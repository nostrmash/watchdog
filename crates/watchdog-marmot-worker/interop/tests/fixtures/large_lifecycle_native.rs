//! Pinned native reference for genuinely matching large lifecycle workloads.

use super::*;

#[tokio::test]
#[ignore = "explicit native Phase 3A scale qualification"]
async fn qualification_native_true_large_staged_artifacts() {
    use cgka_traits::TransportEnvelope;
    use cgka_traits::app_components::{AppComponentData, NostrRoutingV1, encode_nostr_routing_v1};
    use cgka_traits::engine::CreateGroupRequest;
    use cgka_traits::message::{MessageState, StoredMessagePayload};
    use cgka_traits::storage::GroupStorage;
    use sha2::{Digest, Sha256};
    const COUNT: usize = 129;
    async fn relay_package(peer: &OfficialRecipient) -> KeyPackage {
        use base64::Engine as _;
        use nostr::event::FinalizeEvent;
        use nostr::prelude::{EventBuilder, Kind};
        let package = peer.fresh_key_package().await.unwrap();
        let event = EventBuilder::new(
            Kind::Custom(30443),
            base64::engine::general_purpose::STANDARD.encode(package.bytes),
        )
        .finalize(peer.keys())
        .unwrap();
        marmot_worker_runtime::Session::key_package_from_relay_event(
            &serde_json::to_value(event).unwrap(),
            &peer.public_key_hex(),
        )
        .unwrap()
    }
    use cgka_traits::capabilities::{Capability, CapabilityRequirement, Feature, RequirementLevel};
    let mut features = FeatureRegistry::new();
    features.register(
        Feature("self-remove"),
        CapabilityRequirement {
            requires: Capability::Proposal(10),
            level: RequirementLevel::Required,
            description: "MIP-03",
        },
    );
    let client = || {
        OfficialRecipient::generate()
            .unwrap()
            .with_app_capabilities(features.clone(), vec![])
    };
    let author = client();
    let observer = client();
    let mut engine = author.engine().unwrap();
    let (group, created) = engine
        .create_group(CreateGroupRequest {
            name: "synthetic canonical scale".into(),
            description: String::new(),
            members: vec![relay_package(&observer).await],
            required_features: vec![],
            app_components: vec![AppComponentData {
                component_id: NOSTR_ROUTING_COMPONENT_ID,
                data: encode_nostr_routing_v1(
                    &NostrRoutingV1::new([7; 32], vec!["ws://127.0.0.1:7777".to_owned()]).unwrap(),
                )
                .unwrap(),
            }],
            initial_admins: vec![],
        })
        .await
        .unwrap();
    let SendResult::FoundingGroupCreated { mut welcomes } = created else {
        panic!("expected current founding commit")
    };
    observer
        .join_welcome(welcomes.pop().unwrap())
        .await
        .unwrap();
    let mut peers = Vec::new();
    let mut packages = Vec::new();
    for _ in 0..COUNT {
        let peer = client();
        packages.push(relay_package(&peer).await);
        peers.push(peer);
    }
    let source = author.storage.get_group(&group).unwrap().epoch;
    let intent = || SendIntent::Invite {
        group_id: group.clone(),
        key_packages: packages.clone(),
        initial_admins: vec![],
    };
    let rejected = engine.send(intent()).await.unwrap();
    let SendResult::GroupEvolution {
        pending,
        welcomes,
        msg,
    } = rejected
    else {
        panic!("expected staged invite")
    };
    assert_eq!(welcomes.len(), COUNT);
    assert_eq!(author.storage.get_group(&group).unwrap().epoch, source);
    assert_eq!(
        engine.staged_invite_welcome_ids(&msg.id).unwrap().len(),
        COUNT
    );
    engine.publish_failed(pending).await.unwrap();
    assert_eq!(author.storage.get_group(&group).unwrap().epoch, source);
    for welcome in &welcomes {
        let row = author.storage.get_message(&welcome.id).unwrap();
        assert_eq!(row.state, MessageState::Failed);
    }
    println!(
        "qualification_large_welcome_rollback count={}",
        welcomes.len()
    );
    let SendResult::GroupEvolution {
        pending,
        welcomes,
        msg,
    } = engine.send(intent()).await.unwrap()
    else {
        panic!("expected fresh staged invite")
    };
    assert_eq!(welcomes.len(), COUNT);
    let mut bytes = 0;
    for welcome in &welcomes {
        let row = author.storage.get_message(&welcome.id).unwrap();
        bytes += row.payload.len();
        assert_eq!(row.state, MessageState::Sent);
        assert_eq!(
            StoredMessagePayload::decode(&row.payload)
                .unwrap()
                .as_staged_invite_welcome()
                .map(|(message, origin)| (message, origin)),
            Some((welcome, &msg.id))
        );
    }
    assert_eq!(author.storage.get_group(&group).unwrap().epoch, source);
    engine.confirm_published(pending).await.unwrap();
    assert_eq!(
        author.storage.get_group(&group).unwrap().epoch.0,
        source.0 + 1
    );
    observer.ingest(msg).await.unwrap();
    observer.settle(&group).await.unwrap();
    println!("qualification_large_welcome_confirmation count={COUNT} native_stored_bytes={bytes}");
    let mut proposals = Vec::new();
    for peer in &peers {
        let recipient = peer.keys.public_key().to_bytes();
        let welcome = welcomes
            .iter()
            .find(|welcome| {
                matches!(&welcome.envelope,
            TransportEnvelope::Welcome { recipient: owner } if owner.as_slice() == recipient)
            })
            .unwrap();
        peer.join_welcome(welcome.clone()).await.unwrap();
        let SendResult::Proposal { msg, .. } = peer
            .engine()
            .unwrap()
            .send(SendIntent::Leave {
                group_id: group.clone(),
            })
            .await
            .unwrap()
        else {
            panic!("expected SelfRemove proposal")
        };
        // Derive exact stored native identities by comparing ledger memberships,
        // never from outer transport event IDs.
        let before = author
            .storage
            .list_messages(&group, EpochId(source.0 + 1))
            .unwrap()
            .into_iter()
            .map(|row| row.id)
            .collect::<std::collections::HashSet<_>>();
        engine.ingest(msg).await.unwrap();
        let added = author
            .storage
            .list_messages(&group, EpochId(source.0 + 1))
            .unwrap()
            .into_iter()
            .find(|row| !before.contains(&row.id) && row.state == MessageState::Created)
            .expect("one new authenticated retained proposal");
        assert!(
            StoredMessagePayload::decode(&added.payload)
                .unwrap()
                .as_openmls_wire()
                .is_some()
        );
        proposals.push(added.id);
    }
    assert_eq!(
        author.storage.get_group(&group).unwrap().epoch.0,
        source.0 + 1
    );
    println!(
        "qualification_large_proposal_input count={} manifest_digest={}",
        proposals.len(),
        hex::encode(Sha256::digest(
            proposals
                .iter()
                .flat_map(|id| id.as_slice().iter().copied())
                .collect::<Vec<_>>()
        ))
    );
    tokio::time::sleep(std::time::Duration::from_millis(1300)).await;
    engine.advance_convergence(&group).await.unwrap();
    let auto = engine
        .drain_auto_publish()
        .into_iter()
        .next()
        .expect("auto-commit consumes same-epoch self-removes");
    engine.confirm_published(auto.pending).await.unwrap();
    assert_eq!(
        author.storage.get_group(&group).unwrap().epoch.0,
        source.0 + 2
    );
    for proposal in &proposals {
        assert_eq!(
            author.storage.get_message(proposal).unwrap().state,
            MessageState::Processed
        );
    }
    println!(
        "qualification_large_proposal_confirmation count={}",
        proposals.len()
    );
}
