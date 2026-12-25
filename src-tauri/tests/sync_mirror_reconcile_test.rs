//! Issue #413 (72b) — conciliación y restauración del modo espejo en el sync.
//!
//! El job corre contra el proveedor falso en proceso y el esquema real
//! (`:memory:` + migraciones): el barrido importa como siempre y, al final,
//! solo `mirror_quarantine` compara el conjunto de ids del proveedor con la
//! pertenencia local. Lo ausente recibe la marca de `sync_quarantine` sin
//! borrar pista ni fuente; si reaparece en la siguiente conciliación, la marca
//! se retira. `import_only` no concilia (criterios del issue #413).

use std::collections::BTreeSet;

use sqlx::SqlitePool;
use syncify_tauri_lib::commands::ImportPreferences;
use syncify_tauri_lib::crypto;
use syncify_tauri_lib::services::library_membership::{
    record_membership, MembershipCollection, MembershipWrite,
};
use syncify_tauri_lib::services::sync_quarantine::{self, QuarantineFilter};
use syncify_tauri_lib::sync::fake::FakeLibrarySource;
use syncify_tauri_lib::sync::job::{self, RunMeta};
use syncify_tauri_lib::sync::profile::{self, SyncProfileUpdate};
use syncify_tauri_lib::sync::runs;
use syncify_tauri_lib::sync::source::{FavoritesPage, LibrarySource, SourceError, SyncScope};

async fn setup_test_db() -> SqlitePool {
    let _ = crypto::init_crypto([43u8; 32]);

    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;

    pool
}

/// Adaptador que declara páginas de tamaño 1 para forzar más de una petición
/// (el fake pagina por índice servido, no por offset). Delega la identidad del
/// ítem para no ocultar la conciliación si el barrido fuera completo.
struct WithPageSize<'a> {
    inner: &'a FakeLibrarySource,
    page_size: i64,
}

impl LibrarySource for WithPageSize<'_> {
    fn service_name(&self) -> &str {
        self.inner.service_name()
    }

    fn favorites_page_size(&self) -> i64 {
        self.page_size
    }

    async fn fetch_favorites_page(&self, offset: i64) -> Result<FavoritesPage, SourceError> {
        self.inner.fetch_favorites_page(offset).await
    }

    fn favorite_provider_track_id(&self, item: &serde_json::Value) -> Option<String> {
        self.inner.favorite_provider_track_id(item)
    }
}

async fn seed_qobuz_account(pool: &SqlitePool) -> (i64, i64) {
    let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
        .fetch_one(pool)
        .await
        .expect("servicio sembrado");

    let account_id: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, is_active)
         VALUES (?, 'Mirror Qobuz', 1) RETURNING id",
    )
    .bind(service_id)
    .fetch_one(pool)
    .await
    .expect("cuenta sembrada");

    (account_id, service_id)
}

fn prefs_solo_favoritos() -> ImportPreferences {
    ImportPreferences {
        service_name: "qobuz".to_string(),
        favorite_tracks: true,
        favorite_albums: false,
        favorite_artists: false,
        playlists: false,
        purchases: false,
        library_history: false,
        include_appearances: false,
        force_retry_unavailable: false,
        only_playlist_ids: None,
        reopen_deleted_mixes: false,
    }
}

/// Ítem con la forma de track de Qobuz que el importador decodifica. El id es
/// el id del proveedor: es lo que el barrido acumula y lo que el importador
/// guarda en `track_sources.service_track_id`.
fn favorite_track(id: i64, title: &str, isrc: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "title": title,
        "duration": 200,
        "isrc": isrc,
        "track_number": 1,
        "media_number": 1,
        "maximum_bit_depth": 24,
        "maximum_sampling_rate": 96.0,
        "performer": {"id": 501, "name": "Mirror Artist"},
        "composer": {"id": 502, "name": "Mirror Composer"},
        "performers": "Mirror Artist (Main), Mirror Composer (Composer)",
        "album": {
            "id": 9001,
            "title": "Mirror Sessions",
            "released_at": 1_600_000_000i64,
            "image": {
                "small": "https://example.invalid/small.jpg",
                "large": "https://example.invalid/large.jpg"
            },
            "artist": {"id": 501, "name": "Mirror Artist"},
            "tracks": {"total": 2}
        }
    })
}

/// Favorito local ya presente en la biblioteca, con su fuente y su pertenencia:
/// lo que una corrida anterior dejó y esta conciliación debe marcar sin borrar.
async fn seed_local_favorite(
    pool: &SqlitePool,
    account_id: i64,
    service_id: i64,
    provider_id: i64,
    title: &str,
    isrc: &str,
) -> i64 {
    let track_id: i64 =
        sqlx::query_scalar("INSERT INTO tracks (title, isrc) VALUES (?, ?) RETURNING id")
            .bind(title)
            .bind(isrc)
            .fetch_one(pool)
            .await
            .expect("pista local");

    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (?, ?, ?)",
    )
    .bind(track_id)
    .bind(service_id)
    .bind(provider_id.to_string())
    .execute(pool)
    .await
    .expect("fuente local");

    sqlx::query(
        "INSERT INTO library_entries (account_id, track_id, is_liked, added_at)
         VALUES (?, ?, 1, '2026-01-01')",
    )
    .bind(account_id)
    .bind(track_id)
    .execute(pool)
    .await
    .expect("entrada favorita");

    record_membership(
        pool,
        &MembershipWrite {
            account_id,
            track_id,
            collection: MembershipCollection::Favorite,
            collection_id: None,
            provider_item: Some(provider_id.to_string()),
            added_at: Some("2026-01-01".into()),
        },
    )
    .await
    .expect("pertenencia favorita");

    track_id
}

