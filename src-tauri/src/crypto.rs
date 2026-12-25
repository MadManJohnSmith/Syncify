//! Cryptography module for credential encryption
//!
//! Uses AES-256-GCM for encrypting service credentials before storage.
//! Key is stored in the OS Keychain (Windows Credential Manager / macOS Keychain / Linux Secret Service).
//!
//! Sprint 01: Replaced deterministic SHA256-derived key with OS Keychain-backed random key.

use aes_gcm::{
    aead::{Aead, KeyInit, OsRng},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use std::sync::OnceLock;

/// Encryption key stored in OnceLock — initialized once from OS Keychain at startup.
static ENCRYPTION_KEY: OnceLock<[u8; 32]> = OnceLock::new();

/// Por qué no se obtuvo una clave de un almacén. Solo [`KeyLoadError::NotFound`]
/// permite dar por hecho que no hay ninguna; con cualquier otro fallo puede
/// existir y no se escribe encima.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyLoadError {
    NotFound,
    Unreadable(String),
}

impl std::fmt::Display for KeyLoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KeyLoadError::NotFound => f.write_str("no key stored"),
            KeyLoadError::Unreadable(reason) => f.write_str(reason),
        }
    }
}

/// Keychain service/user identifiers for production use.
const KEYCHAIN_SERVICE: &str = "syncify";
const KEYCHAIN_USER: &str = "encryption-key";

// ═══════════════════════════════════════════════════════
// KEY MANAGEMENT
// ═══════════════════════════════════════════════════════

/// Initialize encryption with an explicitly provided key.
/// Returns Err if the OnceLock has already been initialized (double-init guard).
pub fn init_crypto(key: [u8; 32]) -> Result<(), String> {
    ENCRYPTION_KEY
        .set(key)
        .map_err(|_| "Crypto already initialized".to_string())
}

/// Get the active encryption key. Fails if init_crypto() was never called.
fn get_key() -> Result<&'static [u8; 32], String> {
    ENCRYPTION_KEY
        .get()
        .ok_or_else(|| "Crypto not initialized. Call init_keychain_crypto() first.".to_string())
}

/// Generate a cryptographically secure random 32-byte key using OsRng.
/// OsRng reads directly from BCryptGenRandom (Windows) / /dev/urandom (Linux/macOS)
/// without intermediate state. Correct interface for long-lived cryptographic material.
pub fn generate_random_key() -> [u8; 32] {
    use rand::rngs::OsRng as RandOsRng;
    use rand::RngCore;
    let mut key = [0u8; 32];
    RandOsRng.fill_bytes(&mut key);
    key
}

// ═══════════════════════════════════════════════════════
// OS KEYCHAIN OPERATIONS
// ═══════════════════════════════════════════════════════

/// Load the AES-256 key from the OS Keychain using default service/user identifiers.
fn load_key_from_keychain() -> Result<[u8; 32], KeyLoadError> {
    load_key_from_keychain_with_service(KEYCHAIN_SERVICE, KEYCHAIN_USER)
}

/// Store the AES-256 key in the OS Keychain using default service/user identifiers.
fn store_key_in_keychain(key: &[u8; 32]) -> Result<(), String> {
    store_key_in_keychain_with_service(key, KEYCHAIN_SERVICE, KEYCHAIN_USER)
}

/// Load the AES-256 key from the OS Keychain with parametrized service/user (for tests).
pub fn load_key_from_keychain_with_service(
    service: &str,
    user: &str,
) -> Result<[u8; 32], KeyLoadError> {
    let entry = keyring::Entry::new(service, user)
        .map_err(|e| KeyLoadError::Unreadable(format!("Keychain entry creation failed: {}", e)))?;

    let encoded = entry.get_password().map_err(|e| match e {
        keyring::Error::NoEntry => KeyLoadError::NotFound,
        other => KeyLoadError::Unreadable(format!("Keychain read failed: {}", other)),
    })?;

    let decoded = BASE64
        .decode(&encoded)
        .map_err(|e| KeyLoadError::Unreadable(format!("Keychain Base64 decode error: {}", e)))?;

    if decoded.len() != 32 {
        return Err(KeyLoadError::Unreadable(format!(
            "Keychain key has invalid length: {} (expected 32)",
            decoded.len()
        )));
    }

    let mut key = [0u8; 32];
    key.copy_from_slice(&decoded);
    Ok(key)
}

/// Store the AES-256 key in the OS Keychain with parametrized service/user (for tests).
pub fn store_key_in_keychain_with_service(
    key: &[u8; 32],
    service: &str,
    user: &str,
) -> Result<(), String> {
    let entry = keyring::Entry::new(service, user)
        .map_err(|e| format!("Keychain entry creation failed: {}", e))?;

    let encoded = BASE64.encode(key);
    entry
        .set_password(&encoded)
        .map_err(|e| format!("Keychain write failed: {}", e))?;

    Ok(())
}

