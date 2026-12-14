//! Catalog revisions and dedicated sender credentials.
//!
//! Rollback publishes an older document as a new revision. It does not make a
//! revoked sender usable again, and neither the exported catalog nor an audit
//! row contains the secret. The native store persists this book; this module
//! does not open a database.

use crate::catalog::{validate_catalog, CatalogTrust, Runtime};
use crate::crypto::sha256_hex;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditRow {
    pub operation: String,
    pub credential_id: Option<String>,
    pub previous_credential_id: Option<String>,
    pub revision_id: Option<u64>,
    pub at: i64,
}

/// One credential as the store sees it. The secret is empty once revoked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialRecord {
    pub id: String,
    pub project_id: String,
    pub secret: String,
    pub usable: bool,
}

/// One immutable catalog document, including the text the export returns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredRevision {
    pub id: u64,
    pub hash: String,
    pub author: String,
    pub at: i64,
    pub document: String,
}

/// The whole book. Persistence uses this to write and to reload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogSnapshot {
    pub revisions: Vec<StoredRevision>,
    pub active: Option<u64>,
    pub credentials: Vec<CredentialRecord>,
    pub audits: Vec<AuditRow>,
}

struct Revision {
    id: u64,
    hash: String,
    author: String,
    at: i64,
    document: String,
}

/// A revision the store has not written yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedRevision {
    pub id: u64,
    pub document: String,
    pub hash: String,
    pub author: String,
    pub at: i64,
    pub operation: String,
}

/// A self-hosted catalog change. Rollback names an existing revision.
pub enum DocumentChange<'a> {
    Publish { document: &'a str },
    Rollback { revision_id: u64 },
}

/// The stored facts for one catalog revision. The document itself is read
/// through [`CatalogBook::export_document`] for the active revision.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RevisionRecord {
    pub id: u64,
    pub hash: String,
    pub author: String,
    pub at: i64,
}

struct Credential {
    id: String,
    project_id: String,
    secret: String,
    usable: bool,
}

/// A credential an operator route may show or reference. There is no secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialMeta {
    pub id: String,
    pub project_id: String,
    pub purpose: String,
    pub usable: bool,
}

fn audit_operation_ok(operation: &str) -> bool {
    if matches!(
        operation,
        "issue"
            | "rotate"
            | "revoke"
            | "publish"
            | "rollback"
            | "import"
            | "delete"
            | "recover"
            | "backup"
    ) {
        return true;
    }
    // A repeated setup names the attempt. The suffix is an operation identity,
    // not a second copy of the secret.
    let Some(identity) = operation.strip_prefix("import:") else {
        return false;
    };
    !identity.is_empty()
        && identity.len() <= 96
        && identity
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b':'))
}

fn purpose_tag(purpose: &str) -> Option<&'static str> {
    match purpose {
        "nostr_sender" => Some("sender"),
        "probe" => Some("probe"),
        "email" => Some("email"),
        "telegram" => Some("telegram"),
        "enable" => Some("enable"),
        "target" => Some("target"),
        _ => None,
    }
}

fn pack(purpose: &str, material: &str) -> String {
    format!("{purpose}\u{1e}{material}")
}

fn material_of(secret: &str) -> &str {
    let Some((_, rest)) = secret.split_once('\u{1e}') else {
        return secret;
    };
    match rest.split_once('\u{1e}') {
        Some((_, material)) => material,
        None => rest,
    }
}

fn destination_of(secret: &str) -> &str {
    let Some((_, rest)) = secret.split_once('\u{1e}') else {
        return "";
    };
    match rest.split_once('\u{1e}') {
        Some((destination, _)) => destination,
        None => "",
    }
}

fn purpose_of<'a>(secret: &'a str, id: &str) -> &'a str {
    if let Some((purpose, _)) = secret.split_once('\u{1e}') {
        return purpose;
    }
    if id.starts_with("cred-probe-") {
        "probe"
    } else if id.starts_with("cred-email-") {
        "email"
    } else if id.starts_with("cred-telegram-") {
        "telegram"
    } else if id.starts_with("cred-enable-") {
        "enable"
    } else if id.starts_with("cred-target-") {
        "target"
    } else {
        "nostr_sender"
    }
}

#[derive(Default)]
pub struct CatalogBook {
    revisions: Vec<Revision>,
    active: Option<u64>,
    credentials: Vec<Credential>,
    audits: Vec<AuditRow>,
}

