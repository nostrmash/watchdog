//! Bridge the single Store API used by pinned MDK to the patched release.
//!
//! MDK's Linux/BSD backend calls Store::new and installs the resulting
//! keyring-core v1 credential store. Both upstream releases provide that
//! interface. Secret Service operations and credential identities belong to
//! the upstream v2 store. Remove this bridge when the MDK pin includes #5071.

pub use upstream_store::Store;
