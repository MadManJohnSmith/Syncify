//! DT-C (#517): ninguna poda automática borra una decisión humana resuelta.
//! Solo el reset explícito de la biblioteca puede hacerlo.

use sqlx::SqlitePool;
use syncify_tauri_lib::commands::{
    auto_resolve_duplicates_inner, get_merge_proposals, perform_reset_database,
};
use syncify_tauri_lib::services::identity_duplicates::MergeGroup;
use syncify_tauri_lib::services::playlist_canonical::{
    canonicalize_playlist, canonicalize_playlists, record_playlist_source_expansion,
};
use syncify_tauri_lib::services::playlist_duplicates::{
    decide_playlist_duplicate, PlaylistDuplicateDecision,
};
use syncify_tauri_lib::services::track_duplicates::{
    dismiss_duplicates, merge_identity_groups, DismissalGroup,
};
use syncify_tauri_lib::services::track_identity::{record_review, IdentityRequest};

async fn scalar(pool: &SqlitePool, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.expect(sql)
}

async fn run(pool: &SqlitePool, sql: &str) {
    sqlx::query(sql).execute(pool).await.expect(sql);
}

/// Tres playlists homónimas casi iguales: tres pares por revisar.
async fn near_duplicate_playlists(pool: &SqlitePool) -> [i64; 3] {
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email)
         SELECT id, 'a', 'a@example.test' FROM services WHERE name = 'spotify' RETURNING id",
    )
    .fetch_one(pool)
    .await
    .expect("account");
    let mut tracks = Vec::new();
    for index in 0..23 {
        let id: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
            .bind(format!("t{index}"))
            .fetch_one(pool)
            .await
            .expect("track");
        tracks.push(id);
    }
    let mut playlists = [0i64; 3];
    for (index, slot) in playlists.iter_mut().enumerate() {
        let members = &tracks[..20 + index];
        let remote = format!("remote-{index}");
        let playlist: i64 = sqlx::query_scalar(
            "INSERT INTO playlists (account_id, service_playlist_id, name, track_count)
             VALUES (?, ?, 'Mix', ?) RETURNING id",
        )
        .bind(account)
        .bind(&remote)
        .bind(members.len() as i64)
        .fetch_one(pool)
        .await
        .expect("playlist");
        sqlx::query(
            "INSERT INTO playlist_sources (playlist_id, account_id, service_id, service_playlist_id)
             SELECT ?, id, service_id, ? FROM accounts WHERE id = ?",
        )
        .bind(playlist)
        .bind(&remote)
        .bind(account)
        .execute(pool)
        .await
        .expect("source");
        for (position, track) in members.iter().enumerate() {
            sqlx::query(
                "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
            )
            .bind(playlist)
            .bind(track)
            .bind(position as i64 + 1)
            .execute(pool)
            .await
            .expect("member");
        }
        record_playlist_source_expansion(pool, playlist)
            .await
            .expect("expansion");
        *slot = playlist;
    }
    canonicalize_playlists(pool).await.expect("canonicalize");
    playlists
}

async fn statuses(pool: &SqlitePool) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT status FROM playlist_duplicate_reviews ORDER BY playlist_low_id, playlist_high_id",
    )
    .fetch_all(pool)
    .await
    .expect("statuses")
}

async fn decided_pairs(pool: &SqlitePool) -> [i64; 3] {
    let playlists = near_duplicate_playlists(pool).await;
    let [first, second, third] = playlists;
    decide_playlist_duplicate(pool, first, second, PlaylistDuplicateDecision::Merge)
        .await
        .expect("merge");
    decide_playlist_duplicate(pool, first, third, PlaylistDuplicateDecision::Dismiss)
        .await
        .expect("dismiss");
    assert_eq!(
        statuses(pool).await,
        ["merged", "dismissed", "possible_duplicate"]
    );
    playlists
}

