//! Reconectar una cuenta existente sin duplicar (issue #94, ADR-0007 decisión 13).
//!
//! Al completar un login, la cuenta ya conectada se reconoce primero por
//! `external_user_id` y después por email normalizado: se actualiza y el
//! resultado dice `reconnected` y por qué identidad casó. Un usuario distinto
//! del mismo servicio se añade como cuenta nueva y el resultado dice `added`.
//! La UI lee esos dos campos para explicar cuál de los dos casos ocurrió.

use sqlx::sqlite::SqlitePool;
use syncify_tauri_lib::commands::auth::{
    upsert_service_account_for, upsert_service_account_resolved, AccountLogin, AccountMatch,
};

async fn setup_test_db() -> SqlitePool {
    let _ = syncify_tauri_lib::crypto::init_crypto([94u8; 32]);
    let pool = syncify_tauri_lib::db::test_migrated_memory_pool().await;
    pool
}

async fn service_id(pool: &SqlitePool, name: &str) -> i64 {
    sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
        .bind(name)
        .fetch_one(pool)
        .await
        .expect("service seeded by migrations")
}

async fn account_count(pool: &SqlitePool, service: &str) -> i64 {
    let svc = service_id(pool, service).await;
    sqlx::query_scalar("SELECT COUNT(*) FROM accounts WHERE service_id = ?")
        .bind(svc)
        .fetch_one(pool)
        .await
        .expect("count")
}

async fn stored_credentials(pool: &SqlitePool, account_id: i64) -> String {
    let encrypted: String =
        sqlx::query_scalar("SELECT credentials_json FROM accounts WHERE id = ?")
            .bind(account_id)
            .fetch_one(pool)
            .await
            .expect("credentials");
    encrypted
}

#[tokio::test]
async fn upsert_service_account_resolved_dedupes_by_identity() {
    struct Step {
        name: &'static str,
        email: Option<&'static str>,
        external_user_id: Option<&'static str>,
        credentials: &'static str,
        expected_outcome: &'static str,
        expected_matched_by: Option<AccountMatch>,
        /// `Some(true)`: misma fila que la primera cuenta; `Some(false)`: otra.
        expected_same_account_as_first: Option<bool>,
        expected_first_account_credentials: &'static str,
        expected_account_count: i64,
    }

    // Mismo external_user_id (aunque llegue con espacios) reconecta la fila;
    // un usuario distinto del mismo servicio se añade como cuenta nueva sin
    // pisar las credenciales de la anterior.
    let cases: [(&str, &[Step]); 2] = [
        (
            "tidal",
            &[
                Step {
                    name: "Ana",
                    email: None,
                    external_user_id: Some("tid-1"),
                    credentials: "enc_1",
                    expected_outcome: "added",
                    expected_matched_by: None,
                    expected_same_account_as_first: None,
                    expected_first_account_credentials: "enc_1",
                    expected_account_count: 1,
                },
                Step {
                    name: "Ana",
                    email: None,
                    external_user_id: Some(" tid-1 "),
                    credentials: "enc_2",
                    expected_outcome: "reconnected",
                    expected_matched_by: Some(AccountMatch::ExternalUserId),
                    expected_same_account_as_first: Some(true),
                    expected_first_account_credentials: "enc_2",
                    expected_account_count: 1,
                },
            ],
        ),
        (
            "spotify",
            &[
                Step {
                    name: "Ana",
                    email: Some("ana@example.com"),
                    external_user_id: Some("sp-ana"),
                    credentials: "enc_ana",
                    expected_outcome: "added",
                    expected_matched_by: None,
                    expected_same_account_as_first: None,
                    expected_first_account_credentials: "enc_ana",
                    expected_account_count: 1,
                },
                Step {
                    name: "Bea",
                    email: Some("bea@example.com"),
                    external_user_id: Some("sp-bea"),
                    credentials: "enc_bea",
                    expected_outcome: "added",
                    expected_matched_by: None,
                    expected_same_account_as_first: Some(false),
                    expected_first_account_credentials: "enc_ana",
                    expected_account_count: 2,
                },
            ],
        ),
    ];

    for (service, steps) in cases {
        let pool = setup_test_db().await;
        let svc = service_id(&pool, service).await;
        let mut first_account_id = None;

        for step in steps {
            let res = upsert_service_account_resolved(
                &pool,
                svc,
                step.name,
                step.email,
                step.external_user_id,
                step.credentials,
                None,
            )
            .await
            .unwrap_or_else(|e| panic!("{}: {e}", step.name));

            assert_eq!(res.outcome(), step.expected_outcome, "{}", step.name);
            assert_eq!(res.matched_by, step.expected_matched_by, "{}", step.name);
            match step.expected_same_account_as_first {
                Some(true) => assert_eq!(
                    res.account_id,
                    first_account_id.expect("primera cuenta"),
                    "{}: same row, no duplicate",
                    step.name
                ),
                Some(false) => assert_ne!(
                    res.account_id,
                    first_account_id.expect("primera cuenta"),
                    "{}: cuenta nueva",
                    step.name
                ),
                None => {}
            }

            if first_account_id.is_none() {
                first_account_id = Some(res.account_id);
            }
            assert_eq!(
                stored_credentials(&pool, first_account_id.unwrap()).await,
                step.expected_first_account_credentials,
                "{}: credenciales de la primera cuenta",
                step.name
            );
            assert_eq!(
                account_count(&pool, service).await,
                step.expected_account_count,
                "{}",
                step.name
            );
        }
    }
}

