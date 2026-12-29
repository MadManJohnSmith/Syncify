//! Mixes de Tidal (personales y de radio) importados por URL como playlist.
//!
//! Un mix no sale en `/users/{id}/playlists`, así que ningún sync de cuenta lo
//! trae: entra solo cuando el usuario pega su URL o refresca la playlist ya
//! importada. Su identidad remota es `mix:<id>`, que lo distingue del UUID de
//! una playlist y viaja por la misma ruta (`only_playlist_ids`, `playlist_sources`,
//! modos de conflicto).
//!
//! Contrato del proveedor, no documentado por Tidal (ver
//! `docs/features/playlist-system.md`, «Mixes de Tidal»):
//!
//! - `GET /v1/pages/mix?mixId=…&deviceType=BROWSER`: título, tipo y primera
//!   lista de pistas (módulos `MIX_HEADER` y `TRACK_LIST`).
//! - `GET /v1/mixes/{id}/items`: las pistas con la misma envoltura que los
//!   ítems de una playlist. Se pide solo si la página no trae la lista completa
//!   con ISRC.

use super::tidal::{
    should_continue_tidal_pagination, with_provider_ids, TidalClient, TidalPlaylist,
    TidalPlaylistTrackItem, TidalTrack,
};
use serde::Deserialize;
use serde_json::Value;
use sqlx::SqlitePool;
use std::collections::HashSet;

/// Prefijo de la identidad remota de un mix en `service_playlist_id`.
const MIX_ID_PREFIX: &str = "mix:";

const NOT_A_MIX_URL: &str =
    "This is not a Tidal mix link. It should look like https://tidal.com/mix/<id>.";

/// Id del proveedor si esta identidad remota es un mix.
pub fn mix_id_of(service_playlist_id: &str) -> Option<&str> {
    service_playlist_id.trim().strip_prefix(MIX_ID_PREFIX)
}

pub fn mix_playlist_id(mix_id: &str) -> String {
    format!("{MIX_ID_PREFIX}{mix_id}")
}

/// Id del mix de una URL `tidal.com/mix/<id>` o `tidal.com/browse/mix/<id>`,
/// en cualquier subdominio y con los sufijos de compartir (`/u`, `?u`).
pub fn parse_mix_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let with_scheme = if trimmed.contains("://") {
        trimmed.to_string()
    } else {
        format!("https://{trimmed}")
    };
    let url = reqwest::Url::parse(&with_scheme).map_err(|_| NOT_A_MIX_URL.to_string())?;
    let host = url.host_str().unwrap_or_default().to_lowercase();
    if host != "tidal.com" && !host.ends_with(".tidal.com") {
        return Err(NOT_A_MIX_URL.to_string());
    }
    let mut segments = url
        .path_segments()
        .into_iter()
        .flatten()
        .filter(|segment| !segment.is_empty())
        .skip_while(|segment| *segment == "browse");
    match (segments.next(), segments.next()) {
        (Some("mix"), Some(id)) if id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') => {
            Ok(id.to_string())
        }
        _ => Err(NOT_A_MIX_URL.to_string()),
    }
}

/// Un mix leído entero: se pide todo antes de escribir nada, de modo que una
/// página caída no deja la playlist a medias ni mezcla dos versiones del mix.
#[derive(Debug, Clone)]
pub struct TidalMix {
    /// Con `track_count` igual a `tracks.len()`: es lo que certifica la
    /// observación completa en `finish_playlist_import`.
    pub playlist: TidalPlaylist,
    pub tracks: Vec<TidalPlaylistTrackItem>,
    /// Vídeos y entradas sin pista que Tidal ya no ofrece.
    pub skipped: usize,
}

#[derive(Debug, Default)]
struct MixItems {
    tracks: Vec<TidalPlaylistTrackItem>,
    skipped: usize,
}

impl MixItems {
    /// Acepta la pista suelta (`TRACK_LIST`) y la envuelta en `{item, type}`.
    fn push(&mut self, raw: &Value) {
        let kind = raw.get("type").and_then(Value::as_str).unwrap_or("track");
        let wrapped = raw.get("item");
        let is_video = wrapped.is_some() && !kind.eq_ignore_ascii_case("track");
        match with_provider_ids::<_, TidalTrack>(wrapped.unwrap_or(raw).clone()) {
            Ok(item) if !is_video => self.tracks.push(TidalPlaylistTrackItem {
                item,
                item_type: "track".to_string(),
                date_added: crate::services::tidal::extract_tidal_playlist_item_added_at(raw),
            }),
            _ => self.skipped += 1,
        }
    }