#[tokio::test]
async fn a_renamed_playlist_retires_only_its_pending_pairs() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let [_, _, third] = decided_pairs(&pool).await;

    sqlx::query("UPDATE playlists SET name = 'Other' WHERE id = ?")
        .bind(third)
        .execute(&pool)
        .await
        .expect("rename");
    canonicalize_playlist(&pool, third)
        .await
        .expect("recanonicalize");

    assert_eq!(statuses(&pool).await, ["merged", "dismissed"]);
}

#[tokio::test]
async fn a_playlist_leaving_the_catalog_keeps_its_resolved_pairs() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    let [first, _, third] = decided_pairs(&pool).await;

    for playlist in [first, third] {
        sqlx::query("UPDATE playlists SET is_smart = 1 WHERE id = ?")
            .bind(playlist)
            .execute(&pool)
            .await
            .expect("not eligible");
        canonicalize_playlist(&pool, playlist)
            .await
            .expect("forget");
    }

    assert_eq!(statuses(&pool).await, ["merged", "dismissed"]);
}

#[tokio::test]
async fn refreshing_an_identity_review_leaves_the_resolved_one_and_its_evidence() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool_with_foreign_keys().await;
    let service = scalar(&pool, "SELECT id FROM services WHERE name = 'spotify'").await;
    run(
        &pool,
        "INSERT INTO tracks (id, title) VALUES (1, 'Candidate')",
    )
    .await;
    let request = IdentityRequest {
        service_id: service,
        service_track_id: "item",
        account_id: None,
        title: "Song",
        artist: "Artist",
        album: None,
        duration_ms: Some(1),
        isrc: None,
        explicit: None,
    };
    let mut conn = pool.acquire().await.expect("conn");
    let first = record_review(&mut conn, &request, &[])
        .await
        .expect("review");
    drop(conn);
    sqlx::query("INSERT INTO track_identity_review_candidates (review_id, track_id) VALUES (?, 1)")
        .bind(first)
        .execute(&pool)
        .await
        .expect("evidence");
    run(
        &pool,
        "UPDATE track_identity_reviews
         SET status = 'resolved_separate', resolved_at = CURRENT_TIMESTAMP",
    )
    .await;

    let mut conn = pool.acquire().await.expect("conn");
    let second = record_review(&mut conn, &request, &[])
        .await
        .expect("new review");
    record_review(&mut conn, &request, &[])
        .await
        .expect("refresh");
    drop(conn);

    assert_ne!(first, second);
    assert_eq!(
        scalar(&pool, "SELECT COUNT(*) FROM track_identity_reviews").await,
        2
    );
    assert_eq!(
        scalar(
            &pool,
            "SELECT COUNT(*) FROM track_identity_review_candidates"
        )
        .await,
        1
    );
}

#[tokio::test]
async fn auto_resolve_keeps_the_resolved_decisions_of_the_folded_track() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool_with_foreign_keys().await;
    run(&pool, "INSERT INTO artists (id, name) VALUES (1, 'Artist')").await;
    for id in [1, 2] {
        sqlx::query("INSERT INTO tracks (id, title, duration_ms) VALUES (?, 'Same Song', 200000)")
            .bind(id)
            .execute(&pool)
            .await
            .expect("track");
        sqlx::query(
            "INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, 1, 'primary')",
        )
        .bind(id)
        .execute(&pool)
        .await
        .expect("artist");
        // Cada copia trae su propia decisión: sobreviva la que sobreviva.
        sqlx::query(
            "INSERT INTO library_signal_decisions (track_id, code, evidence, decision)
             VALUES (?, 'filler', 'evidence ' || ?, 'dismissed')",
        )
        .bind(id)
        .bind(id)
        .execute(&pool)
        .await
        .expect("signal");
        sqlx::query(
            "INSERT INTO metadata_reviews
                 (track_id, field, service_id, service_track_id, local_value, provider_value,
                  status, resolved_value, resolved_at)
             SELECT ?, 'year', id, 'x', '1999', '2001', 'resolved_local', '1999', CURRENT_TIMESTAMP
             FROM services LIMIT 1",
        )
        .bind(id)
        .execute(&pool)
        .await
        .expect("metadata review");
    }

    let result = auto_resolve_duplicates_inner(&pool).await.expect("resolve");

    assert_eq!(result.tracks_removed, 1);
    assert_eq!(
        scalar(&pool, "SELECT COUNT(*) FROM library_signal_decisions").await,
        2
    );
    assert_eq!(
        scalar(&pool, "SELECT COUNT(*) FROM metadata_reviews").await,
        2
    );
}