async fn login(
    pool: &sqlx::SqlitePool,
    service: &str,
    email: Option<&str>,
    user: Option<&str>,
    credentials: &str,
    target: Option<i64>,
) -> Result<(i64, Option<AccountMatch>), String> {
    let attempt = AccountLogin {
        service_id: service_id(pool, service).await,
        display_name: "Name",
        email,
        external_user_id: user,
        encrypted_credentials: credentials,
        streaming_entitled: None,
        target_account_id: target,
    };
    upsert_service_account_for(pool, attempt)
        .await
        .map(|r| (r.account_id, r.matched_by))
}

async fn identity(pool: &sqlx::SqlitePool, id: i64) -> (Option<String>, Option<String>) {
    sqlx::query_as("SELECT email, external_user_id FROM accounts WHERE id = ?")
        .bind(id)
        .fetch_one(pool)
        .await
        .expect("identity")
}

/// A lookup that failed must not write one user's tokens over another account.
#[tokio::test]
async fn login_without_identity_never_overwrites_an_identified_account() {
    let pool = setup_test_db().await;
    let (ana, _) = login(&pool, "spotify", None, Some("sp-ana"), "enc_ana", None)
        .await
        .unwrap();

    let (unknown, matched) = login(&pool, "spotify", None, None, "enc_unknown", None)
        .await
        .unwrap();

    assert_ne!(unknown, ana);
    assert_eq!(matched, None);
    assert_eq!(stored_credentials(&pool, ana).await, "enc_ana");

    // With two rows there is no telling which one it is: add another.
    let (third, _) = login(&pool, "spotify", None, None, "enc_third", None)
        .await
        .unwrap();
    assert!(third != ana && third != unknown);
    assert_eq!(stored_credentials(&pool, unknown).await, "enc_unknown");
}

/// Apple Music never says who signed in, so its only row is reused.
#[tokio::test]
async fn apple_music_reuses_its_only_account() {
    let pool = setup_test_db().await;
    let (first, _) = login(&pool, "apple_music", Some("a@x.com"), None, "enc_1", None)
        .await
        .unwrap();
    let (again, matched) = login(&pool, "apple_music", None, None, "enc_2", None)
        .await
        .unwrap();
    assert_eq!(again, first);
    assert_eq!(matched, Some(AccountMatch::NoIdentity));
    assert_eq!(identity(&pool, first).await.0.as_deref(), Some("a@x.com"));
}

#[tokio::test]
async fn a_relogin_keeps_the_identity_it_did_not_bring() {
    let pool = setup_test_db().await;
    let (account, _) = login(&pool, "qobuz", Some("a@x.com"), Some("12345"), "e1", None)
        .await
        .unwrap();

    login(&pool, "qobuz", Some("a@x.com"), None, "e2", None)
        .await
        .unwrap();
    assert_eq!(identity(&pool, account).await.1.as_deref(), Some("12345"));

    login(&pool, "qobuz", None, Some("12345"), "e3", None)
        .await
        .unwrap();
    assert_eq!(identity(&pool, account).await.0.as_deref(), Some("a@x.com"));
}

#[tokio::test]
async fn reconnecting_an_account_writes_that_row_or_nothing() {
    let pool = setup_test_db().await;
    let (older, _) = login(&pool, "deezer", Some("a@x.com"), None, "enc_a", None)
        .await
        .unwrap();
    let (newer, _) = login(&pool, "deezer", Some("b@x.com"), None, "enc_b", None)
        .await
        .unwrap();

    // No identity: the chosen row, not the newest.
    let (row, matched) = login(&pool, "deezer", None, None, "enc_a2", Some(older))
        .await
        .unwrap();
    assert_eq!(row, older);
    assert_eq!(matched, Some(AccountMatch::SelectedAccount));
    assert_eq!(stored_credentials(&pool, older).await, "enc_a2");
    assert_eq!(stored_credentials(&pool, newer).await, "enc_b");

    // Someone else's sign-in is refused and changes nothing.
    for email in ["b@x.com", "c@x.com"] {
        let error = login(&pool, "deezer", Some(email), None, "enc_x", Some(older))
            .await
            .expect_err("different user");
        assert!(error.contains("different user"), "{error}");
    }
    assert_eq!(stored_credentials(&pool, older).await, "enc_a2");
    assert_eq!(stored_credentials(&pool, newer).await, "enc_b");
    assert_eq!(account_count(&pool, "deezer").await, 2);
}