impl CatalogBook {
    pub fn issue_sender(
        &mut self,
        project_id: &str,
        entropy: &[u8; 32],
        at: i64,
    ) -> Result<String, String> {
        if !id_ok(project_id) {
            return Err("credential project must be an id".into());
        }
        let id = format!("cred-{}", &sha256_hex(entropy)[..16]);
        if self.credentials.iter().any(|row| row.id == id) {
            return Err("credential already issued".into());
        }
        let secret = hex::encode(entropy);
        self.credentials.push(Credential {
            id: id.clone(),
            project_id: project_id.to_string(),
            secret,
            usable: true,
        });
        self.audits.push(AuditRow {
            operation: "issue".to_string(),
            credential_id: Some(id.clone()),
            previous_credential_id: None,
            revision_id: self.active,
            at,
        });
        Ok(id)
    }

    /// Issues a new sender for the same project. The previous id stays usable
    /// until [`revoke`](Self::revoke).
    pub fn rotate(
        &mut self,
        previous_id: &str,
        entropy: &[u8; 32],
        at: i64,
    ) -> Result<String, String> {
        let project_id = self
            .credentials
            .iter()
            .find(|row| row.id == previous_id && row.usable)
            .map(|row| row.project_id.clone())
            .ok_or_else(|| "credential is not active".to_string())?;
        let id = self.issue_sender(&project_id, entropy, at)?;
        if let Some(row) = self.audits.last_mut() {
            row.operation = "rotate".to_string();
            row.previous_credential_id = Some(previous_id.to_string());
        }
        Ok(id)
    }

    pub fn revoke(&mut self, id: &str, at: i64) -> Result<(), String> {
        let Some(row) = self.credentials.iter_mut().find(|row| row.id == id) else {
            return Err("unknown credential".into());
        };
        row.usable = false;
        row.secret.clear();
        let active = self.active;
        self.audits.push(AuditRow {
            operation: "revoke".to_string(),
            credential_id: Some(id.to_string()),
            previous_credential_id: None,
            revision_id: active,
            at,
        });
        Ok(())
    }

    /// Stores a dedicated secret. A Nostr sender must be an `nsec` the caller
    /// already checked. The packed secret is not returned.
    pub fn import_material(
        &mut self,
        project_id: &str,
        purpose: &str,
        material: &str,
        entropy: &[u8; 32],
        at: i64,
    ) -> Result<String, String> {
        self.store_material(project_id, purpose, material, entropy, at, "import")
    }

    /// Names the one target a stored probe token may be sent with.
    /// The destination stays inside the sealed secret. It is not a new column.
    pub fn bind_probe_destination(&mut self, id: &str, destination: &str) -> Result<(), String> {
        if !id_ok(destination) {
            return Err("credential destination is invalid".into());
        }
        let Some(row) = self
            .credentials
            .iter_mut()
            .find(|row| row.id == id && row.usable)
        else {
            return Err("credential is not active".into());
        };
        if purpose_of(&row.secret, &row.id) != "probe" {
            return Err("credential_purpose_mismatch".into());
        }
        let purpose = purpose_of(&row.secret, &row.id).to_string();
        let material = material_of(&row.secret).to_string();
        row.secret = format!("{purpose}\u{1e}{destination}\u{1e}{material}");
        Ok(())
    }

    /// The credential a previous attempt stored for this operation, if any.
    /// A repeat uses that id and does not store a second secret.
    pub fn credential_for_operation(&self, operation_id: &str) -> Option<CredentialMeta> {
        let marker = format!("import:{operation_id}");
        let id = self
            .audits
            .iter()
            .rev()
            .find(|row| row.operation == marker)
            .and_then(|row| row.credential_id.clone())?;
        self.credential_meta().into_iter().find(|row| row.id == id)
    }

    /// One usable credential of this purpose already attached to the project.
    pub fn usable_project_credential(
        &self,
        project_id: &str,
        purpose: &str,
    ) -> Option<CredentialMeta> {
        self.credential_meta()
            .into_iter()
            .find(|row| row.usable && row.project_id == project_id && row.purpose == purpose)
    }

    /// Records an operation against a credential that already exists.
    pub fn bind_operation(
        &mut self,
        operation_id: &str,
        credential_id: &str,
        at: i64,
    ) -> Result<(), String> {
        if let Some(existing) = self.credential_for_operation(operation_id) {
            if existing.id != credential_id {
                return Err("operation_identity_mismatch".into());
            }
            return Ok(());
        }
        if !self.credentials.iter().any(|row| row.id == credential_id) {
            return Err("unknown credential".into());
        }
        self.audits.push(AuditRow {
            operation: format!("import:{operation_id}"),
            credential_id: Some(credential_id.to_string()),
            previous_credential_id: None,
            revision_id: self.active,
            at,
        });
        Ok(())
    }

