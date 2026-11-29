//! Umbral, diff y fusión manual de casi duplicados (#75) sobre las migraciones
//! reales en SQLite `:memory:`.

use std::collections::BTreeSet;

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};

use super::{
    decide_playlist_duplicate, list_playlist_duplicates, track_set_overlap, union_merged_groups,
    PlaylistDuplicateDecision, DUPLICATE_STATUS_DISMISSED, DUPLICATE_STATUS_MERGED,
    DUPLICATE_STATUS_POSSIBLE,
};
use crate::services::playlist_canonical::{
    canonicalize_playlist, canonicalize_playlists, get_playlist_canonical_membership,
    record_playlist_source_expansion,
};

async fn migrated_pool() -> Pool<Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool :memory:");
    sqlx::migrate!("./migrations")
        .run(&pool)
        .await
        .expect("todas las migraciones reales aplican");
    pool
}

async fn seed_account(pool: &Pool<Sqlite>, service: &str, label: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email)
         SELECT id, ?, ? FROM services WHERE name = ? RETURNING id",
    )
    .bind(label)
    .bind(format!("{label}@example.test"))
    .bind(service)
    .fetch_one(pool)
    .await
    .expect("cuenta sembrada")
}

async fn seed_tracks(pool: &Pool<Sqlite>, count: usize) -> Vec<i64> {
    let mut ids = Vec::with_capacity(count);
    for index in 0..count {
        let id = sqlx::query_scalar("INSERT INTO tracks (title, isrc) VALUES (?, ?) RETURNING id")
            .bind(format!("Dup track {index}"))
            .bind(format!("DUP-{}-{index}", uuid::Uuid::new_v4()))
            .fetch_one(pool)
            .await
            .expect("track sembrada");
        ids.push(id);
    }
    ids
}

/// Playlist remota completa: fuente, pistas y expansión certificada.
async fn seed_remote_playlist(
    pool: &Pool<Sqlite>,
    account_id: i64,
    remote_id: &str,
    name: &str,
    track_ids: &[i64],
) -> i64 {
    let playlist_id = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, service_playlist_id, name, track_count)
         VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(account_id)
    .bind(remote_id)
    .bind(name)
    .bind(track_ids.len() as i64)
    .fetch_one(pool)
    .await
    .expect("playlist remota sembrada");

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
    .expect("fuente remota sembrada");

    for (position, track_id) in track_ids.iter().enumerate() {
        sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
        )
        .bind(playlist_id)
        .bind(track_id)
        .bind(position as i64 + 1)
        .execute(pool)
        .await
        .expect("pista enlazada");
    }
    record_playlist_source_expansion(pool, playlist_id)
        .await
        .expect("expansión certificada");
    playlist_id
}

async fn review_statuses(pool: &Pool<Sqlite>) -> Vec<(i64, i64, String)> {
    sqlx::query_as(
        "SELECT playlist_low_id, playlist_high_id, status
         FROM playlist_duplicate_reviews ORDER BY playlist_low_id, playlist_high_id",
    )
    .fetch_all(pool)
    .await
    .expect("revisiones leídas")
}

async fn row_counts(pool: &Pool<Sqlite>) -> (i64, i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM playlists),
                (SELECT COUNT(*) FROM playlist_sources),
                (SELECT COUNT(*) FROM playlist_tracks)",
    )
    .fetch_one(pool)
    .await
    .expect("recuentos leídos")
}

fn set(ids: &[i64]) -> BTreeSet<i64> {
    ids.iter().copied().collect()
}

