//! Álbum completo bajo pedido (decisión del 2026-12-25, docs/features/track-browser.md).
//!
//! La vista de álbum pide la lista entera al servicio solo al abrirse; nada se
//! importa. Las pistas propias se reconocen aunque vivan en otra edición del
//! álbum (deluxe, explícita, estándar): primero por ISRC y luego por título y
//! duración. Lo que el usuario no tiene vuelve marcado con su servicio.

use super::*;
use crate::services::catalog_search::{
    CatalogAlbum, CatalogAlbumTrack, CatalogPageRequest, CatalogSearchGateway, CatalogSearchRequest,
};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// Servicios a los que se pide la lista, en orden de preferencia.
const TRACKLIST_SERVICES: [&str; 2] = ["qobuz", "tidal"];
/// Caché corta: reabrir el álbum no vuelve a llamar al servicio.
const CACHE_TTL: Duration = Duration::from_secs(10 * 60);
/// Diferencia máxima de duración para reconocer una pista por título.
const DURATION_TOLERANCE_MS: i64 = 3_000;

static CACHE: LazyLock<Mutex<HashMap<i64, (Instant, FullAlbumTracklist)>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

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
    pub service_track_id: Option<String>,
    pub isrc: Option<String>,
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
}

#[tauri::command]
pub async fn get_full_album_tracklist(
    state: State<'_, AppState>,
    album_id: i64,
    refresh: Option<bool>,
) -> Result<FullAlbumTracklist, String> {
    if refresh != Some(true) {
        if let Some((at, cached)) = CACHE.lock().ok().and_then(|c| c.get(&album_id).cloned()) {
            if at.elapsed() < CACHE_TTL {
                return Ok(cached);
            }
        }
    }
    let gateway = CatalogSearchGateway::new(state.db.clone());
    let result = build_full_album_tracklist(&state.db, &gateway, album_id).await?;
    if result.error.is_none() {
        if let Ok(mut cache) = CACHE.lock() {
            cache.insert(album_id, (Instant::now(), result.clone()));
        }
    }
    Ok(result)
}

/// Núcleo testeable: lee lo propio, pide la lista y las junta.
pub async fn build_full_album_tracklist(
    db: &DbPool,
    gateway: &CatalogSearchGateway,
    album_id: i64,
) -> Result<FullAlbumTracklist, String> {
    let (title, artist) = album_identity(db, album_id).await?;
    let local = local_edition_tracks(db, album_id, &title, artist.as_deref()).await?;

    let mut best: Option<(String, CatalogAlbum, Vec<CatalogAlbumTrack>)> = None;
    let mut errors: Vec<String> = Vec::new();
    for service in TRACKLIST_SERVICES {
        match remote_tracklist(gateway, service, &title, artist.as_deref()).await {
            Ok(Some((album, tracks))) => {
                let better = best
                    .as_ref()
                    .is_none_or(|(_, _, current)| tracks.len() > current.len());
                if better {
                    best = Some((service.to_string(), album, tracks));
                }
            }
            Ok(None) => {}
            Err(error) => errors.push(format!("{service}: {error}")),
        }
    }

    Ok(match best {
        Some((service, album, remote)) => FullAlbumTracklist {
            album_id,
            tracks: merge_tracklist(album_id, &local, &remote, &service),
            service: Some(service),
            service_album_id: Some(album.id),
            service_album_title: Some(album.title),
            error: None,
        },
        None => FullAlbumTracklist {
            album_id,
            tracks: merge_tracklist(album_id, &local, &[], ""),
            service: None,
            service_album_id: None,
            service_album_title: None,
            error: Some(if errors.is_empty() {
                "No service has this album".to_string()
            } else {
                errors.join("; ")
            }),
        },
    })
}

