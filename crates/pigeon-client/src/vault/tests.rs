// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Pigeon contributors.

use super::*;

#[test]
fn round_trips_and_rejects_wrong_passphrase() {
    let dir = tempfile::tempdir().unwrap();
    {
        let vault = Vault::create(dir.path(), "correct horse", TEST_COST).unwrap();
        vault.store("identity", b"seed bytes").unwrap();
        assert_eq!(&**vault.load("identity").unwrap().unwrap(), b"seed bytes");
        assert!(vault.load("missing").unwrap().is_none());
    }
    let wrong = Vault::open(dir.path(), "battery staple").unwrap();
    assert!(matches!(wrong.load("identity"), Err(VaultError::Unseal)));
}

#[test]
fn a_format_1_vault_is_refused_with_a_reinit_message() {
    let dir = tempfile::tempdir().unwrap();
    drop(Vault::create(dir.path(), "pw", TEST_COST).unwrap());
    let header_path = dir.path().join(HEADER_FILE);
    let header = fs::read_to_string(&header_path).unwrap();
    assert!(header.contains("\"version\": 2"));
    fs::write(
        &header_path,
        header.replace("\"version\": 2", "\"version\": 1"),
    )
    .unwrap();
    let error = Vault::open(dir.path(), "pw").err().unwrap();
    assert!(matches!(error, VaultError::ClassicalIdentity));
    assert!(
        error
            .to_string()
            .contains("pigeon --home <new directory> init")
    );
}

#[test]
fn a_format_1_sealed_file_does_not_open() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::create(dir.path(), "pw", TEST_COST).unwrap();
    vault.store("identity.mldsa65", b"seed").unwrap();
    let path = dir.path().join("identity.mldsa65.sealed");
    let mut sealed = fs::read(&path).unwrap();
    sealed[..4].copy_from_slice(b"PGV1");
    fs::write(&path, sealed).unwrap();
    assert!(matches!(
        vault.load("identity.mldsa65"),
        Err(VaultError::Corrupt(_))
    ));
}

#[test]
fn a_sealed_file_cannot_stand_in_for_another_label() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::create(dir.path(), "pw", TEST_COST).unwrap();
    vault.store("history", b"secret").unwrap();
    fs::copy(
        dir.path().join("history.sealed"),
        dir.path().join("identity.sealed"),
    )
    .unwrap();
    assert!(matches!(vault.load("identity"), Err(VaultError::Unseal)));
}

#[test]
fn refuses_to_overwrite_or_share_a_vault() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::create(dir.path(), "pw", TEST_COST).unwrap();
    vault.store("history", b"a host's own state").unwrap();
    assert!(matches!(
        Vault::create(dir.path(), "pw", TEST_COST),
        Err(VaultError::AlreadyExists)
    ));
    assert!(matches!(
        Vault::open(dir.path(), "pw"),
        Err(VaultError::Busy)
    ));
    drop(vault);
    assert!(Vault::open(dir.path(), "pw").is_ok());
}

#[cfg(unix)]
#[test]
fn sealed_files_are_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::create(dir.path().join("home").as_path(), "pw", TEST_COST).unwrap();
    vault.store("identity", b"x").unwrap();
    let mode = fs::metadata(vault.dir().join("identity.sealed"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
    let dir_mode = fs::metadata(vault.dir()).unwrap().permissions().mode();
    assert_eq!(dir_mode & 0o777, 0o700);
}

#[test]
fn a_host_key_vault_round_trips_and_names_no_passphrase_in_its_header() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::create_with_key(dir.path(), &[7; 32]).unwrap();
    vault.store("checkpoint", b"state").unwrap();
    drop(vault);

    let reopened = Vault::open_with_key(dir.path(), &[7; 32]).unwrap();
    assert_eq!(&**reopened.load("checkpoint").unwrap().unwrap(), b"state");
    let header = fs::read_to_string(dir.path().join(HEADER_FILE)).unwrap();
    assert!(!header.contains(&hex::encode([7; 32])));
}

/// The expected keys come from argon2-cffi and from HMAC in Python's `hmac`.
#[test]
fn stored_headers_derive_the_same_keys_forever() {
    let salt = "000102030405060708090a0b0c0d0e0f";
    let passphrase = format!(
        r#"{{"version": 2, "kdf": "argon2id", "m_cost_kib": 256, "t_cost": 1, "p_cost": 1, "salt": "{salt}"}}"#
    );
    let host = format!(r#"{{"version": 2, "kdf": "host-key-hkdf-sha256", "salt": "{salt}"}}"#);
    let derived = |header: &str, secret| {
        let header = Header::parse(header.as_bytes()).unwrap();
        hex::encode(*header.derive(secret).unwrap())
    };

    assert_eq!(
        derived(&passphrase, Secret::Passphrase("correct horse")),
        "856ed52e94f434343fde91d4da3d84c3ea38770127c6b972edca8218005de2bf"
    );
    assert_eq!(
        derived(&host, Secret::HostKey(&[0x5a; 32])),
        "cf19b2dd16e2eb29ba9d1222f82cd9459ca09ab4db57bb3f90bb8961aa68b51d"
    );
}

#[test]
fn erasing_leaves_nothing_to_open_and_room_for_a_new_vault() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("vault");
    Vault::erase(&dir).unwrap();
    let vault = Vault::create_with_key(&dir, &[7; 32]).unwrap();
    vault.store("checkpoint", b"state").unwrap();
    assert!(matches!(Vault::erase(&dir), Err(VaultError::Busy)));
    drop(vault);

    Vault::erase(&dir).unwrap();
    Vault::erase(&dir).unwrap();

    assert!(!Vault::exists(&dir));
    assert!(sealed_labels(&dir).unwrap().is_empty());
    assert!(matches!(
        Vault::open_with_key(&dir, &[7; 32]),
        Err(VaultError::NotInitialized)
    ));
    assert!(Vault::create_with_key(&dir, &[8; 32]).is_ok());
}

#[test]
fn an_erase_a_crash_cut_short_leaves_a_vault_nothing_opens_until_it_is_run_again() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Vault::create_with_key(dir.path(), &[7; 32]).unwrap();
    vault.store("checkpoint", b"state").unwrap();
    drop(vault);
    fs::remove_file(dir.path().join(HEADER_FILE)).unwrap();

    assert!(!Vault::exists(dir.path()));
    assert!(matches!(
        Vault::create_with_key(dir.path(), &[7; 32]),
        Err(VaultError::AlreadyExists)
    ));
    Vault::erase(dir.path()).unwrap();
    assert!(Vault::create_with_key(dir.path(), &[7; 32]).is_ok());
}

#[test]
fn erasing_history_leaves_the_rest_of_the_vault() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("vault");
    Vault::erase_history(&dir).unwrap();
    let vault = Vault::create_with_key(&dir, &[7; 32]).unwrap();
    vault.store("checkpoint", b"state").unwrap();
    for suffix in ["", "-wal", "-shm"] {
        fs::write(dir.join(format!("{HISTORY_DATABASE}{suffix}")), b"half").unwrap();
    }
    assert!(matches!(Vault::erase_history(&dir), Err(VaultError::Busy)));
    drop(vault);

    Vault::erase_history(&dir).unwrap();

    let left: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with(HISTORY_DATABASE))
        .collect();
    assert_eq!(left, [""; 0]);
    let vault = Vault::open_with_key(&dir, &[7; 32]).unwrap();
    assert!(vault.load("checkpoint").unwrap().is_some());
}
