//! Drives the existing official SQLite peer for disposable hosted fixtures.

use base64::Engine as _;
use cgka_traits::message::StoredMessagePayload;
use cgka_traits::storage::MessageStorage;
use cgka_traits::{GroupId, TransportMessage};
use marmot_worker_interop::OfficialRecipient;
use marmot_worker_runtime::Session;
use marmot_worker_runtime::push::{self, Platform, TokenRecord};
use nostr::event::Event;
use nostr::key::Keys;
use nostr::nips::nip59::UnwrappedGift;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{BufRead, Write};

fn text<'a>(command: &'a Value, field: &str) -> Result<&'a str, String> {
    command[field]
        .as_str()
        .ok_or_else(|| format!("missing {field}"))
}

fn group(command: &Value) -> Result<GroupId, String> {
    hex::decode(text(command, "group")?)
        .map(GroupId::new)
        .map_err(|error| error.to_string())
}

fn transport(value: &Value) -> Result<TransportMessage, String> {
    if value["kind"].is_number() {
        return serde_json::from_value::<transport_nostr_peeler::NostrTransportEvent>(
            value.clone(),
        )
        .map_err(|error| error.to_string())?
        .to_transport_message()
        .map_err(|error| error.to_string());
    }
    serde_json::from_value(value.clone()).map_err(|error| error.to_string())
}

