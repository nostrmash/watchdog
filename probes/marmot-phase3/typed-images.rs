//! Scratch migration of a real sealed protocol document through the typed row writer.
use super::{display, Authority, Fallible, Session, Store};
use cgka_traits::GroupId;
use serde_json::{json, Value};

pub(super) fn run(
    db: &mut Store<'_>,
    root: &mut Authority,
    revision: i64,
    action: &str,
) -> Fallible<Value> {
    let group = GroupId::new(hex::decode(&root.group).map_err(display)?);
    let (session, index, before) = db.hydrate(root, false)?;
    let epoch = session.epoch(&group).map_err(display)?;
    let mut source = None;
    let session = match action {
        "import" => {
            session
                .storage()
                .probe_seed_typed_images(&group)
                .map_err(display)?;
            let (sealed, journal) = session
                .seal_protocol(db.master, db.project)
                .map_err(display)?;
            let imported =
                Session::open_publications(db.master, db.project, &db.account, &sealed, journal)
                    .map_err(display)?;
            source = Some(json!({
                "sealedBytes":sealed.len(),"plainBytes":imported.committed_plain_bytes()
            }));
            imported
        }
        "restore" => {
            session
                .storage()
                .probe_restore_typed_images(&group)
                .map_err(display)?;
            session
        }
        _ => return Err("unknown typed-image probe action".into()),
    };
    if session.epoch(&group).map_err(display)? != epoch || session.public_key_hex() != db.account {
        return Err("typed protocol image changed account or epoch".into());
    }
    let next = revision
        .checked_add(1)
        .ok_or("typed image revision exhausted")?;
    db.sql.transaction(|| {
        db.save_protocol(root, next, &session, index, &before)?;
        db.activate(revision, root)
    })?;
    Ok(json!({"revision":next,"epoch":epoch,"source":source,"trace":db.io}))
}
