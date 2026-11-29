//! Apariciones (#77) contra el esquema real: todas las migraciones sobre
//! `:memory:` y, para el upgrade, el migrador truncado en 0124 con datos ya
//! escritos antes de aplicar 0125.

use std::borrow::Cow;
use std::collections::BTreeSet;

use sqlx::migrate::Migrator;
use sqlx::sqlite::SqlitePoolOptions;
use sqlx::{Pool, Sqlite};

use super::*;
use crate::commands::accounts::perform_logout_account;
use crate::commands::auth::upsert_service_account;
use crate::services::library_membership::{
    record_membership, MembershipCollection, MembershipWrite,
};
use crate::services::sync_quarantine::reconcile_playlists;

const MIGRATOR: Migrator = sqlx::migrate!("./migrations");

async fn pool_through(max_version: Option<i64>) -> Pool<Sqlite> {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .expect("pool :memory:");
    let migrator = Migrator {
        migrations: Cow::Owned(
            MIGRATOR
                .iter()
                .filter(|m| max_version.is_none_or(|max| m.version <= max))
                .cloned()
                .collect(),
        ),
        ..Migrator::DEFAULT
    };
    migrator.run(&pool).await.expect("migraciones reales");
    pool
}

async fn migrated_pool() -> Pool<Sqlite> {
    pool_through(None).await
}

async fn seed_account(pool: &Pool<Sqlite>, service: &str, label: &str) -> i64 {
    sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email, credentials_json)
         SELECT id, ?, ?, 'cifrado' FROM services WHERE name = ? RETURNING id",
    )
    .bind(label)
    .bind(format!("{label}@example.test"))
    .bind(service)
    .fetch_one(pool)
    .await
    .expect("cuenta")
}

async fn seed_track(pool: &Pool<Sqlite>, label: &str) -> i64 {
    sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
        .bind(label)
        .fetch_one(pool)
        .await
        .expect("track")
}

/// Playlist remota de la cuenta con su fuente; devuelve (playlist, fuente).
async fn seed_remote_playlist(pool: &Pool<Sqlite>, account_id: i64, remote_id: &str) -> (i64, i64) {
    let playlist_id: i64 = sqlx::query_scalar(
        "INSERT INTO playlists (account_id, service_playlist_id, name) VALUES (?, ?, ?) RETURNING id",
    )
    .bind(account_id)
    .bind(remote_id)
    .bind(format!("Playlist {remote_id}"))
    .fetch_one(pool)
    .await
    .expect("playlist");
    let source_id: i64 = sqlx::query_scalar(
        "INSERT INTO playlist_sources (playlist_id, account_id, service_id, service_playlist_id)
         SELECT ?, id, service_id, ? FROM accounts WHERE id = ? RETURNING id",
    )
    .bind(playlist_id)
    .bind(remote_id)
    .bind(account_id)
    .fetch_one(pool)
    .await
    .expect("fuente de playlist");
    (playlist_id, source_id)
}

async fn record(
    pool: &Pool<Sqlite>,
    account_id: i64,
    remote_id: &str,
    tracks: &[i64],
    complete: bool,
) {
    record_playlist_appearances(pool, account_id, remote_id, tracks, complete)
        .await
        .expect("registro de apariciones");
}

async fn all(pool: &Pool<Sqlite>, track_id: i64) -> Vec<TrackAppearance> {
    list_track_appearances(pool, track_id, None, QuarantineFilter::All)
        .await
        .expect("lectura de apariciones")
}

async fn valid(pool: &Pool<Sqlite>, track_id: i64, service: &str) -> Vec<TrackAppearance> {
    list_valid_appearances(pool, track_id, service)
        .await
        .expect("lectura del enrutado")
}

async fn row_count(pool: &Pool<Sqlite>) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM track_appearances")
        .fetch_one(pool)
        .await
        .expect("recuento")
}

async fn reconcile_pl(pool: &Pool<Sqlite>, account_id: i64, present: &[&str]) {
    let present: BTreeSet<String> = present.iter().map(|v| v.to_string()).collect();
    let mut conn = pool.acquire().await.expect("conexión");
    reconcile_playlists(&mut conn, account_id, &present)
        .await
        .expect("conciliación de playlists");
}