    /// Stores material for an operation the book has not seen. The same
    /// operation returns the original id and drops the new material.
    pub fn import_operation(
        &mut self,
        project_id: &str,
        purpose: &str,
        material: &str,
        entropy: &[u8; 32],
        at: i64,
        operation_id: &str,
    ) -> Result<String, String> {
        if let Some(existing) = self.credential_for_operation(operation_id) {
            if existing.project_id != project_id || existing.purpose != purpose {
                return Err("operation_identity_mismatch".into());
            }
            return Ok(existing.id);
        }
        self.store_material(
            project_id,
            purpose,
            material,
            entropy,
            at,
            &format!("import:{operation_id}"),
        )
    }

    /// Generates nothing itself. The caller supplies the new material and the
    /// entropy that names the id. The previous credential stays usable until
    /// it is revoked.
    pub fn rotate_material(
        &mut self,
        previous_id: &str,
        material: &str,
        entropy: &[u8; 32],
        at: i64,
    ) -> Result<String, String> {
        let (project_id, purpose) = self
            .credentials
            .iter()
            .find(|row| row.id == previous_id && row.usable)
            .map(|row| {
                (
                    row.project_id.clone(),
                    purpose_of(&row.secret, &row.id).to_string(),
                )
            })
            .ok_or_else(|| "credential is not active".to_string())?;
        let id = self.store_material(&project_id, &purpose, material, entropy, at, "rotate")?;
        if let Some(row) = self.audits.last_mut() {
            row.previous_credential_id = Some(previous_id.to_string());
        }
        Ok(id)
    }

    /// Clears the secret and keeps the id so it cannot be issued again.
    pub fn delete_credential(&mut self, id: &str, at: i64) -> Result<(), String> {
        let Some(row) = self.credentials.iter_mut().find(|row| row.id == id) else {
            return Err("unknown credential".into());
        };
        row.usable = false;
        row.secret.clear();
        let active = self.active;
        self.audits.push(AuditRow {
            operation: "delete".to_string(),
            credential_id: Some(id.to_string()),
            previous_credential_id: None,
            revision_id: active,
            at,
        });
        Ok(())
    }

    /// Records that a sealed backup was taken. The backup itself is the
    /// ciphertext the store already holds, not this book's plaintext.
    pub fn note_backup(&mut self, at: i64) {
        self.audits.push(AuditRow {
            operation: "backup".to_string(),
            credential_id: None,
            previous_credential_id: None,
            revision_id: self.active,
            at,
        });
    }

    /// Restores one credential. A local revoke or delete, or a backup that
    /// says the credential is not usable, does not make it usable again.
    pub fn recover_material(
        &mut self,
        id: &str,
        project_id: &str,
        purpose: &str,
        material: &str,
        usable: bool,
        at: i64,
    ) -> Result<(), String> {
        if !id_ok(id) || !id_ok(project_id) || purpose_tag(purpose).is_none() {
            return Err("credential is invalid".into());
        }
        let blocked = self.credential_blocked(id);
        if let Some(row) = self.credentials.iter_mut().find(|row| row.id == id) {
            if blocked || !usable {
                row.usable = false;
                row.secret.clear();
            }
            self.audits.push(AuditRow {
                operation: "recover".to_string(),
                credential_id: Some(id.to_string()),
                previous_credential_id: None,
                revision_id: self.active,
                at,
            });
            return Ok(());
        }
        let store = usable && !blocked && !material.is_empty();
        self.credentials.push(Credential {
            id: id.to_string(),
            project_id: project_id.to_string(),
            secret: if store {
                pack(purpose, material)
            } else {
                String::new()
            },
            usable: store,
        });
        self.audits.push(AuditRow {
            operation: "recover".to_string(),
            credential_id: Some(id.to_string()),
            previous_credential_id: None,
            revision_id: self.active,
            at,
        });
        Ok(())
    }

    pub fn credential_meta(&self) -> Vec<CredentialMeta> {
        self.credentials
            .iter()
            .map(|row| CredentialMeta {
                id: row.id.clone(),
                project_id: row.project_id.clone(),
                purpose: purpose_of(&row.secret, &row.id).to_string(),
                usable: row.usable,
            })
            .collect()
    }

    pub fn opened_secrets(&self) -> std::collections::HashMap<String, String> {
        self.credentials
            .iter()
            .filter(|row| row.usable && !row.secret.is_empty())
            .map(|row| (row.id.clone(), material_of(&row.secret).to_string()))
            .collect()
    }

