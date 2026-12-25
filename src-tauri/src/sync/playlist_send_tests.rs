//! Envío confirmado de playlists (#888) contra el esquema real y un servicio en
//! memoria: ninguna prueba abre un socket ni escribe en una cuenta.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use sqlx::SqlitePool;

use super::*;
use crate::services::playlist_canonical::{
    apply_provider_playlist_membership, read_playlist_track_ids,
};
use crate::services::playlist_push::{
    enqueue_after_local_save, get_push_state, is_orphan_error, PushStatus,
};
use crate::sync::playlist_write::{
    FakePlaylistWriteProvider, PlaylistWriteCapabilities, PlaylistWriteProvider,
};

/// Servicio falso con catálogo: `catalog` responde por título.
struct FakeService {
    playlists: FakePlaylistWriteProvider,
    catalog: HashMap<String, Result<TrackMatch, String>>,
    searches: AtomicUsize,
    /// Pistas que el servicio omite sin decirlo.
    skipped: Vec<String>,
    /// Pista que el usuario añade a la playlist mientras el envío escribe.
    edit_during_add: Option<(SqlitePool, i64, i64)>,
    /// SQL de otro proceso que se ejecuta mientras se lee el servicio.
    on_read: Option<(SqlitePool, String)>,
}

impl FakeService {
    fn new() -> Self {
        Self::with(FakePlaylistWriteProvider::new())
    }

    fn with(playlists: FakePlaylistWriteProvider) -> Self {
        Self {
            playlists,
            catalog: HashMap::new(),
            searches: AtomicUsize::new(0),
            skipped: Vec::new(),
            edit_during_add: None,
            on_read: None,
        }
    }

    fn offering(mut self, title: &str, id: &str, matched_by: MatchedBy) -> Self {
        self.catalog.insert(
            title.to_string(),
            Ok(TrackMatch {
                service_track_id: id.to_string(),
                matched_by,
            }),
        );
        self
    }

    fn remote_tracks(&self, playlist_id: &str) -> Vec<String> {
        self.playlists
            .playlist(playlist_id)
            .expect("playlist en el servicio")
            .items
            .into_iter()
            .map(|item| item.track_id)
            .collect()
    }

    fn writes(&self) -> Vec<PlaylistWriteOperation> {
        self.playlists
            .calls()
            .iter()
            .map(PlaylistWriteRequest::operation)
            .collect()
    }
}

impl PlaylistWriteProvider for FakeService {
    fn service_name(&self) -> &'static str {
        "fake"
    }
    fn capabilities(&self) -> PlaylistWriteCapabilities {
        self.playlists.capabilities()
    }
    async fn create_playlist(
        &self,
        name: String,
        description: String,
    ) -> Result<String, PlaylistWriteError> {
        self.playlists.create_playlist(name, description).await
    }
    async fn add_tracks(&self, id: String, tracks: Vec<String>) -> Result<(), PlaylistWriteError> {
        if let Some((db, playlist, track)) = &self.edit_during_add {
            sqlx::query(
                "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, 99)",
            )
            .bind(playlist)
            .bind(track)
            .execute(db)
            .await
            .expect("edición simultánea");
            enqueue_after_local_save(db, *playlist, None)
                .await
                .expect("aviso");
        }
        let kept: Vec<String> = tracks
            .into_iter()
            .filter(|track| !self.skipped.contains(track))
            .collect();
        if kept.is_empty() {
            return Ok(());
        }
        self.playlists.add_tracks(id, kept).await
    }
    async fn update_playlist(
        &self,
        id: String,
        name: Option<String>,
        description: Option<String>,
    ) -> Result<(), PlaylistWriteError> {
        self.playlists.update_playlist(id, name, description).await
    }
}

impl PlaylistReader for FakeService {
    async fn read_playlist(&self, id: String) -> Result<RemotePlaylist, PlaylistWriteError> {
        if let Some((db, sql)) = &self.on_read {
            sqlx::raw_sql(sql)
                .execute(db)
                .await
                .expect("cambio simultáneo");
        }
        self.playlists.read_playlist(id).await
    }
}

impl PlaylistSendProvider for FakeService {
    async fn find_track(&self, track: SendTrack) -> Result<Option<TrackMatch>, String> {
        self.searches.fetch_add(1, Ordering::SeqCst);
        self.catalog.get(&track.title).cloned().transpose()
    }
}

