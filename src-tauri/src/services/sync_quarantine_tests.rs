//! Cuarentena por conjuntos (72a, #406) contra el esquema real: todas las
//! migraciones sobre `:memory:` y, para el upgrade, el migrador truncado en
//! 0121 con datos ya escritos antes de aplicar 0122.

use std::borrow::Cow;
use std::collections::BTreeSet;

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};

use super::*;
use crate::services::library_membership::{record_membership, MembershipWrite};

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn pool_through(max_version: Option<i64>) -> Pool<Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool :memory:");
    let migrator = Migrator {
        migrations: Cow::Owned(
            MIGRATOR
                .iter()
                .filter(|m| max_version.is_none_or(|max| m.version <= max))
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    };
    migrator.run(&pool).await.expect("migraciones reales");
    pool
}

async fn migrated_pool() -> Pool<Sqlite> {
    pool_through(None).await
}

async fn seed_account(pool: &Pool<Sqlite>, label: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email)
         SELECT id, ?, ? FROM services WHERE name = 'deezer' RETURNING id",
    )
    .bind(label)
    .bind(format!("{label}@example.test"))
    .fetch_one(pool)
    .await
    .expect("cuenta")
}

/// Pista con fuente y descarga: lo que la cuarentena nunca debe tocar.
async fn seed_track(pool: &Pool<Sqlite>, label: &str) -> i64 {
    let track_id: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
        .bind(label)
        .fetch_one(pool)
        .await
        .expect("track");
    sqlx::query(
        "INSERT INTO track_sources (track_id, service_id, service_track_id)
         SELECT ?, id, ? FROM services WHERE name = 'deezer'",
    )
    .bind(track_id)
    .bind(format!("dz-{label}"))
    .execute(pool)
    .await
    .expect("fuente");
    sqlx::query("INSERT INTO downloads (track_id, file_path, file_format) VALUES (?, ?, 'FLAC')")
        .bind(track_id)
        .bind(format!("/fixtures/{label}.flac"))
        .execute(pool)
        .await
        .expect("descarga");
    track_id
}

async fn seed_favorite(pool: &Pool<Sqlite>, account_id: i64, track_id: i64) {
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
            provider_item: None,
            added_at: Some("2026-01-01".into()),
        },
    )
    .await
    .expect("pertenencia de favorito");
}

async fn seed_remote_playlist(
    pool: &Pool<Sqlite>,
    account_id: i64,
    remote_id: &str,
    track_ids: &[i64],
) -> i64 {
    let playlist_id: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, service_playlist_id, name) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(account_id)
    .bind(remote_id)
    .bind(format!("Playlist {remote_id}"))
    .fetch_one(pool)
    .await
    .expect("playlist");
    add_source(pool, playlist_id, account_id, remote_id).await;
    for (position, track_id) in track_ids.iter().enumerate() {
        sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
        )
        .bind(playlist_id)
        .bind(track_id)
        .bind(position as i64)
        .execute(pool)
        .await
        .expect("fila de playlist");
        add_playlist_membership(pool, account_id, playlist_id, *track_id).await;
    }
    playlist_id
}

async fn add_source(pool: &Pool<Sqlite>, playlist_id: i64, account_id: i64, remote_id: &str) {
    sqlx::query(
        "INSERT INTO playlist_sources (playlist_id, account_id, service_id, service_playlist_id)
         SELECT ?, ?, service_id, ? FROM accounts WHERE id = ?",
    )
    .bind(playlist_id)
    .bind(account_id)
    .bind(remote_id)
    .bind(account_id)
    .execute(pool)
    .await
    .expect("fuente de playlist");
}

async fn add_playlist_membership(
    pool: &Pool<Sqlite>,
    account_id: i64,
    playlist_id: i64,
    track_id: i64,
) {
    record_membership(
        pool,
        &MembershipWrite {
            account_id,
            track_id,
            collection: MembershipCollection::Playlist,
            collection_id: Some(playlist_id),
            provider_item: None,
            added_at: None,
        },
    )
    .await
    .expect("pertenencia de playlist");
}

fn ids(values: &[i64]) -> BTreeSet<i64> {
    values.iter().copied().collect()
}

fn remote_ids(values: &[&str]) -> BTreeSet<String> {
    values.iter().map(|v| v.to_string()).collect()
}

