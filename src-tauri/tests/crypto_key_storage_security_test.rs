//! Security test suite for Master Key Storage & Permissions [TASK-93] / [SEC-009]
//!
//! Validates:
//! 1. When Keychain storage succeeds, `.crypto_key` is NEVER created on disk.
//! 2. A `.crypto_key` file holding the same key as the Keychain is purged; one holding
//!    anything else is kept, since it may be the only key that opens stored credentials.
//! 3. When Keychain fails (e.g. headless, missing D-Bus Secret Service), `.crypto_key` is used as fallback.
//! 4. On Unix platforms, fallback `.crypto_key` is created with strict 0600 permissions.
//! 5. Pre-existing insecure fallback files (0644/0666) have their permissions hardened to 0600 upon load.
//! 6. When a fallback key exists and Keychain becomes available, the key is migrated to
//!    Keychain and the file purged — but ONLY when the migrated write can be read back
//!    as the same key; a store that lies or does not persist keeps the file.
//! 7. AES-256-GCM encryption and decryption function identically and interoperably between keychain and fallback keys.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use syncify_tauri_lib::crypto::{
    encrypt_with_key, generate_random_key, load_fallback_key, relocate_legacy_fallback_key,
    resolve_or_create_key_with_persistence, write_fallback_key, KeyLoadError,
};

#[test]
fn test_keychain_success_does_not_create_crypto_key_file() {
    let temp_dir = tempfile::tempdir().expect("Failed to create temporary directory");
    let fallback_key_path = temp_dir.path().join(".crypto_key");

    assert!(!fallback_key_path.exists());

    let stored_key = std::cell::RefCell::new(None::<[u8; 32]>);

    // Simulate a functional Keychain: load is empty at first, store persists
    // and the read-back returns it. (A store that reports Ok but never
    // persists is covered by crypto.rs::tests::test_keychain_write_that_
    // does_not_persist_is_not_trusted — it now fails the read-back.)
    let load = || {
        stored_key
            .borrow()
            .as_ref()
            .copied()
            .ok_or(KeyLoadError::NotFound)
    };
    let store = |k: &[u8; 32]| {
        *stored_key.borrow_mut() = Some(*k);
        Ok(())
    };
    let resolved_key =
        resolve_or_create_key_with_persistence(load, store, Some(&fallback_key_path), true, &[])
            .expect("resolve_or_create_key failed");

    assert_eq!(stored_key.borrow().as_ref().copied(), Some(resolved_key));
    // SEC-009 Core Invariant: Master key MUST NOT be written to disk when Keychain is functional
    assert!(
        !fallback_key_path.exists(),
        "Fallback file (.crypto_key) must NOT be generated when Keychain store succeeds"
    );
}

#[test]
fn test_keychain_load_success_removes_the_duplicated_fallback_file() {
    let temp_dir = tempfile::tempdir().expect("temp dir");
    let path = temp_dir.path().join(".crypto_key");
    let key = generate_random_key();
    write_fallback_key(&path, &key).expect("seed");

    let resolved = resolve_or_create_key_with_persistence(
        || Ok(key),
        |_| panic!("store_kc must not be called when load_kc succeeds"),
        Some(&path),
        true,
        &[],
    )
    .expect("resolve");

    assert_eq!(resolved, key);
    assert!(
        !path.exists(),
        "SEC-009: a duplicate copy does not stay on disk"
    );
}

/// A file with another key (or one that cannot be decoded) survives a
/// successful Keychain read: it may be the only key for the stored credentials.
#[test]
fn test_keychain_load_success_keeps_a_different_or_unreadable_key_file() {
    let temp_dir = tempfile::tempdir().expect("temp dir");
    let path = temp_dir.path().join(".crypto_key");
    let keychain_key = generate_random_key();

    for contents in [
        BASE64.encode(generate_random_key()),
        "not a key".to_string(),
    ] {
        fs::write(&path, &contents).expect("seed");
        let resolved = resolve_or_create_key_with_persistence(
            || Ok(keychain_key),
            |_| panic!("store_kc must not be called"),
            Some(&path),
            true,
            &[],
        )
        .expect("resolve");
        assert_eq!(resolved, keychain_key);
        assert_eq!(fs::read_to_string(&path).expect("still there"), contents);
    }
}

/// With two different keys, the one that opens the stored credentials wins and
/// neither is destroyed.
#[test]
fn test_the_key_that_opens_the_stored_credentials_wins() {
    let temp_dir = tempfile::tempdir().expect("temp dir");
    let path = temp_dir.path().join(".crypto_key");
    let keychain_key = generate_random_key();
    let file_key = generate_random_key();
    write_fallback_key(&path, &file_key).expect("seed");

    for (owner, stored) in [(file_key, file_key), (keychain_key, keychain_key)] {
        let secrets = vec![encrypt_with_key("{}", &stored).expect("encrypt")];
        let resolved = resolve_or_create_key_with_persistence(
            || Ok(keychain_key),
            |_| panic!("the keychain entry is never overwritten"),
            Some(&path),
            true,
            &secrets,
        )
        .expect("resolve");
        assert_eq!(resolved, owner);
        assert_eq!(load_fallback_key(&path).expect("file kept"), file_key);
    }
}