struct Fixture {
    db: SqlitePool,
    /// Cuenta del servicio falso al que se envía.
    account: i64,
    service: i64,
}

impl Fixture {
    async fn new() -> Self {
        let db = crate::db::test_migrated_memory_pool().await;
        let (service, account) = seed_account(&db, "fake").await;
        Self {
            db,
            account,
            service,
        }
    }

    /// Pista local; con `id`, la biblioteca la conoce en el servicio.
    async fn track(&self, title: &str, id: Option<&str>) -> i64 {
        let track: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES (?) RETURNING id")
            .bind(title)
            .fetch_one(&self.db)
            .await
            .expect("pista");
        if let Some(id) = id {
            sqlx::query(
                "INSERT INTO track_sources (track_id, service_id, service_track_id)
                 VALUES (?, ?, ?)",
            )
            .bind(track)
            .bind(self.service)
            .bind(id)
            .execute(&self.db)
            .await
            .expect("fuente de pista");
        }
        track
    }

    async fn local_playlist(&self, name: &str, tracks: &[i64]) -> i64 {
        let playlist: i64 = sqlx::query_scalar(
            "INSERT INTO playlists (account_id, local_uuid, name) VALUES (NULL, ?, ?)
             RETURNING id",
        )
        .bind(format!("uuid-{name}"))
        .bind(name)
        .fetch_one(&self.db)
        .await
        .expect("playlist local");
        self.set_tracks(playlist, tracks).await;
        playlist
    }

    /// Playlist importada de `account`, con la huella de su último sync.
    async fn imported_playlist(
        &self,
        account: i64,
        remote_id: &str,
        name: &str,
        tracks: &[i64],
        conflict_mode: &str,
    ) -> i64 {
        let playlist: i64 = sqlx::query_scalar(
            "INSERT INTO playlists (account_id, service_playlist_id, name, conflict_mode)
             VALUES (?, ?, ?, ?) RETURNING id",
        )
        .bind(account)
        .bind(remote_id)
        .bind(name)
        .bind(conflict_mode)
        .fetch_one(&self.db)
        .await
        .expect("playlist importada");
        self.set_tracks(playlist, tracks).await;
        sqlx::query(
            "INSERT INTO playlist_sources
                 (playlist_id, account_id, service_id, service_playlist_id,
                  provider_name, provider_track_ids)
             SELECT ?, id, service_id, ?, ?, ? FROM accounts WHERE id = ?",
        )
        .bind(playlist)
        .bind(remote_id)
        .bind(name)
        .bind(serde_json::to_string(tracks).expect("huella"))
        .bind(account)
        .execute(&self.db)
        .await
        .expect("fuente");
        playlist
    }

    async fn set_tracks(&self, playlist: i64, tracks: &[i64]) {
        sqlx::query("DELETE FROM playlist_tracks WHERE playlist_id = ?")
            .bind(playlist)
            .execute(&self.db)
            .await
            .expect("vaciar");
        for (position, track) in tracks.iter().enumerate() {
            sqlx::query(
                "INSERT INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)",
            )
            .bind(playlist)
            .bind(track)
            .bind(position as i64)
            .execute(&self.db)
            .await
            .expect("pertenencia");
        }
    }

    async fn plan(&self, service: &FakeService, playlist: i64) -> Result<PlaylistSendPlan, String> {
        prepare_playlist_send(
            &self.db,
            service,
            playlist,
            self.account,
            |_, _| {},
            || false,
        )
        .await
    }

    async fn send(&self, service: &FakeService, playlist: i64) -> PlaylistSendResult {
        let plan = self.plan(service, playlist).await.expect("vista previa");
        execute_playlist_send(&self.db, service, &plan)
            .await
            .expect("envío")
    }

    async fn status(&self, playlist: i64) -> PushStatus {
        get_push_state(&self.db, playlist, self.account)
            .await
            .expect("lectura")
            .expect("estado")
            .status_kind()
    }

    async fn sources(&self, playlist: i64) -> Vec<(i64, String)> {
        sqlx::query_as(
            "SELECT account_id, service_playlist_id FROM playlist_sources WHERE playlist_id = ?",
        )
        .bind(playlist)
        .fetch_all(&self.db)
        .await
        .expect("fuentes")
    }
}