async fn reconcile(
    pool: &Pool<Sqlite>,
    account_id: i64,
    scope: CollectionScope,
    present: &[i64],
) -> ReconcileOutcome {
    let mut conn = pool.acquire().await.expect("conexión");
    reconcile_collection(&mut conn, account_id, scope, &ids(present))
        .await
        .expect("conciliación")
}

async fn reconcile_pl(pool: &Pool<Sqlite>, account_id: i64, present: &[&str]) -> ReconcileOutcome {
    let mut conn = pool.acquire().await.expect("conexión");
    reconcile_playlists(&mut conn, account_id, &remote_ids(present))
        .await
        .expect("conciliación de playlists")
}

/// Filas de cada tabla que la cuarentena promete no borrar ni reescribir.
async fn catalog_snapshot(pool: &Pool<Sqlite>) -> Vec<(String, i64)> {
    let mut out = Vec::new();
    for table in [
        "tracks",
        "track_sources",
        "downloads",
        "library_entries",
        "library_memberships",
        "playlists",
        "playlist_sources",
        "playlist_tracks",
    ] {
        let n: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table}"))
            .fetch_one(pool)
            .await
            .expect("conteo");
        out.push((table.to_string(), n));
    }
    let liked: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM library_entries WHERE is_liked = 1")
        .fetch_one(pool)
        .await
        .expect("favoritos crudos");
    out.push(("library_entries.is_liked".into(), liked));
    out
}

async fn marks(pool: &Pool<Sqlite>) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM sync_quarantine")
        .fetch_one(pool)
        .await
        .expect("marcas")
}

#[tokio::test]
async fn unliked_favorite_is_quarantined_and_counter_drops_without_deleting() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "a").await;
    let kept = seed_track(&pool, "kept").await;
    let unliked = seed_track(&pool, "unliked").await;
    let also_in_playlist = seed_track(&pool, "in-playlist").await;
    for track in [kept, unliked, also_in_playlist] {
        seed_favorite(&pool, account, track).await;
    }
    seed_remote_playlist(&pool, account, "pl-1", &[also_in_playlist]).await;
    let before = catalog_snapshot(&pool).await;

    let outcome = reconcile(&pool, account, CollectionScope::Favorites, &[kept]).await;

    assert_eq!(
        outcome,
        ReconcileOutcome {
            quarantined: 2,
            restored: 0
        }
    );
    assert_eq!(catalog_snapshot(&pool).await, before, "nada se borra");
    assert_eq!(
        count_favorites(&pool, account, QuarantineFilter::Live)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        list_favorite_track_ids(&pool, account, QuarantineFilter::Gone)
            .await
            .unwrap(),
        vec![unliked, also_in_playlist]
    );
    assert_eq!(
        count_favorites(&pool, account, QuarantineFilter::All)
            .await
            .unwrap(),
        3
    );
    // Decisión 24: la pista que sigue en una playlist se queda en la
    // biblioteca; la que solo era favorita pasa a «ya no está».
    assert_eq!(
        list_library_track_ids(&pool, Some(account), QuarantineFilter::Live)
            .await
            .unwrap(),
        vec![kept, also_in_playlist]
    );
    assert_eq!(
        list_library_track_ids(&pool, Some(account), QuarantineFilter::Gone)
            .await
            .unwrap(),
        vec![unliked]
    );
    assert_eq!(
        count_library_tracks(&pool, None, QuarantineFilter::Live)
            .await
            .unwrap(),
        2
    );
}

#[tokio::test]
async fn reappearing_entity_is_restored_and_repeat_is_idempotent() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "a").await;
    let one = seed_track(&pool, "one").await;
    let two = seed_track(&pool, "two").await;
    seed_favorite(&pool, account, one).await;
    seed_favorite(&pool, account, two).await;

    reconcile(&pool, account, CollectionScope::Favorites, &[one]).await;
    sqlx::query("UPDATE sync_quarantine SET quarantined_at = '2026-01-02 00:00:00'")
        .execute(&pool)
        .await
        .unwrap();

    let again = reconcile(&pool, account, CollectionScope::Favorites, &[one]).await;
    assert_eq!(
        again,
        ReconcileOutcome::default(),
        "misma ausencia, sin cambios"
    );
    let date: String = sqlx::query_scalar("SELECT quarantined_at FROM sync_quarantine")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        date, "2026-01-02 00:00:00",
        "la fecha de la evidencia no se mueve"
    );

    let back = reconcile(&pool, account, CollectionScope::Favorites, &[one, two]).await;
    assert_eq!(
        back,
        ReconcileOutcome {
            quarantined: 0,
            restored: 1
        }
    );
    assert_eq!(marks(&pool).await, 0);
    assert_eq!(
        count_favorites(&pool, account, QuarantineFilter::Live)
            .await
            .unwrap(),
        2
    );
}

