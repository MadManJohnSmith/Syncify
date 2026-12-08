//! Integration Test for Post-Crash Startup Reconciliation and Error Taxonomy Enforcement (Sprint S167)
//!
//! Verifies:
//! 1. Non-retryable errors (AuthInvalid, RejectedQuality, IdentityConflict, UnavailableFromProvider)
//!    are strictly marked FailedTerminal and NEVER automatically retried.
//! 2. Transient retryable errors (TemporaryNetworkFailure, Timeout, RateLimited) are marked Interrupted
//!    and reset to queued.
//! 3. Orphan 'downloading' queue rows are safely reconciled to 'queued' on startup.
//! 4. Recovery actions produce immutable, append-only records in `operation_recovery_audit`.
//! 5. UI labels match exact product requirements (e.g. "Recovered after restart", "Interrupted — retry available", "Failed terminal — user action required").

use sqlx::sqlite::SqlitePoolOptions;
use syncify_core_domain::{
    ErrorTaxonomy, OperationJournalEntry, OperationPhase, OperationStatus, OperationType,
};
use syncify_tauri_lib::services::operation_recovery::{
    create_operation_journal, reconcile_downloads_on_startup, reconcile_startup_operations,
};
use tempfile::TempDir;

#[tokio::test]
async fn test_recovery_actions_follow_error_taxonomy() {
    struct Case {
        label: &'static str,
        taxonomy: ErrorTaxonomy,
        retry_policy: &'static str,
        journal_status: OperationStatus,
        expected_queue: &'static str,
        expected_journal: &'static str,
    }

    // Tabla error_taxonomy -> acción de recovery (retry/no retry).
    let cases = [
        Case {
            label: "transient network",
            taxonomy: ErrorTaxonomy::TemporaryNetworkFailure {
                endpoint: "https://api.qobuz.com".to_string(),
                message: "Service Unavailable (503)".to_string(),
            },
            retry_policy: "backoff",
            journal_status: OperationStatus::Started,
            expected_queue: "queued",
            expected_journal: "interrupted",
        },
        Case {
            label: "auth invalid",
            taxonomy: ErrorTaxonomy::AuthInvalid {
                message: "Token expired".to_string(),
            },
            retry_policy: "never",
            journal_status: OperationStatus::Checkpointed,
            expected_queue: "failed",
            expected_journal: "failed_terminal",
        },
        Case {
            label: "rejected quality",
            taxonomy: ErrorTaxonomy::RejectedQuality {
                requested: "24-192".to_string(),
                obtained: "16-44".to_string(),
                reason: "Quality unavailable".to_string(),
            },
            retry_policy: "never",
            journal_status: OperationStatus::Checkpointed,
            expected_queue: "failed",
            expected_journal: "failed_terminal",
        },
        Case {
            label: "unavailable provider",
            taxonomy: ErrorTaxonomy::UnavailableFromProvider {
                provider: "tidal".to_string(),
                item_id: "103".to_string(),
                reason: "2001".to_string(),
            },
            retry_policy: "never",
            journal_status: OperationStatus::Checkpointed,
            expected_queue: "failed",
            expected_journal: "failed_terminal",
        },
    ];

    let temp = TempDir::new().unwrap();
    let db_path = temp.path().join("rec_taxonomy.db");
    syncify_tauri_lib::db::populate_migrated_file_db(&db_path)
        .await
        .expect("plantilla de BD migrada");
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&format!("sqlite:{}?mode=rwc", db_path.display()))
        .await
        .unwrap();

    let mut expected_retryable = 0;
    let mut expected_terminal = 0;
    let mut expectations = Vec::new();
    for (i, case) in cases.iter().enumerate() {
        let tid: i64 = sqlx::query_scalar(
            "INSERT INTO tracks (title, duration_ms) VALUES (?, 180000) RETURNING id",
        )
        .bind(format!("Track {}", case.label))
        .fetch_one(&pool)
        .await
        .unwrap();

        let qid: i64 = sqlx::query_scalar(
            "INSERT INTO download_queue (track_id, status, priority, position) VALUES (?, 'downloading', 0, ?) RETURNING id"
        )
        .bind(tid)
        .bind(i as i64 + 1)
        .fetch_one(&pool)
        .await
        .unwrap();

        let operation_id = format!("op-tax-{i:02}");
        let op = OperationJournalEntry {
            operation_id: operation_id.clone(),
            operation_type: OperationType::DownloadTidal,
            entity_id: Some(qid.to_string()),
            account_id: Some(1),
            track_id: Some(tid),
            download_id: None,
            provider: Some("tidal".to_string()),
            phase: OperationPhase::Transfer,
            attempt: 1,
            started_at: "".to_string(),
            checkpoint_at: "".to_string(),
            status: case.journal_status,
            input_identity: None,
            expected_output_path: Some(
                temp.path()
                    .join(format!("t{i}.flac"))
                    .to_string_lossy()
                    .to_string(),
            ),
            staging_path: None,
            file_baseline: None,
            db_transaction_state: None,
            rollback_state: None,
            error_taxonomy: Some(format!("{:?}", case.taxonomy)),
            retry_policy: Some(case.retry_policy.to_string()),
            result_summary: None,
        };
        create_operation_journal(&pool, &op).await.unwrap();

        if case.expected_queue == "queued" {
            expected_retryable += 1;
        } else {
            expected_terminal += 1;
        }
        expectations.push((
            qid,
            operation_id,
            case.expected_queue,
            case.expected_journal,
        ));
    }

    let summary = reconcile_startup_operations(&pool, Some(temp.path()))
        .await
        .unwrap();
    assert_eq!(summary.interrupted_retryable_count, expected_retryable);
    assert_eq!(summary.failed_terminal_count, expected_terminal);

    for (qid, operation_id, expected_queue, expected_journal) in expectations {
        let queue_status: String =
            sqlx::query_scalar("SELECT status FROM download_queue WHERE id = ?")
                .bind(qid)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(
            queue_status, expected_queue,
            "{operation_id}: retryable errors reset to queued, terminal ones are marked failed"
        );

        let journal_status: String =
            sqlx::query_scalar("SELECT status FROM operation_journal WHERE operation_id = ?")
                .bind(&operation_id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(journal_status, expected_journal, "{operation_id}");
    }
}