async fn seed_account(db: &SqlitePool, service_name: &str) -> (i64, i64) {
    sqlx::query("INSERT OR IGNORE INTO services (name) VALUES (?)")
        .bind(service_name)
        .execute(db)
        .await
        .expect("servicio");
    let service: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
        .bind(service_name)
        .fetch_one(db)
        .await
        .expect("id del servicio");
    let account: i64 = sqlx::query_scalar(
        "INSERT INTO accounts (service_id, display_name, email) VALUES (?, 'Main', ?) RETURNING id",
    )
    .bind(service)
    .bind(format!("{service_name}@example.test"))
    .fetch_one(db)
    .await
    .expect("cuenta");
    (service, account)
}

fn titles(tracks: &[UnmatchedTrack]) -> Vec<&str> {
    tracks
        .iter()
        .map(|item| item.track.title.as_str())
        .collect()
}

#[tokio::test]
async fn the_preview_writes_nothing_anywhere() {
    let f = Fixture::new().await;
    let service = FakeService::new().offering("Found", "20", MatchedBy::Isrc);
    let a = f.track("Known", Some("10")).await;
    let b = f.track("Found", None).await;
    let c = f.track("Missing", None).await;
    let playlist = f.local_playlist("Mix", &[a, b, c]).await;

    let plan = f.plan(&service, playlist).await.expect("vista previa");

    assert_eq!(
        plan.destination,
        SendDestination::Create {
            replaces_missing: false
        }
    );
    assert_eq!(
        plan.to_add
            .iter()
            .map(|item| (item.found.service_track_id.as_str(), item.found.matched_by))
            .collect::<Vec<_>>(),
        vec![("10", MatchedBy::Library), ("20", MatchedBy::Isrc)]
    );
    assert_eq!(titles(&plan.unmatched), vec!["Missing"]);
    assert!(service.writes().is_empty(), "nada llegó al servicio");
    let sends: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM playlist_sends")
        .fetch_one(&f.db)
        .await
        .unwrap();
    assert_eq!(sends, 0, "nada quedó apuntado");
    assert!(f.sources(playlist).await.is_empty());
}

#[tokio::test]
async fn sending_a_local_playlist_creates_it_once_and_later_adds_only_what_is_new() {
    let f = Fixture::new().await;
    let service = FakeService::new().offering("B", "20", MatchedBy::Metadata);
    let a = f.track("A", Some("10")).await;
    let b = f.track("B", None).await;
    let playlist = f.local_playlist("Mix", &[a, b, a]).await;

    let sent = f.send(&service, playlist).await;
    assert!(sent.created);
    assert_eq!((sent.added, sent.requested), (3, 3));
    assert_eq!(sent.remote_total, Some(sent.expected_total));
    // El orden y la repetición se conservan.
    assert_eq!(
        service.remote_tracks("fake-playlist-1"),
        vec!["10", "20", "10"]
    );
    assert_eq!(f.status(playlist).await, PushStatus::Synced);
    assert_eq!(
        f.sources(playlist).await,
        vec![(f.account, "fake-playlist-1".to_string())]
    );

    // Sin cambios no hay nada que enviar ni que volver a buscar.
    let searches = service.searches.load(Ordering::SeqCst);
    let again = f
        .plan(&service, playlist)
        .await
        .expect("segunda vista previa");
    assert!(!again.has_changes());
    assert_eq!(again.already_there, 3);
    assert_eq!(service.searches.load(Ordering::SeqCst), searches);

    let c = f.track("C", Some("30")).await;
    f.set_tracks(playlist, &[c, a, b, a]).await;
    let delta = f.send(&service, playlist).await;
    assert!(!delta.created);
    assert_eq!(delta.added, 1);
    assert_eq!(
        service.remote_tracks("fake-playlist-1"),
        vec!["10", "20", "10", "30"]
    );
    assert_eq!(service.playlists.playlist_count(), 1, "no se duplicó");
}

/// El sync que viene después de enviar no debe cambiar la playlist local por su
/// copia, aunque la copia tenga menos pistas u otras ediciones.
#[tokio::test]
async fn the_next_sync_keeps_the_local_playlist_as_the_original() {
    let f = Fixture::new().await;
    let service = FakeService::new();
    let a = f.track("A", Some("10")).await;
    let missing = f.track("Only here", None).await;
    let playlist = f.local_playlist("Mix", &[a, missing]).await;
    let sent = f.send(&service, playlist).await;
    assert_eq!((sent.added, sent.not_found), (1, 1));

    let other_edition = f.track("A (other edition)", Some("11")).await;
    apply_provider_playlist_membership(
        &f.db,
        playlist,
        f.account,
        "fake-playlist-1",
        &[other_edition],
    )
    .await
    .expect("pull");
    assert_eq!(
        read_playlist_track_ids(&f.db, playlist).await.unwrap(),
        vec![a, missing]
    );
}

