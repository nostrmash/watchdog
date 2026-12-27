use marmot_account::AccountHome;
use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let operation = args.next().expect("operation");
    let root = PathBuf::from(args.next().expect("fixture root"));
    let expected = root.join("expected-public-identity");
    let home = AccountHome::open_with_keychain(&root, "watchdog-keyring-qualification");
    if operation == "unavailable" {
        assert!(
            home.and_then(|home| {
                let rows = home.accounts_strict()?;
                home.load_signing_keys(&rows[0].account_id_hex)
            })
            .is_err()
        );
        println!("unavailable_secret_service_refused");
        return;
    }
    let home = home.expect("Secret Service initialized");
    if operation == "seed" {
        let saved = home
            .create_nostr_account()
            .expect("create synthetic account");
        std::fs::write(&expected, &saved.account_id_hex).unwrap();
    }
    let identity = std::fs::read_to_string(&expected).unwrap();
    let stored = home.account(&identity).expect("account metadata");
    let keys = home
        .load_signing_keys(&identity)
        .expect("Secret Service credential");
    assert_eq!(stored.account_id_hex, keys.public_key().to_hex());
    assert_eq!(stored.account_id_hex, identity);
    println!("secret_service_identity_preserved");
}