/// Ruta del fichero de clave de reserva (solo se usa sin llavero del SO).
///
/// Vive en el directorio de CONFIGURACIÓN del usuario, no junto a la base de
/// datos: copiar, respaldar o compartir la carpeta de datos (la BD con las
/// credenciales cifradas) ya no arrastra la clave que las descifra (#672 B5).
/// Sin directorio de configuración no hay ruta: antes se caía al directorio de
/// trabajo, que no es un lugar donde guardar una clave.
pub fn fallback_key_path() -> Option<std::path::PathBuf> {
    let mut path = dirs::config_dir()?;
    path.push("com.syncify.app");
    std::fs::create_dir_all(&path).ok();
    path.push(".crypto_key");
    Some(path)
}

/// Ruta antigua del fichero de clave: junto a la base de datos. Solo para
/// trasladarlo a [`fallback_key_path`].
pub fn legacy_fallback_key_path() -> Option<std::path::PathBuf> {
    let mut path = dirs::data_local_dir()?;
    path.push("com.syncify.app");
    path.push(".crypto_key");
    Some(path)
}

/// Traslada el fichero de clave de la ruta antigua (junto a la BD) a la nueva.
///
/// Devuelve `Ok(true)` si movió la clave. La clave se escribe y relee en el
/// destino ANTES de borrar el origen: no hay instante en que no exista una
/// copia legible. Si el destino ya existe con otra clave no se toca nada
/// (ambigüedad: se registra y gana el destino, el origen se conserva).
pub fn relocate_legacy_fallback_key(
    legacy: &std::path::Path,
    new: &std::path::Path,
) -> Result<bool, String> {
    if legacy == new || !legacy.exists() {
        return Ok(false);
    }
    let legacy_key = load_fallback_key(legacy)?;
    if new.exists() {
        match load_fallback_key(new) {
            Ok(existing) if existing == legacy_key => {
                std::fs::remove_file(legacy)
                    .map_err(|e| format!("Failed to remove duplicated legacy key file: {}", e))?;
                return Ok(true);
            }
            _ => {
                tracing::warn!(
                    "A fallback key file exists at both {} and {} with different contents; \
                     leaving the legacy one untouched",
                    legacy.display(),
                    new.display()
                );
                return Ok(false);
            }
        }
    }
    if let Some(parent) = new.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create the key directory: {}", e))?;
    }
    write_fallback_key(new, &legacy_key)?;
    if load_fallback_key(new)? != legacy_key {
        return Err("Relocated key file does not read back the same key".into());
    }
    std::fs::remove_file(legacy).map_err(|e| {
        format!(
            "Failed to remove the legacy key file after relocating: {}",
            e
        )
    })?;
    tracing::info!(
        "Moved the fallback encryption key away from the database folder to {}",
        new.display()
    );
    Ok(true)
}

/// Write the fallback key with 0600 permissions. It never replaces an existing
/// file: a key that is already there may be the only one that decrypts the
/// stored credentials. The content is written aside and linked into place, so a
/// crash cannot leave a truncated key file behind.
pub fn write_fallback_key(path: &std::path::Path, key: &[u8; 32]) -> Result<(), String> {
    use std::io::Write;

    let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
    // Un resto de un arranque interrumpido nunca llegó a usarse como clave.
    let _ = std::fs::remove_file(&tmp);

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = options.open(&tmp).and_then(|mut file| {
        file.write_all(BASE64.encode(key).as_bytes())?;
        file.sync_all()
    });
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("Failed to write fallback encryption key: {}", e));
    }

    let placed = match std::fs::hard_link(&tmp, path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(e),
        // Sistemas de ficheros sin enlaces duros.
        Err(_) => match path.try_exists() {
            Ok(false) => std::fs::rename(&tmp, path),
            Ok(true) => Err(std::io::ErrorKind::AlreadyExists.into()),
            Err(e) => Err(e),
        },
    };
    let _ = std::fs::remove_file(&tmp);
    placed.map_err(|e| format!("Failed to create fallback encryption key file: {}", e))?;
    tracing::info!("New encryption key stored in fallback file with 0600 permissions");
    Ok(())
}

/// Load fallback key from disk and harden permissions to 0600 if needed
pub fn load_fallback_key(path: &std::path::Path) -> Result<[u8; 32], String> {
    read_fallback_key(path).map_err(|e| match e {
        KeyLoadError::NotFound => "Fallback key file does not exist".into(),
        KeyLoadError::Unreadable(reason) => reason,
    })
}

fn read_fallback_key(path: &std::path::Path) -> Result<[u8; 32], KeyLoadError> {
    let encoded = std::fs::read_to_string(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => KeyLoadError::NotFound,
        _ => KeyLoadError::Unreadable(format!("Failed to read fallback key file: {}", e)),
    })?;
    let decoded = BASE64
        .decode(encoded.trim())
        .map_err(|e| KeyLoadError::Unreadable(format!("Failed to decode fallback key: {}", e)))?;
    if decoded.len() != 32 {
        return Err(KeyLoadError::Unreadable(format!(
            "Invalid fallback key length: {}",
            decoded.len()
        )));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(metadata) = std::fs::metadata(path) {
            let mode = metadata.permissions().mode() & 0o777;
            if mode != 0o600 {
                let perms = std::fs::Permissions::from_mode(0o600);
                if let Err(e) = std::fs::set_permissions(path, perms) {
                    tracing::warn!("Failed to harden fallback key permissions to 0600: {}", e);
                } else {
                    tracing::info!("Hardened fallback encryption key file permissions to 0600");
                }
            }
        }
    }
    let mut key = [0u8; 32];
    key.copy_from_slice(&decoded);
    Ok(key)
}