async fn album_identity(db: &DbPool, album_id: i64) -> Result<(String, Option<String>), String> {
    sqlx::query_as::<_, (String, Option<String>)>(
        r#"
        SELECT al.title,
               (SELECT ar.name FROM artists ar JOIN album_artists aa ON aa.artist_id = ar.id
                WHERE aa.album_id = al.id ORDER BY aa.is_primary DESC, ar.id LIMIT 1)
        FROM albums al WHERE al.id = ?
        "#,
    )
    .bind(album_id)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Database error reading album: {e}"))?
    .ok_or_else(|| "Album not found".to_string())
}

/// Pistas propias de este álbum y de sus otras ediciones: mismo título base
/// (sin «(Deluxe)», «[Explicit]»…) y mismo artista principal.
async fn local_edition_tracks(
    db: &DbPool,
    album_id: i64,
    title: &str,
    artist: Option<&str>,
) -> Result<Vec<LocalAlbumTrack>, String> {
    let rows: Vec<(
        i64,
        String,
        Option<String>,
        Option<String>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
        i64,
        String,
    )> = sqlx::query_as(
        r#"
            SELECT t.id, t.title,
                   (SELECT ar.name FROM artists ar JOIN track_artists ta ON ta.artist_id = ar.id
                    WHERE ta.track_id = t.id ORDER BY ta.is_primary DESC, ar.id LIMIT 1),
                   t.isrc, t.duration_ms, t.track_number, t.disc_number, al.id, al.title
            FROM tracks t
            JOIN albums al ON al.id = t.album_id
            WHERE (al.id = ?1 OR al.id IN (
                SELECT a2.id FROM albums a2
                JOIN album_artists aa2 ON aa2.album_id = a2.id
                JOIN artists ar2 ON ar2.id = aa2.artist_id
                WHERE LOWER(ar2.name) = LOWER(?2)
            ))
            "#,
    )
    .bind(album_id)
    .bind(artist.unwrap_or(""))
    .fetch_all(db)
    .await
    .map_err(|e| format!("Database error reading album tracks: {e}"))?;
    let base = base_title(title);
    Ok(rows
        .into_iter()
        .filter(|row| row.7 == album_id || base_title(&row.8) == base)
        .map(|row| LocalAlbumTrack {
            id: row.0,
            title: row.1,
            artist: row.2,
            isrc: row.3,
            duration_ms: row.4,
            track_number: row.5,
            disc_number: row.6,
            album_id: row.7,
            album_title: row.8,
        })
        .collect())
}

async fn remote_tracklist(
    gateway: &CatalogSearchGateway,
    service: &str,
    title: &str,
    artist: Option<&str>,
) -> Result<Option<(CatalogAlbum, Vec<CatalogAlbumTrack>)>, String> {
    let query = match artist.map(str::trim).filter(|a| !a.is_empty()) {
        Some(artist) => format!("{artist} {title}"),
        None => title.to_string(),
    };
    let request = CatalogSearchRequest::new(query, CatalogPageRequest::new(0, 25))
        .map_err(|e| e.to_string())?;
    let Some(response) = gateway.search_one(service, &request).await else {
        return Ok(None);
    };
    let page = match response.albums.page {
        Some(page) => page,
        None => {
            return Err(response
                .albums
                .error
                .map(|failure| failure.message)
                .unwrap_or_else(|| "search failed".to_string()))
        }
    };
    let Some(album) = pick_album(&page.items, title, artist) else {
        return Ok(None);
    };
    let tracks = gateway
        .album_tracks(service, &album.id)
        .await
        .map_err(|e| e.to_string())?;
    Ok(Some((album, tracks)))
}

/// Entre los resultados con el mismo título base y artista, la edición más
/// completa (más pistas); a igualdad, la de título idéntico.
pub fn pick_album(
    items: &[CatalogAlbum],
    title: &str,
    artist: Option<&str>,
) -> Option<CatalogAlbum> {
    let base = base_title(title);
    items
        .iter()
        .filter(|album| base_title(&album.title) == base)
        .filter(|album| match (artist, album.artist.as_deref()) {
            (Some(wanted), Some(found)) => {
                normalize(found).contains(&normalize(wanted))
                    || normalize(wanted).contains(&normalize(found))
            }
            _ => true,
        })
        .max_by_key(|album| {
            (
                album.track_count.unwrap_or(0),
                i64::from(normalize(&album.title) == normalize(title)),
            )
        })
        .cloned()
}

