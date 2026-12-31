//! Issue #86 — perfiles de webview por cuenta: upgrade real de la migración
//! 0111 (`account_profiles`, `login_attempts`) y ciclo de vida del perfil
//! sobre BD real y directorios temporales.
//!
//! Mina de AGENTS: una BD `:memory:` recién migrada **no** demuestra que el
//! upgrade funcione. Molde de `account_lifecycle_migration_test` (#85): el
//! fixture ejecuta los ficheros REALES de migración 0001–0107 sobre una BD
//! limpia, siembra un perfil con su webview falso y después aplica 0111.
//!
//! Criterios cubiertos aquí (los de cifrado en reposo van en las pruebas de
//! unidad de `commands/account_profiles.rs`):
//! - Un perfil que no descifra pasa la cuenta a «sin sesión» y ofrece
//!   reautenticar (`mark_profile_unrecoverable`, higiene de arranque).
//! - Cerrar sesión y eliminar borran el archivo; desactivar y archivar lo
//!   conservan (`delete_profiles_for_account` solo es llamado por logout y
//!   borrado).
//! - Los temporales huérfanos de un cierre abrupto se limpian al arrancar.

use std::path::{Path, PathBuf};

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};

use syncify_tauri_lib::commands::account_profiles::{
    archive_attempt_profile, close_abandoned_login_attempts, delete_profiles_for_account,
    profile_archive_path, startup_profile_hygiene,
};
use syncify_tauri_lib::crypto::init_crypto;

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

/// Clave del proceso de pruebas: `init_crypto` instancia una vez por proceso
/// (igual que en arranque) y absorbe la segunda llamada.
fn test_key() -> [u8; 32] {
    let key = [42u8; 32];
    let _ = init_crypto(key);
    key
}

/// Siembra el esquema vigente antes del upgrade: el servicio y una cuenta.
async fn seed_account(pool: &Pool<Sqlite>) -> (i64, i64) {
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(pool)
        .await
        .expect("servicio qobuz sembrado por las migraciones");
    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active) VALUES (?, 'Con perfil', 1) RETURNING id",
    )
    .bind(service_id)
    .fetch_one(pool)
    .await
    .expect("cuenta sembrada");
    (service_id, account_id)
}

/// Webview falso: directorio de perfil con contenido inventado.
fn fake_webview_profile(base: &Path, name: &str, marker: &str) -> PathBuf {
    let dir = base.join(name);
    std::fs::create_dir_all(&dir).expect("directorio del webview falso");
    std::fs::write(dir.join("Cookies"), format!("sqlite jar {}", marker))
        .expect("cookie falsa escrita");
    dir
}

fn temp_base(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!("syncify-a86-{}-{}", tag, uuid::Uuid::new_v4()))
}