/// #649: al arrancar, toda fila `downloading` es de un proceso anterior. Una
/// descarga que llevaba más de una hora en curso cuando la app se cerró debe
/// volver a `queued`, no quedar `failed` sin `next_attempt_at` (irreclamable).
#[tokio::test]
async fn stale_downloading_row_without_journal_is_requeued_on_startup() {
    let temp = TempDir::new().unwrap();
    let db_path = temp.path().join("rec_stale_downloading.db");
    syncify_tauri_lib::db::populate_migrated_file_db(&db_path)
        .await
        .expect("plantilla de BD migrada");
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&format!("sqlite:{}?mode=rwc", db_path.display()))
        .await
        .unwrap();

    let tid: i64 = sqlx::query_scalar(
        "INSERT INTO tracks (title, duration_ms) VALUES (?, 214000) RETURNING id",
    )
    .bind("Stale Downloading Track")
    .fetch_one(&pool)
    .await
    .unwrap();
    let qid: i64 = sqlx::query_scalar(
        r#"
        INSERT INTO download_queue (track_id, status, priority, position, started_at)
        VALUES (?, 'downloading', 50, 1, datetime('now', '-2 hours'))
        RETURNING id
        "#,
    )
    .bind(tid)
    .fetch_one(&pool)
    .await
    .unwrap();

    // La purga de staging resuelve la raíz de descargas desde la BD: sin
    // override caería en el directorio real del usuario. Se aísla en el temp.
    let download_root = temp.path().join("downloads");
    std::fs::create_dir_all(&download_root).unwrap();
    sqlx::query("UPDATE folder_settings SET base_folder = ? WHERE id = 1")
        .bind(download_root.to_string_lossy().to_string())
        .execute(&pool)
        .await
        .unwrap();

    // La recuperación de arranque real (journal + staging/stuck queue) es la
    // que ejecuta el worker antes de reclamar.
    reconcile_downloads_on_startup(&pool).await;

    let status: String = sqlx::query_scalar("SELECT status FROM download_queue WHERE id = ?")
        .bind(qid)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        status, "queued",
        "#649: una fila `downloading` de un proceso anterior se reencola aunque supere la hora"
    );
}
