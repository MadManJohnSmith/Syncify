//! Contrato de recuperación de la cola al reabrir (ADR-0022, recorrido 6 de la
//! checklist de salida de beta): lo que quedó `downloading` en una sesión
//! interrumpida vuelve a `queued` con espera escalonada, y los estados
//! terminales no se tocan. Recuperar dos veces no cambia nada.
//!
//! Es observable, no de cableado: solo mira las columnas que ve el usuario de
//! la cola (estado, `started_at`, `next_attempt_at`) en una BD migrada real.

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::download::recover_interrupted_jobs;
use tempfile::TempDir;

async fn migrated_pool() -> (TempDir, SqlitePool) {
    let temp = TempDir::new().unwrap();
    let db_path = temp.path().join("queue_recovery.db");
    syncify_tauri_lib::db::populate_migrated_file_db(&db_path)
        .await
        .expect("plantilla de BD migrada");
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&format!("sqlite:{}?mode=rwc", db_path.display()))
        .await
        .unwrap();
    (temp, pool)
}

async fn track(pool: &SqlitePool, title: &str) -> i64 {
    sqlx::query_scalar("INSERT INTO tracks (title, duration_ms) VALUES (?, 180000) RETURNING id")
        .bind(title)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn queue_row(
    pool: &SqlitePool,
    track_id: i64,
    status: &str,
    started_at: Option<&str>,
    next_attempt_at: Option<&str>,
) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO download_queue (track_id, status, priority, position, started_at, next_attempt_at) \
         VALUES (?, ?, 0, 0, ?, ?) RETURNING id",
    )
    .bind(track_id)
    .bind(status)
    .bind(started_at)
    .bind(next_attempt_at)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn status_of(pool: &SqlitePool, id: i64) -> String {
    sqlx::query_scalar("SELECT status FROM download_queue WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn count(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM download_queue")
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn reopening_requeues_interrupted_downloads_and_keeps_terminal_states() {
    let (_temp, pool) = migrated_pool().await;

    let mut interrupted = Vec::new();
    for n in 1..=3 {
        let tid = track(&pool, &format!("Interrupted {n}")).await;
        interrupted
            .push(queue_row(&pool, tid, "downloading", Some("2026-12-01 10:00:00"), None).await);
    }
    let failed_next = "2035-01-01 00:00:00";
    let failed_track = track(&pool, "Already failed").await;
    let failed = queue_row(&pool, failed_track, "failed", None, Some(failed_next)).await;
    let cancelled_track = track(&pool, "User cancelled").await;
    let cancelled = queue_row(&pool, cancelled_track, "cancelled", None, None).await;
    let complete_track = track(&pool, "Already done").await;
    let complete = queue_row(&pool, complete_track, "complete", None, None).await;
    let total_before = count(&pool).await;

    let recovered = recover_interrupted_jobs(&pool).await;

    assert_eq!(recovered, 3, "solo se reencolan las filas interrumpidas");
    let mut waits = Vec::new();
    for id in &interrupted {
        let (status, started, wait): (String, Option<String>, Option<String>) = sqlx::query_as(
            "SELECT status, started_at, next_attempt_at FROM download_queue WHERE id = ?",
        )
        .bind(id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(status, "queued", "la fila interrumpida vuelve a la cola");
        assert_eq!(
            started, None,
            "el claim anterior no sobrevive a la recuperación"
        );
        waits.push(wait.expect("la fila reencolada tiene espera escalonada"));
    }
    assert!(
        waits.windows(2).all(|pair| pair[0] <= pair[1]),
        "el escalonado por puesto no debe retroceder: {waits:?}"
    );

    assert_eq!(
        status_of(&pool, failed).await,
        "failed",
        "un fallo programado no se reintenta solo"
    );
    let kept_next: Option<String> =
        sqlx::query_scalar("SELECT next_attempt_at FROM download_queue WHERE id = ?")
            .bind(failed)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        kept_next.as_deref(),
        Some(failed_next),
        "el backoff del fallo se conserva"
    );
    assert_eq!(
        status_of(&pool, cancelled).await,
        "cancelled",
        "una cancelación del usuario sigue cancelada"
    );
    assert_eq!(
        status_of(&pool, complete).await,
        "complete",
        "una descarga terminada no se reencola"
    );
    assert_eq!(
        count(&pool).await,
        total_before,
        "la recuperación no crea ni borra filas"
    );

    assert_eq!(
        recover_interrupted_jobs(&pool).await,
        0,
        "la segunda recuperación no tiene nada que hacer"
    );
    assert_eq!(
        count(&pool).await,
        total_before,
        "la segunda recuperación no crea ni borra filas"
    );
    for id in &interrupted {
        assert_eq!(
            status_of(&pool, *id).await,
            "queued",
            "la segunda recuperación no reabre lo ya reencolado"
        );
    }
}