#[tokio::test]
async fn absent_playlist_is_hidden_with_its_memberships_and_restored() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "a").await;
    let shared = seed_track(&pool, "shared").await;
    let only_gone = seed_track(&pool, "only-gone").await;
    let kept = seed_remote_playlist(&pool, account, "pl-kept", &[shared]).await;
    let gone = seed_remote_playlist(&pool, account, "pl-gone", &[shared, only_gone]).await;
    let local: i64 =
        sqlx::query_scalar("INSERT INTO playlists (name) VALUES ('Local') RETURNING id")
            .fetch_one(&pool)
            .await
            .unwrap();
    let before = catalog_snapshot(&pool).await;

    let outcome = reconcile_pl(&pool, account, &["pl-kept"]).await;

    assert_eq!(outcome.quarantined, 1);
    assert_eq!(catalog_snapshot(&pool).await, before, "nada se borra");
    assert_eq!(
        list_playlist_ids(&pool, None, QuarantineFilter::Live)
            .await
            .unwrap(),
        vec![kept, local],
        "la local, sin fuente, nunca entra en cuarentena"
    );
    assert_eq!(
        list_playlist_ids(&pool, Some(account), QuarantineFilter::Gone)
            .await
            .unwrap(),
        vec![gone]
    );
    assert_eq!(
        count_playlists(&pool, Some(account), QuarantineFilter::Live)
            .await
            .unwrap(),
        1
    );
    // Decisión 29: la pertenencia de una playlist ausente deja de contar.
    assert_eq!(
        list_library_track_ids(&pool, Some(account), QuarantineFilter::Gone)
            .await
            .unwrap(),
        vec![only_gone]
    );
    // La playlist ausente se puede abrir y conserva sus filas sin huecos.
    assert_eq!(
        count_playlist_entries(&pool, gone, QuarantineFilter::Live)
            .await
            .unwrap(),
        2
    );

    let back = reconcile_pl(&pool, account, &["pl-kept", "pl-gone"]).await;
    assert_eq!(back.restored, 1);
    assert_eq!(
        count_library_tracks(&pool, Some(account), QuarantineFilter::Gone)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn removed_playlist_track_is_a_marked_gap_in_place() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "a").await;
    let first = seed_track(&pool, "first").await;
    let removed = seed_track(&pool, "removed").await;
    let last = seed_track(&pool, "last").await;
    let playlist = seed_remote_playlist(&pool, account, "pl", &[first, removed, last]).await;
    let other = seed_remote_playlist(&pool, account, "pl-other", &[removed]).await;
    let before = catalog_snapshot(&pool).await;

    let outcome = reconcile(
        &pool,
        account,
        CollectionScope::Playlist(playlist),
        &[first, last],
    )
    .await;

    assert_eq!(outcome.quarantined, 1);
    assert_eq!(catalog_snapshot(&pool).await, before, "nada se borra");
    assert_eq!(
        list_playlist_entries(&pool, playlist, QuarantineFilter::All)
            .await
            .unwrap(),
        vec![
            PlaylistEntry {
                position: 0,
                track_id: first,
                gone: false
            },
            PlaylistEntry {
                position: 1,
                track_id: removed,
                gone: true
            },
            PlaylistEntry {
                position: 2,
                track_id: last,
                gone: false
            },
        ]
    );
    assert_eq!(
        count_playlist_entries(&pool, playlist, QuarantineFilter::Live)
            .await
            .unwrap(),
        2
    );
    assert_eq!(
        count_playlist_entries(&pool, playlist, QuarantineFilter::Gone)
            .await
            .unwrap(),
        1
    );
    // Conciliar una playlist no toca la pertenencia de otra.
    assert_eq!(
        count_playlist_entries(&pool, other, QuarantineFilter::Gone)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        count_library_tracks(&pool, Some(account), QuarantineFilter::Gone)
            .await
            .unwrap(),
        0,
        "la pista sigue viva por la otra playlist"
    );
}

