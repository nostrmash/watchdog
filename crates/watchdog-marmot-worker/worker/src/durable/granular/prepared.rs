//! Immutable Welcome bodies that outgrow a single journal preparation.
use super::{
    Entry, GENERATION, Pointer, RECORD_LIMIT, Result, Store, corrupt, preparation_schema,
    publication_envelope_error,
};
use serde_json::{Map, Value, json};

const FAMILY: &str = "prepared_welcome";
const PARTS: &str = "welcome_parts";
// Existing founding authorization admits up to eight accounts with five
// fresh devices each. The inline journal remains readable at its old bounds.
const MAX_WELCOMES: usize = 8 * 5;

fn part_name(owner: &str, part: usize) -> String {
    format!("{owner}:{part}")
}

impl Store<'_> {
    fn preparation_parts(
        &mut self,
        family: &str,
        owner: &str,
        point: &Pointer,
    ) -> Result<(Map<String, Value>, Vec<Pointer>)> {
        let mut fields: Map<String, Value> = self.read(family, owner, point, RECORD_LIMIT)?;
        let parts = match fields.remove(PARTS) {
            None => Vec::new(),
            Some(parts) => {
                let parts: Vec<Pointer> = serde_json::from_value(parts).map_err(|_| corrupt())?;
                if fields.get("operation_kind").and_then(Value::as_str) != Some("welcome")
                    || fields
                        .get("welcomes")
                        .and_then(Value::as_array)
                        .is_none_or(|rows| !rows.is_empty())
                    || parts.is_empty()
                    || parts.len() > MAX_WELCOMES
                    || parts
                        .iter()
                        .any(|part| part.revision == 0 || part.revision > point.revision)
                {
                    return Err(corrupt());
                }
                parts
            }
        };
        preparation_schema(&fields)?;
        Ok((fields, parts))
    }

    pub(super) fn preparation_metadata(&mut self, entry: &Entry) -> Result<Map<String, Value>> {
        self.preparation_parts("prepared", &entry.key, &entry.prepared)
            .map(|(fields, _)| fields)
    }

    pub(super) fn read_preparation(
        &mut self,
        family: &str,
        owner: &str,
        point: &Pointer,
    ) -> Result<Map<String, Value>> {
        let (mut fields, parts) = self.preparation_parts(family, owner, point)?;
        if parts.is_empty() {
            return Ok(fields);
        }
        let mut welcomes = Vec::<Value>::new();
        for (index, part) in parts.iter().enumerate() {
            let rows: Vec<Value> =
                self.read(FAMILY, &part_name(owner, index), part, RECORD_LIMIT)?;
            if rows.is_empty() || rows.len() > MAX_WELCOMES - welcomes.len() {
                return Err(corrupt());
            }
            welcomes.extend(rows);
        }
        if welcomes.first() != fields.get("message") {
            return Err(corrupt());
        }
        fields.insert("welcomes".into(), Value::Array(welcomes));
        Ok(fields)
    }

    pub(super) fn prepared_fields(&mut self, entry: &Entry) -> Result<Map<String, Value>> {
        self.read_preparation("prepared", &entry.key, &entry.prepared)
    }

    pub(super) fn write_preparation(
        &mut self,
        owner: &str,
        revision: u64,
        fields: &Map<String, Value>,
        split_welcome: bool,
    ) -> Result<Pointer> {
        match self.write("prepared", owner, revision, fields, RECORD_LIMIT) {
            Err(error)
                if split_welcome
                    && error == "storage capacity exhausted"
                    && fields.get("operation_kind").and_then(Value::as_str) == Some("welcome") =>
            {
                ()
            }
            result => return result.map_err(publication_envelope_error),
        }
        let welcomes = fields
            .get("welcomes")
            .and_then(Value::as_array)
            .ok_or_else(corrupt)?;
        if !(2..=MAX_WELCOMES).contains(&welcomes.len())
            || welcomes.first() != fields.get("message")
        {
            return Err(publication_envelope_error(
                "storage capacity exhausted".into(),
            ));
        }
        let mut parts = Vec::new();
        let mut page_start = 0;
        let mut page_bytes = 2;
        for (index, event) in welcomes.iter().enumerate() {
            let bytes = serde_json::to_vec(event).map_err(|_| corrupt())?.len();
            if bytes > RECORD_LIMIT - 2 {
                return Err(publication_envelope_error(
                    "storage capacity exhausted".into(),
                ));
            }
            if page_bytes + 1 + bytes > RECORD_LIMIT && page_start != index {
                parts.push(self.write(
                    FAMILY,
                    &part_name(owner, parts.len()),
                    revision,
                    &&welcomes[page_start..index],
                    RECORD_LIMIT,
                )?);
                page_start = index;
                page_bytes = 2;
            }
            page_bytes += bytes + usize::from(index != page_start);
        }
        parts.push(self.write(
            FAMILY,
            &part_name(owner, parts.len()),
            revision,
            &&welcomes[page_start..],
            RECORD_LIMIT,
        )?);
        let mut header = fields.clone();
        header.insert("welcomes".into(), json!([]));
        header.insert(PARTS.into(), json!(parts));
        self.write("prepared", owner, revision, &header, RECORD_LIMIT)
            .map_err(publication_envelope_error)
    }

    pub(super) fn delete_preparation_parts(&mut self, entry: &Entry) -> Result<()> {
        if entry.welcome_records < 2 {
            return Ok(());
        }
        let (_, parts) = self.preparation_parts("prepared", &entry.key, &entry.prepared)?;
        for (index, _) in parts.iter().enumerate() {
            let removed = self
                .sql
                .exec(
                    "DELETE FROM marmot_granular WHERE generation=? AND family=? AND name=?",
                    vec![
                        (GENERATION as i64).into(),
                        FAMILY.into(),
                        part_name(&entry.key, index).into(),
                    ],
                )
                .map_err(|error| error.to_string())?
                .rows_written();
            if removed != 1 {
                return Err(corrupt());
            }
        }
        Ok(())
    }
}