    fn all_have_isrc(&self) -> bool {
        self.tracks.iter().all(|track| {
            track
                .item
                .isrc
                .as_deref()
                .is_some_and(|isrc| !isrc.trim().is_empty())
        })
    }
}

#[derive(Debug, Deserialize)]
struct MixItemsPage {
    items: Vec<Value>,
    #[serde(rename = "totalNumberOfItems", default)]
    total: i64,
}

/// Primer módulo de `pages/mix` que trae `key`.
fn page_module<'a>(page: &'a Value, key: &str) -> Option<&'a Value> {
    page.get("rows")?
        .as_array()?
        .iter()
        .filter_map(|row| row.get("modules")?.as_array())
        .flatten()
        .find_map(|module| module.get(key).filter(|value| value.is_object()))
}

fn text(value: &Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

/// Un mix de radio suele titularse igual para cualquier pista o artista; el
/// subtítulo es lo que lo distingue en la lista de playlists.
fn mix_name(header: &Value) -> String {
    let title = text(header, "title").unwrap_or_else(|| "Tidal mix".to_string());
    let is_radio = matches!(
        header.get("mixType").and_then(Value::as_str),
        Some("TRACK_MIX" | "ARTIST_MIX" | "SONGWRITER_MIX" | "PRODUCER_MIX")
    );
    match text(header, "subTitle") {
        Some(subtitle) if is_radio && subtitle != title => format!("{title}: {subtitle}"),
        _ => title,
    }
}

fn unavailable(detail: &str) -> String {
    format!(
        "Tidal did not return this mix. It may have expired or belong to another account ({detail})."
    )
}

/// 404 o 403 al leer un mix hablan de ese mix, no de la sesión: renovarla o
/// marcar la cuenta por ellos sería un falso «vuelve a conectar».
fn is_mix_rejection(error: &str) -> bool {
    error.starts_with("Tidal API error 404")
        || error.starts_with("RequiresAuth: Tidal API authentication failed (HTTP 403")
}

impl TidalClient {
    /// Lee un mix completo: nombre y todas sus pistas.
    pub async fn get_mix(&self, mix_id: &str) -> Result<TidalMix, String> {
        let page: Value = self
            .fetch_page_with_retry("mix", 0, || async {
                self.get_json(
                    "mix",
                    "pages/mix",
                    &[("mixId", mix_id), ("deviceType", "BROWSER")],
                )
                .await
            })
            .await
            .map_err(|e| {
                if is_mix_rejection(&e) {
                    unavailable(&e)
                } else {
                    e
                }
            })?;
        let header = page_module(&page, "mix").ok_or_else(|| unavailable("empty page"))?;

        let mut listed = MixItems::default();
        let mut listed_complete = false;
        if let Some(list) = page_module(&page, "pagedList") {
            let raw = list.get("items").and_then(Value::as_array);
            let total = list.get("totalNumberOfItems").and_then(Value::as_u64);
            for item in raw.into_iter().flatten() {
                listed.push(item);
            }
            listed_complete =
                raw.is_some_and(|items| total.is_none_or(|total| items.len() as u64 >= total));
        }

        let items = if listed_complete && listed.all_have_isrc() {
            listed
        } else {
            match self.get_mix_items(mix_id).await {
                Ok(items) => items,
                // La página ya trajo la lista entera; solo faltaba algún ISRC.
                Err(e) if listed_complete && is_mix_rejection(&e) => listed,
                Err(e) if is_mix_rejection(&e) => return Err(unavailable(&e)),
                Err(e) => return Err(e),
            }
        };
        if items.tracks.is_empty() {
            return Err(if items.skipped > 0 {
                "This Tidal mix has no music tracks to import, only videos or unavailable items."
                    .to_string()
            } else {
                unavailable("no tracks")
            });
        }

        Ok(TidalMix {
            playlist: TidalPlaylist {
                uuid: mix_playlist_id(mix_id),
                title: mix_name(header),
                description: text(header, "subTitle"),
                track_count: items.tracks.len() as i32,
                creator: None,
                public_playlist: Some(false),
            },
            tracks: items.tracks,
            skipped: items.skipped,
        })
    }

    async fn get_mix_items(&self, mix_id: &str) -> Result<MixItems, String> {
        const PAGE_SIZE: i32 = 100;
        let path = format!("mixes/{mix_id}/items");
        let mut items = MixItems::default();
        let mut seen: HashSet<String> = HashSet::new();
        let mut offset: i32 = 0;
        loop {
            let page: MixItemsPage = self
                .fetch_page_with_retry("mix items", offset, || {
                    let path = path.as_str();
                    async move {
                        self.get_json(
                            "mix items",
                            path,
                            &[
                                ("offset", &offset.to_string()),
                                ("limit", &PAGE_SIZE.to_string()),
                            ],
                        )
                        .await
                    }
                })
                .await?;
            let before = seen.len();
            for raw in &page.items {
                if seen.insert(raw.to_string()) {
                    items.push(raw);
                }
            }
            offset += page.items.len() as i32;
            // Una página sin nada nuevo es un servidor que ignora `offset`.
            let repeated = !page.items.is_empty() && seen.len() == before;
            if repeated
                || !should_continue_tidal_pagination(page.items.len(), offset as u64, page.total)
            {
                // Aceptar una lista corta quitaría pistas de la playlist.
                if page.total > 0 && (repeated || i64::from(offset) < page.total) {
                    return Err(format!(
                        "Tidal returned only part of this mix ({} of {} items). Nothing was \
                         changed; try again later.",
                        seen.len(),
                        page.total
                    ));
                }
                return Ok(items);
            }
        }
    }
}

/// Reabre una playlist (mix o no) que el usuario borró: el tombstone impide que
/// un sync la recree sola, pero pegar otra vez su URL es pedirla de vuelta.
/// Olvida la huella de la fuente que la pide, para que su contenido se adopte
/// como en una primera importación sea cual sea el modo de conflicto; las
/// huellas de otras fuentes no se tocan.
pub async fn reopen_deleted_mix(
    db: &SqlitePool,
    account_id: i64,
    service_playlist_id: &str,
) -> Result<(), sqlx::Error> {
    let mut tx = db.begin().await?;
    let reopened: Option<i64> = sqlx::query_scalar(
        "UPDATE playlists SET deleted_at = NULL, updated_at = CURRENT_TIMESTAMP
         WHERE deleted_at IS NOT NULL
           AND id = (SELECT playlist_id FROM playlist_sources
                     WHERE account_id = ? AND service_playlist_id = ?)
         RETURNING id",
    )
    .bind(account_id)
    .bind(service_playlist_id)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(playlist_id) = reopened {
        sqlx::query(
            "UPDATE playlist_sources SET provider_track_ids = NULL
             WHERE playlist_id = ? AND account_id = ? AND service_playlist_id = ?",
        )
        .bind(playlist_id)
        .bind(account_id)
        .bind(service_playlist_id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reconoce_las_urls_de_un_mix_y_rechaza_lo_demas() {
        for url in [
            "https://tidal.com/mix/001cef7389daa048adc4e5f9f1c7fd",
            "https://tidal.com/browse/mix/001cef7389daa048adc4e5f9f1c7fd?u",
            "https://listen.tidal.com/mix/001cef7389daa048adc4e5f9f1c7fd/u",
            "  tidal.com/mix/001cef7389daa048adc4e5f9f1c7fd ",
        ] {
            assert_eq!(
                parse_mix_url(url).as_deref(),
                Ok("001cef7389daa048adc4e5f9f1c7fd"),
                "{url}"
            );
        }
        for url in [
            "https://tidal.com/playlist/1b418bb8-90a7-4f87-901d-707993838346",
            "https://tidal.com/mix/",
            "https://tidal.com/mix/..%2Fusers",
            "https://nottidal.com/mix/001cef7389daa048adc4e5f9f1c7fd",
            "https://example.com/tidal.com/mix/001cef",
            "",
        ] {
            assert!(parse_mix_url(url).is_err(), "{url}");
        }
    }

    #[test]
    fn el_nombre_distingue_las_radios_y_respeta_los_mixes_personales() {
        let cases = [
            (
                serde_json::json!({"title": "My Mix 1", "subTitle": "Artist A, Artist B", "mixType": "DISCOVERY_MIX"}),
                "My Mix 1",
            ),
            (
                serde_json::json!({"title": "Track Radio", "subTitle": "Song X", "mixType": "TRACK_MIX"}),
                "Track Radio: Song X",
            ),
            (serde_json::json!({"title": "  "}), "Tidal mix"),
        ];
        for (header, expected) in cases {
            assert_eq!(mix_name(&header), expected);
        }
    }
}
