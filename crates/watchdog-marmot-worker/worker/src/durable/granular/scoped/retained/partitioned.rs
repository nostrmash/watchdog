//! Bounded copies of a retained snapshot's message tree. Only the image
//! directory entry makes the completed copy visible.
use super::{super::live_messages::{ImageMessages, ImagePage, RestoreMessages}, *};
use cgka_traits::GroupId;

const MESSAGE_ROOT: &str = "retained_image_message_root";
const MESSAGE_ROOT_BYTES: usize = 16 * 1024;
pub(super) const RESTORE_CONFLICT: &str = "retained image no longer owns an exclusive message identity";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Capture {
    pub(super) revision: u64,
    name: String,
    messages: ImageMessages,
    source: String,
    state: String,
    after: u64,
    discarding: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Restore {
    pub(super) revision: u64,
    member: RetainedImageMember,
    pub(super) messages: RestoreMessages,
    source: String,
    state: String,
    after: u64,
    pub(super) ready: bool,
    pub(super) discarding: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Garbage {
    pub(super) revision: u64,
    pub(super) group: String,
    messages: ImageMessages,
}

impl Garbage {
    pub(super) fn take(store: &mut Store<'_>, revision: u64, member: &RetainedImageMember) -> Result<Option<Self>> {
        let Some(point) = &member.messages else { return Ok(None) };
        let name = body_key(&store.cipher, &member.entry.id)?;
        let messages: ImageMessages = store.read(MESSAGE_ROOT, &name, point, MESSAGE_ROOT_BYTES)?;
        live::remove(store, MESSAGE_ROOT, &name)?;
        Ok(Some(Self { revision, group: hex::encode(member.entry.id.group.as_slice()), messages }))
    }

    pub(super) fn namespace(&self) -> u64 {
        self.messages.namespace()
    }
}

impl Restore {
    pub(super) fn validate(&self, group: &GroupId, revision: u64) -> Result<()> {
        if self.messages.namespace() == 0 || self.messages.namespace() > self.revision || self.revision > revision
            || self.member.entry.id.group != *group || self.member.entry.id.kind != RetainedImageKind::Snapshot
            || self.member.pointer.revision > self.revision
        {
            return Err(corrupt());
        }
        Ok(())
    }
}

impl Capture {
    pub(super) fn validate(&self, revision: u64) -> Result<()> {
        if self.messages.namespace() == 0 || self.messages.namespace() > self.revision || self.revision > revision {
            return Err(corrupt());
        }
        Ok(())
    }
}

pub(super) enum Change {
    Begin { tag: String, capture: Capture },
    Ignore { tag: String },
    Discard { group: GroupId },
    Append { group: GroupId, page: ImagePage, finish: Option<Finish> },
    BeginRestore { tag: String, work: Box<Restore> },
    IgnoreRestore { tag: String },
    DiscardRestore { group: GroupId },
    AppendRestore { group: GroupId, page: ImagePage },
    Collect { group: GroupId, namespace: u64 },
}

pub(super) struct Finish {
    root: ImageRoot,
    directory: RetainedImageDirectory,
    body: Box<RetainedImageRecord>,
}

fn state_digest(record: &RetainedImageRecord) -> Result<String> {
    Ok(digest(&serde_json::to_vec(record).map_err(|error| error.to_string())?))
}

fn settled(scope: &mut ScopedAccount<'_>, root: &live::Root, group: &GroupId, revision: u64) -> Result<bool> {
    let tag = hex::encode(group.as_slice());
    Ok(!root.messages.is_detached(group) && !root.custody.contains(&tag)
        && !root.repairs.contains_key(&tag) && !root.replay.contains_key(&tag)
        && !root.messages.cutovers().any(|(_, group)| group == tag)
        && !root.has_pending_output(group, revision)? && !scope.has_unsettled_group_publication(&tag)?)
}

pub(super) fn schedule(mut scope: ScopedAccount<'_>, group: &GroupId, name: &str, fault: Option<&str>) -> Result<Value> {
    if name.is_empty() || name.len() > 128 || name.starts_with("openmls-apply-") {
        return Err("invalid partitioned image name".into());
    }
    let tag = hex::encode(group.as_slice());
    let root = live::Root::open(&mut scope)?;
    if let Some(work) = root.image_captures.get(&tag) {
        return if work.name == name && !work.discarding {
            Ok(json!({"capturePending":true,"through":work.after}))
        } else {
            Err("another partitioned image owns the group".into())
        };
    }
    let revision = u64::try_from(scope.row.revision).map_err(|_| corrupt())?;
    if !settled(&mut scope, &root, group, revision)? {
        return Err("full-image operation requires settled group ownership".into());
    }
    let source = root.messages.image_source(group)?;
    let (session, mut directories) = open_with_images(&mut scope, group, ImageSelection::Committed(root), Vec::new())?;
    let directory = directories.loaded.get(group).ok_or_else(corrupt)?;
    if let Some(entry) = directory.entries.iter().find(|entry| {
        entry.entry.id.kind == RetainedImageKind::Snapshot && entry.entry.id.name == name
    }) {
        return if entry.messages.is_some() { Ok(json!({"captured":true})) } else { Err("image name is already in use".into()) };
    }
    let record = session.storage().capture_partitioned_image(group, name).map_err(|error| error.to_string())?;
    let next = next_revision(scope.row)?;
    seal_body(&scope.store.cipher, next, &record)?;
    let capture = Capture { revision: next, name: name.into(), messages: ImageMessages::new(next),
        source, state: state_digest(&record)?, after: 0, discarding: false };
    let root = directories.live.take().ok_or_else(corrupt)?.root;
    let trace = commit(scope, root, Change::Begin { tag, capture }, fault)?;
    Ok(json!({"capturePending":true,"through":0,"trace":trace}))
}

fn member(scope: &mut ScopedAccount<'_>, group: &GroupId, name: &str) -> Result<Option<RetainedImageMember>> {
    let revision = u64::try_from(scope.row.revision).map_err(|_| corrupt())?;
    let root: ImageRoot = scope.store.read(ROOT, ACCOUNT, scope.head.retained_images.as_ref().ok_or_else(corrupt)?, HEAD_LIMIT)?;
    let key = group_key(&scope.store.cipher, group)?;
    let Some(pointer) = root.groups.get(&key) else { return Ok(None) };
    let bytes = scope.store.bytes(DIRECTORY, &key, pointer, DIRECTORY_BYTES)?;
    let authority = RetainedImageAuthority::new(&scope.store.cipher, GENERATION, revision);
    let directory = RetainedImageDirectory::open(authority, group, pointer, &bytes).map_err(|_| corrupt())?;
    Ok(directory.directory().entries.iter().find(|entry| {
        entry.entry.id.kind == RetainedImageKind::Snapshot && entry.entry.id.name == name
    }).cloned())
}

pub(super) fn is_partitioned(scope: &mut ScopedAccount<'_>, group: &GroupId, name: &str) -> Result<bool> {
    Ok(member(scope, group, name)?.is_some_and(|entry| entry.messages.is_some()))
}

pub(super) fn schedule_restore(mut scope: ScopedAccount<'_>, group: &GroupId, name: &str, fault: Option<&str>) -> Result<Value> {
    let tag = hex::encode(group.as_slice());
    let root = live::Root::open(&mut scope)?;
    let selected = member(&mut scope, group, name)?.ok_or("image not found")?;
    if let Some(work) = root.image_restores.get(&tag) {
        return if work.member == selected && !work.discarding {
            Ok(json!({"restorePending":true,"through":work.after}))
        } else {
            Err("another partitioned restore owns the group".into())
        };
    }
    let revision = u64::try_from(scope.row.revision).map_err(|_| corrupt())?;
    if root.messages.restore_cleanup_pending(group) || !settled(&mut scope, &root, group, revision)? {
        return Err("full-image operation requires settled group ownership".into());
    }
    let source = root.messages.image_source(group)?;
    let (session, mut directories) = open_with_images(&mut scope, group, ImageSelection::Exact(name, RetainedImageKind::Snapshot), Vec::new())?;
    session.storage().validate_partitioned_image_installation(group, name).map_err(|error| error.to_string())?;
    let before = session.storage().capture_partitioned_image(group, name).map_err(|error| error.to_string())?;
    let next = next_revision(scope.row)?;
    let work = Restore { revision: next, member: selected, messages: RestoreMessages::new(next),
        source, state: state_digest(&before)?, after: 0, ready: false, discarding: false };
    let root = directories.live.take().ok_or_else(corrupt)?.root;
    let trace = commit(scope, root, Change::BeginRestore { tag, work: Box::new(work) }, fault)?;
    Ok(json!({"restorePending":true,"through":0,"trace":trace}))
}

pub(super) fn advance(mut scope: ScopedAccount<'_>, mut root: live::Root, group: GroupId) -> Result<Value> {
    let revision = u64::try_from(scope.row.revision).map_err(|_| corrupt())?;
    let tag = hex::encode(group.as_slice());
    let capture = root.image_captures.get(&tag).ok_or_else(corrupt)?;
    let change = if capture.discarding {
        Change::Discard { group }
    } else if capture.source != root.messages.image_source(&group)? || !settled(&mut scope, &root, &group, revision)? {
        Change::Ignore { tag }
    } else {
        let page = root.messages.image_page(&mut scope.store, revision, &group, capture.after)?;
        let finish = if page.complete {
            let name = capture.name.clone();
            let expected = capture.state.clone();
            let (session, mut directories) = open_with_images(&mut scope, &group, ImageSelection::Committed(root), Vec::new())?;
            root = directories.live.take().ok_or_else(corrupt)?.root;
            let body = session.storage().capture_partitioned_image(&group, &name).map_err(|error| error.to_string())?;
            let directory = directories.loaded.remove(&group).ok_or_else(corrupt)?;
            if expected != state_digest(&body)? || directory.entries.iter().any(|entry| entry.entry.id == body.entry.id) {
                let trace = commit(scope, root, Change::Ignore { tag }, None)?;
                return Ok(advanced(trace));
            }
            Some(Finish { root: directories.root, directory, body: Box::new(body) })
        } else { None };
        Change::Append { group, page, finish }
    };
    Ok(advanced(commit(scope, root, change, None)?))
}

pub(super) fn abandon(mut scope: ScopedAccount<'_>, tag: String, restoring: bool) -> Result<Value> {
    let root = live::Root::open(&mut scope)?;
    let change = if restoring { Change::IgnoreRestore { tag } } else { Change::Ignore { tag } };
    let mut result = advanced(commit(scope, root, change, None)?);
    result["imageAbandoned"] = json!(true);
    Ok(result)
}

pub(super) fn collect(scope: ScopedAccount<'_>, root: live::Root, group: GroupId) -> Result<Value> {
    let tag = hex::encode(group.as_slice());
    let namespace = *root.image_garbage.iter().filter(|(_, work)| work.group == tag)
        .min_by_key(|(_, work)| work.revision).ok_or_else(corrupt)?.0;
    Ok(advanced(commit(scope, root, Change::Collect { group, namespace }, None)?))
}

fn advanced(trace: Trace) -> Value {
    json!({"state":"advanced","imageStep":true,"reads":trace.record_reads,"writes":trace.records_written,
        "readBytes":trace.payload_read,"writtenBytes":trace.payload_written})
}

fn commit(scope: ScopedAccount<'_>, root: live::Root, change: Change, fault: Option<&str>) -> Result<Trace> {
    scope.commit_protocol_change(None, None, fault, Some(ProtocolWrite::Live(LiveWrite(LiveChange::Image(root, change)))))
}

impl Change {
    pub(super) fn persist(self, root: &mut live::Root, store: &mut Store<'_>, head: &mut Head, revision: u64) -> Result<()> {
        match self {
            Self::Begin { tag, capture } => {
                if root.image_captures.len() >= MAX_GROUPS || root.image_captures.insert(tag, capture).is_some() {
                    return Err(corrupt());
                }
                root.partitioned_images = true;
            }
            Self::Ignore { tag } => {
                let work = root.image_captures.get_mut(&tag).ok_or_else(corrupt)?;
                work.revision = revision;
                work.discarding = true;
            }
            Self::Discard { group } => {
                let tag = hex::encode(group.as_slice());
                let work = root.image_captures.get_mut(&tag).ok_or_else(corrupt)?;
                work.revision = revision;
                if work.messages.drain(store, revision, &group)? {
                    root.image_captures.remove(&tag);
                }
            }
            Self::Append { group, page, finish } => {
                let tag = hex::encode(group.as_slice());
                let work = root.image_captures.get_mut(&tag).ok_or_else(corrupt)?;
                work.after = page.through;
                work.revision = revision;
                work.messages.append(store, revision, &group, page)?;
                if let Some(mut finish) = finish {
                    let name = body_key(&store.cipher, &finish.body.entry.id)?;
                    let bytes = seal_body(&store.cipher, revision, &finish.body)?;
                    let pointer = store.write_raw(BODY, &name, revision, bytes)?;
                    let messages = store.write(MESSAGE_ROOT, &name, revision, &work.messages, MESSAGE_ROOT_BYTES)?;
                    finish.directory.entries.push(RetainedImageMember { entry: finish.body.entry, pointer, messages: Some(messages) });
                    let name = group_key(&store.cipher, &group)?;
                    let bytes = finish.directory.seal(&store.cipher, GENERATION, revision).map_err(|error| error.to_string())?;
                    let directory = store.write_raw(DIRECTORY, &name, revision, bytes)?;
                    finish.root.groups.insert(name, directory);
                    head.retained_images = Some(store.write(ROOT, ACCOUNT, revision, &finish.root, HEAD_LIMIT)?);
                    root.image_captures.remove(&tag);
                }
            }
            Self::BeginRestore { tag, work } => {
                if root.image_restores.len() >= MAX_GROUPS || root.image_restores.insert(tag, *work).is_some() {
                    return Err(corrupt());
                }
                root.partitioned_images = true;
            }
            Self::IgnoreRestore { tag } => {
                let work = root.image_restores.get_mut(&tag).ok_or_else(corrupt)?;
                work.revision = revision;
                work.discarding = true;
            }
            Self::DiscardRestore { group } => {
                let tag = hex::encode(group.as_slice());
                let work = root.image_restores.get_mut(&tag).ok_or_else(corrupt)?;
                work.revision = revision;
                if work.messages.discard(store, revision, &group)? {
                    root.image_restores.remove(&tag);
                }
            }
            Self::AppendRestore { group, page } => {
                let tag = hex::encode(group.as_slice());
                for (other, restore) in &root.image_restores {
                    if other != &tag && !restore.discarding {
                        for (_, row) in &page.rows {
                            if restore.messages.owns(store, revision, &row.id)? {
                                return Err(RESTORE_CONFLICT.into());
                            }
                        }
                    }
                }
                let work = root.image_restores.get_mut(&tag).ok_or_else(corrupt)?;
                work.after = page.through;
                work.ready = page.complete;
                work.revision = revision;
                work.messages.append(&root.messages, store, revision, &group, page)?;
            }
            Self::Collect { group, namespace } => {
                let work = root.image_garbage.get_mut(&namespace).ok_or_else(corrupt)?;
                work.revision = revision;
                if work.messages.drain(store, revision, &group)? {
                    root.image_garbage.remove(&namespace);
                }
            }
        }
        Ok(())
    }
}

pub(super) async fn advance_restore(mut scope: ScopedAccount<'_>, root: live::Root, group: GroupId, fail_install: bool) -> Result<Value> {
    let revision = u64::try_from(scope.row.revision).map_err(|_| corrupt())?;
    let tag = hex::encode(group.as_slice());
    let work = root.image_restores.get(&tag).ok_or_else(corrupt)?;
    if work.discarding {
        return Ok(advanced(commit(scope, root, Change::DiscardRestore { group }, None)?));
    }
    let name = &work.member.entry.id.name;
    if work.source != root.messages.image_source(&group)? || !settled(&mut scope, &root, &group, revision)?
        || member(&mut scope, &group, name)?.as_ref() != Some(&work.member)
    {
        return Ok(advanced(commit(scope, root, Change::IgnoreRestore { tag }, None)?));
    }
    if work.ready {
        return install(scope, root, group, fail_install.then_some("before_head")).await;
    }
    let key = body_key(&scope.store.cipher, &work.member.entry.id)?;
    let page = if let Some(pointer) = &work.member.messages {
        let saved: ImageMessages = scope.store.read(MESSAGE_ROOT, &key, pointer, MESSAGE_ROOT_BYTES)?;
        saved.read_page(&mut scope.store, revision, &group, work.after)?
    } else {
        let bytes = scope.store.bytes(BODY, &key, &work.member.pointer, IMAGE_BYTES)?;
        let authority = RetainedImageAuthority::new(&scope.store.cipher, GENERATION, revision);
        let saved = RetainedImageRecord::open(authority, &work.member, &bytes).map_err(|_| corrupt())?;
        let (rows, complete) = saved.record().inline_message_page(work.after, 8).map_err(|error| error.to_string())?;
        let through = rows.last().map_or(work.after, |(ordinal, _)| *ordinal);
        ImagePage { rows, through, complete }
    };
    Ok(advanced(commit(scope, root, Change::AppendRestore { group, page }, None)?))
}

async fn install(mut scope: ScopedAccount<'_>, root: live::Root, group: GroupId, fault: Option<&str>) -> Result<Value> {
    let revision = u64::try_from(scope.row.revision).map_err(|_| corrupt())?;
    let tag = hex::encode(group.as_slice());
    let name = root.image_restores.get(&tag).ok_or_else(corrupt)?.member.entry.id.name.clone();
    let (session, mut directories) = open_with_images(&mut scope, &group, ImageSelection::Exact(&name, RetainedImageKind::Snapshot), Vec::new())?;
    let view = directories.live.as_mut().ok_or_else(corrupt)?;
    let work = view.root.image_restores.remove(&tag).ok_or_else(corrupt)?;
    let before = session.storage().capture_partitioned_image(&group, &name).map_err(|error| error.to_string())?;
    if work.state != state_digest(&before)? {
        view.root.image_restores.insert(tag.clone(), work);
        let root = directories.live.take().ok_or_else(corrupt)?.root;
        return Ok(advanced(commit(scope, root, Change::IgnoreRestore { tag }, fault)?));
    }
    session.storage().restore_partitioned_image(&group, &name, work.messages.len(), |id| {
        work.messages.owns(&mut scope.store, revision, id).map_err(cgka_traits::storage::StorageError::Backend)
    }).map_err(|error| error.to_string())?;
    let reader = view.reader.clone();
    work.messages.preview(&reader, &group)?;
    view.restored_image = Some((group, work.messages));
    reader.run(&session, async {
        let trace = scope.commit_protocol_change(Some(&session), None, fault, Some(ProtocolWrite::Update(directories)))?;
        let mut result = advanced(trace);
        result["imageRestored"] = json!(true);
        Ok(result)
    }).await
}