#[tokio::test]
async fn una_pista_en_una_playlist_genera_aparicion_con_cuenta_servicio_y_posicion() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "deezer", "dz1").await;
    let (playlist, _) = seed_remote_playlist(&pool, account, "pl-1").await;
    let first = seed_track(&pool, "uno").await;
    let second = seed_track(&pool, "dos").await;

    record(&pool, account, "pl-1", &[first, second], true).await;

    let seen = all(&pool, second).await;
    assert_eq!(seen.len(), 1);
    let appearance = &seen[0];
    assert_eq!(appearance.track_id, second);
    assert_eq!(appearance.account_id, account);
    assert_eq!(appearance.service_name, "deezer");
    assert_eq!(appearance.playlist_id, playlist);
    assert_eq!(appearance.service_playlist_id, "pl-1");
    assert_eq!(
        appearance.position, 2,
        "posición 1-based en el orden del proveedor"
    );
    assert!(!appearance.first_seen_at.is_empty());
    assert!(!appearance.last_seen_at.is_empty());
    assert_eq!(appearance.quarantine, None);
    assert_eq!(appearance.quarantined_at, None);
    assert_eq!(all(&pool, first).await[0].position, 1);
}

#[tokio::test]
async fn cambiar_la_posicion_actualiza_la_aparicion_sin_duplicarla() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "deezer", "dz1").await;
    seed_remote_playlist(&pool, account, "pl-1").await;
    let first = seed_track(&pool, "uno").await;
    let second = seed_track(&pool, "dos").await;

    record(&pool, account, "pl-1", &[first, second], true).await;
    sqlx::query(
        "UPDATE track_appearances SET first_seen_at = '2020-01-01 00:00:00',
                                      last_seen_at = '2020-01-01 00:00:00'",
    )
    .execute(&pool)
    .await
    .unwrap();

    record(&pool, account, "pl-1", &[second, first], true).await;

    assert_eq!(row_count(&pool).await, 2, "la aparición no se duplica");
    let moved = &all(&pool, first).await[0];
    assert_eq!(moved.position, 2);
    assert_eq!(
        moved.first_seen_at, "2020-01-01 00:00:00",
        "la primera vista se conserva"
    );
    assert_ne!(
        moved.last_seen_at, "2020-01-01 00:00:00",
        "la última vista se refresca"
    );
    assert_eq!(all(&pool, second).await[0].position, 1);
}

#[tokio::test]
async fn una_pista_repetida_es_una_aparicion_con_su_primera_posicion() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "deezer", "dz1").await;
    seed_remote_playlist(&pool, account, "pl-1").await;
    let track = seed_track(&pool, "uno").await;
    let other = seed_track(&pool, "dos").await;

    record(&pool, account, "pl-1", &[other, track, other, track], true).await;

    assert_eq!(row_count(&pool).await, 2);
    assert_eq!(all(&pool, track).await[0].position, 2);
    assert_eq!(all(&pool, other).await[0].position, 1);
}

#[tokio::test]
async fn una_observacion_parcial_registra_lo_nuevo_sin_mover_lo_conocido() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "deezer", "dz1").await;
    seed_remote_playlist(&pool, account, "pl-1").await;
    let first = seed_track(&pool, "uno").await;
    let second = seed_track(&pool, "dos").await;
    let third = seed_track(&pool, "tres").await;

    record(&pool, account, "pl-1", &[first, second], true).await;
    // La primera pista no se pudo resolver: los índices llegan corridos.
    record(&pool, account, "pl-1", &[second, third], false).await;

    assert_eq!(
        all(&pool, second).await[0].position,
        2,
        "posición conocida intacta"
    );
    assert_eq!(
        all(&pool, third).await[0].position,
        2,
        "lo nuevo entra con lo observado"
    );
    assert_eq!(row_count(&pool).await, 3);
}

#[tokio::test]
async fn sin_fuente_de_playlist_no_se_registra_nada() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "deezer", "dz1").await;
    let track = seed_track(&pool, "uno").await;

    record(&pool, account, "desconocida", &[track], true).await;

    assert_eq!(row_count(&pool).await, 0);
}