/// Ejecuta un barrido completo de favoritos con el proveedor falso y cierra la
/// corrida; devuelve el resultado del job.
async fn run_sweep(
    pool: &SqlitePool,
    account_id: i64,
    service_id: i64,
    mode: &str,
    pages: Vec<Vec<serde_json::Value>>,
) -> job::SyncRunResult {
    let run_id = runs::insert_running_run(pool, account_id, service_id, SyncScope::Favorites, mode)
        .await
        .expect("corrida creada");

    let source = FakeLibrarySource::with_pages(pages).with_service_name("qobuz");
    let meta = RunMeta {
        run_id,
        account_id,
        service: "qobuz".to_string(),
        scope: "favorites".to_string(),
    };
    let cancel = job::register_live_run(run_id);

    job::run_favorites_job(
        pool,
        &meta,
        service_id,
        &source,
        &prefs_solo_favoritos(),
        Some(&()),
        &(),
        cancel,
    )
    .await
    .expect("barrido")
}

async fn set_mirror_profile(pool: &SqlitePool, account_id: i64) {
    profile::save_account_profile(
        pool,
        account_id,
        &SyncProfileUpdate {
            enabled: true,
            mode: Some("mirror_quarantine".to_string()),
            interval_hours: None,
            collections: None,
        },
    )
    .await
    .expect("el espejo con cuarentena ya es seleccionable");
}

async fn quarantine_rows(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM sync_quarantine")
        .fetch_one(pool)
        .await
        .expect("cuarentena leída")
}

/// El modo espejo marca al favorito ausente sin borrar su pista ni su fuente,
/// y la siguiente conciliación retira la marca cuando reaparece.
#[tokio::test]
async fn mirror_sweep_quarantines_missing_favorite_and_restores_it_when_it_returns() {
    let pool = setup_test_db().await;
    let (account_id, service_id) = seed_qobuz_account(&pool).await;
    set_mirror_profile(&pool, account_id).await;

    let absent_track = seed_local_favorite(
        &pool,
        account_id,
        service_id,
        42_002,
        "Mirror Absent",
        "QZMIRROR00002",
    )
    .await;

    // Primera conciliación: el proveedor solo devuelve la pista 42001.
    let result = run_sweep(
        &pool,
        account_id,
        service_id,
        "mirror_quarantine",
        vec![vec![favorite_track(
            42_001,
            "Mirror Present",
            "QZMIRROR00001",
        )]],
    )
    .await;
    assert_eq!(result.status, "completed");

    assert_eq!(quarantine_rows(&pool).await, 1, "una baja marcada");
    let live = sync_quarantine::count_favorites(&pool, account_id, QuarantineFilter::Live)
        .await
        .expect("favoritos vivos");
    let gone = sync_quarantine::count_favorites(&pool, account_id, QuarantineFilter::Gone)
        .await
        .expect("favoritos ausentes");
    assert_eq!(live, 1, "el favorito que el proveedor devuelve sigue vivo");
    assert_eq!(gone, 1, "el favorito ausente queda en cuarentena");

    // Nada se borra: la pista y su fuente siguen ahí.
    let surviving_track: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks WHERE id = ?")
        .bind(absent_track)
        .fetch_one(&pool)
        .await
        .expect("pista superviviente");
    let surviving_source: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM track_sources WHERE track_id = ? AND service_id = ?",
    )
    .bind(absent_track)
    .bind(service_id)
    .fetch_one(&pool)
    .await
    .expect("fuente superviviente");
    assert_eq!(surviving_track, 1);
    assert_eq!(surviving_source, 1);

    // Segunda conciliación: ambas pistas reaparecen en el proveedor.
    let result = run_sweep(
        &pool,
        account_id,
        service_id,
        "mirror_quarantine",
        vec![vec![
            favorite_track(42_001, "Mirror Present", "QZMIRROR00001"),
            favorite_track(42_002, "Mirror Absent", "QZMIRROR00002"),
        ]],
    )
    .await;
    assert_eq!(result.status, "completed");

    assert_eq!(quarantine_rows(&pool).await, 0, "la marca se retiró");
    let live = sync_quarantine::count_favorites(&pool, account_id, QuarantineFilter::Live)
        .await
        .expect("favoritos vivos");
    assert_eq!(live, 2, "la entidad restaurada vuelve a contar");
}