#[test]
fn threshold_is_ninety_percent_jaccard_and_excludes_identical_sets() {
    // 9/10 = 90 % exacto: entra.
    let at_threshold = track_set_overlap(
        &set(&[1, 2, 3, 4, 5, 6, 7, 8, 9]),
        &set(&(1..=10).collect::<Vec<_>>()),
    );
    assert_eq!((at_threshold.shared, at_threshold.union), (9, 10));
    assert!(at_threshold.is_near_duplicate());

    // 89/99 ≈ 89,9 %: no entra aunque redondearía a 90.
    let left: Vec<i64> = (1..=94).collect();
    let right: Vec<i64> = (6..=99).collect();
    let below = track_set_overlap(&set(&left), &set(&right));
    assert_eq!((below.shared, below.union), (89, 99));
    assert!(!below.is_near_duplicate());

    // Conjunto exacto: es copia, la fusiona la canónica, no se marca.
    let identical = track_set_overlap(&set(&[1, 2, 3]), &set(&[3, 2, 1]));
    assert!(!identical.is_near_duplicate());

    // Sin pistas en común no hay par.
    assert!(!track_set_overlap(&set(&[1]), &set(&[2])).is_near_duplicate());
}

#[test]
fn diff_lists_tracks_only_on_each_side() {
    let overlap = track_set_overlap(&set(&[1, 2, 3, 4]), &set(&[2, 3, 4, 5, 6]));
    assert_eq!(overlap.shared, 3);
    assert_eq!(overlap.union, 6);
    assert_eq!(overlap.only_left, vec![1]);
    assert_eq!(overlap.only_right, vec![5, 6]);
}

#[test]
fn union_merges_only_groups_linked_by_a_merged_pair() {
    let groups = vec![vec![1_i64, 4], vec![2], vec![3]];
    let merged = union_merged_groups(groups, |id| *id, &[(2, 4)]);
    assert_eq!(merged, vec![vec![1, 2, 4], vec![3]]);

    let untouched = union_merged_groups(vec![vec![1_i64], vec![2]], |id| *id, &[]);
    assert_eq!(untouched, vec![vec![1], vec![2]]);
}

#[tokio::test]
async fn near_duplicates_are_marked_with_diff_but_never_merged_automatically() {
    let pool = migrated_pool().await;
    let spotify = seed_account(&pool, "spotify", "Spotify").await;
    let tracks = seed_tracks(&pool, 21).await;

    let original = seed_remote_playlist(&pool, spotify, "sp-1", "Workout", &tracks[0..20]).await;
    // 19 compartidas, una quitada y una nueva: 19/21 ≈ 90,5 %.
    let variant = seed_remote_playlist(
        &pool,
        spotify,
        "sp-2",
        "workout (copy)",
        &[&tracks[1..20], &tracks[20..21]].concat(),
    )
    .await;

    let summary = canonicalize_playlists(&pool)
        .await
        .expect("canonicalización");
    assert_eq!(summary.merged_canonicals, 0, "nada se fusiona solo");
    assert_eq!(summary.canonicals, 2);

    assert_eq!(
        review_statuses(&pool).await,
        vec![(original, variant, DUPLICATE_STATUS_POSSIBLE.to_string())]
    );

    let from_original = list_playlist_duplicates(&pool, original)
        .await
        .expect("pares");
    assert_eq!(from_original.len(), 1);
    let pair = &from_original[0];
    assert_eq!(pair.other_playlist_id, variant);
    assert_eq!(pair.status, DUPLICATE_STATUS_POSSIBLE);
    assert_eq!((pair.shared_tracks, pair.union_tracks), (19, 21));
    assert_eq!(pair.similarity_permille, 904);
    assert_eq!(
        pair.only_in_playlist
            .iter()
            .map(|t| t.track_id)
            .collect::<Vec<_>>(),
        vec![tracks[0]]
    );
    assert_eq!(pair.only_in_playlist[0].title, "Dup track 0");
    assert_eq!(
        pair.only_in_other
            .iter()
            .map(|t| t.track_id)
            .collect::<Vec<_>>(),
        vec![tracks[20]]
    );

    // Visto desde la otra ficha, el diff se invierte.
    let from_variant = list_playlist_duplicates(&pool, variant)
        .await
        .expect("pares");
    assert_eq!(from_variant[0].other_playlist_id, original);
    assert_eq!(from_variant[0].only_in_playlist[0].track_id, tracks[20]);

    // Una segunda pasada es idempotente y sigue sin fusionar.
    let again = canonicalize_playlists(&pool).await.expect("segunda pasada");
    assert_eq!(again, summary);
    assert_eq!(review_statuses(&pool).await.len(), 1);
}