#[tokio::test]
async fn la_playlist_que_desaparece_pone_la_aparicion_en_cuarentena_y_reaparecer_la_restaura() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "deezer", "dz1").await;
    seed_remote_playlist(&pool, account, "pl-1").await;
    seed_remote_playlist(&pool, account, "pl-2").await;
    let track = seed_track(&pool, "uno").await;
    record(&pool, account, "pl-1", &[track], true).await;
    record(&pool, account, "pl-2", &[track], true).await;

    reconcile_pl(&pool, account, &["pl-2"]).await;

    let listed = all(&pool, track).await;
    assert_eq!(listed.len(), 2, "la evidencia se conserva");
    let gone = listed
        .iter()
        .find(|a| a.service_playlist_id == "pl-1")
        .expect("aparición de pl-1");
    assert_eq!(gone.quarantine, Some(AppearanceQuarantine::PlaylistGone));
    assert!(gone.quarantined_at.is_some(), "la cuarentena lleva fecha");
    let routed = valid(&pool, track, "deezer").await;
    assert_eq!(routed.len(), 1);
    assert_eq!(routed[0].service_playlist_id, "pl-2");
    let quarantined = list_track_appearances(&pool, track, None, QuarantineFilter::Gone)
        .await
        .unwrap();
    assert_eq!(quarantined.len(), 1);
    assert_eq!(quarantined[0].service_playlist_id, "pl-1");

    reconcile_pl(&pool, account, &["pl-1", "pl-2"]).await;

    assert_eq!(
        valid(&pool, track, "deezer").await.len(),
        2,
        "el origen reaparece"
    );
    assert!(all(&pool, track)
        .await
        .iter()
        .all(|a| a.quarantine.is_none()));
}

#[tokio::test]
async fn desvincular_la_cuenta_pone_sus_apariciones_en_cuarentena_y_reautenticar_las_restaura() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "deezer", "dz1").await;
    let sibling = seed_account(&pool, "deezer", "dz2").await;
    seed_remote_playlist(&pool, account, "pl-1").await;
    seed_remote_playlist(&pool, sibling, "pl-9").await;
    let track = seed_track(&pool, "uno").await;
    record(&pool, account, "pl-1", &[track], true).await;
    record(&pool, sibling, "pl-9", &[track], true).await;

    perform_logout_account(&pool, account)
        .await
        .expect("cerrar sesión");

    let unlinked = all(&pool, track)
        .await
        .into_iter()
        .find(|a| a.account_id == account)
        .expect("la evidencia se conserva");
    assert_eq!(
        unlinked.quarantine,
        Some(AppearanceQuarantine::AccountUnlinked)
    );
    assert!(
        unlinked.quarantined_at.is_some(),
        "la cuarentena lleva fecha"
    );
    let routed = valid(&pool, track, "deezer").await;
    assert_eq!(routed.len(), 1, "la hermana sigue contando");
    assert_eq!(routed[0].account_id, sibling);

    let service_id: i64 = sqlx::query_scalar("SELECT service_id FROM accounts WHERE id = ?")
        .bind(account)
        .fetch_one(&pool)
        .await
        .unwrap();
    let reauthenticated = upsert_service_account(
        &pool,
        service_id,
        "dz1",
        Some("dz1@example.test"),
        None,
        "cifrado-nuevo",
        None,
    )
    .await
    .expect("reautenticar");
    assert_eq!(reauthenticated, account, "reautenticar reutiliza la fila");

    let restored = valid(&pool, track, "deezer").await;
    assert_eq!(restored.len(), 2, "el origen reaparece");
}

#[tokio::test]
async fn no_hay_poda_por_antiguedad() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "deezer", "dz1").await;
    seed_remote_playlist(&pool, account, "pl-1").await;
    seed_remote_playlist(&pool, account, "pl-2").await;
    let old = seed_track(&pool, "vieja").await;
    let fresh = seed_track(&pool, "nueva").await;
    record(&pool, account, "pl-1", &[old], true).await;
    sqlx::query(
        "UPDATE track_appearances SET first_seen_at = '2001-01-01 00:00:00',
                                      last_seen_at = '2001-01-01 00:00:00'",
    )
    .execute(&pool)
    .await
    .unwrap();

    // Otras escrituras y una cuarentena con restauración no podan nada.
    record(&pool, account, "pl-2", &[fresh], true).await;
    reconcile_pl(&pool, account, &["pl-2"]).await;
    reconcile_pl(&pool, account, &["pl-1", "pl-2"]).await;

    let ancient = valid(&pool, old, "deezer").await;
    assert_eq!(ancient.len(), 1, "la antigüedad no invalida la evidencia");
    assert_eq!(ancient[0].last_seen_at, "2001-01-01 00:00:00");
    assert_eq!(row_count(&pool).await, 2);
}