/// Whether the compiled credential store really persists secrets across
/// process restarts.
///
/// `keyring` silently falls back to its in-memory `mock` store when no
/// platform backend feature applies to the target (e.g. a Windows build that
/// only enables `sync-secret-service`). That store answers `Ok` to writes and
/// reads them back within the same process, but every new `Entry` starts
/// empty, so the "keychain" is empty again on the next launch. Trusting it
/// rotates the encryption key and marks every stored credential
/// irrecoverable on the following start.
///
/// Only `UntilDelete` (disk-backed: Secret Service, Windows Credential
/// Manager) is trusted. `UntilReboot` (kernel keyutils) already proved not to
/// survive restarts in production and is treated like the mock store: the
/// fallback file is the only trusted storage.
pub fn keychain_is_persistent() -> bool {
    use keyring::credential::CredentialPersistence;
    matches!(
        keyring::default::default_credential_builder().persistence(),
        CredentialPersistence::UntilDelete
    )
}

fn unreadable_key_file(path: &std::path::Path, reason: &str) -> String {
    format!(
        "The encryption key file {} cannot be read ({}). It was left untouched. Restore it, \
         or move it elsewhere to start with a new key (saved accounts will need reconnecting).",
        path.display(),
        reason
    )
}

/// Fallback-file-only resolution used when the compiled credential store is
/// not persistent: load the file, or generate and persist a new key there if
/// there is no file at all.
fn fallback_key_only(fallback_path: Option<&std::path::Path>) -> Result<[u8; 32], String> {
    if let Some(path) = fallback_path {
        return match read_fallback_key(path) {
            Ok(key) => {
                tracing::info!("Encryption key loaded from fallback file");
                Ok(key)
            }
            Err(KeyLoadError::NotFound) => {
                let key = generate_random_key();
                write_fallback_key(path, &key)?;
                Ok(key)
            }
            Err(KeyLoadError::Unreadable(reason)) => Err(unreadable_key_file(path, &reason)),
        };
    }

    Err(
        "No existing encryption key and none could be persisted: the platform credential \
         store does not persist across restarts and no fallback file location is available. \
         Refusing to start with an ephemeral key: existing credentials would be marked \
         irrecoverable."
            .to_string(),
    )
}

/// Whether `value` has the shape of something [`encrypt_with_key`] produced.
fn looks_encrypted(value: &str) -> bool {
    BASE64
        .decode(value.trim())
        .is_ok_and(|bytes| bytes.len() >= 12 + 16)
}

fn readable_secrets(secrets: &[String], key: &[u8; 32]) -> usize {
    secrets
        .iter()
        .filter(|secret| decrypt_with_key(secret, key).is_ok())
        .count()
}