    fn store_material(
        &mut self,
        project_id: &str,
        purpose: &str,
        material: &str,
        entropy: &[u8; 32],
        at: i64,
        operation: &str,
    ) -> Result<String, String> {
        if !id_ok(project_id) {
            return Err("credential project must be an id".into());
        }
        let Some(tag) = purpose_tag(purpose) else {
            return Err("credential purpose is invalid".into());
        };
        if material.is_empty()
            || material.len() > 512
            || material.contains('\u{1e}')
            || material.contains('\n')
            || material.contains('\r')
        {
            return Err("credential material is invalid".into());
        }
        if purpose == "nostr_sender" && !material.starts_with("nsec1") {
            return Err("credential material is invalid".into());
        }
        if purpose != "nostr_sender" && material.starts_with("nsec1") {
            return Err("credential_purpose_mismatch".into());
        }
        let id = format!("cred-{tag}-{}", &sha256_hex(entropy)[..16]);
        if self.credentials.iter().any(|row| row.id == id) || self.credential_blocked(&id) {
            return Err("credential already issued".into());
        }
        self.credentials.push(Credential {
            id: id.clone(),
            project_id: project_id.to_string(),
            secret: pack(purpose, material),
            usable: true,
        });
        self.audits.push(AuditRow {
            operation: operation.to_string(),
            credential_id: Some(id.clone()),
            previous_credential_id: None,
            revision_id: self.active,
            at,
        });
        Ok(id)
    }

    fn credential_blocked(&self, id: &str) -> bool {
        self.audits.iter().any(|row| {
            row.credential_id.as_deref() == Some(id)
                && matches!(row.operation.as_str(), "revoke" | "delete")
        }) || self
            .credentials
            .iter()
            .any(|row| row.id == id && !row.usable)
    }

    pub fn publish(
        &mut self,
        document: &str,
        expected_active: Option<u64>,
        author: &str,
        at: i64,
        runtime: Runtime,
        trust: CatalogTrust<'_>,
    ) -> Result<u64, String> {
        self.activate(Activation {
            document,
            expected_active,
            author,
            at,
            runtime,
            trust,
            operation: "publish",
        })
    }

    pub fn rollback(
        &mut self,
        revision_id: u64,
        expected_active: Option<u64>,
        author: &str,
        at: i64,
        runtime: Runtime,
        trust: CatalogTrust<'_>,
    ) -> Result<u64, String> {
        let Some(document) = self
            .revisions
            .iter()
            .find(|row| row.id == revision_id)
            .map(|row| row.document.clone())
        else {
            return Err("unknown catalog revision".into());
        };
        self.activate(Activation {
            document: &document,
            expected_active,
            author,
            at,
            runtime,
            trust,
            operation: "rollback",
        })
    }

    /// Validates a self-hosted publish or rollback without opening credentials.
    /// The caller stores the result as a new revision and moves `catalog_head`.
    pub fn plan_self_hosted(
        revisions: Vec<StoredRevision>,
        active: Option<u64>,
        change: DocumentChange<'_>,
        expected_active: Option<u64>,
        at: i64,
        runtime: Runtime,
    ) -> Result<PlannedRevision, String> {
        Self::plan_publication(
            revisions,
            active,
            change,
            expected_active,
            at,
            &crate::trust::RuntimePolicy::trusted(runtime),
        )
    }

    /// Validates a publish or rollback with the process trust policy.
    /// A hosted policy rejects a self-hosted document and an operator layer.
    pub fn plan_publication(
        revisions: Vec<StoredRevision>,
        active: Option<u64>,
        change: DocumentChange<'_>,
        expected_active: Option<u64>,
        at: i64,
        policy: &crate::trust::RuntimePolicy,
    ) -> Result<PlannedRevision, String> {
        let mut book = Self::restore(CatalogSnapshot {
            revisions,
            active,
            credentials: Vec::new(),
            audits: Vec::new(),
        })?;
        let trust = if policy.hosted {
            CatalogTrust::Hosted {
                grants: &policy.issued,
            }
        } else {
            CatalogTrust::SelfHosted
        };
        let id = match change {
            DocumentChange::Publish { document } => book.publish(
                document,
                expected_active,
                "operator",
                at,
                policy.runtime,
                trust,
            )?,
            DocumentChange::Rollback { revision_id } => book.rollback(
                revision_id,
                expected_active,
                "operator",
                at,
                policy.runtime,
                trust,
            )?,
        };
        let snapshot = book.snapshot();
        let row = snapshot
            .revisions
            .iter()
            .find(|row| row.id == id)
            .ok_or("catalog snapshot is invalid")?;
        let operation = snapshot
            .audits
            .last()
            .map(|row| row.operation.clone())
            .ok_or("catalog snapshot is invalid")?;
        Ok(PlannedRevision {
            id,
            document: row.document.clone(),
            hash: row.hash.clone(),
            author: row.author.clone(),
            at: row.at,
            operation,
        })
    }