#[tokio::test]
async fn only_the_explicit_library_reset_clears_resolved_decisions() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool_with_foreign_keys().await;
    decided_pairs(&pool).await;
    run(
        &pool,
        "INSERT INTO track_duplicate_dismissals (track_id, linked_track_id, reason, key_value)
         VALUES (1, 2, 'isrc', 'K')",
    )
    .await;
    run(
        &pool,
        "INSERT INTO empty_upc_album_decisions (album_id, upc_key, decision, reason)
         VALUES (1, '1', 'kept', 'no_twin')",
    )
    .await;
    run(
        &pool,
        "INSERT INTO migration_review_decisions
             (source_service, destination_service, source_external_id, action)
         VALUES ('spotify', 'tidal', 'x', 'skip')",
    )
    .await;

    perform_reset_database(&pool).await.expect("reset");

    for table in [
        "playlist_duplicate_reviews",
        "track_duplicate_dismissals",
        "empty_upc_album_decisions",
        "decision_log",
    ] {
        assert_eq!(
            scalar(&pool, &format!("SELECT COUNT(*) FROM {table}")).await,
            0,
            "{table}"
        );
    }
    assert_eq!(
        scalar(&pool, "SELECT COUNT(*) FROM migration_review_decisions").await,
        1,
        "the reset keeps the migration history"
    );
}

/// Misma canción a ojos de las reglas: título, artista y duración.
async fn same_song(pool: &SqlitePool, id: i64, isrc: Option<&str>, fingerprint: &str) {
    sqlx::query(
        "INSERT INTO tracks (id, title, duration_ms, isrc, acoustid_fingerprint)
         VALUES (?, 'Same Song', 200000, ?, ?)",
    )
    .bind(id)
    .bind(isrc)
    .bind(fingerprint)
    .execute(pool)
    .await
    .expect("track");
    run(
        pool,
        "INSERT OR IGNORE INTO artists (id, name) VALUES (1, 'Artist')",
    )
    .await;
    sqlx::query("INSERT INTO track_artists (track_id, artist_id, role) VALUES (?, 1, 'primary')")
        .bind(id)
        .execute(pool)
        .await
        .expect("artist");
}

async fn not_duplicates(pool: &SqlitePool, ids: [i64; 2]) {
    dismiss_duplicates(
        pool,
        &[DismissalGroup {
            track_ids: ids.to_vec(),
            reason: "fingerprint".into(),
            key_value: "print".into(),
        }],
    )
    .await
    .expect("dismiss");
}

async fn track_ids(pool: &SqlitePool) -> Vec<i64> {
    sqlx::query_scalar("SELECT id FROM tracks ORDER BY id")
        .fetch_all(pool)
        .await
        .expect("tracks")
}

#[tokio::test]
async fn auto_resolve_never_folds_a_dismissed_pair_even_through_a_third_track() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool_with_foreign_keys().await;
    same_song(&pool, 1, None, "print").await;
    same_song(&pool, 2, None, "print").await;
    not_duplicates(&pool, [1, 2]).await;

    let result = auto_resolve_duplicates_inner(&pool).await.expect("resolve");
    assert_eq!(result.tracks_removed, 0);
    assert_eq!(track_ids(&pool).await, [1, 2]);

    same_song(&pool, 3, None, "other").await;
    let result = auto_resolve_duplicates_inner(&pool).await.expect("resolve");
    assert_eq!(result.tracks_removed, 1);
    let left = track_ids(&pool).await;
    assert_eq!(left.len(), 2, "the dismissed pair stays two rows: {left:?}");
    // El descarte sigue al superviviente: una segunda pasada no los junta.
    let again = auto_resolve_duplicates_inner(&pool).await.expect("resolve");
    assert_eq!(again.tracks_removed, 0);
}