#[tokio::test]
async fn an_imported_playlist_goes_to_another_account_without_becoming_its_source() {
    let f = Fixture::new().await;
    let service = FakeService::new();
    let (_, origin) = seed_account(&f.db, "origin").await;
    let a = f.track("A", Some("10")).await;
    let playlist = f
        .imported_playlist(origin, "remote-1", "Mix", &[a], "gana_proveedor")
        .await;

    let sent = f.send(&service, playlist).await;
    assert!(sent.created);
    assert_eq!(
        f.sources(playlist).await,
        vec![(origin, "remote-1".to_string())],
        "la copia no se apunta como fuente: el sync la usaría para pisar la original"
    );
    let mode: String = sqlx::query_scalar("SELECT conflict_mode FROM playlists WHERE id = ?")
        .bind(playlist)
        .fetch_one(&f.db)
        .await
        .unwrap();
    assert_eq!(
        mode, "gana_proveedor",
        "su relación con el origen no cambia"
    );

    let b = f.track("B", Some("20")).await;
    f.set_tracks(playlist, &[a, b]).await;
    enqueue_after_local_save(&f.db, playlist, None)
        .await
        .expect("guardado");
    assert_eq!(f.status(playlist).await, PushStatus::Pending);
    assert_eq!(service.writes().len(), 2, "guardar no envía nada");

    let delta = f.send(&service, playlist).await;
    assert_eq!((delta.created, delta.added), (false, 1));
    assert_eq!(service.remote_tracks("fake-playlist-1"), vec!["10", "20"]);
}

#[tokio::test]
async fn a_playlist_that_follows_its_service_has_nothing_of_its_own_to_send() {
    let f = Fixture::new().await;
    let service = FakeService::new();
    service.playlists.seed_playlist("remote-1", "Mix", &["10"]);
    let a = f.track("A", Some("10")).await;
    let playlist = f
        .imported_playlist(f.account, "remote-1", "Mix", &[a], "gana_proveedor")
        .await;

    let error = f.plan(&service, playlist).await.expect_err("solo lectura");
    assert!(error.contains("Conflict mode"), "{error}");
}

#[tokio::test]
async fn the_preview_reads_the_service_and_reports_differences_without_undoing_them() {
    let f = Fixture::new().await;
    let service = FakeService::with(
        FakePlaylistWriteProvider::new().with_capabilities(PlaylistWriteCapabilities::CREATE_ADD),
    );
    let a = f.track("A", Some("10")).await;
    let b = f.track("B", Some("20")).await;
    let playlist = f
        .imported_playlist(f.account, "remote-1", "Mix", &[a, b], "editable")
        .await;
    // Desde el último sync, en el servicio quitaron B y añadieron otra.
    service
        .playlists
        .seed_playlist("remote-1", "Mix", &["10", "99"]);
    let c = f.track("C", Some("30")).await;
    f.set_tracks(playlist, &[a, b, c]).await;
    sqlx::query("UPDATE playlists SET name = 'Mix 2' WHERE id = ?")
        .bind(playlist)
        .execute(&f.db)
        .await
        .unwrap();

    let plan = f.plan(&service, playlist).await.expect("vista previa");
    assert_eq!(plan.already_there, 1);
    assert_eq!(plan.only_on_service, 1);
    assert_eq!(plan.removed_on_service, 1, "B no se le devuelve");
    assert_eq!(plan.to_add.len(), 1);
    assert!(!plan.rename && plan.name_stays, "este servicio no renombra");

    let result = execute_playlist_send(&f.db, &service, &plan).await.unwrap();
    assert_eq!(result.error, None);
    assert_eq!(service.remote_tracks("remote-1"), vec!["10", "99", "30"]);
    assert_eq!(service.writes(), vec![PlaylistWriteOperation::AddTracks]);
}

