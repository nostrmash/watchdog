//! Prepare the large MWG5 ledger rows while the MWG5 head remains authoritative.
use super::*;
use marmot_worker_runtime::LiveProtocolRecords;

pub(super) const STAGE: &str = "retained_import_stage";
const MESSAGE_BATCH: usize = 16;
const TRANSPORT_BATCH: usize = 32;
const BATCH_BYTES: usize = 256 * 1024;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::durable::granular::scoped) struct Prepared {
    source: String,
    material: String,
    processed: usize,
    verified_messages: usize,
    verified_processed: usize,
    root: live::Root,
    aborting: bool,
    pub(super) budget: u64,
    promotion_body_bytes: u64,
}

impl Prepared {
    pub(super) fn finish(self, mut records: LiveProtocolRecords) -> Result<live::Edit> {
        if self.aborting || self.root.messages.last() != records.messages.len() as u64
            || self.processed != records.processed.len() || material_digest(&mut records)? != self.material
            || self.verified_messages != records.messages.len() || self.verified_processed != records.processed.len()
        {
            return Err("migration source or preparation changed".into());
        }
        Ok(live::Edit::PromoteImport(self.root, records))
    }
}

fn message_batch(rows: &[cgka_traits::message::MessageRecord]) -> &[cgka_traits::message::MessageRecord] {
    let mut bytes = 0;
    let mut count = 0;
    for row in rows.iter().take(MESSAGE_BATCH) {
        if count != 0 && bytes + row.payload.len() > BATCH_BYTES { break; }
        bytes += row.payload.len();
        count += 1;
    }
    &rows[..count]
}

fn material_digest(records: &mut LiveProtocolRecords) -> Result<String> {
    // Messages carry the legacy order. Processed transport ownership is a map.
    records.processed.sort_unstable_by(|(left, _), (right, _)| left.as_slice().cmp(right.as_slice()));
    serde_json::to_vec(&(&records.messages, &records.processed)).map(|encoded| digest(&encoded)).map_err(|_| corrupt())
}

fn load_stage(store: &mut Store<'_>) -> Result<Option<(u64, Prepared)>> {
    let Some((revision, bytes)) = store.raw(STAGE, ACCOUNT, RECORD_LIMIT + 30)? else { return Ok(None) };
    let prepared = store.cipher.open(Store::scope(STAGE, ACCOUNT, revision), &bytes, RECORD_LIMIT)
        .map_err(|_| corrupt())?;
    Ok(Some((revision, prepared)))
}

fn fence(sql: &AccountSql, source: &Row) -> Result<()> {
    let current = load(sql)?.ok_or("account is not initialized")?;
    if current.revision != source.revision || current.writer != source.writer || current.sealed != source.sealed {
        return Err("revision_conflict".into());
    }
    verify_history_hold(sql)
}