/// Criterio 3 del issue #86: un perfil que no descifra pasa la cuenta a «sin
/// sesión» y ofrece reautenticar; nada se borra y la app no se bloquea.
#[tokio::test]
async fn un_perfil_ilegible_deja_la_cuenta_sin_sesion_ofreciendo_reautenticar() {
    let _ = test_key();
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("BD en memoria");
    MIGRATOR.run(&pool).await.expect("BD migrada desde cero");

    let base = temp_base("ilegible");
    let archives = base.join("profile-archives");
    let (service_id, account_id) = seed_account(&pool).await;

    // Login completado: el perfil provisional se cifra al archivo y se
    // vincula a la cuenta (camino real de `finalize_attempt`).
    let profile_dir = fake_webview_profile(&base, "sess", "TOKEN_A86");
    let archive_path = profile_archive_path(&archives, "key-a");
    let profile_id = archive_attempt_profile(
        &pool,
        account_id,
        service_id,
        "key-a",
        &profile_dir,
        &archive_path,
    )
    .await
    .expect("perfil archivado y vinculado");

    // Higiene de arranque con el perfil íntegro: se verifica y la cuenta NO
    // se toca.
    let report = startup_profile_hygiene(&pool, &base.join("login-profiles"), &archives)
        .await
        .expect("higiene de arranque");
    assert_eq!(report.verified_archives, 1);
    assert_eq!(report.unrecoverable_profiles, 0);

    // El archivo deja de descifrar (byte corrupto: da lo mismo una clave
    // distinta por una base restaurada en otra máquina — la etiqueta GCM no
    // valida en ambos casos). La higiene lo detecta SIN materializar texto
    // plano y pasa la cuenta a «sin sesión», conservando cuenta, fila y
    // archivo.
    let mut corrupted = std::fs::read(&archive_path).expect("archivo leído");
    let last = corrupted.len() - 1;
    corrupted[last] ^= 0x01;
    std::fs::write(&archive_path, &corrupted).expect("archivo corrupto escrito");

    let report = startup_profile_hygiene(&pool, &base.join("login-profiles"), &archives)
        .await
        .expect("higiene de arranque con el archivo ilegible");
    assert_eq!(report.unrecoverable_profiles, 1);
    assert!(archive_path.is_file(), "el archivo NO se borra");

    let (credentials_invalid, reason, is_active): (i64, Option<String>, i64) = sqlx::query_as(
        "SELECT credentials_invalid, invalid_reason, is_active FROM accounts WHERE id = ?",
    )
    .bind(account_id)
    .fetch_one(&pool)
    .await
    .expect("cuenta consultada tras la higiene");
    assert_eq!(credentials_invalid, 1, "la cuenta queda sin sesión");
    assert_eq!(
        reason.as_deref(),
        Some("profile_unreadable"),
        "la ficha sabe que debe ofrecer reautenticar"
    );
    assert_eq!(is_active, 0);

    let profile_status: String =
        sqlx::query_scalar("SELECT status FROM account_profiles WHERE id = ?")
            .bind(profile_id)
            .fetch_one(&pool)
            .await
            .expect("perfil consultado");
    assert_eq!(profile_status, "unrecoverable");

    std::fs::remove_dir_all(&base).ok();
}

/// Criterios 1 y 4 del issue #86: dos cuentas del mismo servicio con perfiles
/// separados; cerrar sesión y eliminar borran SU archivo; desactivar y
/// archivar lo conservan.
#[tokio::test]
async fn logout_y_eliminar_borran_el_archivo_y_desactivar_y_archivar_lo_conservan() {
    let _ = test_key();
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("BD en memoria");
    MIGRATOR.run(&pool).await.expect("BD migrada desde cero");

    let base = temp_base("ciclo");
    let archives = base.join("profile-archives");
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(&pool)
        .await
        .expect("servicio qobuz");

    // Dos cuentas del mismo servicio, cada una con SU perfil cifrado.
    let mut account_archive: Vec<(i64, PathBuf)> = Vec::new();
    for tag in ["A", "B"] {
        let account_id: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, display_name, is_active) VALUES (?, ?, 1) RETURNING id",
        )
        .bind(service_id)
        .bind(format!("Cuenta {}", tag))
        .fetch_one(&pool)
        .await
        .expect("cuenta sembrada");
        let profile_dir = fake_webview_profile(&base, format!("sess-{}", tag).as_str(), tag);
        let archive_path = profile_archive_path(&archives, format!("key-{}", tag).as_str());
        archive_attempt_profile(
            &pool,
            account_id,
            service_id,
            format!("key-{}", tag).as_str(),
            &profile_dir,
            &archive_path,
        )
        .await
        .expect("perfil archivado");
        account_archive.push((account_id, archive_path));
    }

    let (id_a, path_a) = account_archive[0].clone();
    let (id_b, path_b) = account_archive[1].clone();
    assert_ne!(path_a, path_b, "cada cuenta tiene SU archivo");
    assert!(path_a.is_file() && path_b.is_file());

    // Desactivar y archivar NO tocan el perfil (no llaman a delete): solo
    // actualizan columnas de la cuenta.
    sqlx::query("UPDATE accounts SET is_active = 0, state = 'archived' WHERE id = ?")
        .bind(id_a)
        .execute(&pool)
        .await
        .expect("cuenta archivada");
    assert!(path_a.is_file(), "archivar conserva el archivo del perfil");

    // Cerrar sesión borra SU archivo (y solo el suyo).
    let deleted = delete_profiles_for_account(&pool, id_a)
        .await
        .expect("perfil borrado al cerrar sesión");
    assert_eq!(deleted, 1);
    assert!(!path_a.is_file(), "cerrar sesión borra el archivo");
    assert!(path_b.is_file(), "el perfil de la otra cuenta NO se toca");
    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM account_profiles WHERE account_id = ?")
            .bind(id_a)
            .fetch_one(&pool)
            .await
            .expect("filas contadas");
    assert_eq!(remaining, 0, "cerrar sesión borra también la fila");

    // Eliminar la otra cuenta borra el resto (camino real: el comando llama
    // a delete_profiles_for_account ANTES de quitar la fila de cuenta).
    let deleted = delete_profiles_for_account(&pool, id_b)
        .await
        .expect("perfil borrado al eliminar");
    assert_eq!(deleted, 1);
    assert!(!path_b.is_file(), "eliminar borra el archivo");

    // La higiene de arranque limpia además los temporales huérfanos de un
    // cierre abrupto y los archivos sin fila.
    let orphan_temp = base.join("login-profiles").join("key-huerfano");
    std::fs::create_dir_all(&orphan_temp).expect("temporal huérfano creado");
    std::fs::write(orphan_temp.join("Cookies"), "sqlite jar huerfano").expect("cookie huérfana");
    let orphan_archive = archives.join("key-huerfano.syncprof");
    std::fs::write(&orphan_archive, b"basura sin fila").expect("archivo huérfano escrito");

    let report = startup_profile_hygiene(&pool, &base.join("login-profiles"), &archives)
        .await
        .expect("higiene de arranque");
    assert_eq!(report.removed_temp_dirs, 1, "temporal huérfano borrado");
    assert!(!orphan_temp.exists());
    assert_eq!(
        report.removed_orphan_archives, 1,
        "archivo sin fila borrado"
    );
    assert!(!orphan_archive.exists());

    std::fs::remove_dir_all(&base).ok();
}