/// `import_only` no ejecuta conciliación: un favorito local que el proveedor
/// no devuelve en este barrido no se marca.
#[tokio::test]
async fn import_only_sweep_does_not_quarantine_anything() {
    let pool = setup_test_db().await;
    let (account_id, service_id) = seed_qobuz_account(&pool).await;

    seed_local_favorite(
        &pool,
        account_id,
        service_id,
        42_002,
        "Mirror Absent",
        "QZIMPORT00002",
    )
    .await;

    let result = run_sweep(
        &pool,
        account_id,
        service_id,
        "import_only",
        vec![vec![favorite_track(
            42_001,
            "Import Present",
            "QZIMPORT00001",
        )]],
    )
    .await;
    assert_eq!(result.status, "completed");

    assert_eq!(quarantine_rows(&pool).await, 0);
    let live = sync_quarantine::count_favorites(&pool, account_id, QuarantineFilter::Live)
        .await
        .expect("favoritos vivos");
    // El favorito previo y el importado siguen vivos: importar nunca detecta bajas.
    assert_eq!(live, 2);
}

/// Un barrido con huecos no demuestra bajas: el modo espejo no concilia una
/// corrida parcial (el almacén marcaría todo lo que no llegó a verse).
#[tokio::test]
async fn partial_mirror_sweep_skips_reconciliation() {
    let pool = setup_test_db().await;
    let (account_id, service_id) = seed_qobuz_account(&pool).await;
    set_mirror_profile(&pool, account_id).await;

    seed_local_favorite(
        &pool,
        account_id,
        service_id,
        42_002,
        "Mirror Absent",
        "QZPARTIAL00002",
    )
    .await;

    let run_id = runs::insert_running_run(
        &pool,
        account_id,
        service_id,
        SyncScope::Favorites,
        "mirror_quarantine",
    )
    .await
    .expect("corrida creada");
    let source = FakeLibrarySource::with_pages(vec![vec![favorite_track(
        42_001,
        "Mirror Present",
        "QZPARTIAL00001",
    )]])
    .with_service_name("qobuz")
    // La segunda página falla de forma permanente: el barrido queda parcial.
    .with_failure_at(1, SourceError::permanent("simulated permanent gap"));
    let wrapped = WithPageSize {
        inner: &source,
        page_size: 1,
    };
    let meta = RunMeta {
        run_id,
        account_id,
        service: "qobuz".to_string(),
        scope: "favorites".to_string(),
    };
    let cancel = job::register_live_run(run_id);

    let result = job::run_favorites_job(
        &pool,
        &meta,
        service_id,
        &wrapped,
        &prefs_solo_favoritos(),
        Some(&()),
        &(),
        cancel,
    )
    .await
    .expect("la corrida termina, con huecos");
    assert_eq!(result.status, "partial");
    assert_eq!(
        quarantine_rows(&pool).await,
        0,
        "un barrido parcial no marca"
    );

    // Control: el conjunto vacío no se usó para marcar nada.
    let tracked: BTreeSet<i64> =
        sync_quarantine::list_favorite_track_ids(&pool, account_id, QuarantineFilter::All)
            .await
            .expect("favoritos")
            .into_iter()
            .collect();
    assert_eq!(tracked.len(), 2);
}

/// #688: el proveedor reporta más favoritos de los que entrega (la lista acaba
/// en página vacía antes del total). Ese barrido no demuestra bajas: el modo
/// espejo no concilia y el snapshot queda `partial`, no `complete`.
#[tokio::test]
async fn short_mirror_sweep_below_reported_total_skips_reconciliation() {
    let pool = setup_test_db().await;
    let (account_id, service_id) = seed_qobuz_account(&pool).await;
    set_mirror_profile(&pool, account_id).await;

    seed_local_favorite(
        &pool,
        account_id,
        service_id,
        42_002,
        "Mirror Absent",
        "QZSHORT000002",
    )
    .await;

    let run_id = runs::insert_running_run(
        &pool,
        account_id,
        service_id,
        SyncScope::Favorites,
        "mirror_quarantine",
    )
    .await
    .expect("corrida creada");
    let source = FakeLibrarySource::with_pages(vec![vec![favorite_track(
        42_001,
        "Mirror Present",
        "QZSHORT000001",
    )]])
    .with_service_name("qobuz")
    .with_reported_total(Some(5));
    let meta = RunMeta {
        run_id,
        account_id,
        service: "qobuz".to_string(),
        scope: "favorites".to_string(),
    };
    let cancel = job::register_live_run(run_id);

    job::run_favorites_job(
        &pool,
        &meta,
        service_id,
        &source,
        &prefs_solo_favoritos(),
        Some(&()),
        &(),
        cancel,
    )
    .await
    .expect("barrido");

    assert_eq!(
        quarantine_rows(&pool).await,
        0,
        "un barrido por debajo del total reportado no marca"
    );
    let completeness: String = sqlx::query_scalar(
        "SELECT completeness FROM account_import_counts WHERE account_id = ? AND collection = 'favorites'",
    )
    .bind(account_id)
    .fetch_one(&pool)
    .await
    .expect("snapshot");
    assert_eq!(completeness, "partial");
}