/// Junta la lista del servicio con lo propio. Cada pista propia se usa una
/// vez; las que no aparecen en la lista quedan al final (otra edición, o una
/// versión que el servicio no trae).
pub fn merge_tracklist(
    album_id: i64,
    local: &[LocalAlbumTrack],
    remote: &[CatalogAlbumTrack],
    service: &str,
) -> Vec<FullAlbumTrack> {
    let mut used = vec![false; local.len()];
    // Las propias de este álbum ganan a las de otras ediciones.
    let order: Vec<usize> = {
        let mut idx: Vec<usize> = (0..local.len()).collect();
        idx.sort_by_key(|&i| i64::from(local[i].album_id != album_id));
        idx
    };
    let mut out = Vec::with_capacity(remote.len().max(local.len()));
    for track in remote {
        let isrc = track
            .isrc
            .as_deref()
            .map(normalize_isrc_text)
            .filter(|s| !s.is_empty());
        let by_isrc = isrc.as_ref().and_then(|isrc| {
            order.iter().copied().find(|&i| {
                !used[i] && local[i].isrc.as_deref().map(normalize_isrc_text).as_ref() == Some(isrc)
            })
        });
        let found = by_isrc.map(|i| (i, "isrc")).or_else(|| {
            order
                .iter()
                .copied()
                .find(|&i| {
                    !used[i]
                        && normalize(&local[i].title) == normalize(&track.title)
                        && local[i]
                            .duration_ms
                            .is_none_or(|d| (d - track.duration_ms).abs() <= DURATION_TOLERANCE_MS)
                })
                .map(|i| (i, "title"))
        });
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
            service: Some(service.to_string()),
            service_track_id: Some(track.id.clone()),
            isrc: isrc.clone(),
        };
        if let Some((i, how)) = found {
            used[i] = true;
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
            service_track_id: None,
            isrc: own.isrc.clone(),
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

fn normalize_isrc_text(isrc: &str) -> String {
    isrc.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_uppercase()
}

fn normalize(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Título sin el sufijo de edición: «Album (Deluxe Edition)», «Album [Explicit]»
/// y «Album - Remastered» dan «album».
pub fn base_title(title: &str) -> String {
    let mut t = title.trim().to_string();
    loop {
        let trimmed = t.trim_end();
        let cut = if trimmed.ends_with(')') {
            trimmed.rfind('(')
        } else if trimmed.ends_with(']') {
            trimmed.rfind('[')
        } else {
            None
        };
        match cut {
            Some(i) if i > 0 => t = trimmed[..i].to_string(),
            _ => break,
        }
    }
    let lower = t.to_lowercase();
    for marker in [
        " - deluxe",
        " - remaster",
        " - explicit",
        " - expanded",
        " - special",
        " - anniversary",
    ] {
        if let Some(i) = lower.find(marker) {
            t.truncate(i);
            break;
        }
    }
    normalize(&t)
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
        }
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
        let merged = merge_tracklist(10, &own, &list, "qobuz");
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
        let merged = merge_tracklist(10, &own, &list, "tidal");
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
        let merged = merge_tracklist(10, &own, &[], "");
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
        };
        let items = vec![
            album("a", "Album", "Band", 10),
            album("b", "Album (Deluxe)", "Band", 16),
            album("c", "Album Live", "Band", 20),
            album("d", "Album (Deluxe)", "Someone Else", 30),
        ];
        assert_eq!(
            pick_album(&items, "Album", Some("Band")).map(|a| a.id),
            Some("b".into())
        );
        assert!(pick_album(&items, "Nothing", Some("Band")).is_none());
    }
}