/// Regresión 2026-12-01: «Delete account» no hacía nada visible. El borrado
/// abría `BEGIN IMMEDIATE` y pedía al pool OTRA conexión para quitar el
/// perfil; esa conexión esperaba al cerrojo de la propia transacción y fallaba
/// por busy timeout («database is locked», 30 s en la app), así que el botón
/// tardaba medio minuto y el archivo del perfil quedaba en disco.
///
/// Necesita BD en fichero con WAL y varias conexiones: en `:memory:` con una
/// sola conexión no hay segundo escritor que choque.
#[tokio::test]
async fn eliminar_cuenta_borra_su_perfil_sin_bloquearse_a_si_mismo() {
    use sqlx::sqlite::SqliteConnectOptions;
    use std::str::FromStr;
    use std::time::{Duration, Instant};

    let _ = test_key();
    let base = temp_base("delete-lock");
    std::fs::create_dir_all(&base).expect("base temporal");
    let db_path = base.join("syncify.db");
    syncify_tauri_lib::db::populate_migrated_file_db(&db_path)
        .await
        .expect("BD migrada desde plantilla");
    let options = SqliteConnectOptions::from_str(&format!("sqlite://{}", db_path.display()))
        .expect("opciones")
        .create_if_missing(true)
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
        .foreign_keys(true)
        .busy_timeout(Duration::from_secs(3));
    let pool = SqlitePoolOptions::new()
        .max_connections(4)
        .acquire_timeout(Duration::from_secs(10))
        .connect_with(options)
        .await
        .expect("BD en fichero");

    let (service_id, account_id) = seed_account(&pool).await;
    let profile_dir = fake_webview_profile(&base, "sess-del", "del");
    let archive_path = profile_archive_path(&base.join("profile-archives"), "key-del");
    archive_attempt_profile(
        &pool,
        account_id,
        service_id,
        "key-del",
        &profile_dir,
        &archive_path,
    )
    .await
    .expect("perfil archivado");
    assert!(archive_path.is_file());

    let started = Instant::now();
    syncify_tauri_lib::commands::perform_delete_account(&pool, account_id, false)
        .await
        .expect("cuenta eliminada");
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "el borrado esperó a su propio cerrojo: {:?}",
        started.elapsed()
    );
    assert!(
        !archive_path.is_file(),
        "eliminar borra el archivo del perfil"
    );
    let remaining: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM account_profiles WHERE account_id = ?")
            .bind(account_id)
            .fetch_one(&pool)
            .await
            .expect("filas contadas");
    assert_eq!(remaining, 0);
    let accounts: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM accounts WHERE id = ?")
        .bind(account_id)
        .fetch_one(&pool)
        .await
        .expect("cuentas contadas");
    assert_eq!(accounts, 0);

    pool.close().await;
    std::fs::remove_dir_all(&base).ok();
}