/// Internal key resolution pipeline: Keychain -> Fallback -> Generate -> (Keychain / Fallback 0600)
///
/// No step overwrites or deletes a key that could be the only copy:
/// the keychain is written only after it reports that it holds no entry, the
/// fallback file is deleted only when the keychain holds the very same key, and
/// no new key is generated while the keychain cannot be read and
/// `stored_secrets` (the encrypted values already in the database) depend on
/// whatever it holds.
///
/// `keychain_persistent` selects between the full pipeline (`true`) and the
/// fallback file as the single source of truth (`false`, see
/// [`keychain_is_persistent`]). Keeping it as a parameter makes the decision
/// testable without touching a real credential store.
pub fn resolve_or_create_key_with_persistence<FLoad, FStore>(
    mut load_kc: FLoad,
    mut store_kc: FStore,
    fallback_path: Option<&std::path::Path>,
    keychain_persistent: bool,
    stored_secrets: &[String],
) -> Result<[u8; 32], String>
where
    FLoad: FnMut() -> Result<[u8; 32], KeyLoadError>,
    FStore: FnMut(&[u8; 32]) -> Result<(), String>,
{
    if !keychain_persistent {
        tracing::warn!(
            "The compiled credential store does not persist across restarts on this \
             platform; using the fallback key file exclusively"
        );
        return fallback_key_only(fallback_path);
    }

    let keychain_error = match load_kc() {
        Ok(key) => {
            tracing::info!("Encryption key loaded from OS Keychain");
            if let Some(path) = fallback_path {
                match read_fallback_key(path) {
                    Ok(file_key) if file_key == key => {
                        if let Err(e) = std::fs::remove_file(path) {
                            tracing::warn!("Failed to remove duplicated fallback key file: {}", e);
                        } else {
                            tracing::info!("Removed duplicated fallback encryption key file");
                        }
                    }
                    Ok(file_key) => {
                        tracing::warn!(
                            "The OS Keychain and {} hold different keys; keeping both",
                            path.display()
                        );
                        // Gana la que abre más credenciales guardadas.
                        if readable_secrets(stored_secrets, &file_key)
                            > readable_secrets(stored_secrets, &key)
                        {
                            return Ok(file_key);
                        }
                    }
                    Err(KeyLoadError::NotFound) => {}
                    Err(KeyLoadError::Unreadable(reason)) => tracing::warn!(
                        "Keeping unreadable fallback key file {}: {}",
                        path.display(),
                        reason
                    ),
                }
            }
            return Ok(key);
        }
        Err(e) => e,
    };
    let keychain_is_empty = keychain_error == KeyLoadError::NotFound;

    // 2. Fallback to file storage (e.g. dev environments or missing secret service)
    if let Some(path) = fallback_path {
        match read_fallback_key(path) {
            Ok(key) => {
                tracing::info!("Encryption key loaded from fallback file");
                // Migrate only into a keychain known to be empty, and only
                // delete the file when the write can be read back as the same
                // key. A store that accepts writes and drops them would
                // otherwise make us delete the only real copy of the key.
                if keychain_is_empty {
                    match store_kc(&key) {
                        Ok(()) => match load_kc() {
                            Ok(stored) if stored == key => {
                                tracing::info!("Successfully migrated fallback key to OS Keychain");
                                if let Err(e) = std::fs::remove_file(path) {
                                    tracing::warn!(
                                        "Failed to remove migrated fallback key file: {}",
                                        e
                                    );
                                }
                            }
                            Ok(_) => tracing::error!(
                                "OS Keychain holds a different key after the migration write; \
                                 keeping the fallback file {}",
                                path.display()
                            ),
                            Err(e) => tracing::warn!(
                                "Migrated key could not be read back from the OS Keychain ({}); \
                                 keeping the fallback file {}",
                                e,
                                path.display()
                            ),
                        },
                        Err(e) => tracing::warn!(
                            "Failed to migrate fallback key to the OS Keychain ({}); keeping the \
                             fallback file {}",
                            e,
                            path.display()
                        ),
                    }
                }
                return Ok(key);
            }
            Err(KeyLoadError::NotFound) => {}
            Err(KeyLoadError::Unreadable(reason)) => {
                return Err(unreadable_key_file(path, &reason));
            }
        }
    }

    // 3. No key anywhere we could read.
    if !keychain_is_empty {
        if stored_secrets.iter().any(|secret| looks_encrypted(secret)) {
            return Err(format!(
                "The OS keyring could not be read ({}). Saved accounts depend on the key it \
                 holds, so Syncify will not create a new one. Unlock or start the keyring \
                 and open Syncify again.",
                keychain_error
            ));
        }
        // Nada cifrado todavía: se puede empezar, sin tocar el llavero.
        let Some(path) = fallback_path else {
            return Err(format!(
                "No existing encryption key and none could be persisted: OS Keychain failed \
                 ({}) and no fallback file location is available.",
                keychain_error
            ));
        };
        let key = generate_random_key();
        write_fallback_key(path, &key)?;
        tracing::warn!(
            "OS Keychain could not be read ({}); new key stored in fallback file {}",
            keychain_error,
            path.display()
        );
        return Ok(key);
    }

    tracing::info!("No existing key found in OS Keychain or fallback, generating new key...");
    let key = generate_random_key();

    match store_kc(&key) {
        Ok(()) => {
            // Verify the keyring actually persisted it. Some secret-service
            // backends (KWallet without a session bus, reachable from an
            // AppImage) return Ok while discarding the write, which silently
            // turns every credential into undecryptable garbage on the next
            // launch. Only trust a read-back.
            match load_kc() {
                Ok(stored) if stored == key => {
                    tracing::info!("New encryption key stored in OS Keychain");
                }
                Ok(other) => {
                    // A different key is already there: keep it, ours is void.
                    tracing::error!(
                        "Keychain write did not persist the new key; recovered an existing \
                         key instead of the generated one"
                    );
                    return Ok(other);
                }
                Err(read_err) => {
                    tracing::error!("Keychain write could not be read back: {}", read_err);
                    if let Some(path) = fallback_path {
                        write_fallback_key(path, &key)?;
                        tracing::warn!(
                            "Persisted the new encryption key to the fallback file {} because \
                             the OS Keychain write is not readable",
                            path.display()
                        );
                        return Ok(key);
                    }
                    return Err(format!(
                        "The OS Keychain accepted a new encryption key but cannot read it back \
                         ({}), and no fallback file location is available. Refusing to start \
                         with a key that would be lost: existing credentials would be marked \
                         irrecoverable on the next launch.",
                        read_err
                    ));
                }
            }
        }
        Err(kc_err) => match fallback_path {
            Some(path) => {
                write_fallback_key(path, &key)?;
                tracing::warn!(
                    "Failed to store key in OS Keychain: {}, using fallback file {}",
                    kc_err,
                    path.display()
                );
            }
            None => {
                // Arrancar con una clave efímera dejaría las credenciales
                // ilegibles en el siguiente arranque.
                return Err(format!(
                    "No existing encryption key and none could be persisted: \
                     OS Keychain failed ({}) and no fallback file location is \
                     available. Refusing to start with an ephemeral key: \
                     existing credentials would be marked irrecoverable.",
                    kc_err
                ));
            }
        },
    }

    Ok(key)
}

/// Key resolution against the real platform credential store (see
/// [`resolve_or_create_key_with_persistence`]).
pub fn resolve_or_create_key<FLoad, FStore>(
    load_kc: FLoad,
    store_kc: FStore,
    fallback_path: Option<&std::path::Path>,
    stored_secrets: &[String],
) -> Result<[u8; 32], String>
where
    FLoad: FnMut() -> Result<[u8; 32], KeyLoadError>,
    FStore: FnMut(&[u8; 32]) -> Result<(), String>,
{
    resolve_or_create_key_with_persistence(
        load_kc,
        store_kc,
        fallback_path,
        keychain_is_persistent(),
        stored_secrets,
    )
}

