//! ADR-0031 — versión activa y TTML acompañante. Letras inventadas.

use sqlx::SqlitePool;
use syncify_tauri_lib::db::test_migrated_memory_pool;
use syncify_tauri_lib::services::lyrics_versions::{
    active_version, active_versions_bulk, pin_version, record_legacy_observation,
    record_legacy_observation_with_vocals, LyricsVersion,
};

const DUET: &str = r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata"><head><metadata><ttm:agent type="person" xml:id="v1"/><ttm:agent type="person" xml:id="v2"/></metadata></head><body><div><p begin="1" end="2" ttm:agent="v1">One</p><p begin="3" end="4" ttm:agent="v2">Two</p></div></body></tt>"#;
const SOLO: &str = r#"<tt xmlns="http://www.w3.org/ns/ttml"><body><div><p begin="1" end="2">One</p></div></body></tt>"#;

async fn setup() -> SqlitePool {
    let pool = test_migrated_memory_pool().await;
    sqlx::query("INSERT INTO tracks (id, title) VALUES (1, 'Paper Boats')")
        .execute(&pool)
        .await
        .unwrap();
    pool
}

async fn record(
    pool: &SqlitePool,
    source: &str,
    level: &str,
    content: &str,
    ttml: Option<&str>,
) -> LyricsVersion {
    record_legacy_observation_with_vocals(
        pool,
        1,
        source,
        None,
        "lrc",
        Some(level),
        content,
        false,
        ttml,
    )
    .await
    .unwrap()
}

async fn active_id(pool: &SqlitePool) -> i64 {
    let one = active_version(pool, 1).await.unwrap().unwrap().id;
    let bulk = active_versions_bulk(pool, &[1]).await.unwrap();
    assert_eq!(bulk[&1].id, one, "las dos lecturas eligen lo mismo");
    one
}

#[tokio::test]
async fn voices_win_only_at_the_same_sync_level() {
    let pool = setup().await;
    // `apple_music_ttml` va antes que `unison` en el orden de fábrica.
    let preferred = record(&pool, "apple_music_ttml", "line", "[00:01.00]A", None).await;
    assert_eq!(active_id(&pool).await, preferred.id);

    // Un TTML sin voces (solo crédito o tiempos) no da ventaja.
    record(&pool, "unison", "line", "[00:01.00]S", Some(SOLO)).await;
    assert_eq!(active_id(&pool).await, preferred.id);

    let duet = record(&pool, "unison", "line", "[00:01.00]B", Some(DUET)).await;
    assert_eq!(active_id(&pool).await, duet.id);

    let finer = record(&pool, "kugou", "word", "[00:01.00]<00:01.00>C", None).await;
    assert_eq!(
        active_id(&pool).await,
        finer.id,
        "no se cambia palabra por línea a cambio de voces"
    );

    pin_version(&pool, 1, preferred.id).await.unwrap();
    assert_eq!(active_id(&pool).await, preferred.id, "el Pin manda");
}

#[tokio::test]
async fn the_ttml_belongs_to_its_text() {
    let pool = setup().await;
    let first = record(&pool, "unison", "line", "[00:01.00]A", None).await;
    let voiced = record(&pool, "unison", "line", "[00:01.00]A", Some(DUET)).await;
    assert_eq!(voiced.id, first.id, "el mismo texto gana sus voces");

    // Releer el `.lrc` sin TTML no las borra.
    let again = record_legacy_observation(
        &pool,
        1,
        "unison",
        None,
        "lrc",
        Some("line"),
        "[00:01.00]A",
        true,
    )
    .await
    .unwrap();
    assert_eq!(again.vocal_ttml.as_deref(), Some(DUET));

    let other = record(&pool, "unison", "line", "[00:01.00]Edited", None).await;
    assert!(other.vocal_ttml.is_none(), "otro texto no las hereda");
}