async fn run(
    peer: &OfficialRecipient,
    server: &Keys,
    secondary: &Session,
    control: &Session,
    branches: &mut Vec<Session>,
    command: &Value,
) -> Result<Value, String> {
    match text(command, "op")? {
        "package" => {
            let package = peer.fresh_key_package().await?;
            Ok(json!({"pubkey":peer.public_key_hex(),"bytesHex":hex::encode(package.bytes)}))
        }
        "join" => {
            let group = peer.join_welcome(transport(&command["message"])?).await?;
            Ok(json!({"group":hex::encode(group.as_slice())}))
        }
        "send" => {
            let message = peer
                .send_chat(&group(command)?, text(command, "text")?)
                .await?;
            Ok(json!({"message":message}))
        }
        "ingest" => Ok(json!({"chats":peer.ingest(transport(&command["message"])?).await?})),
        "register_push" => {
            let group_id = group(command)?;
            let server_hex = server.public_key().to_hex();
            let token = b"watchdog-hosted-synthetic-push";
            let mut record = TokenRecord {
                group_id_hex: hex::encode(group_id.as_slice()),
                member_id_hex: peer.public_key_hex(),
                leaf_index: peer.own_leaf(&group_id)?,
                platform: Platform::Fcm,
                token_fingerprint: push::token_fingerprint(Platform::Fcm, token),
                server_pubkey_hex: server_hex.clone(),
                relay_hint: Some(text(command, "relay")?.to_owned()),
                owner_ts: 1_700_000_000,
                encrypted_token: push::encrypt_token(Platform::Fcm, token, &server_hex)?,
                owner_sig: String::new(),
                removed: false,
            };
            record.owner_sig = push::sign_owner_proof(peer.keys(), &record, false)?;
            let registration = json!({
                "v": "marmot-push-v1",
                "tokens": [{
                    "member_id_hex": record.member_id_hex,
                    "leaf_index": record.leaf_index,
                    "platform": record.platform.name(),
                    "token_fingerprint": record.token_fingerprint,
                    "server_pubkey_hex": record.server_pubkey_hex,
                    "relay_hint": record.relay_hint,
                    "encrypted_token": base64::engine::general_purpose::STANDARD.encode(record.encrypted_token),
                    "owner_ts": record.owner_ts,
                    "owner_sig": record.owner_sig,
                }],
            });
            let message = peer
                .send_app(&group_id, 447, &registration.to_string())
                .await?;
            Ok(json!({"message":message}))
        }
        "create_secondary" | "create_control" => {
            let secondary = if text(command, "op")? == "create_control" {
                control
            } else {
                secondary
            };
            let recipient = text(command, "recipient")?;
            let relay = text(command, "relay")?.to_owned();
            let package = Session::key_package_from_relay_event(&command["event"], recipient)
                .map_err(|error| error.to_string())?;
            secondary
                .configure(
                    "isolated-hosted-secondary",
                    recipient,
                    &[relay.clone()],
                    false,
                )
                .map_err(|error| error.to_string())?;
            let (id, mut welcomes) = secondary
                .create_group(
                    "hosted-secondary-welcome",
                    "Hosted secondary",
                    vec![package],
                    vec![relay],
                )
                .await
                .map_err(|error| error.to_string())?;
            if welcomes.len() != 1 {
                return Err("expected one secondary Welcome".into());
            }
            Ok(json!({"group":hex::encode(id.as_slice()), "welcome":welcomes.remove(0)}))
        }
        "secondary_update" => {
            let group = group(command)?;
            let (commit, _) = secondary
                .self_update("hosted-secondary-update", &group)
                .await
                .map_err(|error| error.to_string())?;
            secondary
                .confirm("hosted-secondary-update")
                .await
                .map_err(|error| error.to_string())?;
            let message = secondary
                .send_chat("hosted-secondary-future", &group, text(command, "text")?)
                .await
                .map_err(|error| error.to_string())?;
            Ok(json!({"commit":commit, "message":message}))
        }
        "secondary_chat" => {
            let message = secondary
                .send_chat(
                    "hosted-secondary-after",
                    &group(command)?,
                    text(command, "text")?,
                )
                .await
                .map_err(|error| error.to_string())?;
            Ok(json!({"message":message}))
        }
        "settle" => {
            peer.settle(&group(command)?).await?;
            Ok(json!({"settled":true}))
        }
        "secondary_ingest" | "control_ingest" => {
            let secondary = if text(command, "op")? == "control_ingest" {
                control
            } else {
                secondary
            };
            let chats = secondary
                .ingest(transport(&command["message"])?)
                .await
                .map_err(|error| error.to_string())?;
            Ok(json!({"chats":chats}))
        }
        "competing_commits" => {
            let group = group(command)?;
            let project = "isolated-hosted-secondary";
            let key = [0x73; 32];
            let base = secondary
                .seal(&key, project)
                .map_err(|error| error.to_string())?;
            let author = secondary.public_key_hex();
            let epoch = secondary.epoch(&group).map_err(|error| error.to_string())?;
            let mut messages = Vec::new();
            for index in 0..65 {
                let branch = Session::open(&key, project, &author, &base)
                    .map_err(|error| error.to_string())?;
                let operation = format!("hosted-native-branch-{index}");
                let (commit, _) = branch
                    .self_update(&operation, &group)
                    .await
                    .map_err(|error| error.to_string())?;
                branch
                    .confirm(&operation)
                    .await
                    .map_err(|error| error.to_string())?;
                if branch.epoch(&group).map_err(|error| error.to_string())? != epoch + 1 {
                    return Err("native competing commit did not advance one epoch".into());
                }
                let record = branch
                    .storage()
                    .get_message(&commit.id)
                    .map_err(|error| error.to_string())?;
                let payload = StoredMessagePayload::decode(&record.payload)
                    .map_err(|error| error.to_string())?;
                let wire = payload
                    .as_openmls_wire()
                    .ok_or("native Commit body is unavailable")?;
                let id = hex::encode(Sha256::digest(&wire.payload));
                messages.push(json!({"transport":commit,"id":id}));
                branches.push(branch);
            }
            Ok(json!({"epoch":epoch, "commits":messages}))
        }
        "check_canonical_branch" => {
            let event = transport(&command["message"])?;
            let group = group(command)?;
            let expected = text(command, "text")?;
            let mut winners = Vec::new();
            for (index, branch) in branches.iter().enumerate() {
                if branch
                    .ingest(event.clone())
                    .await
                    .ok()
                    .is_some_and(|chats| chats == [expected])
                {
                    winners.push(index);
                }
            }
            if winners.len() != 1 {
                return Err("expected exactly one native branch to read the hosted chat".into());
            }
            let branch = &branches[winners[0]];
            let next = branch
                .send_chat(
                    "hosted-dense-peer-reply",
                    &group,
                    "native reply after hosted convergence",
                )
                .await
                .map_err(|error| error.to_string())?;
            Ok(
                json!({"winningBranch":winners[0],"epoch":branch.epoch(&group).map_err(|error|error.to_string())?,
                "reply":next}),
            )
        }
        "inspect_trigger" => {
            let event: Event = serde_json::from_value(command["message"].clone())
                .map_err(|error| error.to_string())?;
            event.verify().map_err(|error| error.to_string())?;
            let gift =
                UnwrappedGift::from_gift_wrap(server, &event).map_err(|error| error.to_string())?;
            Ok(json!({"kind":gift.rumor.kind.as_u16()}))
        }
        _ => Err("unrecognized qualification operation".to_owned()),
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let peer = OfficialRecipient::generate()?;
    let server = Keys::generate();
    let secondary = Session::generate()?;
    let control = Session::generate()?;
    let mut branches = Vec::new();
    let mut output = std::io::stdout().lock();
    for input in std::io::stdin().lock().lines() {
        let command = serde_json::from_str::<Value>(&input?)?;
        let response = run(
            &peer,
            &server,
            &secondary,
            &control,
            &mut branches,
            &command,
        )
        .await
        .unwrap_or_else(|error| json!({"error":error}));
        writeln!(output, "{response}")?;
        output.flush()?;
    }
    Ok(())
}