#[tokio::test]
async fn el_enrutado_filtra_por_servicio_sin_distinguir_mayusculas() {
    let pool = migrated_pool().await;
    let deezer = seed_account(&pool, "deezer", "dz1").await;
    let qobuz = seed_account(&pool, "qobuz", "qb1").await;
    seed_remote_playlist(&pool, deezer, "dz-pl").await;
    seed_remote_playlist(&pool, qobuz, "qb-pl").await;
    let track = seed_track(&pool, "uno").await;
    record(&pool, deezer, "dz-pl", &[track], true).await;
    record(&pool, qobuz, "qb-pl", &[track], true).await;

    let routed = valid(&pool, track, "Qobuz").await;
    assert_eq!(routed.len(), 1);
    assert_eq!(routed[0].account_id, qobuz);
    assert_eq!(routed[0].service_name, "qobuz");
    assert_eq!(all(&pool, track).await.len(), 2);
}

#[tokio::test]
async fn el_cierre_de_importacion_registra_las_apariciones() {
    let pool = migrated_pool().await;
    let account = seed_account(&pool, "deezer", "dz1").await;
    let (playlist, _) = seed_remote_playlist(&pool, account, "pl-1").await;
    let first = seed_track(&pool, "uno").await;
    let second = seed_track(&pool, "dos").await;
    for (position, track) in [first, second].iter().enumerate() {
        sqlx::query(
            "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
        )
        .bind(playlist)
        .bind(track)
        .bind(position as i64 + 1)
        .execute(&pool)
        .await
        .unwrap();
    }

    crate::services::playlist_canonical::finish_playlist_import(
        &pool,
        playlist,
        false,
        account,
        "pl-1",
        &[first, second],
        &[],
    )
    .await;

    let routed = valid(&pool, second, "deezer").await;
    assert_eq!(routed.len(), 1);
    assert_eq!(routed[0].account_id, account);
    assert_eq!(routed[0].position, 2);
}

#[tokio::test]
async fn el_upgrade_traslada_la_evidencia_ya_observada() {
    let pool = pool_through(Some(124)).await;
    let account = seed_account(&pool, "deezer", "dz1").await;
    let (snap_playlist, _) = seed_remote_playlist(&pool, account, "con-huella").await;
    let (member_playlist, _) = seed_remote_playlist(&pool, account, "sin-huella").await;
    let (_, corrupt_source) = seed_remote_playlist(&pool, account, "corrupta").await;
    let a = seed_track(&pool, "a").await;
    let b = seed_track(&pool, "b").await;
    let c = seed_track(&pool, "c").await;

    // Huella del proveedor (0120): orden b, a, b; una pista inexistente se ignora.
    sqlx::query(
        "UPDATE playlist_sources
         SET provider_track_ids = ?, provider_snapshot_at = '2026-10-01 10:00:00'
         WHERE playlist_id = ?",
    )
    .bind(format!("[{b},{a},{b},999999]"))
    .bind(snap_playlist)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE playlist_sources SET provider_track_ids = 'no-es-json' WHERE id = ?")
        .bind(corrupt_source)
        .execute(&pool)
        .await
        .unwrap();

    // Sin huella: pertenencia de playlist de la cuenta y su fila local.
    sqlx::query("INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, 3)")
        .bind(member_playlist)
        .bind(c)
        .execute(&pool)
        .await
        .unwrap();
    record_membership(
        &pool,
        &MembershipWrite {
            account_id: account,
            track_id: c,
            collection: MembershipCollection::Playlist,
            collection_id: Some(member_playlist),
            provider_item: None,
            added_at: None,
        },
    )
    .await
    .unwrap();

    MIGRATOR.run(&pool).await.expect("upgrade a 0125");

    let snap_b = all(&pool, b).await;
    assert_eq!(snap_b.len(), 1);
    assert_eq!(snap_b[0].service_playlist_id, "con-huella");
    assert_eq!(snap_b[0].position, 1);
    assert_eq!(snap_b[0].first_seen_at, "2026-10-01 10:00:00");
    assert_eq!(all(&pool, a).await[0].position, 2);

    let member_c = all(&pool, c).await;
    assert_eq!(member_c.len(), 1);
    assert_eq!(member_c[0].service_playlist_id, "sin-huella");
    assert_eq!(member_c[0].position, 3);
    assert_eq!(member_c[0].service_name, "deezer");

    assert_eq!(
        row_count(&pool).await,
        3,
        "ni la pista inexistente ni la huella corrupta"
    );
}
