//! Issues #756 y #757 — nuevo orden de prioridad y techos `inherit` de fábrica.
//!
//! Mina de AGENTS: una BD `:memory:` recién migrada no demuestra el upgrade.
//! El fixture aplica las migraciones REALES anteriores a 0139 (con los valores
//! de fábrica antiguos y, en algunos casos, ediciones del usuario) y después
//! la 0139: solo debe cambiar lo que sigue en su valor de fábrica anterior.

use sqlx::{Pool, Sqlite};

const NEW_VERSION: i64 = 139;

async fn pool_before_0139() -> Pool<Sqlite> {
    syncify_tauri_lib::db::test_memory_pool_through(Some(NEW_VERSION - 1), false).await
}

async fn apply_0139(pool: &Pool<Sqlite>) {
    syncify_tauri_lib::db::run_test_migrations_through(pool, None).await;
}

async fn priorities(pool: &Pool<Sqlite>) -> Vec<(String, i64)> {
    sqlx::query_as(
        "SELECT service_name, priority FROM service_preferences ORDER BY priority, service_name",
    )
    .fetch_all(pool)
    .await
    .expect("prioridades")
}

async fn max_qualities(pool: &Pool<Sqlite>) -> Vec<(String, String)> {
    sqlx::query_as(
        "SELECT service_name, max_quality FROM quality_preferences ORDER BY service_name",
    )
    .fetch_all(pool)
    .await
    .expect("calidades")
}

fn pairs(items: &[(&str, i64)]) -> Vec<(String, i64)> {
    items.iter().map(|(n, p)| (n.to_string(), *p)).collect()
}

#[tokio::test]
async fn el_upgrade_reordena_la_prioridad_si_sigue_en_el_orden_de_fabrica_anterior() {
    let pool = pool_before_0139().await;
    assert_eq!(
        priorities(&pool).await,
        pairs(&[
            ("spotify", 1),
            ("qobuz", 2),
            ("tidal", 3),
            ("deezer", 4),
            ("soundcloud", 5)
        ]),
        "semilla previa (fábrica antigua)"
    );

    apply_0139(&pool).await;

    assert_eq!(
        priorities(&pool).await,
        pairs(&[
            ("qobuz", 1),
            ("tidal", 2),
            ("spotify", 3),
            ("deezer", 4),
            ("soundcloud", 5)
        ])
    );
}

#[tokio::test]
async fn el_upgrade_respeta_un_orden_de_prioridad_que_el_usuario_ya_cambio() {
    let pool = pool_before_0139().await;
    // El usuario puso Tidal primero: ya no es el orden de fábrica.
    sqlx::query("UPDATE service_preferences SET priority = CASE service_name WHEN 'tidal' THEN 1 WHEN 'spotify' THEN 2 WHEN 'qobuz' THEN 3 ELSE priority END")
        .execute(&pool)
        .await
        .expect("orden del usuario");
    let before = priorities(&pool).await;

    apply_0139(&pool).await;

    assert_eq!(priorities(&pool).await, before, "no se pisa una elección");
}

#[tokio::test]
async fn el_upgrade_pone_inherit_solo_donde_el_techo_seguia_en_fabrica() {
    let pool = pool_before_0139().await;
    assert_eq!(
        max_qualities(&pool).await,
        vec![
            ("deezer".to_string(), "lossless".to_string()),
            ("qobuz".to_string(), "hires".to_string()),
            ("soundcloud".to_string(), "lossy".to_string()),
            ("spotify".to_string(), "high".to_string()),
            ("tidal".to_string(), "master".to_string()),
        ],
        "semilla previa (fábrica antigua)"
    );
    // Qobuz y Tidal: elección explícita distinta del valor de fábrica anterior.
    sqlx::query(
        "UPDATE quality_preferences SET max_quality = 'lossless' WHERE service_name = 'qobuz'",
    )
    .execute(&pool)
    .await
    .expect("techo de Qobuz");
    sqlx::query("UPDATE quality_preferences SET max_quality = 'hifi' WHERE service_name = 'tidal'")
        .execute(&pool)
        .await
        .expect("techo de Tidal");

    apply_0139(&pool).await;

    assert_eq!(
        max_qualities(&pool).await,
        vec![
            ("deezer".to_string(), "inherit".to_string()),
            ("qobuz".to_string(), "lossless".to_string()),
            ("soundcloud".to_string(), "inherit".to_string()),
            ("spotify".to_string(), "inherit".to_string()),
            ("tidal".to_string(), "hifi".to_string()),
        ]
    );
}
