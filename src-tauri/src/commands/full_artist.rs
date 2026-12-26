//! Discografía completa del artista bajo pedido (2026-12-25): los lanzamientos
//! que el servicio tiene y la biblioteca no. Solo lectura hasta que el usuario
//! pulsa Add en uno.

use super::*;
use crate::commands::full_album::{
    base_title, best_edition, normalize, service_id, TtlCache, TRACKLIST_SERVICES,
};
use crate::services::catalog_search::{
    CatalogAlbum, CatalogPageRequest, CatalogSearchErrorKind, CatalogSearchGateway,
    CatalogSearchRequest, MAX_CATALOG_PAGE_SIZE,
};
use std::collections::BTreeMap;
use std::sync::LazyLock;

/// Tope de páginas de álbumes que se piden a cada servicio.
const MAX_PAGES: u32 = 3;

/// Lanzamientos del servicio, con el nombre del servicio.
#[derive(Debug, Clone, Default)]
pub struct ArtistReleases {
    items: Vec<(String, CatalogAlbum)>,
    /// Algún servicio tiene más álbumes de los que se piden.
    truncated: bool,
}

pub type ArtistCache = TtlCache<ArtistReleases>;

static ARTIST_CACHE: LazyLock<ArtistCache> = LazyLock::new(ArtistCache::default);

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MissingRelease {
    pub title: String,
    pub release_year: Option<i64>,
    pub track_count: Option<i64>,
    pub cover_url: Option<String>,
    pub upc: Option<String>,
    pub explicit: Option<bool>,
    pub service: String,
    pub service_album_id: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ArtistDiscography {
    pub artist_id: i64,
    /// Solo los lanzamientos que faltan en la biblioteca.
    pub releases: Vec<MissingRelease>,
    /// Motivo por el que no se pudo consultar (sin conexión, sin cuenta…).
    pub error: Option<String>,
    /// Se llegó al tope de resultados de un servicio: puede faltar algo.
    pub truncated: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AddArtistAlbumReport {
    pub album_id: i64,
    /// `false`: ya estaba en la biblioteca.
    pub created: bool,
}

#[derive(Debug, sqlx::FromRow)]
struct LocalRelease {
    id: i64,
    title: String,
    release_date: Option<String>,
    upc: Option<String>,
    qobuz_id: Option<String>,
    tidal_id: Option<String>,
    by_artist: bool,
}

#[tauri::command]
pub async fn get_full_artist_discography(
    state: State<'_, AppState>,
    artist_id: i64,
    force_refresh: Option<bool>,
) -> Result<ArtistDiscography, String> {
    let gateway = CatalogSearchGateway::new(state.db.clone());
    build_artist_discography(
        &state.db,
        &gateway,
        &ARTIST_CACHE,
        artist_id,
        force_refresh == Some(true),
    )
    .await
}

/// Guarda en la biblioteca un lanzamiento que falta: la ficha del álbum pide
/// después su lista de pistas.
#[tauri::command]
pub async fn add_missing_artist_album(
    state: State<'_, AppState>,
    artist_id: i64,
    service: String,
    service_album_id: String,
) -> Result<AddArtistAlbumReport, String> {
    let gateway = CatalogSearchGateway::new(state.db.clone());
    perform_add_missing_artist_album(
        &state.db,
        &gateway,
        &ARTIST_CACHE,
        artist_id,
        &service,
        &service_album_id,
    )
    .await
}

pub async fn build_artist_discography(
    db: &DbPool,
    gateway: &CatalogSearchGateway,
    cache: &ArtistCache,
    artist_id: i64,
    force_refresh: bool,
) -> Result<ArtistDiscography, String> {
    let releases = match remote_releases(db, gateway, cache, artist_id, force_refresh).await? {
        Ok(releases) => releases,
        Err(error) => {
            return Ok(ArtistDiscography {
                artist_id,
                releases: Vec::new(),
                error: Some(error),
                truncated: false,
            })
        }
    };
    let local = local_releases(db, artist_id).await?;

    // Las ediciones de un mismo disco (título base y año) son una sola tarjeta.
    let mut groups: BTreeMap<(String, Option<i64>), Vec<&(String, CatalogAlbum)>> = BTreeMap::new();
    for release in &releases.items {
        groups
            .entry((base_title(&release.1.title), release_year(&release.1)))
            .or_default()
            .push(release);
    }
    let mut missing: Vec<MissingRelease> = groups
        .into_values()
        .filter(|editions| {
            !editions
                .iter()
                .any(|(service, album)| find_local(&local, service, album).is_some())
        })
        .filter_map(|editions| {
            let title = editions.first()?.1.title.clone();
            let albums = editions.iter().map(|(_, album)| album).collect();
            let best = best_edition(albums, &title, false)?;
            let (service, _) = editions.iter().find(|(_, album)| album == best)?;
            Some(MissingRelease {
                title: best.title.clone(),
                release_year: release_year(best),
                track_count: best.track_count,
                cover_url: best.cover_url.clone(),
                upc: best.upc.clone(),
                explicit: best.explicit,
                service: service.clone(),
                service_album_id: best.id.clone(),
            })
        })
        .collect();
    missing.sort_by(|a, b| {
        b.release_year
            .cmp(&a.release_year)
            .then_with(|| a.title.cmp(&b.title))
    });
    Ok(ArtistDiscography {
        artist_id,
        releases: missing,
        error: None,
        truncated: releases.truncated,
    })
}

pub async fn perform_add_missing_artist_album(
    db: &DbPool,
    gateway: &CatalogSearchGateway,
    cache: &ArtistCache,
    artist_id: i64,
    service: &str,
    service_album_id: &str,
) -> Result<AddArtistAlbumReport, String> {
    // Los datos del álbum salen de la respuesta del servicio, no de la vista.
    let releases = remote_releases(db, gateway, cache, artist_id, false)
        .await?
        .map_err(|error| format!("The discography could not be loaded: {error}"))?;
    let (_, album) = releases
        .items
        .iter()
        .find(|(name, album)| name == service && album.id == service_album_id)
        .ok_or_else(|| "This release is no longer in the discography".to_string())?;
    let column = match service {
        "qobuz" => "qobuz_id",
        "tidal" => "tidal_id",
        _ => return Err(format!("Unknown service: {service}")),
    };
    service_id(db, service).await?;

    let db_error = |e: sqlx::Error| format!("Database error adding album: {e}");
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(db_error)?;
    let local = local_releases(&mut *tx, artist_id).await?;
    if let Some(album_id) = find_local(&local, service, album) {
        return Ok(AddArtistAlbumReport {
            album_id,
            created: false,
        });
    }
    let release_date = album
        .released_at
        .and_then(crate::services::library_values::date_from_unix);
    let album_id: i64 = sqlx::query_scalar(&format!(
        "INSERT INTO albums \
         (title, release_date, cover_art_url, upc, {column}, total_tracks, is_stub) \
         VALUES (?, ?, ?, ?, ?, ?, 1) RETURNING id"
    ))
    .bind(&album.title)
    .bind(release_date)
    .bind(&album.cover_url)
    .bind(&album.upc)
    .bind(&album.id)
    .bind(album.track_count.filter(|count| *count > 0))
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    sqlx::query(
        "INSERT OR IGNORE INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)",
    )
    .bind(album_id)
    .bind(artist_id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    Ok(AddArtistAlbumReport {
        album_id,
        created: true,
    })
}

/// Álbumes que el servicio atribuye al artista (nombre exacto, no parecido).
/// El `Err` interior es el motivo por el que ningún servicio respondió.
async fn remote_releases(
    db: &DbPool,
    gateway: &CatalogSearchGateway,
    cache: &ArtistCache,
    artist_id: i64,
    force_refresh: bool,
) -> Result<Result<ArtistReleases, String>, String> {
    let name: String = sqlx::query_scalar("SELECT name FROM artists WHERE id = ?")
        .bind(artist_id)
        .fetch_optional(db)
        .await
        .map_err(|e| format!("Database error reading artist: {e}"))?
        .ok_or_else(|| "Artist not found".to_string())?;
    if !force_refresh {
        if let Some(cached) = cache.get(artist_id) {
            return Ok(Ok(cached));
        }
    }

    let wanted = normalize(&name);
    let mut releases = ArtistReleases::default();
    let mut partial = false;
    let mut errors: Vec<String> = Vec::new();
    let mut answered = false;
    for service in TRACKLIST_SERVICES {
        for page_index in 0..MAX_PAGES {
            let page =
                CatalogPageRequest::new(page_index * MAX_CATALOG_PAGE_SIZE, MAX_CATALOG_PAGE_SIZE);
            let request =
                CatalogSearchRequest::new(name.clone(), page).map_err(|e| e.to_string())?;
            let Some(response) = gateway.search_one(service, &request).await else {
                break;
            };
            let Some(found) = response.albums.page else {
                // Un servicio sin cuenta no está caído.
                partial |= response
                    .albums
                    .error
                    .as_ref()
                    .is_none_or(|failure| failure.kind != CatalogSearchErrorKind::NoAccount);
                let message = response
                    .albums
                    .error
                    .map(|failure| failure.message)
                    .unwrap_or_else(|| "search failed".to_string());
                errors.push(format!("{service}: {message}"));
                break;
            };
            answered = true;
            let more = found.has_more();
            releases.truncated |= more && page_index + 1 == MAX_PAGES;
            releases.items.extend(
                found
                    .items
                    .into_iter()
                    .filter(|album| {
                        album.artist.as_deref().map(normalize).as_deref() == Some(&wanted)
                    })
                    .map(|album| (service.to_string(), album)),
            );
            if !more {
                break;
            }
        }
    }
    if !answered {
        return Ok(Err(if errors.is_empty() {
            "No service is available".to_string()
        } else {
            errors.join("; ")
        }));
    }
    if !partial {
        cache.put(artist_id, releases.clone());
    }
    Ok(Ok(releases))
}

/// Álbumes locales contra los que casar: todos, marcando los del artista.
async fn local_releases<'e, E>(executor: E, artist_id: i64) -> Result<Vec<LocalRelease>, String>
where
    E: sqlx::Executor<'e, Database = sqlx::Sqlite>,
{
    sqlx::query_as(
        "SELECT al.id, al.title, al.release_date, al.upc, al.qobuz_id, al.tidal_id, \
                EXISTS (SELECT 1 FROM album_artists aa \
                        WHERE aa.album_id = al.id AND aa.artist_id = ?) AS by_artist \
         FROM albums al ORDER BY al.id",
    )
    .bind(artist_id)
    .fetch_all(executor)
    .await
    .map_err(|e| format!("Database error reading albums: {e}"))
}

fn release_year(album: &CatalogAlbum) -> Option<i64> {
    album
        .released_at
        .and_then(crate::services::library_values::date_from_unix)
        .and_then(|date| date.get(..4)?.parse().ok())
}

/// El álbum local que es este lanzamiento: por UPC, por id del proveedor o,
/// entre los del artista, por título base y año.
fn find_local(local: &[LocalRelease], service: &str, album: &CatalogAlbum) -> Option<i64> {
    let upc = |value: Option<&str>| {
        value
            .map(|v| v.trim().trim_start_matches('0').to_string())
            .filter(|v| !v.is_empty())
    };
    let wanted_upc = upc(album.upc.as_deref());
    let base = base_title(&album.title);
    let year = release_year(album);
    local
        .iter()
        .find(|own| {
            let stored = match service {
                "qobuz" => own.qobuz_id.as_deref(),
                "tidal" => own.tidal_id.as_deref(),
                _ => None,
            };
            stored == Some(album.id.as_str())
                || (wanted_upc.is_some() && upc(own.upc.as_deref()) == wanted_upc)
        })
        .or_else(|| {
            local.iter().find(|own| {
                let own_year = own
                    .release_date
                    .as_deref()
                    .and_then(|date| date.get(..4)?.parse::<i64>().ok());
                own.by_artist
                    && base_title(&own.title) == base
                    && own_year.zip(year).is_none_or(|(a, b)| a == b)
            })
        })
        .map(|own| own.id)
}
