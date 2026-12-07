//! #604 — descargar mientras se sincroniza produce «(code: 5) database is locked».
//!
//! Reproducción sobre una BD SQLite EN FICHERO temporal (no `:memory:`) con el
//! MISMO pool de la app ([`syncify_tauri_lib::db::connect_pool`]: 10 conexiones,
//! WAL y `busy_timeout` de la app en cada conexión).
//!
//! Escenario: una escritura del sync retiene el escritor de SQLite mientras la
//! ruta de encolado de descargas intenta su INSERT. La transacción DEFERRED de
//! `enqueue_candidates` lee primero (snapshot viejo) y escribe después; si el
//! sync confirma en medio, la escalada lectura→escritura falla con
//! `SQLITE_BUSY_SNAPSHOT` (código 5) SIN consultar `busy_timeout` — el patrón
//! documentado en `db::is_sqlite_locked_error` (S195). Con `BEGIN IMMEDIATE`
//! la transacción hace fila en `busy_timeout` desde el principio y el encolado
//! sale bien cuando el sync confirma.

async fn insert_track(pool: &syncify_tauri_lib::db::DbPool, title: &str) -> i64 {
    sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
        .bind(title)
        .fetch_one(pool)
        .await
        .expect("insertar pista")
}

/// #604: un fallo por bloqueo NO acaba como `failed` permanente. La fila
/// reclamada vuelve a `queued` con `next_attempt_at` futuro (el claim la
/// retoma cuando llegue la hora) y el mensaje de usuario nunca muestra el
/// código 5; con un sync en curso el aviso lo nombra explícitamente.
#[tokio::test]
async fn db_lock_failure_requeues_the_row_with_a_clear_message() {
    let pool: syncify_tauri_lib::db::DbPool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool en memoria");
    static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");
    MIGRATOR.run(&pool).await.expect("migraciones");

    // Fixtures con las FK reales del esquema (las migraciones ya siembran
    // servicios, así que IGNORE y luego los ids reales).
    sqlx::query("INSERT OR IGNORE INTO services (name) VALUES ('qobuz')")
        .execute(&pool)
        .await
        .expect("servicio");
    sqlx::query(
        "INSERT OR IGNORE INTO accounts (service_id) \
         SELECT id FROM services WHERE name = 'qobuz'",
    )
    .execute(&pool)
    .await
    .expect("cuenta");
    let track_id = insert_track(&pool, "Pista de prueba").await;
    sqlx::query("INSERT INTO download_queue (id, track_id, status) VALUES (7, ?, 'downloading')")
        .bind(track_id)
        .execute(&pool)
        .await
        .expect("fila reclamada");

    let worker = syncify_tauri_lib::worker::DownloadWorker::new(
        pool.clone(),
        syncify_tauri_lib::worker::DownloadWorkerState::new(1),
    );

    // Sin sync en curso: aviso genérico reintentable, sin código SQLite.
    let message = worker
        .requeue_row_for_db_lock(7)
        .await
        .expect("la fila reclamada se reencola");
    assert!(
        !message.contains("code: 5")
            && !message.contains("código 5")
            && !message.contains("SQLITE"),
        "el mensaje no expone el código SQLite: {message}"
    );
    let (status, error_message, next_attempt): (String, Option<String>, Option<String>) =
        sqlx::query_as(
            "SELECT status, error_message, next_attempt_at FROM download_queue WHERE id = 7",
        )
        .fetch_one(&pool)
        .await
        .expect("leer la fila");
    assert_eq!(status, "queued", "la fila no queda `failed` ni colgada");
    assert_eq!(error_message.as_deref(), Some(message));
    assert!(next_attempt.is_some(), "el claim la retoma más tarde");

    // Con una sincronización en curso el aviso la nombra: «mientras se
    // sincroniza la biblioteca…» y promete reanudación automática.
    sqlx::query(
        "INSERT INTO sync_runs (account_id, service_id, mode, scope, status) \
         SELECT (SELECT id FROM accounts LIMIT 1), \
                (SELECT id FROM services WHERE name = 'qobuz'), \
                'import_only', 'favorites', 'running'",
    )
    .execute(&pool)
    .await
    .expect("corrida de sync viva");
    sqlx::query("UPDATE download_queue SET status = 'downloading' WHERE id = 7")
        .execute(&pool)
        .await
        .expect("fila reclamada otra vez");
    let message = worker
        .requeue_row_for_db_lock(7)
        .await
        .expect("la fila reclamada se reencola");
    assert!(
        message.contains("sincroniza") && message.contains("reanudará"),
        "el aviso con sync activo nombra la sincronización y la reanudación: {message}"
    );
    assert!(
        !message.contains("code: 5") && !message.contains("código 5"),
        "el mensaje con sync activo tampoco expone el código: {message}"
    );

    // La fila ya no estaba `downloading`: no se repite el aviso.
    assert_eq!(worker.requeue_row_for_db_lock(7).await, None);
}
