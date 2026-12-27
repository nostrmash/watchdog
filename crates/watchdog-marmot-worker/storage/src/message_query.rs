//! Pinned canonical message predicates used by the retained runtime and ledger.

use cgka_traits::message::{MessageRecord, MessageState, StoredMessagePayload};
use cgka_traits::storage::OpenMlsContentFilter;
use cgka_traits::{EpochId, GroupId};
use openmls::prelude::tls_codec::Deserialize as _;
use openmls::prelude::{ContentType, MlsMessageBodyIn, MlsMessageIn, ProtocolMessage};

#[derive(Clone, Debug)]
pub struct MessageQuery {
    pub group: GroupId,
    pub states: Vec<MessageState>,
    pub after_epoch: EpochId,
    pub through_epoch: Option<EpochId>,
    pub content: Option<OpenMlsContentFilter>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum MessageContent {
    Unclassified,
    Other,
    Application,
    Proposal,
    Commit,
}

// Match the pinned native parser. Unclassifiable records are always offered
// to the canonical engine rather than inferred from the storage epoch.
pub fn message_content(row: &MessageRecord) -> (MessageContent, u64) {
    use MessageContent::*;
    let Ok(payload) = StoredMessagePayload::decode(&row.payload) else {
        return (Unclassified, 0);
    };
    let Some(wire) = payload.as_openmls_wire() else {
        return (Other, 0);
    };
    let Ok(message) = MlsMessageIn::tls_deserialize_exact(&wire.payload) else {
        return (Unclassified, 0);
    };
    let protocol: ProtocolMessage = match message.extract() {
        MlsMessageBodyIn::PrivateMessage(private) => private.into(),
        MlsMessageBodyIn::PublicMessage(public) => public.into(),
        _ => return (Unclassified, 0),
    };
    let epoch = protocol.epoch().as_u64();
    if i64::try_from(epoch).is_err() {
        return (Unclassified, 0);
    }
    (
        match protocol.content_type() {
            ContentType::Application => Application,
            ContentType::Proposal => Proposal,
            ContentType::Commit => Commit,
        },
        epoch,
    )
}

impl MessageQuery {
    pub fn could_match(
        &self,
        state: MessageState,
        through_record_epoch: u64,
        from_record_epoch: u64,
        content: MessageContent,
        from_wire_epoch: u64,
        through_wire_epoch: u64,
    ) -> bool {
        if !self.record_range_matches(state, from_record_epoch, through_record_epoch) {
            return false;
        }
        use MessageContent::*;
        use OpenMlsContentFilter::*;
        match self.content {
            None => true,
            Some(_) if content == Unclassified => true,
            Some(WithoutProcessedApplications) => {
                content != Other && (content != Application || state != MessageState::Processed)
            }
            Some(WithoutProcessedApplicationsThrough(epoch)) => {
                content != Other
                    && (content != Application
                        || state != MessageState::Processed
                        || through_wire_epoch > epoch.0)
            }
            Some(Commits) => content == Commit,
            Some(ApplicationsAt(epoch)) => {
                content == Application && (from_wire_epoch..=through_wire_epoch).contains(&epoch.0)
            }
            Some(CommitsAndProposalsBetween { from, through }) => {
                matches!(content, Commit | Proposal)
                    && through_wire_epoch >= from.0
                    && from_wire_epoch <= through.0
            }
        }
    }

    fn record_range_matches(&self, state: MessageState, from: u64, through: u64) -> bool {
        through >= self.after_epoch.0
            && self.through_epoch.is_none_or(|epoch| from <= epoch.0)
            && (self.states.is_empty() || self.states.contains(&state))
    }

    pub fn matches(&self, row: &MessageRecord) -> bool {
        if row.group_id != self.group {
            return false;
        }
        let epoch = row.epoch.0;
        let (content, wire_epoch) =
            if self.content.is_some() && self.record_range_matches(row.state, epoch, epoch) {
                message_content(row)
            } else {
                (MessageContent::Unclassified, 0)
            };
        self.could_match(row.state, epoch, epoch, content, wire_epoch, wire_epoch)
    }
}