    pub fn resolve(&self, id: &str) -> Option<&str> {
        self.credentials
            .iter()
            .find(|row| row.id == id && row.usable && !row.secret.is_empty())
            .map(|row| material_of(&row.secret))
    }

    pub fn active_id(&self) -> Option<u64> {
        self.active
    }

    pub fn revision(&self, id: u64) -> Option<RevisionRecord> {
        self.revisions
            .iter()
            .find(|row| row.id == id)
            .map(|row| RevisionRecord {
                id: row.id,
                hash: row.hash.clone(),
                author: row.author.clone(),
                at: row.at,
            })
    }

    pub fn export_document(&self) -> Option<&str> {
        let id = self.active?;
        self.revisions
            .iter()
            .find(|row| row.id == id)
            .map(|row| row.document.as_str())
    }

    pub fn issued_ids(&self) -> Vec<String> {
        self.credentials.iter().map(|row| row.id.clone()).collect()
    }

    /// Grants for hosted publication. A revoked credential stays in the list
    /// with `usable` false, so rollback cannot treat it as missing and guess.
    pub fn hosted_grants(&self) -> Vec<crate::hosted::IssuedGrant> {
        self.credentials
            .iter()
            .filter_map(|row| {
                let purpose =
                    crate::hosted::CredentialPurpose::parse(purpose_of(&row.secret, &row.id))?;
                Some(crate::hosted::IssuedGrant {
                    id: row.id.clone(),
                    purpose,
                    project_id: row.project_id.clone(),
                    destination: destination_of(&row.secret).to_string(),
                    usable: row.usable,
                })
            })
            .collect()
    }

    pub fn audits(&self) -> &[AuditRow] {
        &self.audits
    }

    pub fn snapshot(&self) -> CatalogSnapshot {
        CatalogSnapshot {
            revisions: self
                .revisions
                .iter()
                .map(|row| StoredRevision {
                    id: row.id,
                    hash: row.hash.clone(),
                    author: row.author.clone(),
                    at: row.at,
                    document: row.document.clone(),
                })
                .collect(),
            active: self.active,
            credentials: self
                .credentials
                .iter()
                .map(|row| CredentialRecord {
                    id: row.id.clone(),
                    project_id: row.project_id.clone(),
                    secret: row.secret.clone(),
                    usable: row.usable,
                })
                .collect(),
            audits: self.audits.clone(),
        }
    }

    /// Rebuilds a book from a snapshot the store loaded. A hash that does not
    /// match its document, a secret inside a document, or a usable credential
    /// with an empty secret is rejected.
    pub fn restore(snapshot: CatalogSnapshot) -> Result<Self, String> {
        if snapshot.revisions.len() > 10_000 || snapshot.credentials.len() > 10_000 {
            return Err("catalog snapshot is invalid".into());
        }
        let mut revisions = Vec::with_capacity(snapshot.revisions.len());
        for (index, row) in snapshot.revisions.iter().enumerate() {
            if row.id != (index as u64) + 1 || sha256_hex(row.document.as_bytes()) != row.hash {
                return Err("catalog snapshot is invalid".into());
            }
            if !id_ok(&row.author)
                || snapshot.credentials.iter().any(|credential| {
                    !credential.secret.is_empty() && row.author == credential.secret
                })
            {
                return Err("catalog snapshot is invalid".into());
            }
            revisions.push(Revision {
                id: row.id,
                hash: row.hash.clone(),
                author: row.author.clone(),
                at: row.at,
                document: row.document.clone(),
            });
        }
        if snapshot
            .active
            .is_some_and(|id| !revisions.iter().any(|row| row.id == id))
        {
            return Err("catalog snapshot is invalid".into());
        }
        let mut credentials = Vec::with_capacity(snapshot.credentials.len());
        for row in &snapshot.credentials {
            if !id_ok(&row.id)
                || !id_ok(&row.project_id)
                || credentials
                    .iter()
                    .any(|seen: &Credential| seen.id == row.id)
                || row.usable == row.secret.is_empty()
            {
                return Err("catalog snapshot is invalid".into());
            }
            credentials.push(Credential {
                id: row.id.clone(),
                project_id: row.project_id.clone(),
                secret: row.secret.clone(),
                usable: row.usable,
            });
        }
        for row in &snapshot.revisions {
            if credentials.iter().any(|credential| {
                !credential.secret.is_empty() && row.document.contains(&credential.secret)
            }) || row.document.contains("nsec1")
            {
                return Err("catalog snapshot is invalid".into());
            }
        }
        for row in &snapshot.audits {
            if !audit_operation_ok(&row.operation) {
                return Err("catalog snapshot is invalid".into());
            }
            if row
                .credential_id
                .as_ref()
                .is_some_and(|id| !credentials.iter().any(|credential| credential.id == *id))
                || row
                    .previous_credential_id
                    .as_ref()
                    .is_some_and(|id| !credentials.iter().any(|credential| credential.id == *id))
            {
                return Err("catalog snapshot is invalid".into());
            }
        }
        Ok(Self {
            revisions,
            active: snapshot.active,
            credentials,
            audits: snapshot.audits,
        })
    }

