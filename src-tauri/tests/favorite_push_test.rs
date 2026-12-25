//! L-65 (decisión 1): el corazón va al servicio; si ninguno lo acepta queda
//! como «Local favorite» y la sync no lo deshace. Los servicios son dobles:
//! ninguna cuenta real recibe nada.

use std::sync::{Arc, Mutex};

use sqlx::SqlitePool;
use syncify_tauri_lib::commands::perform_set_favorite;

async fn seed() -> SqlitePool {
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    // Servicio 2 = qobuz por migración; cuenta activa.
    sqlx::query("INSERT INTO accounts (id, service_id, display_name, email, is_active) VALUES (1, 2, 'Q', 'q@x', 1)")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("INSERT INTO albums (id, title, qobuz_id, is_favorite) VALUES (1, 'Linked', 'qb-1', 0), (2, 'Loose', NULL, 0)")
        .execute(&pool)
        .await
        .unwrap();
    pool
}

async fn album_favorite(pool: &SqlitePool, id: i64) -> i64 {
    sqlx::query_scalar("SELECT is_favorite FROM albums WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn el_corazon_va_al_servicio_y_no_queda_decision_local() {
    let pool = seed().await;
    let calls = Arc::new(Mutex::new(Vec::new()));
    let seen = calls.clone();
    let result = perform_set_favorite(&pool, "album", 1, true, move |service, kind, id, on| {
        seen.lock().unwrap().push((service, kind, id, on));
        async { Ok(()) }
    })
    .await
    .unwrap();
    assert_eq!(result.pushed, vec!["qobuz".to_string()]);
    assert!(!result.local_only);
    assert_eq!(
        *calls.lock().unwrap(),
        vec![(
            "qobuz".to_string(),
            "album".to_string(),
            "qb-1".to_string(),
            true
        )]
    );
    assert_eq!(album_favorite(&pool, 1).await, 1);
    let overrides: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM favorite_local_overrides")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(overrides, 0);
}

#[tokio::test]
async fn sin_servicio_queda_local_y_la_sync_no_lo_apaga() {
    let pool = seed().await;
    let result = perform_set_favorite(&pool, "album", 2, true, |_, _, _, _| async { Ok(()) })
        .await
        .unwrap();
    assert!(result.local_only);
    assert_eq!(album_favorite(&pool, 2).await, 1);
    // Una sync que no lo encuentra en el servicio intenta apagarlo.
    sqlx::query("UPDATE albums SET is_favorite = 0 WHERE id = 2")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        album_favorite(&pool, 2).await,
        1,
        "Local favorite sobrevive a la sync"
    );
}

#[tokio::test]
async fn un_off_que_el_servicio_rechaza_se_recuerda_entre_syncs() {
    let pool = seed().await;
    sqlx::query("UPDATE albums SET is_favorite = 1 WHERE id = 1")
        .execute(&pool)
        .await
        .unwrap();
    let result = perform_set_favorite(&pool, "album", 1, false, |_, _, _, _| async {
        Err("network down".to_string())
    })
    .await
    .unwrap();
    assert_eq!(result.failed.len(), 1);
    assert_eq!(album_favorite(&pool, 1).await, 0);
    // La siguiente sync lo trae encendido desde el servicio: se queda apagado.
    sqlx::query("UPDATE albums SET is_favorite = 1 WHERE id = 1")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(album_favorite(&pool, 1).await, 0, "el off local manda");
}
