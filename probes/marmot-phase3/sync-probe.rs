//! Runs synthetic authoritative records through Watchdog's actual sync dispatch.
use super::{display, dynamic, AccountSql, Authority, Fallible, Store};
use crate::durable::{plan_session_sync, Command, Gate};
use cgka_traits::GroupId;
use serde_json::{json, Value};
use worker::SqlStorageValue;

const EXACT: &str = "phase3-recovery/";
const ORDINARY: &str = "phase3-sync/";

fn open<'a>(
    sql: &'a AccountSql,
    master: &'a [u8; 32],
    project: &'a str,
) -> Fallible<Option<(Store<'a>, Authority, i64)>> {
    if sql
        .exec(
            "SELECT name FROM sqlite_master WHERE type='table' AND name='probe_head'",
            None,
        )
        .map_err(display)?
        .raw()
        .next()
        .transpose()
        .map_err(display)?
        .is_none()
    {
        return Ok(None);
    }
    let rows = sql
        .exec(
            "SELECT account, generation, revision FROM probe_head WHERE id=1",
            None,
        )
        .map_err(display)?
        .raw()
        .next()
        .transpose()
        .map_err(display)?;
    let Some(rows) = rows else {
        return Ok(None);
    };
    let SqlStorageValue::String(account) = &rows[0] else {
        return Err("invalid qualification account".into());
    };
    let revision = super::sql_i64(&rows[2])?;
    let mut db = Store {
        sql,
        master,
        project,
        account: account.clone(),
        generation: super::sql_i64(&rows[1])?.try_into().map_err(display)?,
        io: Default::default(),
        read_budget: None,
    };
    let (version, sealed) = db
        .raw("authority")?
        .ok_or("qualification sync authority missing")?;
    if version != revision {
        return Err("stale qualification sync authority".into());
    }
    let root: Authority = db.decode("authority", version, &sealed)?;
    if !root.message_ledger {
        return Err("qualification sync requires authoritative messages".into());
    }
    Ok(Some((db, root, revision)))
}

pub(in crate::durable) fn plan(
    sql: &AccountSql,
    master: &[u8; 32],
    project: &str,
    command: &Command,
) -> Fallible<Option<Gate>> {
    let Some((mut db, root, _)) = open(sql, master, project)? else {
        return Ok(None);
    };
    let (session, _, _) = db.hydrate(&root, false)?;
    let mut gate = plan_session_sync(&session, true, command)?;
    let pull = gate
        .pull
        .as_mut()
        .ok_or("missing qualification sync plan")?;
    for stream in &mut pull.streams {
        *stream = format!("{ORDINARY}{stream}");
    }
    for encoded in std::iter::once(&root.group).chain(root.secondary.iter()) {
        let group = GroupId::new(hex::decode(encoded).map_err(display)?);
        if let Some((position, id)) = dynamic::planned_recovery(&mut db, &root, &group)? {
            pull.filters.push(json!({"ids":[id],"limit":1}));
            pull.streams.push(format!("{EXACT}{encoded}/{position}"));
        }
    }
    Ok(Some(gate))
}

pub(in crate::durable) async fn ingest(
    sql: &AccountSql,
    master: &[u8; 32],
    project: &str,
    events: Vec<Value>,
    stream: &str,
) -> Fallible<Value> {
    let (mut db, mut root, revision) =
        open(sql, master, project)?.ok_or("missing qualification sync state")?;
    if let Some(key) = stream.strip_prefix(EXACT) {
        let (encoded, position) = key
            .split_once('/')
            .ok_or("invalid planned recovery scope")?;
        if encoded != root.group && root.secondary.as_deref() != Some(encoded) {
            return Err("planned recovery group does not belong to the account".into());
        }
        let group = GroupId::new(hex::decode(encoded).map_err(display)?);
        let result = dynamic::ingest_planned_recovery(
            &mut db,
            &mut root,
            revision,
            &group,
            position.parse().map_err(display)?,
            events,
        )
        .await?;
        return Ok(json!({"stream":stream,"failed":false,"recovery":result,
            "chats":result["output"]["chats"].as_array().cloned().unwrap_or_default()}));
    }
    let ordinary_stream = stream
        .strip_prefix(ORDINARY)
        .ok_or("unknown qualification sync stream")?;
    dynamic::ingest_ordinary_sync(&mut db, &mut root, revision, ordinary_stream, events).await
}