#[tokio::test]
async fn a_dismissed_pair_is_never_proposed_for_merge() {
    for isrcs in [[None, None], [Some("AAAAA0000001"), Some("BBBBB0000002")]] {
        let pool = syncify_tauri_lib::db::test_migrated_memory_pool_with_foreign_keys().await;
        same_song(&pool, 1, isrcs[0], "print").await;
        same_song(&pool, 2, isrcs[1], "print").await;
        assert_eq!(get_merge_proposals(&pool).await.expect("before").len(), 1);

        not_duplicates(&pool, [1, 2]).await;

        assert!(
            get_merge_proposals(&pool).await.expect("after").is_empty(),
            "{isrcs:?}"
        );
        let stale = MergeGroup {
            keep_track_id: 1,
            merge_track_ids: vec![2],
        };
        assert!(merge_identity_groups(&pool, &[stale]).await.is_err());
    }
}

#[tokio::test]
async fn auto_resolve_moves_every_resolved_decision_to_the_surviving_track() {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool_with_foreign_keys().await;
    // La que tiene ISRC sobrevive (1); la 2 se pliega.
    same_song(&pool, 1, Some("AAAAA0000001"), "a").await;
    same_song(&pool, 2, None, "print").await;
    // Otra canción, descartada como duplicado de la 2.
    run(
        &pool,
        "INSERT INTO tracks (id, title, acoustid_fingerprint) VALUES (9, 'Other', 'print')",
    )
    .await;
    not_duplicates(&pool, [2, 9]).await;
    for sql in [
        "INSERT INTO library_signal_decisions (track_id, code, evidence, decision)
         VALUES (1, 'filler', 'same', 'accepted'), (2, 'filler', 'same', 'dismissed')",
        "INSERT INTO track_identity_reviews
             (service_id, service_track_id, reason, status, resolved_track_id, resolved_at)
         SELECT id, 'merged', 'r', 'resolved_merged', 2, CURRENT_TIMESTAMP FROM services LIMIT 1",
        "INSERT INTO track_identity_review_candidates (review_id, track_id)
         SELECT id, 2 FROM track_identity_reviews",
        "INSERT INTO lyrics_deletion_marks (track_id, format) VALUES (2, '*')",
        "INSERT INTO lyrics_restored_formats (track_id, format) VALUES (2, 'lrc')",
        "INSERT INTO edition_provider_items (id, service_id, service_track_id, provenance)
         SELECT 1, id, 'item', 'test' FROM services LIMIT 1",
        "INSERT INTO edition_item_tracks (item_id, track_id, validation_status, provenance)
         VALUES (1, 2, 'verified', 'test')",
    ] {
        run(&pool, sql).await;
    }

    let result = auto_resolve_duplicates_inner(&pool).await.expect("resolve");

    assert_eq!(result.tracks_removed, 1);
    assert_eq!(track_ids(&pool).await, [1, 9]);
    for (sql, expected) in [
        ("SELECT resolved_track_id FROM track_identity_reviews", 1),
        ("SELECT track_id FROM track_identity_review_candidates", 1),
        ("SELECT COUNT(*) FROM lyrics_deletion_marks WHERE track_id = 1 AND format = '*'", 1),
        ("SELECT COUNT(*) FROM lyrics_restored_formats WHERE track_id = 1 AND format = 'lrc'", 1),
        ("SELECT COUNT(*) FROM edition_item_tracks WHERE track_id = 1 AND validation_status = 'verified'", 1),
        ("SELECT COUNT(*) FROM library_signal_decisions WHERE decision = 'accepted'", 1),
        ("SELECT COUNT(*) FROM library_signal_decisions", 1),
        ("SELECT COUNT(*) FROM track_duplicate_dismissals WHERE track_id = 1 AND linked_track_id = 9", 1),
    ] {
        assert_eq!(scalar(&pool, sql).await, expected, "{sql}");
    }
}