#[tokio::test]
async fn a_rename_travels_only_when_it_was_made_in_syncify() {
    let f = Fixture::new().await;
    let service = FakeService::new();
    let a = f.track("A", Some("10")).await;
    let playlist = f
        .imported_playlist(f.account, "remote-1", "Mix", &[a], "editable")
        .await;
    service
        .playlists
        .seed_playlist("remote-1", "Renamed there", &["10"]);
    assert!(!f.plan(&service, playlist).await.unwrap().has_changes());

    sqlx::query("UPDATE playlists SET name = 'Renamed here' WHERE id = ?")
        .bind(playlist)
        .execute(&f.db)
        .await
        .unwrap();
    let result = f.send(&service, playlist).await;
    assert!(result.renamed);
    assert_eq!(
        service.playlists.playlist("remote-1").unwrap().name,
        "Renamed here"
    );
    assert!(!f.plan(&service, playlist).await.unwrap().has_changes());
}

#[tokio::test]
async fn a_change_after_the_preview_stops_the_send() {
    let f = Fixture::new().await;
    let service = FakeService::new();
    let a = f.track("A", Some("10")).await;
    let b = f.track("B", Some("20")).await;
    let playlist = f.local_playlist("Mix", &[a]).await;
    let plan = f.plan(&service, playlist).await.unwrap();
    f.set_tracks(playlist, &[a, b]).await;

    let error = execute_playlist_send(&f.db, &service, &plan)
        .await
        .expect_err("la confirmación era para otra lista");
    assert!(error.contains("changed after the preview"), "{error}");
    assert!(service.writes().is_empty());
}

/// Un timeout al añadir pudo escribir a medias: el siguiente envío lee lo que
/// hay y completa, sin crear otra playlist ni repetir pistas.
#[tokio::test]
async fn after_an_ambiguous_failure_the_next_send_completes_without_duplicates() {
    let f = Fixture::new().await;
    let service = FakeService::with(FakePlaylistWriteProvider::new().with_failure(
        PlaylistWriteOperation::AddTracks,
        PlaylistWriteErrorKind::Timeout,
    ));
    let a = f.track("A", Some("10")).await;
    let b = f.track("B", Some("20")).await;
    let playlist = f.local_playlist("Mix", &[a, b]).await;

    let failed = f.send(&service, playlist).await;
    assert!(failed.created && failed.added == 0);
    assert!(failed.error.unwrap().contains("may have saved part of it"));
    assert_eq!(f.status(playlist).await, PushStatus::Error);

    // El servicio sí había guardado la primera pista.
    service
        .playlists
        .seed_playlist("fake-playlist-1", "Mix", &["10"]);
    let result = f.send(&service, playlist).await;
    assert!(!result.created);
    assert_eq!(result.added, 1);
    assert_eq!(service.remote_tracks("fake-playlist-1"), vec!["10", "20"]);
    assert_eq!(f.status(playlist).await, PushStatus::Synced);
}

#[tokio::test]
async fn a_copy_deleted_on_the_service_is_announced_and_created_again() {
    let f = Fixture::new().await;
    let service = FakeService::new();
    let a = f.track("A", Some("10")).await;
    let playlist = f.local_playlist("Mix", &[a]).await;
    f.send(&service, playlist).await;
    service.playlists.drop_playlist("fake-playlist-1");

    let plan = f.plan(&service, playlist).await.unwrap();
    assert_eq!(
        plan.destination,
        SendDestination::Create {
            replaces_missing: true
        }
    );
    let result = execute_playlist_send(&f.db, &service, &plan).await.unwrap();
    assert!(result.created);
    assert_eq!(
        f.sources(playlist).await,
        vec![(f.account, "fake-playlist-2".to_string())],
        "el enlace apunta a la nueva"
    );
    let state = get_push_state(&f.db, playlist, f.account)
        .await
        .unwrap()
        .unwrap();
    assert!(!is_orphan_error(state.last_error.as_deref()));
}

