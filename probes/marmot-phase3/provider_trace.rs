//! Installed only in the isolated Phase 3 workerd proof.
use std::collections::BTreeMap;
use std::sync::Mutex;

use cgka_traits::storage::{StorageError, StorageResult};

#[derive(Default)]
pub(super) struct ProviderTrace {
    calls: Mutex<BTreeMap<&'static str, usize>>,
    omit_history: bool,
}

impl ProviderTrace {
    pub(super) fn omitting_history() -> Self {
        Self {
            omit_history: true,
            ..Self::default()
        }
    }

    pub(super) fn call(&self, method: &'static str) -> StorageResult<()> {
        let mut calls = self
            .calls
            .lock()
            .map_err(|_| StorageError::Backend("probe trace poisoned".into()))?;
        *calls.entry(method).or_default() += 1;
        if self.omit_history {
            *calls.entry("unloaded").or_default() += 1;
            return Err(StorageError::Backend(
                "probe message dependency was not loaded".into(),
            ));
        }
        Ok(())
    }

    pub(super) fn require_covered(&self) -> StorageResult<()> {
        if self.calls()?.contains_key("unloaded") {
            return Err(StorageError::Backend(
                "probe transaction has an unloaded dependency".into(),
            ));
        }
        Ok(())
    }

    pub(super) fn calls(&self) -> StorageResult<BTreeMap<&'static str, usize>> {
        self.calls
            .lock()
            .map(|calls| calls.clone())
            .map_err(|_| StorageError::Backend("probe trace poisoned".into()))
    }
}
