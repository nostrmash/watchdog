pub(crate) fn key_package_projection_available(
    deadline: Result<Option<u64>, ()>,
    old_recovery: bool,
    now: u64,
) -> bool {
    match deadline {
        Ok(Some(deadline)) => now < deadline,
        Ok(None) => !old_recovery,
        Err(()) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_recovery_readiness_obeys_its_deadline() {
        let expiry = Ok(Some(100));
        assert!(key_package_projection_available(expiry, false, 99));
        assert!(!key_package_projection_available(expiry, false, 100));
        assert!(!key_package_projection_available(expiry, false, 101));
        assert!(!key_package_projection_available(Ok(None), true, 99));
        assert!(key_package_projection_available(Ok(None), false, 99));
        assert!(!key_package_projection_available(Err(()), false, 99));
    }
}