/// La misma lista importada desde las dos cuentas es una sola canónica: enviar
/// la de Spotify a Qobuz no debe crear una segunda copia en Qobuz.
#[tokio::test]
async fn the_same_playlist_already_in_the_account_is_reused() {
    let f = Fixture::new().await;
    let service = FakeService::new();
    let (_, origin) = seed_account(&f.db, "origin").await;
    let a = f.track("A", Some("10")).await;
    let here = f
        .imported_playlist(origin, "remote-1", "Mix", &[a], "gana_proveedor")
        .await;
    let there = f
        .imported_playlist(f.account, "remote-2", "Mix", &[a], "gana_proveedor")
        .await;
    service.playlists.seed_playlist("remote-2", "Mix", &["10"]);
    let canonical: i64 = sqlx::query_scalar(
        "INSERT INTO playlist_canonicals (normalized_name, content_hash, track_count)
         VALUES ('mix', printf('%064d', 1), 1) RETURNING id",
    )
    .fetch_one(&f.db)
    .await
    .expect("canónica");
    for playlist in [here, there] {
        sqlx::query(
            "INSERT INTO playlist_canonical_members (canonical_id, playlist_id) VALUES (?, ?)",
        )
        .bind(canonical)
        .bind(playlist)
        .execute(&f.db)
        .await
        .expect("miembro");
    }

    let plan = f.plan(&service, here).await.unwrap();
    assert!(!plan.has_changes());
    assert_eq!(plan.already_there, 1);

    // Sin ese grupo son dos listas distintas: se avisa del nombre repetido.
    sqlx::query("DELETE FROM playlist_canonical_members")
        .execute(&f.db)
        .await
        .unwrap();
    assert!(f.plan(&service, here).await.unwrap().same_name_exists);
}

#[tokio::test]
async fn a_failed_search_is_not_reported_as_missing_and_progress_reaches_the_end() {
    let f = Fixture::new().await;
    let mut service = FakeService::new();
    service
        .catalog
        .insert("Broken".into(), Err("ISRC search failed: 503".into()));
    let a = f.track("Broken", None).await;
    let b = f.track("Absent", None).await;
    let playlist = f.local_playlist("Mix", &[a, b, a]).await;

    let progress = Mutex::new(Vec::new());
    let plan = prepare_playlist_send(
        &f.db,
        &service,
        playlist,
        f.account,
        |done, total| progress.lock().unwrap().push((done, total)),
        || false,
    )
    .await
    .unwrap();
    assert_eq!(
        plan.unmatched
            .iter()
            .map(|item| item.error.is_some())
            .collect::<Vec<_>>(),
        vec![true, false, true]
    );
    assert_eq!(*progress.lock().unwrap(), vec![(0, 2), (1, 2), (2, 2)]);
    assert!(!plan.has_changes(), "una playlist vacía no se crea");

    let cancelled = prepare_playlist_send(&f.db, &service, playlist, f.account, |_, _| {}, || true)
        .await
        .expect_err("cancelada");
    assert!(cancelled.contains("cancelled"));
}

#[tokio::test]
async fn long_playlists_travel_in_chunks_and_keep_what_arrived() {
    let f = Fixture::new().await;
    let service = FakeService::new();
    let mut tracks = Vec::new();
    for n in 0..150 {
        tracks.push(f.track(&format!("T{n}"), Some(&n.to_string())).await);
    }
    let playlist = f.local_playlist("Long", &tracks).await;
    let result = f.send(&service, playlist).await;
    assert_eq!((result.added, result.remote_total), (150, Some(150)));
    assert_eq!(
        service.writes(),
        vec![
            PlaylistWriteOperation::Create,
            PlaylistWriteOperation::AddTracks,
            PlaylistWriteOperation::AddTracks
        ]
    );
}

/// Un mix de Tidal importado lleva `mix:<id>` como identidad y no es
/// una playlist que se pueda leer. Enviarlo a esa cuenta crea una.
#[tokio::test]
async fn an_imported_mix_is_not_a_destination() {
    let f = Fixture::new().await;
    let service = FakeService::new();
    let a = f.track("A", Some("10")).await;
    let playlist = f
        .imported_playlist(f.account, "mix:abc", "My Mix", &[a], "gana_proveedor")
        .await;

    let result = f.send(&service, playlist).await;

    assert!(result.created && result.error.is_none());
    assert_eq!(
        f.sources(playlist).await,
        vec![(f.account, "mix:abc".to_string())],
        "el mix sigue siendo la fuente"
    );
    let baseline: String =
        sqlx::query_scalar("SELECT provider_track_ids FROM playlist_sources WHERE playlist_id = ?")
            .bind(playlist)
            .fetch_one(&f.db)
            .await
            .unwrap();
    assert_eq!(baseline, format!("[{a}]"));
}

