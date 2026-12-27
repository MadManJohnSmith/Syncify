//! Álbum completo bajo pedido (decisión del 2026-12-25, docs/features/track-browser.md).
//!
//! La vista de álbum pide la lista entera al servicio al abrirse; nada se
//! importa solo. Las pistas propias se reconocen aunque vivan en otra edición
//! del álbum (deluxe, explícita, estándar): primero por ISRC y luego por título
//! y duración. Lo que el usuario no tiene vuelve marcado con su servicio, y se
//! puede añadir pista a pista o todo de una vez.
//!
//! La caché guarda solo la lista del servicio: lo propio se vuelve a leer en
//! cada consulta, así que una pista recién añadida sale encendida sin sync.

use super::*;
use crate::services::album_editions;
use crate::services::catalog_search::{
    CatalogAlbum, CatalogAlbumTrack, CatalogPageRequest, CatalogSearchError,
    CatalogSearchErrorKind, CatalogSearchGateway, CatalogSearchRequest,
};
use crate::services::library_membership::{self, MembershipCollection, MembershipWrite};
use crate::services::track_duplicates::not_merged_sql;
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use syncify_core_domain::library_signals::title_declares_explicit;
use syncify_core_domain::metadata::{
    has_technical_role_prefix, sanitize_artist_name, sanitize_track_title,
};

/// Servicios a los que se pide la lista, en orden de preferencia.
pub(crate) const TRACKLIST_SERVICES: [&str; 2] = ["qobuz", "tidal"];
/// Caché corta: reabrir la vista no vuelve a llamar al servicio.
const CACHE_TTL: Duration = Duration::from_secs(10 * 60);
/// Diferencia máxima de duración para reconocer una pista por título.
const DURATION_TOLERANCE_MS: i64 = 3_000;

/// Respuestas del servicio por id local, con caducidad.
pub struct TtlCache<T> {
    entries: Mutex<HashMap<i64, (Instant, T)>>,
}

impl<T> Default for TtlCache<T> {
    fn default() -> Self {
        Self {
            entries: Mutex::new(HashMap::new()),
        }
    }
}

impl<T: Clone> TtlCache<T> {
    pub fn get(&self, key: i64) -> Option<T> {
        let entries = self.entries.lock().ok()?;
        let (at, value) = entries.get(&key)?;
        (at.elapsed() < CACHE_TTL).then(|| value.clone())
    }

    pub fn put(&self, key: i64, value: T) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.insert(key, (Instant::now(), value));
        }
    }

    pub fn remove(&self, key: i64) {
        if let Ok(mut entries) = self.entries.lock() {
            entries.remove(&key);
        }
    }
}

/// Lista de una edición tal como la dio el servicio.
#[derive(Debug, Clone)]
pub struct RemoteTracklist {
    pub service: String,
    pub album: CatalogAlbum,
    pub tracks: Vec<CatalogAlbumTrack>,
}

pub type AlbumCache = TtlCache<RemoteTracklist>;

pub(crate) static ALBUM_CACHE: LazyLock<AlbumCache> = LazyLock::new(AlbumCache::default);
/// Listas de la edición base para exportar, aparte de las de la vista.
pub(crate) static BASE_CACHE: LazyLock<AlbumCache> = LazyLock::new(AlbumCache::default);

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FullAlbumTrack {
    pub title: String,
    pub artist: Option<String>,
    pub duration_ms: Option<i64>,
    pub track_number: Option<i64>,
    pub disc_number: Option<i64>,
    /// Pista propia de la biblioteca; `None` si falta.
    pub library_track_id: Option<i64>,
    /// Álbum de la biblioteca donde vive la pista propia (otra edición, quizá).
    pub library_album_id: Option<i64>,
    pub library_album_title: Option<String>,
    /// `isrc` o `title`: cómo se reconoció la pista propia.
    pub matched_by: Option<String>,
    /// Servicio de la pista que falta (o de la lista, para las propias).
    pub service: Option<String>,
    /// `services.id` de ese servicio: lo pide la reproducción efímera.
    pub service_id: Option<i64>,
    pub service_track_id: Option<String>,
    pub isrc: Option<String>,
    pub explicit: Option<bool>,
    /// Hueco de la lista (título comparable y repetición): la elección de
    /// versión se guarda contra él.
    pub slot_key: String,
    /// Copias propias entre las que se puede cambiar; vacío si no hay otra.
    pub versions: Vec<TrackVersion>,
}