#[tokio::test]
async fn reconciliation_is_scoped_to_one_account() {
    let pool = migrated_pool().await;
    let a = seed_account(&pool, "a").await;
    let b = seed_account(&pool, "b").await;
    let track = seed_track(&pool, "t").await;
    seed_favorite(&pool, a, track).await;
    seed_favorite(&pool, b, track).await;
    let playlist = seed_remote_playlist(&pool, a, "shared", &[track]).await;
    add_source(&pool, playlist, b, "shared-b").await;

    reconcile(&pool, a, CollectionScope::Favorites, &[]).await;
    reconcile_pl(&pool, a, &[]).await;

    assert_eq!(
        count_favorites(&pool, a, QuarantineFilter::Live)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        count_favorites(&pool, b, QuarantineFilter::Live)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        list_playlist_ids(&pool, Some(a), QuarantineFilter::Gone)
            .await
            .unwrap(),
        vec![playlist]
    );
    assert_eq!(
        list_playlist_ids(&pool, None, QuarantineFilter::Live)
            .await
            .unwrap(),
        vec![playlist],
        "la fuente de la otra cuenta mantiene viva la playlist"
    );
    assert_eq!(
        count_library_tracks(&pool, None, QuarantineFilter::Live)
            .await
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn deleting_the_marked_row_removes_the_mark() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "a").await;
    let track = seed_track(&pool, "t").await;
    seed_favorite(&pool, account, track).await;
    seed_remote_playlist(&pool, account, "pl", &[track]).await;
    reconcile(&pool, account, CollectionScope::Favorites, &[]).await;
    reconcile_pl(&pool, account, &[]).await;
    assert_eq!(marks(&pool).await, 2);

    sqlx::query("DELETE FROM library_memberships WHERE account_id = ?")
        .bind(account)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM playlist_sources WHERE account_id = ?")
        .bind(account)
        .execute(&pool)
        .await
        .unwrap();

    assert_eq!(marks(&pool).await, 0, "sin marcas huérfanas");
}

#[tokio::test]
async fn a_mark_points_to_exactly_one_entity() {
    let pool = migrated_pool().await;
    let none = sqlx::query("INSERT INTO sync_quarantine DEFAULT VALUES")
        .execute(&pool)
        .await;
    assert!(none.is_err(), "una marca sin entidad viola el CHECK");
}

/// Mina de AGENTS: una BD recién migrada no prueba el upgrade. Datos escritos
/// con el esquema 0121, después 0122 con el migrador completo (que revalida
/// los checksums): todo sigue visible y la tabla nace vacía.
#[tokio::test]
async fn upgrade_from_0121_keeps_everything_visible() {
    let pool = pool_through(Some(121)).await;
    let account = seed_account(&pool, "a").await;
    let fav = seed_track(&pool, "fav").await;
    let listed = seed_track(&pool, "listed").await;
    seed_favorite(&pool, account, fav).await;
    let playlist = seed_remote_playlist(&pool, account, "pl", &[listed]).await;
    let before = catalog_snapshot(&pool).await;

    MIGRATOR.run(&pool).await.expect("upgrade a 0122");

    let applied: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM _sqlx_migrations WHERE version = 122 AND success = 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(applied, 1);
    assert_eq!(catalog_snapshot(&pool).await, before);
    assert_eq!(marks(&pool).await, 0);
    assert_eq!(
        list_library_track_ids(&pool, None, QuarantineFilter::Live)
            .await
            .unwrap(),
        vec![fav, listed]
    );
    assert_eq!(
        count_favorites(&pool, account, QuarantineFilter::Live)
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        list_playlist_ids(&pool, Some(account), QuarantineFilter::Live)
            .await
            .unwrap(),
        vec![playlist]
    );
    assert_eq!(
        count_library_tracks(&pool, None, QuarantineFilter::Gone)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        count_playlists(&pool, None, QuarantineFilter::Gone)
            .await
            .unwrap(),
        0
    );
}

// ── #82: planes de consulta del sync a escala (migración 0132) ──────────

async fn query_plan(pool: &Pool<Sqlite>, sql: &str, binds: &[i64]) -> String {
    let mut query = sqlx::query_as::<_, (i64, i64, i64, String)>(sql);
    for bind in binds {
        query = query.bind(*bind);
    }
    query
        .fetch_all(pool)
        .await
        .expect("EXPLAIN QUERY PLAN")
        .into_iter()
        .map(|(_, _, _, detail)| detail)
        .collect::<Vec<_>>()
        .join("\n")
}