#[tokio::test]
async fn a_track_already_there_under_an_unknown_id_is_not_added_twice() {
    let f = Fixture::new().await;
    let service = FakeService::new().offering("B", "20", MatchedBy::Isrc);
    let a = f.track("A", Some("10")).await;
    let b = f.track("B", None).await;
    let playlist = f
        .imported_playlist(f.account, "remote-1", "Mix", &[a], "editable")
        .await;
    f.set_tracks(playlist, &[a, b, b]).await;
    service
        .playlists
        .seed_playlist("remote-1", "Mix", &["10", "20"]);

    let plan = f.plan(&service, playlist).await.unwrap();

    assert_eq!((plan.already_there, plan.only_on_service), (2, 0));
    assert_eq!(plan.to_add.len(), 1, "solo falta la repetición");
}

/// Un servicio que omite una pista no la «quitó»: sigue ofreciéndose.
#[tokio::test]
async fn a_track_the_service_skipped_is_offered_again() {
    let f = Fixture::new().await;
    let mut service = FakeService::new();
    service.skipped = vec!["20".to_string()];
    let a = f.track("A", Some("10")).await;
    let b = f.track("B", Some("20")).await;
    let c = f.track("C", Some("30")).await;
    let playlist = f
        .imported_playlist(f.account, "remote-1", "Mix", &[a], "editable")
        .await;
    f.set_tracks(playlist, &[a, b, c]).await;
    service.playlists.seed_playlist("remote-1", "Mix", &["10"]);

    let result = f.send(&service, playlist).await;
    assert_eq!((result.remote_total, result.expected_total), (Some(2), 3));
    assert_eq!(f.status(playlist).await, PushStatus::Pending);

    let again = f.plan(&service, playlist).await.unwrap();
    assert_eq!(again.removed_on_service, 0);
    assert_eq!(again.to_add.len(), 1);
    assert_eq!(again.to_add[0].track.track_id, b);
}

/// El servicio guardó todo y se perdió la respuesta: la vista previa siguiente
/// lo comprueba y retira el error, porque ya no hay nada que confirmar.
#[tokio::test]
async fn a_preview_that_finds_everything_there_clears_the_old_error() {
    let f = Fixture::new().await;
    let service = FakeService::with(FakePlaylistWriteProvider::new().with_failure(
        PlaylistWriteOperation::AddTracks,
        PlaylistWriteErrorKind::Timeout,
    ));
    let a = f.track("A", Some("10")).await;
    let playlist = f.local_playlist("Mix", &[a]).await;
    f.send(&service, playlist).await;
    assert_eq!(f.status(playlist).await, PushStatus::Error);
    service
        .playlists
        .seed_playlist("fake-playlist-1", "Mix", &["10"]);

    assert!(!f.plan(&service, playlist).await.unwrap().has_changes());
    assert_eq!(f.status(playlist).await, PushStatus::Synced);
}

#[tokio::test]
async fn a_name_changed_on_the_service_survives_later_sends() {
    let f = Fixture::new().await;
    let service = FakeService::new();
    let (_, origin) = seed_account(&f.db, "origin").await;
    let a = f.track("A", Some("10")).await;
    let b = f.track("B", Some("20")).await;
    let playlist = f
        .imported_playlist(origin, "remote-1", "Mix", &[a], "gana_proveedor")
        .await;
    f.send(&service, playlist).await;
    service
        .playlists
        .seed_playlist("fake-playlist-1", "Road", &["10"]);

    f.set_tracks(playlist, &[a, b]).await;
    let result = f.send(&service, playlist).await;

    assert!(!result.renamed);
    let next = f.plan(&service, playlist).await.unwrap();
    assert!(!next.rename && !next.has_changes());
}

/// La vista previa solo habla del nombre: la descripción del servicio se queda.
#[tokio::test]
async fn a_rename_does_not_carry_the_description() {
    let f = Fixture::new().await;
    let service = FakeService::new();
    let a = f.track("A", Some("10")).await;
    let playlist = f
        .imported_playlist(f.account, "remote-1", "Mix", &[a], "editable")
        .await;
    service.playlists.seed_playlist("remote-1", "Mix", &["10"]);
    sqlx::query("UPDATE playlists SET name = 'New', description = 'private note' WHERE id = ?")
        .bind(playlist)
        .execute(&f.db)
        .await
        .unwrap();

    assert!(f.send(&service, playlist).await.renamed);
    assert!(matches!(
        service.playlists.calls().last(),
        Some(PlaylistWriteRequest::Update {
            description: None,
            ..
        })
    ));
}

