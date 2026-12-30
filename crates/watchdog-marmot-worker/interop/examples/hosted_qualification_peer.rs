//! Drives the existing official SQLite peer for disposable hosted fixtures.

use base64::Engine as _;
use cgka_traits::{GroupId, TransportMessage};
use marmot_worker_interop::OfficialRecipient;
use marmot_worker_runtime::Session;
use marmot_worker_runtime::push::{self, Platform, TokenRecord};
use nostr::event::Event;
use nostr::key::Keys;
use nostr::nips::nip59::UnwrappedGift;
use serde_json::{Value, json};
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
        "create_secondary" => {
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
    let mut output = std::io::stdout().lock();
    for input in std::io::stdin().lock().lines() {
        let command = serde_json::from_str::<Value>(&input?)?;
        let response = run(&peer, &server, &secondary, &command)
            .await
            .unwrap_or_else(|error| json!({"error":error}));
        writeln!(output, "{response}")?;
        output.flush()?;
    }
    Ok(())
}