/// La marca de hueco de una fila de playlist busca la pertenencia de ESA
/// pista en ESA playlist: con 0132 es una búsqueda puntual por
/// (collection_type, collection_id, track_id), no un recorrido de todas las
/// pertenencias de la playlist por cada fila.
#[tokio::test]
async fn el_listado_de_una_playlist_usa_el_indice_de_pertenencia_por_pista() {
    let pool = migrated_pool().await;
    let plan = query_plan(
        &pool,
        &format!("EXPLAIN QUERY PLAN {PLAYLIST_ENTRIES_BASE}"),
        &[1],
    )
    .await;
    assert!(
        plan.contains(
            "idx_library_memberships_collection_track (collection_type=? AND collection_id=? AND track_id=?)"
        ),
        "plan sin el índice de 0132:\n{plan}"
    );
    assert!(
        !plan
            .contains("idx_library_memberships_collection (collection_type=? AND collection_id=?)"),
        "el plan sigue recorriendo la playlist entera por fila:\n{plan}"
    );
}

/// El listado de biblioteca (lo que la UI pide tras la corrida) decide si una
/// fila de playlist local tiene pertenencia con la misma búsqueda puntual.
#[tokio::test]
async fn el_listado_de_biblioteca_usa_el_indice_de_pertenencia_por_pista() {
    let pool = migrated_pool().await;
    let plan = query_plan(
        &pool,
        &format!("EXPLAIN QUERY PLAN {}", library_tracks_base()),
        &[],
    )
    .await;
    assert!(
        plan.contains("idx_library_memberships_collection_track"),
        "plan sin el índice de 0132:\n{plan}"
    );
}

/// La poda de corridas (decisión 22) borra en cascada sus errores: SQLite
/// localiza los hijos de la FK con `run_id = ?`, que con 0132 usa índice.
#[tokio::test]
async fn los_errores_de_una_corrida_se_localizan_por_indice() {
    let pool = migrated_pool().await;
    let plan = query_plan(
        &pool,
        "EXPLAIN QUERY PLAN SELECT 1 FROM sync_run_errors WHERE run_id = ?",
        &[1],
    )
    .await;
    assert!(
        plan.contains("idx_sync_run_errors_run (run_id=?)"),
        "plan sin el índice de 0132:\n{plan}"
    );
}

/// Upgrade desde 0131 con datos: los índices se construyen sobre filas ya
/// escritas y la conciliación sigue dando lo mismo.
#[tokio::test]
async fn la_migracion_0132_se_aplica_sobre_datos_de_0131() {
    let pool = pool_through(Some(131)).await;
    let account = seed_account(&pool, "upgrade-0132").await;
    let kept = seed_track(&pool, "kept").await;
    let dropped = seed_track(&pool, "dropped").await;
    let playlist: i64 =
        sqlx::query_scalar("INSERT INTO playlists (name) VALUES ('Upgrade') RETURNING id")
            .fetch_one(&pool)
            .await
            .expect("playlist");
    for track in [kept, dropped] {
        record_membership(
            &pool,
            &MembershipWrite {
                account_id: account,
                track_id: track,
                collection: crate::services::library_membership::MembershipCollection::Playlist,
                collection_id: Some(playlist),
                provider_item: None,
                added_at: None,
            },
        )
        .await
        .expect("pertenencia previa a 0132");
    }

    MIGRATOR.run(&pool).await.expect("upgrade a 0132");
    let indexes: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type = 'index' \
         AND name IN ('idx_library_memberships_collection_track', 'idx_sync_run_errors_run') \
         ORDER BY name",
    )
    .fetch_all(&pool)
    .await
    .expect("índices");
    assert_eq!(
        indexes,
        vec![
            "idx_library_memberships_collection_track".to_string(),
            "idx_sync_run_errors_run".to_string()
        ]
    );

    let mut conn = pool.acquire().await.expect("conexión");
    let outcome = reconcile_collection(
        &mut conn,
        account,
        CollectionScope::Playlist(playlist),
        &BTreeSet::from([kept]),
    )
    .await
    .expect("conciliación tras el upgrade");
    assert_eq!(
        outcome,
        ReconcileOutcome {
            quarantined: 1,
            restored: 0
        }
    );
}
