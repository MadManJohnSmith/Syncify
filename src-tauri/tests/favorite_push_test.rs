//! L-65 (decisión 1): el corazón va al servicio; si ninguno lo acepta queda
//! como «Local favorite» y la sync no lo deshace. Los servicios son dobles:
//! ninguna cuenta real recibe nada.

use std::sync::{Arc, Mutex};

use sqlx::SqlitePool;
use syncify_tauri_lib::commands::library_actions::{
    run_library_action_with_push, LibraryActionCallback, LibraryActionProgress,
    LibraryActionSummary, LibraryBatchAction, LibrarySelection,
};
use syncify_tauri_lib::commands::{
    perform_get_favorites_counts, perform_push_favorite_sync, perform_search_favorites_tracks,
    perform_set_favorite, push_bulk_favorites, push_favorite_to_active_accounts,
    retry_pending_favorite_pushes, FavoritesFilter,
};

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

/// Pistas 10 y 11 enlazadas a qobuz, 12 solo local; artista 5 enlazado.
async fn seed_tracks() -> SqlitePool {
    let pool = seed().await;
    exec(
        &pool,
        "INSERT INTO tracks (id, title, is_favorite) VALUES (10, 'Zeta', 0), (11, 'Alpha', 0), (12, 'Loose', 0)",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO track_sources (track_id, service_id, service_track_id) VALUES (10, 2, 'qt-10'), (11, 2, 'qt-11')",
    )
    .await;
    exec(
        &pool,
        "INSERT INTO artists (id, name, qobuz_id, is_favorite) VALUES (5, 'Muse', 'qa-5', 0)",
    )
    .await;
    pool
}

async fn exec(pool: &SqlitePool, sql: &'static str) {
    sqlx::query(sql).execute(pool).await.unwrap();
}