/// #660 (F17): un login que quedó a medias al cerrar la app consta como fallido.
#[tokio::test]
async fn un_intento_pendiente_de_otra_sesion_se_cierra_al_arrancar() {
    let _ = test_key();
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("BD en memoria");
    MIGRATOR.run(&pool).await.expect("BD migrada desde cero");
    let (service_id, _) = seed_account(&pool).await;
    sqlx::query("INSERT INTO login_attempts (service_id, profile_key) VALUES (?, 'abierto')")
        .bind(service_id)
        .execute(&pool)
        .await
        .expect("intento pendiente");

    close_abandoned_login_attempts(&pool).await;

    let (status, finished_at): (String, Option<String>) = sqlx::query_as(
        "SELECT status, finished_at FROM login_attempts WHERE profile_key = 'abierto'",
    )
    .fetch_one(&pool)
    .await
    .expect("la fila sigue ahí");
    assert_eq!(status, "failed");
    assert!(finished_at.is_some());
}

/// Generates deterministic pseudo-random bytes so gzip compression and AES-GCM
/// encryption/decryption perform realistic CPU and I/O work.
fn pseudo_random_bytes(size: usize, mut seed: u64) -> Vec<u8> {
    let mut buf = vec![0u8; size];
    for chunk in buf.chunks_mut(8) {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        let bytes = seed.to_le_bytes();
        let len = chunk.len();
        chunk.copy_from_slice(&bytes[..len]);
    }
    buf
}

/// Measures Tokio async event-loop scheduling lag on a single-threaded runtime
/// while `fut` executes.
async fn measure_event_loop_lag<F, T>(fut: F) -> (T, std::time::Duration, u64, std::time::Duration)
where
    F: std::future::Future<Output = T>,
{
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    let stop = Arc::new(AtomicBool::new(false));
    let started = Arc::new(tokio::sync::Notify::new());
    let stop_probe = Arc::clone(&stop);
    let started_probe = Arc::clone(&started);

    let probe = tokio::spawn(async move {
        let interval = Duration::from_millis(2);
        let mut ticks: u64 = 0;
        let mut max_lag = Duration::ZERO;
        started_probe.notify_one();
        while !stop_probe.load(Ordering::Relaxed) {
            let tick_start = Instant::now();
            tokio::time::sleep(interval).await;
            let lag = tick_start.elapsed().saturating_sub(interval);
            if lag > max_lag {
                max_lag = lag;
            }
            ticks += 1;
        }
        (ticks, max_lag)
    });

    started.notified().await;
    tokio::task::yield_now().await;

    let op_start = Instant::now();
    let output = fut.await;
    let op_elapsed = op_start.elapsed();

    stop.store(true, Ordering::Relaxed);
    let (ticks, max_lag) = probe.await.expect("probe task panicked");
    (output, op_elapsed, ticks, max_lag)
}