/// Una copia propia que puede ocupar un hueco de la lista.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TrackVersion {
    pub track_id: i64,
    pub album_title: String,
    pub title: String,
    pub explicit: bool,
    pub duration_ms: Option<i64>,
    pub downloaded: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FullAlbumTracklist {
    pub album_id: i64,
    pub tracks: Vec<FullAlbumTrack>,
    /// Servicio del que salió la lista completa.
    pub service: Option<String>,
    pub service_album_id: Option<String>,
    pub service_album_title: Option<String>,
    /// Motivo por el que no se pudo traer la lista (sin conexión, sin cuenta…).
    pub error: Option<String>,
    /// El servicio solo tiene la edición limpia de un álbum explícito: no se usa.
    pub clean_only: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlbumTrackRef {
    pub service: String,
    pub service_track_id: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AddTrackFailure {
    pub title: String,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AddedTrack {
    pub service_track_id: String,
    pub track_id: i64,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AddAlbumTracksReport {
    pub added: usize,
    /// Ya estaban en la biblioteca.
    pub skipped: usize,
    pub failed: Vec<AddTrackFailure>,
    /// Pista de la biblioteca de cada una que se añadió o ya estaba.
    pub tracks: Vec<AddedTrack>,
}

#[derive(Debug, Clone)]
pub struct LocalAlbumTrack {
    pub id: i64,
    pub title: String,
    pub artist: Option<String>,
    pub isrc: Option<String>,
    pub duration_ms: Option<i64>,
    pub track_number: Option<i64>,
    pub disc_number: Option<i64>,
    pub album_id: i64,
    pub album_title: String,
    pub explicit: bool,
}

pub(crate) struct AlbumIdentity {
    pub(crate) title: String,
    pub(crate) artist: Option<String>,
    qobuz_id: Option<String>,
    tidal_id: Option<String>,
}

#[tauri::command]
pub async fn get_full_album_tracklist(
    state: State<'_, AppState>,
    album_id: i64,
    force_refresh: Option<bool>,
) -> Result<FullAlbumTracklist, String> {
    let gateway = CatalogSearchGateway::new(state.db.clone());
    build_full_album_tracklist(
        &state.db,
        &gateway,
        &ALBUM_CACHE,
        album_id,
        force_refresh == Some(true),
    )
    .await
}

/// Añade a la biblioteca las pistas que faltan de la lista del álbum (una o
/// todas). Cada fallo vuelve con su motivo.
#[tauri::command]
pub async fn add_missing_album_tracks(
    state: State<'_, AppState>,
    album_id: i64,
    tracks: Vec<AlbumTrackRef>,
) -> Result<AddAlbumTracksReport, String> {
    let gateway = CatalogSearchGateway::new(state.db.clone());
    perform_add_missing_album_tracks(&state.db, &gateway, &ALBUM_CACHE, album_id, &tracks).await
}

/// Núcleo testeable: lee lo propio, pide la lista (o la saca de la caché), las
/// junta y aplica la elección de edición guardada (0167).
pub async fn build_full_album_tracklist(
    db: &DbPool,
    gateway: &CatalogSearchGateway,
    cache: &AlbumCache,
    album_id: i64,
    force_refresh: bool,
) -> Result<FullAlbumTracklist, String> {
    load_tracklist(db, gateway, cache, album_id, force_refresh)
        .await
        .map(|loaded| loaded.view)
}

pub(crate) struct LoadedTracklist {
    pub(crate) view: FullAlbumTracklist,
    /// La lista del servicio de la que salió, si la hubo.
    pub(crate) remote: Option<RemoteTracklist>,
    /// Álbum al que se añade lo que falta: el de la edición que se muestra.
    pub(crate) target_album_id: i64,
}

pub(crate) async fn load_tracklist(
    db: &DbPool,
    gateway: &CatalogSearchGateway,
    cache: &AlbumCache,
    album_id: i64,
    force_refresh: bool,
) -> Result<LoadedTracklist, String> {
    let editions = album_editions::load_context(db, album_id).await?;
    let target = editions.shown_album_id();
    // «Una edición» y «Separadas» piden esa edición, no la más completa.
    let exact = editions.shows_one_edition();
    let identity = album_identity(db, target).await?;
    let mut local = local_edition_tracks(db, target, &identity).await?;
    if exact {
        local.retain(|track| track.album_id == target);
    }
    let explicit = library_is_explicit(&identity.title, &local);

    // La biblioteca pudo volverse explícita después de guardar la lista.
    let cached = (!force_refresh)
        .then(|| cache.get(target))
        .flatten()
        .filter(|list| !(explicit && is_clean_edition(list)));
    let remote = match cached {
        Some(list) => Ok(list),
        None => fetch_remote(gateway, &identity, explicit, exact)
            .await
            .map(|fetched| {
                // Con un servicio conectado caído la lista puede no ser la
                // más completa: no se guarda como tal.
                if !fetched.partial {
                    cache.put(target, fetched.list.clone());
                }
                fetched.list
            }),
    };

    let (mut view, remote) = match remote {
        Ok(list) => {
            let service_id = service_id(db, &list.service).await?;
            let view = FullAlbumTracklist {
                album_id,
                tracks: merge_tracklist(
                    target,
                    &local,
                    &list.tracks,
                    Some((&list.service, service_id)),
                ),
                service: Some(list.service.clone()),
                service_album_id: Some(list.album.id.clone()),
                service_album_title: Some(list.album.title.clone()),
                error: None,
                clean_only: false,
            };
            (view, Some(list))
        }
        Err(error) => {
            let view = FullAlbumTracklist {
                album_id,
                tracks: merge_tracklist(target, &local, &[], None),
                service: None,
                service_album_id: None,
                service_album_title: None,
                clean_only: error == CLEAN_ONLY,
                error: Some(error),
            };
            (view, None)
        }
    };
    view.tracks = editions.apply(std::mem::take(&mut view.tracks));
    // Lo dudoso entre ediciones va a Reviews; nunca se junta solo.
    if let Err(error) = editions.queue_doubtful_matches(db).await {
        tracing::warn!(album_id, %error, "could not queue doubtful edition matches");
    }
    Ok(LoadedTracklist {
        view,
        remote,
        target_album_id: target,
    })
}

/// La lista con la que se numera una exportación.
#[derive(Debug, Clone, Default)]
pub struct ReferenceList {
    pub tracks: Option<Vec<CatalogAlbumTrack>>,
    /// Aviso para la vista previa cuando numera la lista de otra edición.
    pub warning: Option<String>,
}

/// La lista que numera una exportación: la de la edición base si se eligió una
/// y el servicio la tiene; si no, la que enseña la vista.
pub async fn export_reference_list(
    db: &DbPool,
    gateway: &CatalogSearchGateway,
    cache: &AlbumCache,
    base_cache: &AlbumCache,
    album_id: i64,
) -> Result<ReferenceList, String> {
    let editions = album_editions::load_context(db, album_id).await?;
    let loaded = load_tracklist(db, gateway, cache, album_id, false).await?;
    let shown = loaded.remote.map(|list| list.tracks);
    let as_shown = |tracks| ReferenceList {
        tracks,
        warning: None,
    };
    let one_edition = editions.shows_one_edition();
    let reference = editions
        .base_album_id()
        .or_else(|| one_edition.then(|| editions.most_complete_edition()));
    let Some(reference) = reference else {
        return Ok(as_shown(shown));
    };
    if one_edition && reference == loaded.target_album_id {
        return Ok(as_shown(shown));
    }
    let identity = album_identity(db, reference).await?;
    let mut local = local_edition_tracks(db, reference, &identity).await?;
    local.retain(|track| track.album_id == reference);
    let explicit = library_is_explicit(&identity.title, &local);
    // La biblioteca pudo volverse explícita después de guardar la lista.
    let cached = base_cache
        .get(reference)
        .filter(|list| !(explicit && is_clean_edition(list)));
    let own = match cached {
        Some(list) => Some(list),
        None => match fetch_remote(gateway, &identity, explicit, true).await {
            Ok(fetched) => {
                if !fetched.partial {
                    base_cache.put(reference, fetched.list.clone());
                }
                Some(fetched.list)
            }
            Err(error) => {
                tracing::warn!(album_id, %error, "could not load the base edition tracklist");
                None
            }
        },
    };
    // En «una edición» o «separadas», la lista de otra edición no numera esta.
    if let Some(list) = own {
        return Ok(as_shown(Some(list.tracks)));
    }
    let tracks = shown.filter(|_| !one_edition);
    let warning = tracks.is_some().then(|| {
        "The base edition's tracklist could not be loaded: another edition's tracklist \
         numbers this export"
            .to_string()
    });
    Ok(ReferenceList { tracks, warning })
}

pub async fn perform_add_missing_album_tracks(
    db: &DbPool,
    gateway: &CatalogSearchGateway,
    cache: &AlbumCache,
    album_id: i64,
    refs: &[AlbumTrackRef],
) -> Result<AddAlbumTracksReport, String> {
    // La lista sale de la caché (o del servicio): la vista solo dice qué
    // pistas quiere, nunca con qué metadatos.
    let LoadedTracklist {
        view: list,
        remote,
        target_album_id,
    } = load_tracklist(db, gateway, cache, album_id, false).await?;
    let Some(remote) = remote else {
        return Err(format!(
            "The album tracklist could not be loaded: {}",
            list.error.unwrap_or_default()
        ));
    };
    let service_id = service_id(db, &remote.service).await?;
    let account_id = gateway
        .resolve_account_id(&remote.service)
        .await
        .map_err(|e| e.to_string())?;

    let owned: HashMap<&str, i64> = list
        .tracks
        .iter()
        .filter_map(|row| Some((row.service_track_id.as_deref()?, row.library_track_id?)))
        .collect();

    let mut report = AddAlbumTracksReport::default();
    for wanted in refs {
        let track = (wanted.service == remote.service)
            .then(|| {
                remote
                    .tracks
                    .iter()
                    .find(|t| t.id == wanted.service_track_id)
            })
            .flatten();
        let Some(track) = track else {
            report.failed.push(AddTrackFailure {
                title: wanted.service_track_id.clone(),
                reason: "This track is no longer in the album tracklist".to_string(),
            });
            continue;
        };
        if let Some(track_id) = owned.get(track.id.as_str()) {
            report.skipped += 1;
            report.tracks.push(AddedTrack {
                service_track_id: track.id.clone(),
                track_id: *track_id,
            });
            continue;
        }
        match add_album_track(db, target_album_id, service_id, account_id, track).await {
            Ok((track_id, added)) => {
                if added {
                    report.added += 1;
                } else {
                    report.skipped += 1;
                }
                report.tracks.push(AddedTrack {
                    service_track_id: track.id.clone(),
                    track_id,
                });
            }
            Err(reason) => {
                tracing::warn!(album_id, track = %track.id, %reason, "could not add album track");
                report.failed.push(AddTrackFailure {
                    title: track.title.clone(),
                    reason,
                });
            }
        }
    }
    Ok(report)
}

/// Trae una pista del servicio a la biblioteca, enlazada a este álbum, en una
/// transacción. La identidad es la del proveedor o el ISRC (la misma
/// grabación): nunca se casa por título, así una versión limpia no sustituye a
/// una explícita. Devuelve la pista y si es nueva en este álbum.
async fn add_album_track(
    db: &DbPool,
    album_id: i64,
    service_id: i64,
    account_id: Option<i64>,
    remote: &CatalogAlbumTrack,
) -> Result<(i64, bool), String> {
    let db_error = |e: sqlx::Error| format!("Database error: {e}");
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(db_error)?;

    let isrc = crate::services::library_values::canonical_isrc(remote.isrc.as_deref());
    let mut existing: Option<i64> = sqlx::query_scalar(
        "SELECT track_id FROM track_sources WHERE service_id = ? AND service_track_id = ? LIMIT 1",
    )
    .bind(service_id)
    .bind(&remote.id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(db_error)?;
    if existing.is_none() {
        if let Some(isrc) = isrc.as_deref() {
            existing = sqlx::query_scalar("SELECT id FROM tracks WHERE isrc IN (?, ?) LIMIT 1")
                .bind(isrc)
                .bind(remote.isrc.as_deref())
                .fetch_optional(&mut *tx)
                .await
                .map_err(db_error)?;
        }
    }
    // Una pista plegada en otra no se lista: se usa la que la absorbió.
    let mut seen = HashSet::new();
    while let Some(id) = existing.filter(|id| seen.insert(*id)) {
        let target: Option<i64> = sqlx::query_scalar(
            "SELECT target_track_id FROM track_merges \
             WHERE source_track_id = ? AND status = 'applied' LIMIT 1",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;
        match target {
            Some(target) => existing = Some(target),
            None => break,
        }
    }

    let (track_id, added) = match existing {
        Some(track_id) => {
            let in_album: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM tracks WHERE id = ?1 AND album_id = ?2) \
                     OR EXISTS (SELECT 1 FROM track_album_links \
                                WHERE track_id = ?1 AND album_id = ?2)",
            )
            .bind(track_id)
            .bind(album_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
            if !in_album {
                let orphan = sqlx::query(
                    "UPDATE tracks SET album_id = ?, track_number = ?, disc_number = ? \
                     WHERE id = ? AND album_id IS NULL",
                )
                .bind(album_id)
                .bind(remote.track_number)
                .bind(remote.disc_number.unwrap_or(1))
                .bind(track_id)
                .execute(&mut *tx)
                .await
                .map_err(db_error)?;
                if orphan.rows_affected() == 0 {
                    sqlx::query(
                        "INSERT OR IGNORE INTO track_album_links \
                         (track_id, album_id, track_number, disc_number) VALUES (?, ?, ?, ?)",
                    )
                    .bind(track_id)
                    .bind(album_id)
                    .bind(remote.track_number)
                    .bind(remote.disc_number)
                    .execute(&mut *tx)
                    .await
                    .map_err(db_error)?;
                }
            }
            (track_id, !in_album)
        }
        None => {
            let title = sanitize_track_title(&remote.title);
            let explicit = remote
                .explicit
                .unwrap_or_else(|| title_declares_explicit(&remote.title));
            let track_id: i64 = sqlx::query_scalar(
                "INSERT INTO tracks \
                 (title, album_id, duration_ms, isrc, track_number, disc_number, explicit) \
                 VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
            )
            .bind(&title)
            .bind(album_id)
            .bind(Some(remote.duration_ms).filter(|ms| *ms > 0))
            .bind(&isrc)
            .bind(remote.track_number)
            .bind(remote.disc_number.unwrap_or(1))
            .bind(explicit)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
            link_track_artist(&mut tx, track_id, album_id, &remote.artist).await?;
            (track_id, true)
        }
    };

    sqlx::query(
        "INSERT OR IGNORE INTO track_sources (track_id, service_id, service_track_id, available) \
         VALUES (?, ?, ?, 1)",
    )
    .bind(track_id)
    .bind(service_id)
    .bind(&remote.id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    // Un álbum con pistas enlazadas deja de ser un hueco.
    sqlx::query("UPDATE albums SET is_stub = 0 WHERE id = ? AND is_stub = 1")
        .bind(album_id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;

    if let Some(account_id) = account_id {
        sqlx::query(
            "INSERT OR IGNORE INTO library_entries (account_id, track_id, added_at, is_liked) \
             VALUES (?, ?, CURRENT_TIMESTAMP, 0)",
        )
        .bind(account_id)
        .bind(track_id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        library_membership::insert_membership(
            &mut *tx,
            &MembershipWrite {
                account_id,
                track_id,
                collection: MembershipCollection::Library,
                collection_id: None,
                provider_item: Some(remote.id.clone()),
                added_at: Some(chrono::Utc::now().to_rfc3339()),
            },
        )
        .await
        .map_err(db_error)?;
    }
    library_membership::refresh_track_library_added_at(&mut *tx, track_id)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok((track_id, added))
}

/// El artista acreditado; si el servicio manda una lista de créditos en vez de
/// un nombre, el del álbum.
async fn link_track_artist(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    track_id: i64,
    album_id: i64,
    credited: &str,
) -> Result<(), String> {
    let db_error = |e: sqlx::Error| format!("Database error: {e}");
    let name = sanitize_artist_name(credited);
    let usable = !name.is_empty() && !has_technical_role_prefix(&name) && !name.contains(" - ");
    let artist_id: Option<i64> = if usable {
        let found = sqlx::query_scalar(
            "SELECT id FROM artists WHERE name = ? COLLATE NOCASE ORDER BY id LIMIT 1",
        )
        .bind(&name)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_error)?;
        match found {
            Some(id) => Some(id),
            None => Some(
                sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) RETURNING id")
                    .bind(&name)
                    .fetch_one(&mut **tx)
                    .await
                    .map_err(db_error)?,
            ),
        }
    } else {
        sqlx::query_scalar(
            "SELECT artist_id FROM album_artists WHERE album_id = ? \
             ORDER BY is_primary DESC, artist_id LIMIT 1",
        )
        .bind(album_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(db_error)?
    };
    if let Some(artist_id) = artist_id {
        sqlx::query(
            "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) \
             VALUES (?, ?, 'primary')",
        )
        .bind(track_id)
        .bind(artist_id)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    }
    Ok(())
}

pub(crate) async fn service_id(db: &DbPool, service: &str) -> Result<i64, String> {
    sqlx::query_scalar("SELECT id FROM services WHERE name = ?")
        .bind(service)
        .fetch_optional(db)
        .await
        .map_err(|e| format!("Database error reading service: {e}"))?
        .ok_or_else(|| format!("Unknown service: {service}"))
}

pub(crate) async fn album_identity(db: &DbPool, album_id: i64) -> Result<AlbumIdentity, String> {
    let row: (String, Option<String>, Option<String>, Option<String>) = sqlx::query_as(
        r#"
        SELECT al.title,
               (SELECT ar.name FROM artists ar JOIN album_artists aa ON aa.artist_id = ar.id
                WHERE aa.album_id = al.id ORDER BY aa.is_primary DESC, ar.id LIMIT 1),
               al.qobuz_id, al.tidal_id
        FROM albums al WHERE al.id = ?
        "#,
    )
    .bind(album_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Database error reading album: {e}"))?
    .ok_or_else(|| "Album not found".to_string())?;
    Ok(AlbumIdentity {
        title: row.0,
        artist: row.1,
        qobuz_id: row.2,
        tidal_id: row.3,
    })
}

/// Pistas propias: las que lista la ficha del álbum y las de sus otras
/// ediciones (mismo título base, sin «(Deluxe)», «[Explicit]»…, y mismo
/// artista principal).
pub(crate) async fn local_edition_tracks(
    db: &DbPool,
    album_id: i64,
    identity: &AlbumIdentity,
) -> Result<Vec<LocalAlbumTrack>, String> {
    let db_error = |e: sqlx::Error| format!("Database error reading album tracks: {e}");
    let release: HashSet<i64> = crate::commands::library::album_release_track_ids(db, album_id)
        .await
        .map_err(db_error)?
        .into_iter()
        .collect();

    let siblings: Vec<(i64, String)> = sqlx::query_as(
        r#"
        SELECT a2.id, a2.title FROM albums a2
        JOIN album_artists aa2 ON aa2.album_id = a2.id
        JOIN artists ar2 ON ar2.id = aa2.artist_id
        WHERE LOWER(ar2.name) = LOWER(?)
        "#,
    )
    .bind(identity.artist.as_deref().unwrap_or(""))
    .fetch_all(db)
    .await
    .map_err(db_error)?;
    let base = base_title(&identity.title);
    // Solo ids enteros leídos de la BD: seguros de interpolar.
    let editions = siblings
        .iter()
        .filter(|(_, title)| base_title(title) == base)
        .map(|(id, _)| *id)
        .chain([album_id])
        .map(|id| id.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let release_ids = release
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",");

    type Row = (
        i64,
        String,
        Option<String>,
        Option<String>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<String>,
        Option<i64>,
    );
    let rows: Vec<Row> = sqlx::query_as(&format!(
        r#"
        SELECT t.id, t.title,
               (SELECT ar.name FROM artists ar JOIN track_artists ta ON ta.artist_id = ar.id
                WHERE ta.track_id = t.id ORDER BY ta.role != 'primary', ar.id LIMIT 1),
               t.isrc, t.duration_ms, t.track_number, t.disc_number, al.id, al.title, t.explicit
        FROM tracks t
        LEFT JOIN albums al ON al.id = t.album_id
        WHERE (t.album_id IN ({editions}) OR t.id IN ({release_ids}))
          AND {live}
        ORDER BY t.id
        "#,
        live = not_merged_sql("t"),
    ))
    .fetch_all(db)
    .await
    .map_err(db_error)?;

    Ok(rows
        .into_iter()
        .map(|row| {
            // Lo que la ficha ya lista es de este álbum, viva donde viva.
            let here = release.contains(&row.0) || row.7 == Some(album_id);
            let explicit = row.9 == Some(1) || title_declares_explicit(&row.1);
            LocalAlbumTrack {
                id: row.0,
                title: row.1,
                artist: row.2,
                isrc: row.3,
                duration_ms: row.4,
                track_number: row.5,
                disc_number: row.6,
                album_id: row.7.filter(|_| !here).unwrap_or(album_id),
                album_title: row
                    .8
                    .filter(|_| !here)
                    .unwrap_or_else(|| identity.title.clone()),
                explicit,
            }
        })
        .collect())
}

fn library_is_explicit(title: &str, local: &[LocalAlbumTrack]) -> bool {
    title_declares_explicit(title) || local.iter().any(|t| t.explicit)
}

const CLEAN_ONLY: &str = "Only a clean edition of this explicit album is available";

struct FetchedTracklist {
    list: RemoteTracklist,
    /// Algún servicio conectado falló.
    partial: bool,
}

/// Edición sin nada explícito: así lo dice el servicio del álbum o, si no lo
/// marca, sus pistas.
fn is_clean_edition(list: &RemoteTracklist) -> bool {
    if list.tracks.iter().any(|t| t.explicit == Some(true)) {
        return false;
    }
    match list.album.explicit {
        Some(explicit) => !explicit,
        None => list.tracks.iter().any(|t| t.explicit == Some(false)),
    }
}

/// Lista de la edición más completa entre Qobuz y Tidal. `Err` con el motivo
/// si ninguno la tiene o no se pudo consultar. Para una biblioteca explícita
/// las ediciones limpias no cuentan, aunque no haya otra.
async fn fetch_remote(
    gateway: &CatalogSearchGateway,
    identity: &AlbumIdentity,
    explicit: bool,
    exact: bool,
) -> Result<FetchedTracklist, String> {
    let mut found: Vec<RemoteTracklist> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    let mut partial = false;
    for service in TRACKLIST_SERVICES {
        match remote_tracklist(gateway, service, identity, explicit, exact).await {
            Ok(Some(list)) => found.push(list),
            Ok(None) => {}
            Err(failure) => {
                // Un servicio sin cuenta no está caído.
                partial |= failure.kind != CatalogSearchErrorKind::NoAccount;
                errors.push(format!("{service}: {}", failure.message));
            }
        }
    }
    let total = found.len();
    if explicit {
        found.retain(|list| !is_clean_edition(list));
    }
    let only_clean = found.is_empty() && total > 0;
    let mut best: Option<RemoteTracklist> = None;
    for list in found {
        if best
            .as_ref()
            .is_none_or(|current| list.tracks.len() > current.tracks.len())
        {
            best = Some(list);
        }
    }
    match best {
        Some(list) => Ok(FetchedTracklist { list, partial }),
        None if only_clean => Err(CLEAN_ONLY.to_string()),
        None if errors.is_empty() => Err("No service has this album".to_string()),
        None => Err(errors.join("; ")),
    }
}

async fn remote_tracklist(
    gateway: &CatalogSearchGateway,
    service: &str,
    identity: &AlbumIdentity,
    explicit: bool,
    exact: bool,
) -> Result<Option<RemoteTracklist>, CatalogSearchError> {
    let title = identity.title.as_str();
    let artist = identity.artist.as_deref();
    let query = match artist.map(str::trim).filter(|a| !a.is_empty()) {
        Some(artist) => format!("{artist} {title}"),
        None => title.to_string(),
    };
    let request = CatalogSearchRequest::new(query, CatalogPageRequest::new(0, 25))
        .map_err(|e| CatalogSearchError::permanent(e.to_string()))?;
    let Some(response) = gateway.search_one(service, &request).await else {
        return Ok(None);
    };
    let Some(page) = response.albums.page else {
        return Err(match response.albums.error {
            Some(failure) => CatalogSearchError::new(failure.kind, failure.message),
            None => CatalogSearchError::permanent("search failed"),
        });
    };
    let stored_id = match service {
        "qobuz" => identity.qobuz_id.as_deref(),
        "tidal" => identity.tidal_id.as_deref(),
        _ => None,
    };
    // Sin resultado en la búsqueda, vale el id que la biblioteca ya guarda;
    // también si lo único encontrado es la edición limpia de un explícito.
    let stored = stored_id.map(|id| CatalogAlbum {
        id: id.to_string(),
        title: title.to_string(),
        artist: artist.map(str::to_string),
        track_count: None,
        released_at: None,
        cover_url: None,
        upc: None,
        explicit: None,
    });
    let mut items = page.items;
    if exact {
        items.retain(|album| normalize(&album.title) == normalize(title));
    }
    let album = match pick_album(&items, title, artist, explicit) {
        Some(clean) if explicit && clean.explicit == Some(false) => {
            stored.filter(|own| own.id != clean.id).or(Some(clean))
        }
        Some(found) => Some(found),
        None => stored,
    };
    let Some(album) = album else {
        return Ok(None);
    };
    let tracks = gateway.album_tracks(service, &album.id).await?;
    Ok((!tracks.is_empty()).then(|| RemoteTracklist {
        service: service.to_string(),
        album,
        tracks,
    }))
}

/// Entre ediciones del mismo disco, la más completa (más pistas); a igualdad,
/// la explícita y luego la de título idéntico. Con biblioteca explícita, una
/// edición limpia no compite si hay otra.
pub(crate) fn best_edition<'a>(
    mut editions: Vec<&'a CatalogAlbum>,
    title: &str,
    library_explicit: bool,
) -> Option<&'a CatalogAlbum> {
    if library_explicit && editions.iter().any(|a| a.explicit != Some(false)) {
        editions.retain(|a| a.explicit != Some(false));
    }
    editions.into_iter().max_by_key(|album| {
        (
            album.track_count.unwrap_or(0),
            album.explicit == Some(true),
            normalize(&album.title) == normalize(title),
        )
    })
}

/// Resultado de búsqueda que es este álbum (mismo título base y artista).
pub fn pick_album(
    items: &[CatalogAlbum],
    title: &str,
    artist: Option<&str>,
    library_explicit: bool,
) -> Option<CatalogAlbum> {
    let base = base_title(title);
    let matching = items
        .iter()
        .filter(|album| base_title(&album.title) == base)
        .filter(|album| match (artist, album.artist.as_deref()) {
            (Some(wanted), Some(found)) => {
                normalize(found).contains(&normalize(wanted))
                    || normalize(wanted).contains(&normalize(found))
            }
            _ => true,
        })
        .collect();
    best_edition(matching, title, library_explicit).cloned()
}

/// Junta la lista del servicio con lo propio. Cada pista propia se usa una
/// vez; las que no aparecen en la lista quedan al final (otra edición, o una
/// versión que el servicio no trae).
pub fn merge_tracklist(
    album_id: i64,
    local: &[LocalAlbumTrack],
    remote: &[CatalogAlbumTrack],
    service: Option<(&str, i64)>,
) -> Vec<FullAlbumTrack> {
    let mut used = vec![false; local.len()];
    // Las propias de este álbum ganan a las de otras ediciones.
    let order: Vec<usize> = {
        let mut idx: Vec<usize> = (0..local.len()).collect();
        idx.sort_by_key(|&i| i64::from(local[i].album_id != album_id));
        idx
    };
    let isrcs: Vec<Option<String>> = remote
        .iter()
        .map(|t| {
            t.isrc
                .as_deref()
                .map(normalize_isrc_text)
                .filter(|s| !s.is_empty())
        })
        .collect();
    // Primero todos los ISRC: un título parecido no le quita la pista a la
    // fila que la tiene identificada.
    let mut matches: Vec<Option<(usize, &str)>> = vec![None; remote.len()];
    for (row, isrc) in isrcs.iter().enumerate() {
        let Some(isrc) = isrc else { continue };
        let found = order.iter().copied().find(|&i| {
            !used[i] && local[i].isrc.as_deref().map(normalize_isrc_text).as_ref() == Some(isrc)
        });
        if let Some(i) = found {
            used[i] = true;
            matches[row] = Some((i, "isrc"));
        }
    }
    // Título idéntico y, si no, sin la marca de remasterización o reedición.
    // Una pista explícita y una limpia nunca se toman la una por la otra.
    // Y, solo entre dos explícitas, sin el «(Explicit)» de una de ellas (#1009).
    for (same, explicit_only) in [
        (normalize as fn(&str) -> String, false),
        (track_match_key, false),
        (explicit_match_key, true),
    ] {
        for (row, track) in remote.iter().enumerate() {
            if matches[row].is_some() || (explicit_only && track.explicit != Some(true)) {
                continue;
            }
            let wanted = same(&track.title);
            // Con títulos repetidos gana la que ocupa esa posición.
            let elsewhere = |i: usize| {
                local[i].track_number != track.track_number.map(i64::from)
                    || local[i].disc_number.unwrap_or(1)
                        != i64::from(track.disc_number.unwrap_or(1))
            };
            let candidates = order.iter().copied().filter(|&i| {
                !used[i]
                    && same(&local[i].title) == wanted
                    && (!explicit_only || local[i].explicit)
                    && !explicit_conflict(&local[i], track)
                    && local[i]
                        .duration_ms
                        .is_none_or(|d| (d - track.duration_ms).abs() <= DURATION_TOLERANCE_MS)
            });
            let found = candidates.min_by_key(|&i| (local[i].album_id != album_id, elsewhere(i)));
            if let Some(i) = found {
                used[i] = true;
                matches[row] = Some((i, "title"));
            }
        }
    }

    let mut out = Vec::with_capacity(remote.len().max(local.len()));
    for ((track, isrc), found) in remote.iter().zip(isrcs).zip(matches) {
        let mut row = FullAlbumTrack {
            title: track.title.clone(),
            artist: Some(track.artist.clone()).filter(|a| !a.is_empty()),
            duration_ms: Some(track.duration_ms).filter(|d| *d > 0),
            track_number: track.track_number.map(i64::from),
            disc_number: track.disc_number.map(i64::from),
            library_track_id: None,
            library_album_id: None,
            library_album_title: None,
            matched_by: None,
            service: service.map(|(name, _)| name.to_string()),
            service_id: service.map(|(_, id)| id),
            service_track_id: Some(track.id.clone()),
            isrc,
            explicit: track.explicit,
            slot_key: String::new(),
            versions: Vec::new(),
        };
        if let Some((i, how)) = found {
            let own = &local[i];
            row.library_track_id = Some(own.id);
            row.library_album_id = Some(own.album_id);
            row.library_album_title = Some(own.album_title.clone());
            row.matched_by = Some(how.to_string());
            row.title = own.title.clone();
        }
        out.push(row);
    }
    for (i, own) in local.iter().enumerate() {
        // Sin lista del servicio, solo se muestran las de este álbum.
        if used[i] || (remote.is_empty() && own.album_id != album_id) {
            continue;
        }
        // La versión limpia (o explícita) de otra edición no ocupa el sitio de
        // la que se lista aquí, tampoco en «Play Album».
        if own.album_id != album_id
            && remote.iter().any(|track| {
                explicit_conflict(own, track)
                    && unmarked_key(&own.title) == unmarked_key(&track.title)
            })
        {
            continue;
        }
        out.push(FullAlbumTrack {
            title: own.title.clone(),
            artist: own.artist.clone(),
            duration_ms: own.duration_ms,
            track_number: own.track_number,
            disc_number: own.disc_number,
            library_track_id: Some(own.id),
            library_album_id: Some(own.album_id),
            library_album_title: Some(own.album_title.clone()),
            matched_by: None,
            service: None,
            service_id: None,
            service_track_id: None,
            isrc: own.isrc.clone(),
            explicit: Some(own.explicit),
            slot_key: String::new(),
            versions: Vec::new(),
        });
    }
    if remote.is_empty() {
        out.sort_by_key(|t| {
            (
                t.disc_number.unwrap_or(1),
                t.track_number.unwrap_or(i64::MAX),
            )
        });
    }
    out
}

/// `true` si una es explícita y la otra no. Lo propio sin marca cuenta como
/// limpio; una pista del servicio sin marca no contradice a nadie.
fn explicit_conflict(own: &LocalAlbumTrack, remote: &CatalogAlbumTrack) -> bool {
    remote
        .explicit
        .is_some_and(|explicit| explicit != own.explicit)
}

/// Quita del final del título los «(…)», «[…]» y « - …» cuyas palabras
/// acepte `drop`, y lo normaliza.
fn strip_suffixes(title: &str, drop: fn(&[&str]) -> bool) -> String {
    let mut rest = title.trim();
    loop {
        let cut = if let Some(inner) = rest.strip_suffix(')') {
            inner.rsplit_once('(')
        } else if let Some(inner) = rest.strip_suffix(']') {
            inner.rsplit_once('[')
        } else {
            rest.rsplit_once(" - ")
        };
        let Some((head, tail)) = cut else { break };
        let tail = tail.to_lowercase();
        let words: Vec<&str> = tail
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        if head.trim().is_empty() || !drop(&words) {
            break;
        }
        rest = head.trim_end();
    }
    normalize(rest)
}

fn is_reissue_suffix(words: &[&str]) -> bool {
    const MARKS: [&str; 4] = ["remaster", "remastered", "deluxe", "bonus"];
    const FILLERS: [&str; 5] = ["track", "edition", "version", "digital", "digitally"];
    words.iter().any(|w| MARKS.contains(w))
        && words.iter().all(|w| {
            MARKS.contains(w)
                || FILLERS.contains(w)
                || (w.len() == 4 && w.bytes().all(|b| b.is_ascii_digit()))
        })
}

/// Título de pista sin la marca de remasterización o reedición. «Clean»,
/// «Explicit», «Extended», «Live», «Remix»… siguen siendo otra pista.
pub(crate) fn track_match_key(title: &str) -> String {
    strip_suffixes(title, is_reissue_suffix)
}

/// Además sin «Explicit». «Clean» nunca se quita.
fn explicit_match_key(title: &str) -> String {
    strip_suffixes(title, |words| {
        is_reissue_suffix(words) || matches!(words, ["explicit"] | ["explicit", "version"])
    })
}

/// Además sin «Clean»/«Explicit»: para saber si dos pistas son la misma
/// canción en sus dos versiones.
pub(crate) fn unmarked_key(title: &str) -> String {
    strip_suffixes(title, |words| {
        is_reissue_suffix(words)
            || matches!(
                words,
                ["clean" | "explicit"] | ["clean" | "explicit", "version"]
            )
    })
}

pub(crate) fn normalize_isrc_text(isrc: &str) -> String {
    isrc.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_uppercase()
}

pub(crate) fn normalize(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Título sin los calificadores de edición conocidos: «Album (Deluxe
/// Edition)», «Album [Explicit]» y «Album - 2015 Remaster» dan «album»;
/// «Weezer (Blue Album)» conserva lo suyo.
pub fn base_title(title: &str) -> String {
    crate::services::library_dedup::release_title_key(title)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local(
        id: i64,
        title: &str,
        isrc: Option<&str>,
        ms: i64,
        n: i64,
        album_id: i64,
        album: &str,
    ) -> LocalAlbumTrack {
        LocalAlbumTrack {
            id,
            title: title.into(),
            artist: Some("Band".into()),
            isrc: isrc.map(Into::into),
            duration_ms: Some(ms),
            track_number: Some(n),
            disc_number: Some(1),
            album_id,
            album_title: album.into(),
            explicit: false,
        }
    }

    fn remote(id: &str, title: &str, isrc: Option<&str>, ms: i64, n: i32) -> CatalogAlbumTrack {
        CatalogAlbumTrack {
            id: id.into(),
            title: title.into(),
            artist: "Band".into(),
            isrc: isrc.map(Into::into),
            duration_ms: ms,
            track_number: Some(n),
            disc_number: Some(1),
            explicit: None,
        }
    }

    fn catalog(title: &str, explicit: bool) -> CatalogAlbumTrack {
        CatalogAlbumTrack {
            id: "r1".into(),
            title: title.into(),
            artist: "Band".into(),
            isrc: None,
            duration_ms: 200_000,
            track_number: Some(1),
            disc_number: Some(1),
            explicit: Some(explicit),
        }
    }

    fn matched(own: &str, own_explicit: bool, remote: &str, explicit: bool) -> bool {
        let mut track = local(1, own, None, 200_000, 1, 2, "Album (Other)");
        track.explicit = own_explicit;
        let rows = merge_tracklist(
            1,
            &[track],
            &[catalog(remote, explicit)],
            Some(("qobuz", 2)),
        );
        rows[0].library_track_id.is_some()
    }

    #[test]
    fn only_reissue_marks_are_ignored_when_matching_tracks() {
        assert!(matched("Song", false, "Song (2015 Remaster)", false));
        assert!(matched("Song - Remastered 2011", false, "Song", false));
        assert!(matched("Song", false, "Song [Bonus Track]", false));
        for other in [
            "Song (Extended)",
            "Song (Live)",
            "Song (Remix)",
            "Song - Radio Edit",
            "Song (Demo)",
            "Song (Instrumental)",
        ] {
            assert!(!matched("Song", false, other, false), "{other}");
        }
    }

    #[test]
    fn clean_and_explicit_tracks_never_stand_in_for_each_other() {
        assert!(!matched("Song (Clean)", false, "Song (Explicit)", true));
        assert!(!matched("Song (Clean)", false, "Song", true));
        assert!(!matched("Song", false, "Song", true));
        assert!(!matched("Song", true, "Song", false));
        assert!(matched("Song", true, "Song", true));
        // La limpia de otra edición tampoco se lista junto a la explícita.
        let other = local(1, "Song (Clean)", None, 200_000, 1, 2, "Album (Clean)");
        let rows = merge_tracklist(1, &[other], &[catalog("Song", true)], Some(("qobuz", 2)));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].library_track_id, None);
    }

    #[test]
    fn an_explicit_marker_matches_only_between_explicit_tracks() {
        assert!(matched("Song (Explicit)", true, "Song", true));
        assert!(matched("Song [Explicit]", true, "Song", true));
        assert!(!matched("Song (Explicit)", true, "Song", false));
        assert!(!matched("Song (Explicit)", false, "Song", true));
        assert!(!matched("Song (Clean)", true, "Song", true));
    }

    #[test]
    fn base_title_drops_edition_suffixes() {
        assert_eq!(base_title("Album (Deluxe Edition)"), "album");
        assert_eq!(base_title("Album [Explicit]"), "album");
        assert_eq!(base_title("Album - Remastered 2011"), "album");
        assert_eq!(base_title("Album (Deluxe) [Explicit]"), "album");
        assert_eq!(
            base_title("(What's the Story) Morning Glory?"),
            "whats the story morning glory"
        );
        for edition in [
            "Album (Deluxe Edition)",
            "Album (Super Deluxe)",
            "Album (2015 Remaster)",
            "Album (20th Anniversary Edition)",
            "Album (Collector's Edition)",
            "Album [Complete Edition]",
            "Album (Extended)",
            "Album (Bonus Track Version)",
            "Album [Clean]",
            "Album - EP",
            "Album - Single",
            "Album (1994)",
        ] {
            assert_eq!(base_title(edition), "album", "{edition}");
        }
        assert_ne!(
            base_title("Weezer (Blue Album)"),
            base_title("Weezer (Green Album)")
        );
        assert_ne!(base_title("Weezer (Blue Album)"), base_title("Weezer"));
        assert_ne!(base_title("Album (Live)"), base_title("Album"));
    }

    #[test]
    fn owned_tracks_light_up_and_missing_ones_keep_their_service() {
        // Pistas 1 y 3 en la estándar (álbum 10), la 2 en la deluxe (álbum 11).
        let own = vec![
            local(1, "One", Some("USAAA0000001"), 200_000, 1, 10, "Album"),
            local(3, "Three", None, 180_000, 3, 10, "Album"),
            local(
                2,
                "Two",
                Some("usaaa-00000-02"),
                210_000,
                2,
                11,
                "Album (Deluxe)",
            ),
        ];
        let list = vec![
            remote("q1", "One", Some("USAAA0000001"), 200_000, 1),
            remote("q2", "Two", Some("USAAA0000002"), 210_000, 2),
            remote("q3", "Three", Some("USAAA0000003"), 181_000, 3),
            remote("q4", "Four", Some("USAAA0000004"), 190_000, 4),
        ];
        let merged = merge_tracklist(10, &own, &list, Some(("qobuz", 2)));
        assert_eq!(merged.len(), 4);
        assert_eq!(merged[0].library_track_id, Some(1));
        assert_eq!(merged[0].matched_by.as_deref(), Some("isrc"));
        assert_eq!(merged[1].library_track_id, Some(2));
        assert_eq!(
            merged[1].library_album_title.as_deref(),
            Some("Album (Deluxe)")
        );
        assert_eq!(merged[2].library_track_id, Some(3));
        assert_eq!(merged[2].matched_by.as_deref(), Some("title"));
        assert_eq!(merged[3].library_track_id, None);
        assert_eq!(merged[3].service.as_deref(), Some("qobuz"));
        assert_eq!(merged[3].service_track_id.as_deref(), Some("q4"));
    }

    #[test]
    fn same_title_with_a_different_length_is_not_the_same_track() {
        let own = vec![local(5, "Song", None, 300_000, 1, 10, "Album")];
        let list = vec![remote("t1", "Song", None, 200_000, 1)];
        let merged = merge_tracklist(10, &own, &list, Some(("tidal", 5)));
        assert_eq!(
            merged.len(),
            2,
            "the owned version stays, the other one shows as missing"
        );
        assert_eq!(merged[0].library_track_id, None);
        assert_eq!(merged[1].library_track_id, Some(5));
    }

    #[test]
    fn without_a_service_list_only_this_album_is_shown_in_order() {
        let own = vec![
            local(2, "Two", None, 1, 2, 10, "Album"),
            local(1, "One", None, 1, 1, 10, "Album"),
            local(9, "Other", None, 1, 1, 11, "Album (Deluxe)"),
        ];
        let merged = merge_tracklist(10, &own, &[], None);
        let ids: Vec<_> = merged.iter().map(|t| t.library_track_id).collect();
        assert_eq!(ids, vec![Some(1), Some(2)]);
    }

    #[test]
    fn pick_album_prefers_the_most_complete_edition_of_the_same_record() {
        let album = |id: &str, title: &str, artist: &str, n: i64| CatalogAlbum {
            id: id.into(),
            title: title.into(),
            artist: Some(artist.into()),
            track_count: Some(n),
            released_at: None,
            cover_url: None,
            upc: None,
            explicit: None,
        };
        let items = vec![
            album("a", "Album", "Band", 10),
            album("b", "Album (Deluxe)", "Band", 16),
            album("c", "Album Live", "Band", 20),
            album("d", "Album (Deluxe)", "Someone Else", 30),
        ];
        assert_eq!(
            pick_album(&items, "Album", Some("Band"), false).map(|a| a.id),
            Some("b".into())
        );
        assert!(pick_album(&items, "Nothing", Some("Band"), false).is_none());
    }
}