/// Initialize crypto from the OS Keychain or fallback file. `stored_secrets`
/// are the encrypted values already saved in the database.
pub fn init_keychain_crypto(stored_secrets: &[String]) -> Result<(), String> {
    let mut fallback_path = fallback_key_path();
    if let (Some(legacy), Some(new)) = (legacy_fallback_key_path(), fallback_path.clone()) {
        if let Err(e) = relocate_legacy_fallback_key(&legacy, &new) {
            tracing::warn!("Could not relocate the legacy fallback key file: {}", e);
        }
        // Si no se pudo trasladar, la clave sigue siendo la antigua.
        if matches!(new.try_exists(), Ok(false)) && legacy.exists() {
            fallback_path = Some(legacy);
        }
    }
    let key = resolve_or_create_key(
        load_key_from_keychain,
        store_key_in_keychain,
        fallback_path.as_deref(),
        stored_secrets,
    )?;
    init_crypto(key)
}

// ═══════════════════════════════════════════════════════
// ENCRYPT / DECRYPT (public API — signatures UNCHANGED)
// ═══════════════════════════════════════════════════════

/// Encrypt a string using an explicit 32-byte key (AES-256-GCM).
pub fn encrypt_with_key(plaintext: &str, key: &[u8; 32]) -> Result<String, String> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| format!("Cipher init error: {}", e))?;

    // Generate random nonce
    let mut nonce_bytes = [0u8; 12];
    use aes_gcm::aead::rand_core::RngCore;
    OsRng.fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);

    // Encrypt
    let ciphertext = cipher
        .encrypt(nonce, plaintext.as_bytes())
        .map_err(|e| format!("Encryption error: {}", e))?;

    // Combine nonce + ciphertext and base64 encode
    let mut combined = nonce_bytes.to_vec();
    combined.extend(ciphertext);

    Ok(BASE64.encode(&combined))
}

/// Decrypt a stored string using an explicit 32-byte key (AES-256-GCM).
pub fn decrypt_with_key(encrypted: &str, key: &[u8; 32]) -> Result<String, String> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| format!("Cipher init error: {}", e))?;

    // Decode base64
    let combined = BASE64
        .decode(encrypted)
        .map_err(|e| format!("Base64 decode error: {}", e))?;

    if combined.len() < 12 {
        return Err("Invalid encrypted data: too short".into());
    }

    // Split nonce and ciphertext
    let (nonce_bytes, ciphertext) = combined.split_at(12);
    let nonce = Nonce::from_slice(nonce_bytes);

    // Decrypt
    let plaintext = cipher
        .decrypt(nonce, ciphertext)
        .map_err(|e| format!("Decryption error: {}", e))?;

    String::from_utf8(plaintext).map_err(|e| format!("UTF-8 decode error: {}", e))
}

/// Encrypt a string for storage using the active OnceLock key.
pub fn encrypt(plaintext: &str) -> Result<String, String> {
    let key = get_key()?;
    encrypt_with_key(plaintext, key)
}

/// Decrypt a stored string using the active OnceLock key.
pub fn decrypt(encrypted: &str) -> Result<String, String> {
    let key = get_key()?;
    decrypt_with_key(encrypted, key)
}

// ═══════════════════════════════════════════════════════
// ENCRYPT / DECRYPT BINARIOS (perfiles de cuenta, issue #86)
// ═══════════════════════════════════════════════════════

/// Encrypt raw bytes (el archivo del perfil de webview) with an explicit
/// 32-byte key (AES-256-GCM). Mismo esquema que las credenciales: nonce
/// aleatorio de 12 bytes prefijado al ciphertext.
pub fn encrypt_bytes_with_key(plaintext: &[u8], key: &[u8; 32]) -> Result<Vec<u8>, String> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| format!("Cipher init error: {}", e))?;

    let mut nonce_bytes = [0u8; 12];
    use aes_gcm::aead::rand_core::RngCore;
    OsRng.fill_bytes(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);

    let ciphertext = cipher
        .encrypt(nonce, plaintext)
        .map_err(|e| format!("Encryption error: {}", e))?;

    let mut combined = nonce_bytes.to_vec();
    combined.extend(ciphertext);
    Ok(combined)
}

/// Decrypt raw bytes with an explicit key. Un fallo aquí (etiqueta GCM) es
/// clave equivocada o fichero manipulado: indistinguibles a propósito.
pub fn decrypt_bytes_with_key(encrypted: &[u8], key: &[u8; 32]) -> Result<Vec<u8>, String> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|e| format!("Cipher init error: {}", e))?;

    if encrypted.len() < 12 {
        return Err("Invalid encrypted data: too short".into());
    }
    let (nonce_bytes, ciphertext) = encrypted.split_at(12);
    let nonce = Nonce::from_slice(nonce_bytes);

    cipher
        .decrypt(nonce, ciphertext)
        .map_err(|e| format!("Decryption error: {}", e))
}