    fn activate(&mut self, request: Activation<'_>) -> Result<u64, String> {
        if !id_ok(request.author)
            || self
                .credentials
                .iter()
                .any(|row| row.secret == request.author)
        {
            return Err("operator author must be an id".into());
        }
        if self.active != request.expected_active {
            return Err("catalog publish conflict".into());
        }
        if request.document.contains("nsec1")
            || self
                .credentials
                .iter()
                .any(|row| !row.secret.is_empty() && request.document.contains(&row.secret))
        {
            return Err("catalog document contains a credential secret".into());
        }
        validate_catalog(request.document, request.runtime, request.trust)?;
        let id = self.revisions.last().map(|row| row.id).unwrap_or(0) + 1;
        self.revisions.push(Revision {
            id,
            hash: sha256_hex(request.document.as_bytes()),
            author: request.author.to_string(),
            at: request.at,
            document: request.document.to_string(),
        });
        self.active = Some(id);
        self.audits.push(AuditRow {
            operation: request.operation.to_string(),
            credential_id: None,
            previous_credential_id: None,
            revision_id: Some(id),
            at: request.at,
        });
        Ok(id)
    }
}

struct Activation<'a> {
    document: &'a str,
    expected_active: Option<u64>,
    author: &'a str,
    at: i64,
    runtime: Runtime,
    trust: CatalogTrust<'a>,
    operation: &'static str,
}