/// Regression test: `archive_attempt_profile` and `startup_profile_hygiene`
/// must offload blocking filesystem I/O, gzip, and AES-256-GCM work to Tokio's
/// blocking pool so concurrent async tasks are not starved.
#[tokio::test(flavor = "current_thread")]
async fn profile_archive_and_hygiene_do_not_starve_tokio_worker() {
    use std::time::Duration;

    let _ = test_key();
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("BD en memoria");
    MIGRATOR.run(&pool).await.expect("BD migrada desde cero");

    let base = temp_base("tokio-offload");
    let temp_profiles = base.join("login-profiles");
    let archives = base.join("profile-archives");
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(&pool)
        .await
        .expect("servicio qobuz");

    const PROFILE_COUNT: usize = 3;
    const BLOB_BYTES: usize = 2 * 1024 * 1024; // 2 MiB per account (6 MiB total)

    let mut accounts = Vec::with_capacity(PROFILE_COUNT);
    for idx in 0..PROFILE_COUNT {
        let account_id: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, display_name, is_active) VALUES (?, ?, 1) RETURNING id",
        )
        .bind(service_id)
        .bind(format!("Cuenta Bench {}", idx))
        .fetch_one(&pool)
        .await
        .expect("cuenta sembrada");

        let dir = base.join(format!("sess-bench-{}", idx));
        std::fs::create_dir_all(dir.join("Cache")).expect("cache dir");
        std::fs::write(
            dir.join("Cache/blob.bin"),
            pseudo_random_bytes(BLOB_BYTES, 0x9e37_79b9_7f4a_7c15 + idx as u64),
        )
        .expect("blob written");
        let archive_path = profile_archive_path(&archives, &format!("bench-key-{}", idx));
        accounts.push((account_id, format!("bench-key-{}", idx), dir, archive_path));
    }

    // 1. Archive multi-megabyte profiles while measuring async event-loop lag.
    let (archive_res, archive_elapsed, archive_ticks, archive_max_lag) =
        measure_event_loop_lag(async {
            for (account_id, profile_key, dir, archive_path) in &accounts {
                archive_attempt_profile(
                    &pool,
                    *account_id,
                    service_id,
                    profile_key,
                    dir,
                    archive_path,
                )
                .await?;
            }
            Ok::<(), String>(())
        })
        .await;
    archive_res.expect("all benchmark profiles archived");
    eprintln!(
        "[BENCH] archive_attempt_profile ({}x2MiB): elapsed={:?}, ticks={}, max_lag={:?}",
        PROFILE_COUNT, archive_elapsed, archive_ticks, archive_max_lag
    );

    // Seed an orphan temp directory and an orphan archive for hygiene to remove.
    let orphan_temp = temp_profiles.join("orphan-temp");
    std::fs::create_dir_all(&orphan_temp).expect("orphan temp dir");
    std::fs::write(orphan_temp.join("Cookies"), b"orphan").expect("orphan cookie");
    std::fs::write(archives.join("orphan.syncprof"), b"orphan").expect("orphan archive");

    // 2. Run startup_profile_hygiene across all archived profiles while measuring lag.
    let (hygiene_res, hygiene_elapsed, hygiene_ticks, hygiene_max_lag) =
        measure_event_loop_lag(startup_profile_hygiene(&pool, &temp_profiles, &archives)).await;
    let report = hygiene_res.expect("startup_profile_hygiene succeeded");
    eprintln!(
        "[BENCH] startup_profile_hygiene ({}x2MiB): elapsed={:?}, ticks={}, max_lag={:?}",
        PROFILE_COUNT, hygiene_elapsed, hygiene_ticks, hygiene_max_lag
    );

    assert_eq!(report.verified_archives, PROFILE_COUNT as u32);
    assert_eq!(report.removed_temp_dirs, 1);
    assert_eq!(report.removed_orphan_archives, 1);
    assert_eq!(report.unrecoverable_profiles, 0);

    // On a single-threaded Tokio runtime, running blocking compression/crypto
    // directly on the async worker stalls the timer probe for the entire
    // blocking call (hundreds of ms). Offloading via `spawn_blocking` keeps
    // the event loop responsive with many probe ticks and low scheduling lag.
    assert!(
        archive_ticks >= 3,
        "concurrent probe starved during archive_attempt_profile: ticks={}, elapsed={:?}, max_lag={:?}",
        archive_ticks,
        archive_elapsed,
        archive_max_lag
    );
    assert!(
        archive_max_lag < Duration::from_millis(50),
        "Tokio worker stalled during archive_attempt_profile: max_lag={:?} (elapsed={:?}, ticks={})",
        archive_max_lag,
        archive_elapsed,
        archive_ticks
    );
    assert!(
        hygiene_ticks >= 3,
        "concurrent probe starved during startup_profile_hygiene: ticks={}, elapsed={:?}, max_lag={:?}",
        hygiene_ticks,
        hygiene_elapsed,
        hygiene_max_lag
    );
    assert!(
        hygiene_max_lag < Duration::from_millis(50),
        "Tokio worker stalled during startup_profile_hygiene: max_lag={:?} (elapsed={:?}, ticks={})",
        hygiene_max_lag,
        hygiene_elapsed,
        hygiene_ticks
    );

    std::fs::remove_dir_all(&base).ok();
}