/// La clave activa del OnceLock. Solo para módulos que necesitan ejecutar el
/// pipeline completo (compresión + cifrado del contenedor del perfil, #86)
/// con la MISMA clave que las credenciales: no se persiste ni se registra.
pub fn key() -> Result<&'static [u8; 32], String> {
    get_key()
}

/// Huella legible de la clave: primeros 16 bytes de SHA-256 en hex. Se guarda
/// como `key_id` en `account_profiles` (migración 0111) para diagnosticar una
/// clave ausente o una base restaurada en otra máquina sin exponer la clave.
pub fn key_fingerprint_with_key(key: &[u8; 32]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(key);
    let hex: String = digest[..16].iter().map(|b| format!("{:02x}", b)).collect();
    hex
}

/// Huella de la clave activa.
pub fn key_fingerprint() -> Result<String, String> {
    let key = get_key()?;
    Ok(key_fingerprint_with_key(key))
}

// ═══════════════════════════════════════════════════════
// PROFILE PERMISSIONS HARDENING & LOCALSTORAGE AUDIT (TASK-112)
// ═══════════════════════════════════════════════════════

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileHardeningReport {
    pub directories_hardened: usize,
    pub files_hardened: usize,
    pub audited_localstorage_items: usize,
    pub purged_localstorage_files: usize,
}

/// Configures strict process umask (0o077) on Unix platforms.
/// This guarantees that any new files and directories created by SQLite,
/// logging, key fallbacks, cookies, or Tauri webview have at most 0700/0600 permissions.
#[cfg(unix)]
pub fn set_secure_process_umask() {
    unsafe {
        libc::umask(0o077);
    }
}

#[cfg(not(unix))]
pub fn set_secure_process_umask() {
    // No-op on non-Unix platforms
}

/// Audits and purges residual external authentication sessions in `localstorage/`
/// (such as `https_accounts.spotify.com_*.localstorage*`), preventing cleartext tokens
/// or session artifacts from lingering outside encrypted storage.
pub fn audit_and_purge_webview_localstorage(
    profile_dir: &std::path::Path,
) -> Result<usize, std::io::Error> {
    let ls_dir = profile_dir.join("localstorage");
    if !ls_dir.exists() {
        return Ok(0);
    }

    let mut purged_count = 0;
    let read_dir = match std::fs::read_dir(&ls_dir) {
        Ok(rd) => rd,
        Err(e) => {
            tracing::warn!("Failed to read localstorage directory {:?}: {}", ls_dir, e);
            return Err(e);
        }
    };

    for entry in read_dir.flatten() {
        let path = entry.path();
        let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");

        // Identify external auth localstorage files (Spotify OAuth WebView residual files)
        if file_name.contains("spotify") || file_name.contains("accounts.spotify.com") {
            tracing::info!(
                "Auditing and purging residual external auth localstorage file: {:?}",
                path
            );
            // Audit: read bytes to check for sensitive token keys (sp_dc, tokens, etc.)
            if let Ok(bytes) = std::fs::read(&path) {
                let content_lossy = String::from_utf8_lossy(&bytes);
                if content_lossy.contains("sp_dc")
                    || content_lossy.contains("access_token")
                    || content_lossy.contains("refresh_token")
                {
                    tracing::warn!(
                        "Sensitive token string found in residual auth localstorage {:?}; purging immediately",
                        path
                    );
                }
            }

            if let Err(e) = std::fs::remove_file(&path) {
                tracing::warn!(
                    "Failed to remove residual localstorage file {:?}: {}",
                    path,
                    e
                );
            } else {
                purged_count += 1;
            }
        }
    }

    Ok(purged_count)
}

/// Hardens file and directory permissions across the application profile.
/// On Unix platforms, enforces 0700 for directories and 0600 for sensitive files.
/// Also audits and cleans residual WebView localstorage artifacts.
pub fn ensure_secure_profile_permissions(
    profile_dir: &std::path::Path,
) -> Result<ProfileHardeningReport, std::io::Error> {
    let mut report = ProfileHardeningReport::default();

    if !profile_dir.exists() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(profile_dir)?;
            report.directories_hardened += 1;
        }
        #[cfg(not(unix))]
        {
            std::fs::create_dir_all(profile_dir)?;
        }
        return Ok(report);
    }

    // Step 1: Audit and purge external auth webview residual files first
    if let Ok(purged) = audit_and_purge_webview_localstorage(profile_dir) {
        report.purged_localstorage_files = purged;
    }

    // Step 2: On Unix, enforce 0700 on root profile_dir and 0700/0600 recursively
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;

        // Check and harden the root profile directory itself
        if let Ok(meta) = std::fs::symlink_metadata(profile_dir) {
            if meta.is_dir() {
                let mode = meta.permissions().mode() & 0o777;
                if mode != 0o700 {
                    match std::fs::set_permissions(
                        profile_dir,
                        std::fs::Permissions::from_mode(0o700),
                    ) {
                        Ok(()) => report.directories_hardened += 1,
                        Err(e) => tracing::debug!(
                            "Could not set 0700 on root profile dir {:?}: {}",
                            profile_dir,
                            e
                        ),
                    }
                }
            }
        }

        // Walk the profile directory
        for entry in walkdir::WalkDir::new(profile_dir)
            .follow_links(false)
            .into_iter()
            .filter_map(|e| e.ok())
        {
            let path = entry.path();
            if path == profile_dir {
                continue;
            }

            if let Ok(meta) = entry.metadata() {
                // If entry is a symlink, avoid touching target
                if meta.file_type().is_symlink() {
                    continue;
                }

                let mode = meta.permissions().mode() & 0o777;
                if meta.is_dir() {
                    if mode != 0o700 {
                        match std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
                        {
                            Ok(()) => report.directories_hardened += 1,
                            Err(e) => {
                                tracing::debug!("Could not set 0700 on dir {:?}: {}", path, e)
                            }
                        }
                    }
                } else if meta.is_file() && mode != 0o600 {
                    match std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)) {
                        Ok(()) => report.files_hardened += 1,
                        Err(e) => {
                            tracing::debug!("Could not set 0600 on file {:?}: {}", path, e)
                        }
                    }
                }
            }
        }
    }

    Ok(report)
}