#[tokio::test]
async fn pairs_below_threshold_or_with_other_names_are_not_marked() {
    let pool = migrated_pool().await;
    let spotify = seed_account(&pool, "spotify", "Spotify").await;
    let tracks = seed_tracks(&pool, 40).await;

    // 17 compartidas de 20: 85 %.
    seed_remote_playlist(&pool, spotify, "sp-a", "Chill", &tracks[0..18]).await;
    seed_remote_playlist(&pool, spotify, "sp-b", "Chill", &tracks[1..20]).await;
    // Mismo contenido casi idéntico pero distinto nombre normalizado.
    seed_remote_playlist(&pool, spotify, "sp-c", "Focus", &tracks[20..40]).await;
    seed_remote_playlist(&pool, spotify, "sp-d", "Focus II", &tracks[21..40]).await;
    // Mismo nombre, contenido distinto.
    seed_remote_playlist(&pool, spotify, "sp-e", "Party", &tracks[0..10]).await;
    seed_remote_playlist(&pool, spotify, "sp-f", "Party", &tracks[30..40]).await;

    canonicalize_playlists(&pool)
        .await
        .expect("canonicalización");
    assert!(review_statuses(&pool).await.is_empty());
}

#[tokio::test]
async fn sixty_nine_measured_pairs_are_detected_with_their_diff() {
    // Reproduce la forma de la medida de ADR-0006 (69 pares con >= 90 % dentro
    // del mismo nombre) con controles por debajo del umbral alrededor.
    let pool = migrated_pool().await;
    let spotify = seed_account(&pool, "spotify", "Spotify").await;
    let tidal = seed_account(&pool, "tidal", "Tidal").await;
    let tracks = seed_tracks(&pool, 30).await;

    let mut expected_pairs = Vec::new();
    for index in 0..69 {
        let name = format!("Mix {index}");
        // Varía el tamaño del diff: 1 o 2 pistas extra sobre 20 compartidas,
        // siempre >= 90 % (20/22 ≈ 90,9 %).
        let extra = 1 + index % 2;
        let account = if index % 3 == 0 { tidal } else { spotify };
        let base = &tracks[0..20];
        let variant = [&tracks[0..20], &tracks[20..20 + extra]].concat();
        let low = seed_remote_playlist(&pool, spotify, &format!("a-{index}"), &name, base).await;
        let high = seed_remote_playlist(
            &pool,
            account,
            &format!("b-{index}"),
            &name.to_uppercase(),
            &variant,
        )
        .await;
        expected_pairs.push((low, high, extra));
    }
    // Controles: 20 compartidas y 3 extra (≈ 87 %) no cuentan.
    for index in 0..10 {
        let name = format!("Control {index}");
        seed_remote_playlist(&pool, spotify, &format!("c-{index}"), &name, &tracks[0..20]).await;
        seed_remote_playlist(&pool, spotify, &format!("d-{index}"), &name, &tracks[0..23]).await;
    }

    let summary = canonicalize_playlists(&pool)
        .await
        .expect("canonicalización");
    assert_eq!(summary.merged_canonicals, 0);

    let reviews = review_statuses(&pool).await;
    assert_eq!(reviews.len(), 69);
    assert!(reviews
        .iter()
        .all(|(_, _, status)| status == DUPLICATE_STATUS_POSSIBLE));

    for (low, high, extra) in expected_pairs {
        let pairs = list_playlist_duplicates(&pool, low).await.expect("pares");
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].other_playlist_id, high);
        assert!(pairs[0].only_in_playlist.is_empty());
        assert_eq!(pairs[0].only_in_other.len(), extra);
        assert!(pairs[0].similarity_permille >= 900);
    }
}