/// A keychain that cannot be read may still hold the key: no new one is made
/// while saved credentials depend on it, and the keychain is not written.
#[test]
fn test_unreadable_keychain_with_stored_credentials_refuses_to_start() {
    let temp_dir = tempfile::tempdir().expect("temp dir");
    let path = temp_dir.path().join(".crypto_key");
    let secrets = vec![encrypt_with_key("{}", &generate_random_key()).expect("encrypt")];

    let error = resolve_or_create_key_with_persistence(
        || Err(KeyLoadError::Unreadable("keyring is locked".into())),
        |_| panic!("an unreadable keychain is never written"),
        Some(&path),
        true,
        &secrets,
    )
    .expect_err("must not invent a key");

    assert!(error.contains("keyring is locked"), "{error}");
    assert!(!path.exists());
}

#[test]
fn test_unreadable_key_file_is_never_replaced() {
    let temp_dir = tempfile::tempdir().expect("temp dir");
    let path = temp_dir.path().join(".crypto_key");

    for persistent in [true, false] {
        fs::write(&path, "truncated").expect("seed");
        let error = resolve_or_create_key_with_persistence(
            || Err(KeyLoadError::NotFound),
            |_| panic!("nothing to store"),
            Some(&path),
            persistent,
            &[],
        )
        .expect_err("a damaged key file stops the start");
        assert!(error.contains("left untouched"), "{error}");
        assert_eq!(fs::read_to_string(&path).expect("read"), "truncated");
    }
}

#[test]
fn test_write_fallback_key_never_overwrites() {
    let temp_dir = tempfile::tempdir().expect("temp dir");
    let path = temp_dir.path().join(".crypto_key");
    let first = generate_random_key();
    write_fallback_key(&path, &first).expect("first write");

    write_fallback_key(&path, &generate_random_key()).expect_err("must not replace");

    assert_eq!(load_fallback_key(&path).expect("read"), first);
    assert_eq!(
        fs::read_dir(temp_dir.path()).expect("list").count(),
        1,
        "no temporary file is left behind"
    );
}

#[test]
fn test_keychain_failure_triggers_fallback_with_strict_0600_permissions() {
    let temp_dir = tempfile::tempdir().expect("Failed to create temporary directory");
    let fallback_key_path = temp_dir.path().join(".crypto_key");

    assert!(!fallback_key_path.exists());

    // Simulate: Headless / missing Secret Service / D-Bus failure
    let resolved_key = resolve_or_create_key_with_persistence(
        || {
            Err(KeyLoadError::Unreadable(
                "D-Bus Secret Service not available".into(),
            ))
        },
        |_| Err("D-Bus Secret Service connection refused".to_string()),
        Some(&fallback_key_path),
        true,
        &[],
    )
    .expect("resolve_or_create_key should succeed using fallback");

    // Fallback file must exist
    assert!(
        fallback_key_path.exists(),
        "Fallback file (.crypto_key) must be generated when Keychain operations fail"
    );

    #[cfg(unix)]
    {
        let metadata = fs::metadata(&fallback_key_path).expect("Failed to read metadata");
        let mode = metadata.permissions().mode() & 0o777;
        assert_eq!(
            mode, 0o600,
            "Fallback file must be created with strict 0600 permissions (got 0o{:o})",
            mode
        );
    }

    // Verify written content is valid Base64 decoding to the generated 32-byte key
    let content = fs::read_to_string(&fallback_key_path).expect("Failed to read fallback file");
    let decoded = BASE64.decode(content.trim()).expect("Base64 decode failed");
    assert_eq!(decoded.len(), 32);
    assert_eq!(&decoded[..], &resolved_key[..]);
}