#[tokio::test]
async fn an_edit_saved_during_the_send_stays_flagged() {
    let f = Fixture::new().await;
    let mut service = FakeService::new();
    let a = f.track("A", Some("10")).await;
    let b = f.track("B", Some("20")).await;
    let playlist = f.local_playlist("Mix", &[a]).await;
    service.edit_during_add = Some((f.db.clone(), playlist, b));

    assert!(f.send(&service, playlist).await.error.is_none());
    assert_eq!(f.status(playlist).await, PushStatus::Pending);
}

#[tokio::test]
async fn switching_to_provider_wins_after_the_preview_stops_the_send() {
    let f = Fixture::new().await;
    let service = FakeService::new();
    let a = f.track("A", Some("10")).await;
    let b = f.track("B", Some("20")).await;
    let playlist = f
        .imported_playlist(f.account, "remote-1", "Mix", &[a], "editable")
        .await;
    f.set_tracks(playlist, &[a, b]).await;
    service.playlists.seed_playlist("remote-1", "Mix", &["10"]);
    let plan = f.plan(&service, playlist).await.unwrap();
    sqlx::query("UPDATE playlists SET conflict_mode = 'gana_proveedor' WHERE id = ?")
        .bind(playlist)
        .execute(&f.db)
        .await
        .unwrap();

    assert!(execute_playlist_send(&f.db, &service, &plan).await.is_err());
    assert!(service.writes().is_empty());
}

#[tokio::test]
async fn an_edit_saved_during_the_preview_stays_flagged() {
    let f = Fixture::new().await;
    let mut service = FakeService::new();
    let a = f.track("A", Some("10")).await;
    let b = f.track("B", Some("20")).await;
    let playlist = f.local_playlist("Mix", &[a]).await;
    f.send(&service, playlist).await;
    service.on_read = Some((
        f.db.clone(),
        format!(
            "INSERT OR IGNORE INTO playlist_tracks (playlist_id, track_id, position)
             VALUES ({playlist}, {b}, 1);
             UPDATE playlist_push_state SET status = 'pending';"
        ),
    ));

    assert!(!f.plan(&service, playlist).await.unwrap().has_changes());
    assert_eq!(f.status(playlist).await, PushStatus::Pending);
}

/// Un sync que leyó el servicio durante el envío ya apuntó lo que llegó.
#[tokio::test]
async fn a_sync_during_the_send_does_not_count_the_tracks_twice() {
    let f = Fixture::new().await;
    let mut service = FakeService::new();
    let a = f.track("A", Some("10")).await;
    let c = f.track("C", Some("30")).await;
    let playlist = f
        .imported_playlist(f.account, "remote-1", "Mix", &[a], "editable")
        .await;
    f.set_tracks(playlist, &[a, c]).await;
    service.playlists.seed_playlist("remote-1", "Mix", &["10"]);
    let plan = f.plan(&service, playlist).await.unwrap();
    service.on_read = Some((
        f.db.clone(),
        format!("UPDATE playlist_sources SET provider_track_ids = '[{a}, {c}]'"),
    ));

    execute_playlist_send(&f.db, &service, &plan).await.unwrap();

    let baseline: String = sqlx::query_scalar("SELECT provider_track_ids FROM playlist_sources")
        .fetch_one(&f.db)
        .await
        .unwrap();
    assert_eq!(baseline, format!("[{a}, {c}]"));
}

/// En otra carpeta, un `.m3u8` con el mismo nombre puede ser del usuario.
#[tokio::test]
async fn changing_the_library_folder_forgets_the_written_m3u8() {
    let f = Fixture::new().await;
    let playlist = f.local_playlist("Mix", &[]).await;
    let recorded = || async {
        sqlx::query_scalar::<_, Option<String>>("SELECT library_m3u8 FROM playlists WHERE id = ?")
            .bind(playlist)
            .fetch_one(&f.db)
            .await
            .unwrap()
    };
    sqlx::raw_sql(
        "UPDATE folder_settings SET base_folder = '/a' WHERE id = 1;
         UPDATE playlists SET library_m3u8 = 'Mix.m3u8';
         UPDATE folder_settings SET base_folder = '/a' WHERE id = 1;",
    )
    .execute(&f.db)
    .await
    .unwrap();
    assert_eq!(recorded().await.as_deref(), Some("Mix.m3u8"));

    sqlx::query("UPDATE folder_settings SET base_folder = '/b' WHERE id = 1")
        .execute(&f.db)
        .await
        .unwrap();
    assert_eq!(recorded().await, None);
}