// ═══════════════════════════════════════════════════════
// TESTS
// ═══════════════════════════════════════════════════════

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_keychain_write_that_does_not_persist_is_not_trusted() {
        // Regresión de producción: un secret-service (KWallet sin bus de
        // sesión, alcanzable desde un AppImage) devolvía Ok al guardar y luego
        // no persistía nada. La app arrancaba con una clave efímera, y en el
        // siguiente arranque TODAS las credenciales se marcaban como
        // irrecuperables. Aquí el store mente y no hay ruta de fallback.
        let err = resolve_or_create_key_with_persistence(
            || Err(KeyLoadError::NotFound),
            |_| Ok(()),
            None,
            true,
            &[],
        )
        .expect_err("must refuse to start with an unverifiable key");
        assert!(err.contains("cannot read it back"), "{}", err);
    }

    #[test]
    fn test_keychain_write_that_does_not_persist_falls_back_to_file() {
        // Mismo keyring mentiroso pero con ruta de fallback disponible: debe
        // persistir ahí en vez de perder la clave.
        let temp_dir = tempfile::tempdir().expect("tempdir");
        let fallback = temp_dir.path().join(".crypto_key");
        let key = resolve_or_create_key_with_persistence(
            || Err(KeyLoadError::NotFound),
            |_| Ok(()),
            Some(&fallback),
            true,
            &[],
        )
        .expect("fallback must succeed");
        assert_eq!(load_fallback_key(&fallback).expect("read back"), key);
    }

    #[test]
    fn test_existing_key_wins_over_generated_when_store_is_racy() {
        // Si el store dice Ok pero ya hay OTRA clave en el keyring (otro
        // proceso ganó la carrera entre load y store), se conserva la
        // existente: devolver la generada dejaría las credenciales de ese
        // proceso sin descifrar.
        let existing = [9u8; 32];
        // Secuencia: 1er load falla, store dice Ok, read-back devuelve la clave
        // que otro proceso escribió (distinta de la generada).
        let mut loads = 0;
        let resolved = resolve_or_create_key_with_persistence(
            || {
                loads += 1;
                if loads == 1 {
                    Err(KeyLoadError::NotFound)
                } else {
                    Ok(existing)
                }
            },
            |_| Ok(()),
            None,
            true,
            &[],
        )
        .expect("existing key must be recovered");
        assert_eq!(resolved, existing);
    }

    // Corre en CI a propósito: este round-trip es la única red que detecta un
    // backend de keyring NO persistente (con linux-native el store pasaba y
    // el load fallaba, lo que hacía perder las credenciales en cada arranque).
    //
    // Sin D-Bus de sesión (runner de CI, ssh sin sesion gráfica) no hay
    // keyring: se salta, porque ese caso lo cubre el fallback a archivo
    // (test_resolve_key_*). La clave es la asymetría: si el STORE tiene éxito y
    // el LOAD falla, eso ES la regresión y el test debe fallar.
    #[test]
    fn test_keychain_roundtrip() {
        let key = generate_random_key();
        if let Err(e) = store_key_in_keychain_with_service(&key, "syncify-test", "test-key") {
            assert!(
                e.contains("DBus") || e.contains("No such file") || e.contains("Platform"),
                "unexpected keyring store failure (a broken backend must fail loudly): {}",
                e
            );
            eprintln!("SKIP: no usable keyring in this environment: {}", e);
            return;
        }
        let loaded = load_key_from_keychain_with_service("syncify-test", "test-key")
            .expect("keyring accepted the write but cannot read it back — non-persistent backend");
        assert_eq!(key, loaded);
        // Cleanup: remove test entry from OS keyring
        let _ = keyring::Entry::new("syncify-test", "test-key").and_then(|e| e.delete_credential());
    }

    #[test]
    fn test_load_fallback_key_hardens_insecure_permissions() {
        let temp_dir = tempfile::tempdir().expect("Failed to create tempdir");
        let fallback_file = temp_dir.path().join(".crypto_key");
        let key = generate_random_key();

        // Write insecurely using std::fs::write
        std::fs::write(&fallback_file, BASE64.encode(key)).expect("Failed to write key");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o644);
            std::fs::set_permissions(&fallback_file, perms).expect("Failed to set 0644");
            let mode_before = std::fs::metadata(&fallback_file)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode_before, 0o644);
        }

        let loaded = load_fallback_key(&fallback_file).expect("Failed to load fallback key");
        assert_eq!(key, loaded);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode_after = std::fs::metadata(&fallback_file)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(
                mode_after, 0o600,
                "load_fallback_key must harden permissions to 0600"
            );
        }
    }

    #[test]
    fn test_resolve_key_keychain_failure_uses_fallback_with_0600() {
        let temp_dir = tempfile::tempdir().expect("Failed to create tempdir");
        let fallback_file = temp_dir.path().join(".crypto_key");

        // Simulate: load from keychain fails, and store in keychain also fails
        let key = resolve_or_create_key_with_persistence(
            || Err(KeyLoadError::Unreadable("Keychain load error".into())),
            |_| Err("Keychain store error".into()),
            Some(&fallback_file),
            true,
            &[],
        )
        .expect("resolve_or_create_key failed");

        assert!(
            fallback_file.exists(),
            "Fallback file must exist when keychain operations fail"
        );

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&fallback_file)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(
                mode, 0o600,
                "Fallback file created on keychain failure must have 0600 permissions"
            );
        }

        let loaded = load_fallback_key(&fallback_file).expect("Failed to load fallback file");
        assert_eq!(key, loaded);
    }

    // ── Persistencia declarada del store (regresión Windows mock store) ──────

    #[test]
    fn test_non_persistent_store_generates_and_reuses_fallback_file() {
        let temp_dir = tempfile::tempdir().expect("tempdir");
        let fallback = temp_dir.path().join(".crypto_key");

        let first = resolve_or_create_key_with_persistence(
            || panic!("load must not be called for a non-persistent store"),
            |_| panic!("store must not be called for a non-persistent store"),
            Some(&fallback),
            false,
            &[],
        )
        .expect("a new fallback key must be generated");
        assert!(fallback.exists());

        let second = resolve_or_create_key_with_persistence(
            || panic!("load must not be called for a non-persistent store"),
            |_| panic!("store must not be called for a non-persistent store"),
            Some(&fallback),
            false,
            &[],
        )
        .expect("the same fallback key must be reused");
        assert_eq!(first, second, "the key must be stable across resolutions");
    }

    #[test]
    fn test_non_persistent_store_without_fallback_path_refuses_to_start() {
        let err = resolve_or_create_key_with_persistence(
            || panic!("load must not be called for a non-persistent store"),
            |_| panic!("store must not be called for a non-persistent store"),
            None,
            false,
            &[],
        )
        .expect_err("an ephemeral key must never be used");
        assert!(err.contains("does not persist"), "{}", err);
    }

    /// La migración a keychain solo borra el archivo de fallback cuando la
    /// escritura se puede releer IDÉNTICA. Antes bastaba un `store_kc` Ok, así
    /// que un store mentiroso destruía la única copia de la clave.
    #[test]
    fn test_migration_keeps_fallback_file_when_readback_fails() {
        let temp_dir = tempfile::tempdir().expect("tempdir");
        let fallback = temp_dir.path().join(".crypto_key");
        let existing = generate_random_key();
        write_fallback_key(&fallback, &existing).expect("seed fallback");

        let key = resolve_or_create_key_with_persistence(
            || Err(KeyLoadError::NotFound),
            |_| Ok(()),
            Some(&fallback),
            true,
            &[],
        )
        .expect("key must resolve from fallback");

        assert_eq!(key, existing);
        assert!(
            fallback.exists(),
            "a migration whose write cannot be read back must keep the fallback file"
        );
        assert_eq!(load_fallback_key(&fallback).expect("read back"), existing);
    }

    /// La migración feliz sigue funcionando: escribirse y releerse la misma
    /// clave purga el archivo.
    #[test]
    fn test_migration_purges_fallback_file_when_readback_matches() {
        let temp_dir = tempfile::tempdir().expect("tempdir");
        let fallback = temp_dir.path().join(".crypto_key");
        let existing = generate_random_key();
        write_fallback_key(&fallback, &existing).expect("seed fallback");

        let stored = std::cell::RefCell::new(None::<[u8; 32]>);
        let load = || {
            stored
                .borrow()
                .as_ref()
                .copied()
                .ok_or(KeyLoadError::NotFound)
        };
        let store = |k: &[u8; 32]| {
            *stored.borrow_mut() = Some(*k);
            Ok(())
        };
        let key = resolve_or_create_key_with_persistence(load, store, Some(&fallback), true, &[])
            .expect("key must resolve from fallback");

        assert_eq!(key, existing);
        assert_eq!(stored.borrow().as_ref().copied(), Some(existing));
        assert!(
            !fallback.exists(),
            "a verified migration must purge the fallback file"
        );
    }

    /// Guardia de configuración: el build de Windows debe llevar el backend
    /// nativo (Credential Manager). Sin la feature `windows-native`, keyring
    /// compila el store mock y esta comprobación falla en el CI de Windows.
    #[cfg(target_os = "windows")]
    #[test]
    fn windows_build_uses_a_persistent_credential_store() {
        assert!(
            keychain_is_persistent(),
            "The Windows build must enable the `windows-native` keyring feature: without \
             it, keyring falls back to its in-memory mock store and every launch would \
             rotate the encryption key"
        );
    }
}