#[test]
fn test_load_fallback_key_hardens_insecure_permissions() {
    let temp_dir = tempfile::tempdir().expect("Failed to create temporary directory");
    let fallback_key_path = temp_dir.path().join(".crypto_key");
    let key = generate_random_key();

    // Intentionally write file with overly permissive mode 0644
    fs::write(&fallback_key_path, BASE64.encode(key)).expect("Failed to write key");

    #[cfg(unix)]
    {
        fs::set_permissions(&fallback_key_path, fs::Permissions::from_mode(0o644))
            .expect("Failed to set 0644");
        let mode_before = fs::metadata(&fallback_key_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode_before, 0o644);
    }

    let loaded = load_fallback_key(&fallback_key_path).expect("load_fallback_key failed");
    assert_eq!(key, loaded);

    #[cfg(unix)]
    {
        let mode_after = fs::metadata(&fallback_key_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(
            mode_after, 0o600,
            "load_fallback_key must remediate insecure 0644 permissions to strict 0600"
        );
    }
}

#[test]
fn test_fallback_migration_to_keychain_when_available() {
    let temp_dir = tempfile::tempdir().expect("Failed to create temporary directory");
    let fallback_key_path = temp_dir.path().join(".crypto_key");
    let fallback_key = generate_random_key();

    // Fallback key exists from a prior headless run
    write_fallback_key(&fallback_key_path, &fallback_key).expect("Failed to write fallback");
    assert!(fallback_key_path.exists());

    let migrated_to_kc = Arc::new(AtomicBool::new(false));
    let migrated_to_kc_clone = Arc::clone(&migrated_to_kc);

    // Keychain load fails (not yet in keychain); the store persists and the
    // read-back returns the same key (a working keychain).
    let stored_key = Arc::new(std::sync::Mutex::new(None::<[u8; 32]>));
    let stored_for_load = Arc::clone(&stored_key);
    let load = move || {
        stored_for_load
            .lock()
            .expect("stored key mutex")
            .as_ref()
            .copied()
            .ok_or(KeyLoadError::NotFound)
    };
    let stored_for_store = Arc::clone(&stored_key);
    let store = move |k: &[u8; 32]| {
        assert_eq!(*k, fallback_key);
        migrated_to_kc_clone.store(true, Ordering::SeqCst);
        *stored_for_store.lock().expect("stored key mutex") = Some(*k);
        Ok(())
    };
    let resolved_key =
        resolve_or_create_key_with_persistence(load, store, Some(&fallback_key_path), true, &[])
            .expect("resolve_or_create_key failed");

    assert_eq!(resolved_key, fallback_key);
    assert!(
        migrated_to_kc.load(Ordering::SeqCst),
        "Fallback key should be migrated to Keychain"
    );
    assert!(
        !fallback_key_path.exists(),
        "Fallback file should be purged after migration to Keychain"
    );
}

#[test]
fn test_fallback_migration_keeps_file_when_keychain_cannot_read_back() {
    let temp_dir = tempfile::tempdir().expect("Failed to create temporary directory");
    let fallback_key_path = temp_dir.path().join(".crypto_key");
    let fallback_key = generate_random_key();

    write_fallback_key(&fallback_key_path, &fallback_key).expect("Failed to write fallback");

    // A store that accepts writes but never persists them (keyring mock store,
    // a dead KWallet). The read-back fails, so the file must survive intact:
    // deleting it would lose the only copy of the key.
    let resolved_key = resolve_or_create_key_with_persistence(
        || Err(KeyLoadError::NotFound),
        |_| Ok(()),
        Some(&fallback_key_path),
        true,
        &[],
    )
    .expect("resolve_or_create_key failed");

    assert_eq!(resolved_key, fallback_key);
    assert!(
        fallback_key_path.exists(),
        "The fallback file must NOT be purged when the keychain write cannot be read back"
    );
    assert_eq!(
        load_fallback_key(&fallback_key_path).expect("fallback file must remain readable"),
        fallback_key
    );
}

/// #672 B5: el fichero de clave deja la carpeta de la base de datos. Se mueve
/// a la ruta nueva con 0600, sin perder la clave ni dejar copia junto a la BD.
#[test]
fn test_legacy_key_file_next_to_the_db_is_relocated_with_0600() {
    let data_dir = tempfile::tempdir().expect("data dir");
    let config_dir = tempfile::tempdir().expect("config dir");
    let legacy = data_dir.path().join(".crypto_key");
    let new = config_dir
        .path()
        .join("com.syncify.app")
        .join(".crypto_key");
    let key = generate_random_key();
    write_fallback_key(&legacy, &key).expect("seed legacy key");

    let moved = relocate_legacy_fallback_key(&legacy, &new).expect("relocation");

    assert!(moved);
    assert!(
        !legacy.exists(),
        "no key copy may stay next to the database"
    );
    assert_eq!(load_fallback_key(&new).expect("new key readable"), key);
    #[cfg(unix)]
    assert_eq!(
        fs::metadata(&new).unwrap().permissions().mode() & 0o777,
        0o600
    );

    // Idempotente: sin fichero antiguo no hay nada que hacer.
    assert!(!relocate_legacy_fallback_key(&legacy, &new).unwrap());
    assert_eq!(load_fallback_key(&new).unwrap(), key);
}

/// Si ya hay una clave distinta en la ruta nueva no se pisa ni se borra la
/// antigua: perder una de las dos haría ilegibles las credenciales.
#[test]
fn test_relocation_never_overwrites_a_different_key() {
    let data_dir = tempfile::tempdir().expect("data dir");
    let config_dir = tempfile::tempdir().expect("config dir");
    let legacy = data_dir.path().join(".crypto_key");
    let new = config_dir.path().join(".crypto_key");
    let legacy_key = generate_random_key();
    let new_key = generate_random_key();
    write_fallback_key(&legacy, &legacy_key).unwrap();
    write_fallback_key(&new, &new_key).unwrap();

    let moved = relocate_legacy_fallback_key(&legacy, &new).unwrap();

    assert!(!moved);
    assert_eq!(load_fallback_key(&legacy).unwrap(), legacy_key);
    assert_eq!(load_fallback_key(&new).unwrap(), new_key);
}