pub(in crate::durable) fn retained_migration(
    sql: &AccountSql, key: [u8; 32], project: &str, action: &str, budget: u64, expected_revision: u64,
) -> Result<Value> {
    let source = load(sql)?.ok_or("account is not initialized")?;
    if source.revision as u64 != expected_revision || !is_outcomes(&source) {
        return Err("revision_conflict".into());
    }
    let mut scope = ScopedAccount::open(sql, key, project, &source)?.ok_or_else(corrupt)?;
    let budget = scope.head.admission_budget.map_or(budget, |stored| stored.min(budget));
    let previous = load_stage(&mut scope.store)?;
    if action == "preflight" {
        let mut result = preflight(&mut scope, true)?;
        result["approvedBudgetBytes"] = json!(budget);
        let promotion_body_bytes = ["sourceSealedBytes", "baseSealedBytes", "imageSealedBytes", "typedOpenMlsSealedBytes", "pendingOutputSealedBytes"]
            .iter().filter_map(|field| result[*field].as_u64()).sum::<u64>();
        result["promotionBodyBytes"] = json!(promotion_body_bytes);
        result["stagingPending"] = json!(previous.is_some());
        if let Some((revision, prepared)) = &previous {
            result["stagedMessages"] = json!(prepared.root.messages.last());
            result["stagedProcessedTransport"] = json!(prepared.processed);
            result["verifiedMessages"] = json!(prepared.verified_messages);
            result["verifiedProcessedTransport"] = json!(prepared.verified_processed);
            result["stagingStale"] = json!(*revision != next_revision(&source)? || prepared.source != digest(&source.sealed));
            result["stagingAborting"] = json!(prepared.aborting);
        }
        return Ok(result);
    }
    if action == "abort" {
        let Some((revision, mut stage)) = previous else { return Ok(json!({"abortPending":false})) };
        return sql.transaction(|| {
            fence(sql, &source)?;
            // These families are written by ledger preparation only. MWG5
            // has no active root for them. The phase flag fences promotion
            // after a partial sweep, including a lost response.
            let deleted = sql.exec("DELETE FROM marmot_granular WHERE generation = ? AND revision = ?
                AND (family,name) IN (SELECT family,name FROM marmot_granular WHERE generation = ? AND revision = ?
                AND family IN ('mdk-message','mdk-message-id','mdk-selector','retained_live_deferred','retained_live_processed_transport')
                ORDER BY family,name LIMIT 64)", vec![(GENERATION as i64).into(), (revision as i64).into(),
                (GENERATION as i64).into(), (revision as i64).into()]).map_err(|error| error.to_string())?.rows_written();
            if deleted < 64 {
                live::remove(&scope.store, STAGE, ACCOUNT)?;
            } else {
                stage.aborting = true;
                scope.store.write(STAGE, ACCOUNT, revision, &stage, RECORD_LIMIT)?;
            }
            Ok(json!({"abortPending":deleted == 64,"deleted":deleted}))
        });
    }

    let next = next_revision(&source)?;
    let source_digest = digest(&source.sealed);
    let session = scope.protocol()?;
    let binding = SealBinding { project_id: project, account_hex: &source.account_hex };
    let (mut base, images) = session.retained_image_import(binding).map_err(|error| error.to_string())?;
    let mut records = base.detach_live_records();
    let promotion_body_bytes = if previous.is_none() {
        live::check_import(base.groups().cloned(), &records, true)?;
        check_envelope(base.groups().count(), images.len())?;
        let mut bytes = scope.head.protocol.sealed_bytes as u64
            + live::import_typed_bytes(&scope.store.cipher, next, &records)?
            + output::import_body_bytes(&scope.store.cipher, next, &records.outputs)?;
        let base_bytes = base.seal(&scope.store.cipher, GENERATION, next).map_err(|error| error.to_string())?.len();
        if base_bytes > PROTOCOL_LIMIT { return Err("granular protocol capacity exhausted".into()); }
        bytes += base_bytes as u64;
        for image in &images { bytes += seal_body(&scope.store.cipher, next, image)?.len() as u64; }
        bytes
    } else { 0 };
    let has_preparation = previous.is_some();
    let mut stage = match previous {
        None if action == "stage" => Prepared {
            source: source_digest, material: material_digest(&mut records)?, processed: 0,
            verified_messages: 0, verified_processed: 0, root: live::Root::default(), aborting: false, budget, promotion_body_bytes,
        },
        Some((revision, stage)) if revision == next && stage.source == source_digest && !stage.aborting => stage,
        None => return Err("staging generation is incomplete".into()),
        Some(_) => return Err("revision_conflict".into()),
    };
    records.processed.sort_unstable_by(|(left, _), (right, _)| left.as_slice().cmp(right.as_slice()));
    let offset = usize::try_from(stage.root.messages.last()).map_err(|_| corrupt())?;
    let verified = stage.verified_messages == records.messages.len() && stage.verified_processed == records.processed.len();
    if action == "promote" {
        if !verified { return Err("staging generation is incomplete".into()); }
        stage.root.messages.validate(base.groups().cloned(), next)?;
        let source = scope.head.protocol.clone();
        let sealed = scope.store.bytes("protocol", ACCOUNT, &source, PROTOCOL_LIMIT)?;
        stage.budget = budget;
        let trace = scope.commit_protocol_change(Some(&session), None, None,
            Some(ProtocolWrite::Import { source, sealed, prepared: Some(stage) }))?;
        return Ok(json!({"format":"MWIL","revision":next,"trace":trace}));
    }
    if action != "stage" { return Err("unsupported migration action".into()); }
    if verified && has_preparation { return Ok(json!({"ready":true,"messages":offset,"processedTransport":stage.processed})); }
    sql.transaction(|| {
        fence(sql, &source)?;
        let pending = records.messages.get(offset..).ok_or_else(corrupt)?;
        if !pending.is_empty() {
            stage.root.messages.import(&mut scope.store, next, message_batch(pending).to_vec())?;
        } else if stage.processed < records.processed.len() {
            let pending = records.processed.get(stage.processed..).ok_or_else(corrupt)?;
            let count = pending.len().min(TRANSPORT_BATCH);
            stage.root.messages.commit_processed(&mut scope.store, next, &pending[..count], &Default::default())?;
            stage.processed += count;
        } else if stage.verified_messages < records.messages.len() {
            let batch = message_batch(&records.messages[stage.verified_messages..]);
            stage.root.messages.verify_import_page(&mut scope.store, next, stage.verified_messages, batch, &[])?;
            stage.verified_messages += batch.len();
        } else if stage.verified_processed < records.processed.len() {
            let pending = &records.processed[stage.verified_processed..];
            let batch = &pending[..pending.len().min(TRANSPORT_BATCH)];
            stage.root.messages.verify_import_page(&mut scope.store, next, 0, &[], batch)?;
            stage.verified_processed += batch.len();
        }
        let messages = stage.root.messages.last();
        let ready = stage.verified_messages == records.messages.len() && stage.verified_processed == records.processed.len();
        scope.store.write(STAGE, ACCOUNT, next, &stage, RECORD_LIMIT)?;
        migration_room(sql, Some(budget), scope.head.unresolved, PROMOTION_ALLOWANCE.saturating_add(stage.promotion_body_bytes))?;
        Ok(json!({"ready":ready,"messages":messages,"processedTransport":stage.processed,"trace":scope.store.trace}))
    })
}