fn id_ok(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id.as_bytes()[0].is_ascii_lowercase()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn http_catalog(sender: &str, enable: &str, url: &str) -> String {
        format!(
            r#"{{"version":1,"projects":[{{"id":"orders","name":"Orders","senderSecret":"{sender}"}}],"monitors":[{{"id":"orders-api","project":"orders","name":"Orders API","kind":"http","enableVar":"{enable}","severity":"critical","http":{{"urlVar":"{url}","path":"/ready"}}}}]}}"#
        )
    }

    fn publish_hosted(
        book: &mut CatalogBook,
        document: &str,
        expected: Option<u64>,
        at: i64,
    ) -> Result<u64, String> {
        let grants = book.hosted_grants();
        book.publish(
            document,
            expected,
            "op-1",
            at,
            Runtime::Native,
            CatalogTrust::Hosted { grants: &grants },
        )
    }

    fn rollback_hosted(
        book: &mut CatalogBook,
        revision_id: u64,
        expected: Option<u64>,
        at: i64,
    ) -> Result<u64, String> {
        let grants = book.hosted_grants();
        book.rollback(
            revision_id,
            expected,
            "op-1",
            at,
            Runtime::Native,
            CatalogTrust::Hosted { grants: &grants },
        )
    }

    fn slot(book: &mut CatalogBook, purpose: &str, entropy: &[u8; 32], at: i64) -> String {
        book.import_material("orders", purpose, "slot-material", entropy, at)
            .unwrap()
    }

    #[test]
    fn self_hosted_accepts_the_binding_a_hosted_document_must_not_name() {
        let document = http_catalog(
            "MARMOT_STORAGE_KEY",
            "ENABLE_ORDERS_API",
            "ORDERS_READY_URL",
        );
        validate_catalog(&document, Runtime::Native, CatalogTrust::SelfHosted).unwrap();
        let error = validate_catalog(
            &document,
            Runtime::Native,
            CatalogTrust::Hosted { grants: &[] },
        )
        .unwrap_err();
        assert!(error.contains("was not issued"), "{error}");
        assert!(!error.contains("MARMOT_STORAGE_KEY"), "{error}");
    }

    #[test]
    fn rotate_revoke_and_rollback_keep_the_old_secret_unusable() {
        let mut book = CatalogBook::default();
        let old_id = book.issue_sender("orders", &[7u8; 32], 1).unwrap();
        let old_secret = book.resolve(&old_id).unwrap().to_string();
        let new_id = book.rotate(&old_id, &[9u8; 32], 2).unwrap();
        let new_secret = book.resolve(&new_id).unwrap().to_string();
        let enable = slot(&mut book, "enable", &[5u8; 32], 3);
        let url = slot(&mut book, "target", &[6u8; 32], 4);
        let first_doc = http_catalog(&old_id, &enable, &url);
        let first = publish_hosted(&mut book, &first_doc, None, 5).unwrap();
        book.revoke(&old_id, 6).unwrap();
        assert!(book.resolve(&old_id).is_none());

        let second_doc = http_catalog(&new_id, &enable, &url);
        let second = publish_hosted(&mut book, &second_doc, Some(first), 7).unwrap();
        let conflict = publish_hosted(&mut book, &second_doc, Some(first), 8).unwrap_err();
        assert!(conflict.contains("conflict"), "{conflict}");
        assert_eq!(book.active_id(), Some(second));

        let refused = rollback_hosted(&mut book, first, Some(second), 9).unwrap_err();
        assert!(refused.contains("not usable"), "{refused}");
        assert_eq!(book.active_id(), Some(second));
        let export = book.export_document().unwrap();
        assert!(!export.contains(&old_id), "{export}");
        assert!(export.contains(&new_id), "{export}");
        assert!(book
            .snapshot()
            .revisions
            .iter()
            .any(|row| row.id == first && row.document.contains(&old_id)));
        assert!(!export.contains(&old_secret), "{export}");
        assert!(!export.contains(&new_secret), "{export}");
        assert!(book.resolve(&old_id).is_none());
        assert_eq!(book.resolve(&new_id), Some(new_secret.as_str()));
        let audit = format!("{:?}", book.audits());
        assert!(!audit.contains(&old_secret), "{audit}");
        assert!(!audit.contains(&new_secret), "{audit}");
        assert!(book.audits().iter().any(|row| row.operation == "revoke"
            && row.credential_id.as_deref() == Some(old_id.as_str())));
        assert!(book.audits().iter().all(|row| row.operation != "rollback"));
    }

    #[test]
    fn an_invalid_document_or_an_embedded_secret_does_not_activate() {
        let mut book = CatalogBook::default();
        assert!(book
            .publish(
                "{",
                None,
                "op-1",
                1,
                Runtime::Native,
                CatalogTrust::SelfHosted
            )
            .is_err());
        assert!(book.active_id().is_none());

        let id = book.issue_sender("orders", &[3u8; 32], 2).unwrap();
        let secret = book.resolve(&id).unwrap().to_string();
        let enable = book.issue_sender("orders", &[4u8; 32], 3).unwrap();
        let url = book.issue_sender("orders", &[5u8; 32], 4).unwrap();
        let document = http_catalog(&secret, &enable, &url);
        let error = publish_hosted(&mut book, &document, None, 5).unwrap_err();
        assert!(error.contains("credential secret"), "{error}");
        assert!(book.active_id().is_none());
        assert!(!error.contains(&secret), "{error}");
    }

    #[test]
    fn a_repeated_operation_keeps_the_first_credential_and_restores() {
        let mut book = CatalogBook::default();
        let id = book
            .import_operation(
                "orders",
                "nostr_sender",
                "nsec1examplekey",
                &[4u8; 32],
                1,
                "setup:orders:sender",
            )
            .unwrap();
        let again = book
            .import_operation(
                "orders",
                "nostr_sender",
                "nsec1otherkey",
                &[5u8; 32],
                2,
                "setup:orders:sender",
            )
            .unwrap();
        assert_eq!(again, id);
        assert_eq!(book.credentials.len(), 1);
        assert!(book.resolve(&id).unwrap().starts_with("nsec1example"));
        let restored = CatalogBook::restore(book.snapshot()).unwrap();
        assert_eq!(
            restored
                .credential_for_operation("setup:orders:sender")
                .unwrap()
                .id,
            id
        );
        let mut bad = book.snapshot();
        bad.audits[0].operation = "import:has space".into();
        assert!(CatalogBook::restore(bad).is_err());
    }

    #[test]
    fn a_restored_book_matches_and_a_tampered_hash_is_refused() {
        let mut book = CatalogBook::default();
        let id = book.issue_sender("orders", &[8u8; 32], 1).unwrap();
        let secret = book.resolve(&id).unwrap().to_string();
        let enable = slot(&mut book, "enable", &[1u8; 32], 2);
        let url = slot(&mut book, "target", &[2u8; 32], 3);
        let document = http_catalog(&id, &enable, &url);
        publish_hosted(&mut book, &document, None, 4).unwrap();
        let restored = CatalogBook::restore(book.snapshot()).unwrap();
        assert_eq!(restored.resolve(&id), Some(secret.as_str()));
        assert_eq!(restored.export_document(), book.export_document());
        let mut tampered = book.snapshot();
        tampered.revisions[0].hash = "0".repeat(64);
        match CatalogBook::restore(tampered) {
            Err(error) => {
                assert_eq!(error, "catalog snapshot is invalid");
                assert!(!error.contains(&secret));
            }
            Ok(_) => panic!("tampered snapshot was restored"),
        }
    }

    #[test]
    fn recover_and_rollback_do_not_resurrect_a_revoked_sender() {
        let mut book = CatalogBook::default();
        let id = book
            .import_material("orders", "nostr_sender", "nsec1examplekey", &[4u8; 32], 1)
            .unwrap();
        assert!(book.resolve(&id).unwrap().starts_with("nsec1"));
        book.revoke(&id, 2).unwrap();
        book.recover_material(&id, "orders", "nostr_sender", "nsec1examplekey", true, 3)
            .unwrap();
        assert!(book.resolve(&id).is_none());
        let mut rolled = CatalogBook::restore(book.snapshot()).unwrap();
        assert!(rolled.resolve(&id).is_none());
        let _ = rolled.rollback(
            1,
            rolled.active_id(),
            "op-1",
            4,
            Runtime::Native,
            CatalogTrust::SelfHosted,
        );
        assert!(rolled.resolve(&id).is_none());
        let audit = format!("{:?}", rolled.audits());
        assert!(!audit.contains("nsec1"));
    }

    #[test]
    fn a_revoked_id_cannot_be_imported_again() {
        let mut book = CatalogBook::default();
        let entropy = [9u8; 32];
        let id = book
            .import_material("orders", "probe", "probe-token", &entropy, 1)
            .unwrap();
        book.delete_credential(&id, 2).unwrap();
        let error = book
            .import_material("orders", "probe", "probe-token", &entropy, 3)
            .unwrap_err();
        assert!(error.contains("already"), "{error}");
        assert!(book.resolve(&id).is_none());
    }

    #[test]
    fn a_sender_cannot_fill_another_slot_or_another_project() {
        let mut book = CatalogBook::default();
        let sender = book.issue_sender("orders", &[7u8; 32], 1).unwrap();
        let enable = slot(&mut book, "enable", &[5u8; 32], 2);
        let url = slot(&mut book, "target", &[6u8; 32], 3);
        let other = book
            .import_material("billing", "target", "other-target", &[8u8; 32], 4)
            .unwrap();
        let swapped = http_catalog(&sender, &enable, &sender);
        let error = publish_hosted(&mut book, &swapped, None, 5).unwrap_err();
        assert!(error.contains("credential_purpose_mismatch"), "{error}");
        assert!(book.active_id().is_none());
        let foreign = http_catalog(&sender, &enable, &other);
        let error = publish_hosted(&mut book, &foreign, None, 6).unwrap_err();
        assert!(error.contains("credential_project_mismatch"), "{error}");
        assert!(book.active_id().is_none());
        let probe = book
            .import_material("orders", "probe", "probe-token", &[9u8; 32], 7)
            .unwrap();
        let bearer = format!(
            r#"{{"version":1,"projects":[{{"id":"orders","name":"Orders","senderSecret":"{sender}"}}],"monitors":[{{"id":"orders-api","project":"orders","name":"Orders API","kind":"http","enableVar":"{enable}","severity":"critical","http":{{"urlVar":"{url}","path":"/ready","bearerSecret":"{sender}"}}}}]}}"#
        );
        let error = publish_hosted(&mut book, &bearer, None, 8).unwrap_err();
        assert!(error.contains("credential_purpose_mismatch"), "{error}");
        let accepted = format!(
            r#"{{"version":1,"projects":[{{"id":"orders","name":"Orders","senderSecret":"{sender}"}}],"monitors":[{{"id":"orders-api","project":"orders","name":"Orders API","kind":"http","enableVar":"{enable}","severity":"critical","http":{{"urlVar":"{url}","path":"/ready","bearerSecret":"{probe}"}}}}]}}"#
        );
        let error = publish_hosted(&mut book, &accepted, None, 9).unwrap_err();
        assert!(error.contains("credential_destination_missing"), "{error}");
        assert!(book.active_id().is_none());
        book.bind_probe_destination(&probe, &other).unwrap();
        let error = publish_hosted(&mut book, &accepted, None, 10).unwrap_err();
        assert!(error.contains("credential_destination_mismatch"), "{error}");
        assert!(book.active_id().is_none());
        book.bind_probe_destination(&probe, &url).unwrap();
        assert_eq!(book.resolve(&probe), Some("probe-token"));
        publish_hosted(&mut book, &accepted, None, 11).unwrap();
        book.revoke(&probe, 10).unwrap();
        let current = book.active_id();
        let again = publish_hosted(&mut book, &accepted, current, 11).unwrap_err();
        assert!(again.contains("not usable"), "{again}");
    }
}