#[tokio::test]
async fn manual_merge_groups_sources_without_deleting_rows_and_dismiss_separates() {
    let pool = migrated_pool().await;
    let spotify = seed_account(&pool, "spotify", "Spotify").await;
    let qobuz = seed_account(&pool, "qobuz", "Qobuz").await;
    let tracks = seed_tracks(&pool, 21).await;

    let first = seed_remote_playlist(&pool, spotify, "sp-1", "Roadtrip", &tracks[0..20]).await;
    let second = seed_remote_playlist(&pool, qobuz, "qb-1", "Roadtrip", &tracks[0..21]).await;
    canonicalize_playlists(&pool)
        .await
        .expect("canonicalización");
    let before = row_counts(&pool).await;

    let after_merge =
        decide_playlist_duplicate(&pool, second, first, PlaylistDuplicateDecision::Merge)
            .await
            .expect("fusión manual");
    assert_eq!(after_merge.len(), 1);
    assert_eq!(after_merge[0].status, DUPLICATE_STATUS_MERGED);
    assert!(after_merge[0].decided_at.is_some());
    assert_eq!(row_counts(&pool).await, before, "la fusión no borra filas");

    let membership = get_playlist_canonical_membership(&pool, second)
        .await
        .expect("membresía")
        .expect("fusionada en una canónica");
    let source_playlists: BTreeSet<i64> = membership
        .sources
        .iter()
        .map(|source| source.playlist_id)
        .collect();
    assert_eq!(
        source_playlists,
        set(&[first, second]),
        "conserva ambas fuentes"
    );
    assert!(
        !membership.is_primary,
        "la primaria sigue siendo la más antigua"
    );

    // La decisión sobrevive a una recanonicalización completa (p. ej. un sync).
    let summary = canonicalize_playlists(&pool)
        .await
        .expect("recanonicalización");
    assert_eq!(summary.merged_canonicals, 1);
    canonicalize_playlist(&pool, first)
        .await
        .expect("recanonicalización puntual");
    assert_eq!(
        get_playlist_canonical_membership(&pool, first)
            .await
            .expect("membresía")
            .expect("sigue fusionada")
            .sources
            .len(),
        2
    );

    // Separar: dismiss sobre el par fusionado.
    let after_dismiss =
        decide_playlist_duplicate(&pool, first, second, PlaylistDuplicateDecision::Dismiss)
            .await
            .expect("separación");
    assert!(
        after_dismiss.is_empty(),
        "un descarte no se vuelve a mostrar"
    );
    assert_eq!(
        review_statuses(&pool).await,
        vec![(first, second, DUPLICATE_STATUS_DISMISSED.to_string())]
    );
    let separated = get_playlist_canonical_membership(&pool, first)
        .await
        .expect("membresía")
        .expect("canónica propia");
    assert_eq!(separated.sources.len(), 1);
    assert_eq!(row_counts(&pool).await, before);
}