async fn flag(pool: &SqlitePool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

#[tokio::test]
async fn pista_y_artista_van_al_servicio() {
    let pool = seed_tracks().await;
    for (kind, id, item) in [("track", 10, "qt-10"), ("artist", 5, "qa-5")] {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let seen = calls.clone();
        let result = perform_set_favorite(&pool, kind, id, true, move |_, _, item, _| {
            seen.lock().unwrap().push(item);
            async { Ok(()) }
        })
        .await
        .unwrap();
        assert_eq!(result.pushed, vec!["qobuz".to_string()], "{kind}");
        assert_eq!(*calls.lock().unwrap(), vec![item.to_string()], "{kind}");
    }
}

#[tokio::test]
async fn el_lote_suma_enviados_fallidos_y_solo_locales() {
    let pool = seed_tracks().await;
    let tally = push_bulk_favorites(
        &pool,
        "track",
        &[10, 11, 12],
        true,
        &|_, _, item, _| async move {
            if item == "qt-11" {
                Err("expired".to_string())
            } else {
                Ok(())
            }
        },
    )
    .await;
    assert_eq!((tally.pushed, tally.failed, tally.local_only), (1, 1, 1));
    assert_eq!(
        flag(&pool, "SELECT COUNT(*) FROM tracks WHERE is_favorite = 1").await,
        3,
        "un fallo no pierde la elección local"
    );
}

#[tokio::test]
async fn el_reintento_manda_lo_pendiente_y_deja_de_recordarlo() {
    let pool = seed_tracks().await;
    perform_set_favorite(&pool, "track", 10, true, |_, _, _, _| async {
        Err("offline".to_string())
    })
    .await
    .unwrap();

    let calls = Arc::new(Mutex::new(Vec::new()));
    let seen = calls.clone();
    let tally = retry_pending_favorite_pushes(&pool, Some("qobuz"), &move |_, _, item, on| {
        seen.lock().unwrap().push((item, on));
        async { Ok(()) }
    })
    .await
    .unwrap();
    assert_eq!(tally.pushed, 1);
    assert_eq!(*calls.lock().unwrap(), vec![("qt-10".to_string(), true)]);
    assert_eq!(
        flag(&pool, "SELECT COUNT(*) FROM favorite_local_overrides").await,
        0
    );
}

#[tokio::test]
async fn un_reintento_que_vuelve_a_fallar_conserva_la_eleccion() {
    let pool = seed_tracks().await;
    let down = |_, _, _, _| async { Err::<(), String>("offline".to_string()) };
    perform_set_favorite(&pool, "track", 10, true, down)
        .await
        .unwrap();
    let tally = retry_pending_favorite_pushes(&pool, None, &down)
        .await
        .unwrap();
    assert_eq!((tally.pushed, tally.failed), (0, 1));
    assert_eq!(
        flag(&pool, "SELECT is_favorite FROM tracks WHERE id = 10").await,
        1
    );
    assert_eq!(
        flag(
            &pool,
            "SELECT COUNT(*) FROM favorite_local_overrides WHERE entity_id = 10"
        )
        .await,
        1
    );
}

#[tokio::test]
async fn cada_cuenta_activa_del_servicio_recibe_el_corazon() {
    let pool = seed().await;
    exec(
        &pool,
        "INSERT INTO accounts (id, service_id, display_name, email, is_active) \
         VALUES (2, 2, 'R', 'r@x', 1), (3, 2, 'S', 's@x', 0)",
    )
    .await;
    let calls = Arc::new(Mutex::new(Vec::new()));
    let seen = calls.clone();
    push_favorite_to_active_accounts(&pool, "qobuz", move |account| {
        seen.lock().unwrap().push(account);
        async { Ok(()) }
    })
    .await
    .unwrap();
    assert_eq!(*calls.lock().unwrap(), vec![1, 2]);
}

/// Un id numérico del servicio no puede acabar en la fila local con ese id.
#[tokio::test]
async fn un_id_numerico_del_servicio_no_marca_la_fila_local_homonima() {
    let pool = seed_tracks().await;
    for kind in ["track", "album", "artist"] {
        for item in ["1", "5", "10"] {
            perform_push_favorite_sync(&pool, 1, 2, "qobuz", kind, item, true)
                .await
                .unwrap();
        }
    }
    assert_eq!(
        flag(
            &pool,
            "SELECT (SELECT COUNT(*) FROM tracks WHERE is_favorite = 1)
                  + (SELECT COUNT(*) FROM albums WHERE is_favorite = 1)
                  + (SELECT COUNT(*) FROM artists WHERE is_favorite = 1)"
        )
        .await,
        0
    );
}

#[tokio::test]
async fn el_corazon_masivo_de_biblioteca_llega_a_los_servicios() {
    let pool = seed_tracks().await;
    let calls = Arc::new(Mutex::new(Vec::new()));
    let seen = calls.clone();
    let summary = run_library_action_with_push(
        &pool,
        LibrarySelection::Ids { ids: vec![10, 12] },
        LibraryBatchAction::SetFavorite {
            favorite: true,
            account_id: None,
        },
        None,
        None,
        &LibraryActionCallback(
            |_: &LibraryActionProgress| {},
            |_: &LibraryActionSummary| {},
        ),
        Some(move |_: String, _: String, item: String, _: bool| {
            seen.lock().unwrap().push(item);
            async { Ok::<(), String>(()) }
        }),
    )
    .await
    .unwrap();
    let tally = summary.favorite_sync.expect("tally");
    assert_eq!((tally.pushed, tally.failed, tally.local_only), (1, 0, 1));
    assert_eq!(*calls.lock().unwrap(), vec!["qt-10".to_string()]);
}

#[tokio::test]
async fn la_busqueda_y_los_totales_abarcan_todos_los_favoritos() {
    let pool = seed_tracks().await;
    exec(&pool, "UPDATE tracks SET is_favorite = 1").await;
    let filter = FavoritesFilter {
        search: Some("alph".to_string()),
        sort: None,
    };
    let found = perform_search_favorites_tracks(&pool, None, Some(0), Some(1), &filter)
        .await
        .unwrap();
    assert_eq!(found.iter().map(|t| t.id).collect::<Vec<_>>(), vec![11]);

    let counts = perform_get_favorites_counts(&pool, None, None, true)
        .await
        .unwrap();
    assert_eq!(counts.tracks, 3);
}