#[tokio::test]
async fn a_merged_pair_that_diverges_below_threshold_is_separated() {
    let pool = migrated_pool().await;
    let spotify = seed_account(&pool, "spotify", "Spotify").await;
    let tracks = seed_tracks(&pool, 30).await;

    let first = seed_remote_playlist(&pool, spotify, "sp-1", "Gym", &tracks[0..20]).await;
    let second = seed_remote_playlist(&pool, spotify, "sp-2", "Gym", &tracks[0..21]).await;
    canonicalize_playlists(&pool)
        .await
        .expect("canonicalización");
    decide_playlist_duplicate(&pool, first, second, PlaylistDuplicateDecision::Merge)
        .await
        .expect("fusión manual");

    // El proveedor añade 5 pistas a la segunda: 20/26 ≈ 77 %.
    for (offset, track_id) in tracks[21..26].iter().enumerate() {
        sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
        )
        .bind(second)
        .bind(track_id)
        .bind(22 + offset as i64)
        .execute(&pool)
        .await
        .expect("pista añadida");
    }
    sqlx::query("UPDATE playlists SET track_count = 26 WHERE id = ?")
        .bind(second)
        .execute(&pool)
        .await
        .expect("total declarado");
    sqlx::query("UPDATE playlist_sources SET reported_track_count = 26 WHERE playlist_id = ?")
        .bind(second)
        .execute(&pool)
        .await
        .expect("total del proveedor");
    record_playlist_source_expansion(&pool, second)
        .await
        .expect("expansión certificada");
    canonicalize_playlist(&pool, second)
        .await
        .expect("recanonicalización");

    assert!(review_statuses(&pool).await.is_empty());
    let membership = get_playlist_canonical_membership(&pool, second)
        .await
        .expect("membresía")
        .expect("canónica propia");
    assert_eq!(membership.sources.len(), 1);
}

#[tokio::test]
async fn deciding_a_pair_that_is_not_a_near_duplicate_is_rejected() {
    let pool = migrated_pool().await;
    let spotify = seed_account(&pool, "spotify", "Spotify").await;
    let tracks = seed_tracks(&pool, 20).await;

    let first = seed_remote_playlist(&pool, spotify, "sp-1", "Jazz", &tracks[0..10]).await;
    let second = seed_remote_playlist(&pool, spotify, "sp-2", "Jazz", &tracks[10..20]).await;
    canonicalize_playlists(&pool)
        .await
        .expect("canonicalización");

    let error = decide_playlist_duplicate(&pool, first, second, PlaylistDuplicateDecision::Merge)
        .await
        .expect_err("un par distinto no se fusiona");
    assert!(error.contains("not a near-duplicate pair"), "{error}");
    assert!(
        decide_playlist_duplicate(&pool, first, first, PlaylistDuplicateDecision::Merge)
            .await
            .is_err()
    );
    assert!(PlaylistDuplicateDecision::parse("auto").is_err());
}

#[tokio::test]
async fn migration_0129_upgrades_a_populated_catalog_and_detects_existing_pairs() {
    // Una BD :memory: recién migrada no demuestra el upgrade: se siembra el
    // catálogo bajo 0128 y se aplica 0129 encima.
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool :memory:");
    let migrator = sqlx::migrate!("./migrations");
    let through_0128 = sqlx::migrate::Migrator {
        migrations: std::borrow::Cow::Owned(
            migrator
                .iter()
                .filter(|migration| migration.version <= 128)
                .map(|migration| (*migration).clone())
                .collect(),
        ),
        ignore_missing: false,
        locking: true,
        no_tx: false,
    };
    through_0128.run(&pool).await.expect("migración hasta 0128");

    let spotify = seed_account(&pool, "spotify", "Upgrade").await;
    let tracks = seed_tracks(&pool, 11).await;
    let first = seed_remote_playlist(&pool, spotify, "up-1", "Upgrade", &tracks[0..10]).await;
    let second = seed_remote_playlist(&pool, spotify, "up-2", "Upgrade", &tracks[0..11]).await;
    let before = row_counts(&pool).await;

    migrator
        .run(&pool)
        .await
        .expect("0129 aplica sobre datos reales");
    assert!(
        review_statuses(&pool).await.is_empty(),
        "la migración no inventa pares"
    );

    canonicalize_playlists(&pool)
        .await
        .expect("canonicalización");
    assert_eq!(
        review_statuses(&pool).await,
        vec![(first, second, DUPLICATE_STATUS_POSSIBLE.to_string())]
    );
    assert_eq!(row_counts(&pool).await, before);
}
