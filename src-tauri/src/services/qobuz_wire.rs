//! Shared Qobuz API wire models, defensive serde deserializers, genre
//! canonicalization, and deterministic MD5 request signing.
//!
//! Kept free of `tauri`, `sqlx`, and `reqwest` dependencies so both the sync
//! service (`services::qobuz`) and the downloader (`download::qobuz`) share a
//! single pure schema and signing implementation.

use serde::{Deserialize, Serialize};

/// Helper to deserialize ID as either string or integer.
pub fn deserialize_id<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error;
    let value: serde_json::Value = serde::Deserialize::deserialize(deserializer)?;
    match value {
        serde_json::Value::String(s) => Ok(s),
        serde_json::Value::Number(n) => Ok(n.to_string()),
        _ => Err(D::Error::custom("expected string or number")),
    }
}

/// Optional field the sync does not need: a malformed value is left out instead
/// of failing the whole page.
fn deserialize_lenient<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let value: Option<serde_json::Value> = serde::Deserialize::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

/// Helper to deserialize track ID as i64 from either integer or string.
pub fn deserialize_id_i64<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error;
    let value: serde_json::Value = serde::Deserialize::deserialize(deserializer)?;
    match value {
        serde_json::Value::Number(n) => n
            .as_i64()
            .ok_or_else(|| D::Error::custom("invalid integer")),
        serde_json::Value::String(s) => s.parse::<i64>().map_err(D::Error::custom),
        _ => Err(D::Error::custom("expected integer or string")),
    }
}

/// Helper to deserialize optional i64 from integer or string.
pub fn deserialize_opt_id_i64<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value: Option<serde_json::Value> = serde::Deserialize::deserialize(deserializer)?;
    match value {
        Some(serde_json::Value::Number(n)) => Ok(n.as_i64()),
        Some(serde_json::Value::String(s)) => Ok(s.parse::<i64>().ok()),
        _ => Ok(None),
    }
}

/// Helper to deserialize track duration (seconds) from float, integer, or string.
pub fn deserialize_duration_secs<'de, D>(deserializer: D) -> Result<i64, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value: Option<serde_json::Value> = serde::Deserialize::deserialize(deserializer)?;
    match value {
        Some(serde_json::Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(f) = n.as_f64() {
                Ok(f.round() as i64)
            } else {
                Ok(0)
            }
        }
        Some(serde_json::Value::String(s)) => {
            Ok(s.parse::<f64>().map(|f| f.round() as i64).unwrap_or(0))
        }
        _ => Ok(0),
    }
}

/// Helper to deserialize string from either raw string, object, or array.
pub fn deserialize_string_or_stringify<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value: Option<serde_json::Value> = serde::Deserialize::deserialize(deserializer)?;
    match value {
        Some(serde_json::Value::String(s)) => {
            if s.trim().is_empty() {
                Ok(None)
            } else {
                Ok(Some(s))
            }
        }
        Some(serde_json::Value::Object(map)) => {
            if let Some(t) = map.get("title").and_then(|v| v.as_str()) {
                Ok(Some(t.to_string()))
            } else if let Some(n) = map.get("name").and_then(|v| v.as_str()) {
                Ok(Some(n.to_string()))
            } else {
                Ok(serde_json::to_string(&serde_json::Value::Object(map)).ok())
            }
        }
        Some(serde_json::Value::Array(arr)) => {
            Ok(serde_json::to_string(&serde_json::Value::Array(arr)).ok())
        }
        Some(serde_json::Value::Number(n)) => Ok(Some(n.to_string())),
        _ => Ok(None),
    }
}

/// Helper to deserialize artist from object or string.
pub fn deserialize_artist<'de, D>(deserializer: D) -> Result<Option<QobuzArtist>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value: Option<serde_json::Value> = serde::Deserialize::deserialize(deserializer)?;
    match value {
        Some(serde_json::Value::Object(map)) => {
            let id = map.get("id").and_then(|v| {
                if let Some(n) = v.as_i64() {
                    Some(n)
                } else if let Some(s) = v.as_str() {
                    s.parse::<i64>().ok()
                } else {
                    None
                }
            });
            let name = map
                .get("name")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            Ok(Some(QobuzArtist { id, name }))
        }
        Some(serde_json::Value::String(s)) => {
            if s.trim().is_empty() {
                Ok(None)
            } else {
                Ok(Some(QobuzArtist {
                    id: None,
                    name: Some(s),
                }))
            }
        }
        _ => Ok(None),
    }
}

/// Helper to deserialize label from object or string.
pub fn deserialize_label<'de, D>(deserializer: D) -> Result<Option<QobuzLabel>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value: Option<serde_json::Value> = serde::Deserialize::deserialize(deserializer)?;
    match value {
        Some(serde_json::Value::Object(map)) => {
            let id = map.get("id").and_then(|v| {
                if let Some(n) = v.as_i64() {
                    Some(n)
                } else if let Some(s) = v.as_str() {
                    s.parse::<i64>().ok()
                } else {
                    None
                }
            });
            let name = map
                .get("name")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            Ok(Some(QobuzLabel { id, name }))
        }
        Some(serde_json::Value::String(s)) => {
            if s.trim().is_empty() {
                Ok(None)
            } else {
                Ok(Some(QobuzLabel {
                    id: None,
                    name: Some(s),
                }))
            }
        }
        _ => Ok(None),
    }
}

/// Helper to deserialize tracks container from either `{ items: [...], total: ... }` or `[ ... ]`.
pub fn deserialize_tracks_container<'de, D>(
    deserializer: D,
) -> Result<Option<QobuzTracksContainer>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    use serde::de::Error;
    let value: Option<serde_json::Value> = serde::Deserialize::deserialize(deserializer)?;
    let val = match value {
        Some(v) => v,
        None => return Ok(None),
    };

    match val {
        serde_json::Value::Object(map) => {
            if let Some(items_val) = map.get("items") {
                let items: Vec<QobuzTrack> =
                    serde_json::from_value(items_val.clone()).map_err(D::Error::custom)?;
                let total = map
                    .get("total")
                    .and_then(|t| t.as_i64())
                    .map(|t| t as i32)
                    .unwrap_or(items.len() as i32);
                Ok(Some(QobuzTracksContainer { items, total }))
            } else {
                Ok(Some(QobuzTracksContainer {
                    items: Vec::new(),
                    total: 0,
                }))
            }
        }
        serde_json::Value::Array(arr) => {
            let items: Vec<QobuzTrack> =
                serde_json::from_value(serde_json::Value::Array(arr)).map_err(D::Error::custom)?;
            let total = items.len() as i32;
            Ok(Some(QobuzTracksContainer { items, total }))
        }
        serde_json::Value::Null => Ok(None),
        _ => Ok(None),
    }
}

/// Qobuz track from API.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QobuzTrack {
    #[serde(deserialize_with = "deserialize_id_i64")]
    pub id: i64,
    #[serde(default)]
    pub title: Option<String>,
    /// Qobuz keeps "Live", "Acoustic", "Remastered"... apart from the title.
    #[serde(default, deserialize_with = "deserialize_string_or_stringify")]
    pub version: Option<String>,
    #[serde(default, deserialize_with = "deserialize_duration_secs")]
    pub duration: i64,
    #[serde(default)]
    pub isrc: Option<String>,
    #[serde(default, deserialize_with = "deserialize_string_or_stringify")]
    pub copyright: Option<String>,
    #[serde(default, deserialize_with = "deserialize_string_or_stringify")]
    pub performers: Option<String>,
    #[serde(default, deserialize_with = "deserialize_artist")]
    pub composer: Option<QobuzArtist>,
    #[serde(default, deserialize_with = "deserialize_string_or_stringify")]
    pub work: Option<String>,
    #[serde(default)]
    pub track_number: Option<i32>,
    #[serde(default)]
    pub media_number: Option<i32>, // This is the disc number in Qobuz API
    #[serde(default)]
    pub maximum_bit_depth: Option<i32>,
    #[serde(default)]
    pub maximum_sampling_rate: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_lenient")]
    pub parental_warning: Option<bool>,
    #[serde(default, deserialize_with = "deserialize_lenient")]
    pub bpm: Option<u32>,
    #[serde(default, deserialize_with = "deserialize_artist")]
    pub performer: Option<QobuzArtist>,
    #[serde(default)]
    pub album: Option<QobuzAlbum>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct QobuzArtist {
    #[serde(default, deserialize_with = "deserialize_opt_id_i64")]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
}

/// Backward-compatible alias for callers that previously referenced `download::qobuz::QobuzPerformer`.
pub type QobuzPerformer = QobuzArtist;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct QobuzLabel {
    #[serde(default, deserialize_with = "deserialize_opt_id_i64")]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct QobuzGoodie {
    #[serde(default, deserialize_with = "deserialize_opt_id_i64")]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub original_url: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_id_i64")]
    pub file_format_id: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct QobuzGenre {
    #[serde(default)]
    pub name: Option<String>,
}

impl QobuzGenre {
    /// #875: Qobuz localiza el nombre según la cuenta («Electrónica», «Bandas
    /// sonoras de cine»); los tags y la BD llevan la forma canónica en inglés.
    pub fn english_name(&self) -> Option<String> {
        self.name
            .as_deref()
            .map(syncify_metadata_domain::canonicalize_genre)
    }

    /// [`Self::english_name`], o nada si el nombre no es un género («Varios»):
    /// es lo que se escribe cuando el enriquecimiento no da otro.
    pub fn tag_genre(&self) -> Option<String> {
        self.english_name()
            .filter(|genre| syncify_metadata_domain::is_valid_genre(genre))
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QobuzAlbum {
    #[serde(deserialize_with = "deserialize_id")]
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default, deserialize_with = "deserialize_lenient")]
    pub release_date_original: Option<String>,
    #[serde(default, deserialize_with = "deserialize_opt_id_i64")]
    pub released_at: Option<i64>,
    #[serde(default)]
    pub image: Option<QobuzImage>,
    #[serde(default, deserialize_with = "deserialize_label")]
    pub label: Option<QobuzLabel>,
    #[serde(default, deserialize_with = "deserialize_string_or_stringify")]
    pub upc: Option<String>,
    #[serde(default, deserialize_with = "deserialize_artist")]
    pub artist: Option<QobuzArtist>,
    #[serde(default)]
    pub release_type: Option<String>,
    #[serde(default, deserialize_with = "deserialize_tracks_container")]
    pub tracks: Option<QobuzTracksContainer>,
    #[serde(default)]
    pub tracks_count: Option<i32>,
    #[serde(default, deserialize_with = "deserialize_lenient")]
    pub media_count: Option<i32>,
    // FIX 2026-08-25 (matriz de metadatos): la API de Qobuz trae el género del
    // álbum; antes ni se deserializaba y `tracks.genre` quedaba NULL al 100%.
    #[serde(default)]
    pub genre: Option<QobuzGenre>,
    #[serde(default, deserialize_with = "deserialize_lenient")]
    pub goodies: Option<Vec<QobuzGoodie>>,
}

impl QobuzAlbum {
    /// Nombre de género plano para `OriginTrackMetadata.genre`.
    pub fn genre_name(&self) -> Option<String> {
        self.genre.as_ref().and_then(QobuzGenre::english_name)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct QobuzImage {
    #[serde(default)]
    pub small: Option<String>,
    #[serde(default)]
    pub large: Option<String>,
    #[serde(default)]
    pub thumbnail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct QobuzTracksContainer {
    #[serde(default)]
    pub items: Vec<QobuzTrack>,
    #[serde(default)]
    pub total: i32,
}

/// Search result from Qobuz API.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct QobuzSearchResponse {
    #[serde(default)]
    pub tracks: Option<QobuzTracksContainer>,
}

/// Build pure deterministic MD5 signature for `track/getFileUrl`.
pub fn build_request_signature(
    format_id: &str,
    track_id: &str,
    ts: &str,
    app_secret: &str,
) -> String {
    let raw = format!(
        "trackgetFileUrlformat_id{}intentstreamtrack_id{}{}{}",
        format_id, track_id, ts, app_secret
    );
    let digest = md5::compute(raw.as_bytes());
    let sig = format!("{:x}", digest);
    tracing::debug!(
        "[Qobuz] Generated signature for format={} track_id={}",
        format_id,
        track_id
    );
    sig
}

/// Pure parameter signing for arbitrary Qobuz API endpoints.
///
/// Sorts `params` alphabetically by key, strips `/` from `endpoint_path`,
/// concatenates `method + key1 + val1 + ... + app_secret`, computes the
/// lowercase hex MD5 digest, and appends `("request_sig", sig)`.
pub fn sign_api_request(endpoint_path: &str, params: &mut Vec<(&str, String)>, app_secret: &str) {
    params.sort_by(|a, b| a.0.cmp(b.0));
    let mut concat = endpoint_path.replace('/', "");
    for (k, v) in params.iter() {
        concat.push_str(k);
        concat.push_str(v);
    }
    concat.push_str(app_secret);
    let digest = md5::compute(concat.as_bytes());
    params.push(("request_sig", format!("{:x}", digest)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserializes_irregular_qobuz_payload_and_round_trips_serialization() {
        let json = serde_json::json!({
            "id": "2798336",
            "title": "Bohemian Rhapsody",
            "version": { "title": "Remastered" },
            "duration": 354.82,
            "isrc": "GBUM71100621",
            "performers": ["Freddie Mercury", "Brian May"],
            "composer": "Freddie Mercury",
            "work": { "name": "Opera Suite" },
            "track_number": 11,
            "media_number": 1,
            "maximum_bit_depth": 24,
            "maximum_sampling_rate": 96.0,
            "parental_warning": false,
            "bpm": 72,
            "performer": { "id": "44", "name": "Queen" },
            "album": {
                "id": 6269513,
                "title": "A Night at the Opera",
                "release_date_original": "1975-11-21",
                "released_at": "185846400",
                "label": "EMI Records",
                "upc": 60252771765_i64,
                "artist": "Queen",
                "tracks_count": 12,
                "media_count": 1,
                "genre": { "name": "Electrónica" },
                "goodies": [
                    {
                        "id": "99",
                        "name": "Digital Booklet",
                        "url": "https://example.invalid/booklet.pdf",
                        "file_format_id": 21
                    }
                ]
            }
        });

        let track: QobuzTrack = serde_json::from_value(json).expect("track should deserialize");
        assert_eq!(track.id, 2798336);
        assert_eq!(track.title.as_deref(), Some("Bohemian Rhapsody"));
        assert_eq!(track.version.as_deref(), Some("Remastered"));
        assert_eq!(track.duration, 355);
        assert_eq!(track.media_number, Some(1));
        assert_eq!(track.maximum_bit_depth, Some(24));
        assert_eq!(track.maximum_sampling_rate, Some(96.0));
        assert_eq!(track.parental_warning, Some(false));
        assert_eq!(track.bpm, Some(72));
        assert_eq!(
            track.composer.as_ref().and_then(|c| c.name.as_deref()),
            Some("Freddie Mercury")
        );
        assert_eq!(track.work.as_deref(), Some("Opera Suite"));
        assert_eq!(track.performer.as_ref().and_then(|p| p.id), Some(44));

        let album = track.album.as_ref().expect("album should be present");
        assert_eq!(album.id, "6269513");
        assert_eq!(album.release_date_original.as_deref(), Some("1975-11-21"));
        assert_eq!(album.released_at, Some(185846400));
        assert_eq!(
            album.label.as_ref().and_then(|l| l.name.as_deref()),
            Some("EMI Records")
        );
        assert_eq!(album.upc.as_deref(), Some("60252771765"));
        assert_eq!(album.tracks_count, Some(12));
        assert_eq!(album.media_count, Some(1));
        assert_eq!(
            album.genre_name(),
            album.genre.as_ref().and_then(QobuzGenre::english_name)
        );
        assert_eq!(album.genre_name().as_deref(), Some("Electronic"));
        assert_eq!(
            album.goodies.as_ref().map(|g| g.len()),
            Some(1),
            "goodies should deserialize"
        );

        let serialized = serde_json::to_string(&track).expect("track should serialize");
        let reparsed: QobuzTrack =
            serde_json::from_str(&serialized).expect("serialized track should deserialize");
        assert_eq!(reparsed.id, track.id);
        assert_eq!(reparsed.bpm, track.bpm);
        assert_eq!(
            reparsed.album.as_ref().map(|a| a.id.as_str()),
            Some("6269513")
        );
    }

    /// An empty id would file every such album under one row of the library.
    #[test]
    fn an_album_without_id_is_rejected() {
        for json in [
            r#"{"title": "No ID"}"#,
            r#"{"id": null, "title": "Null ID"}"#,
        ] {
            assert!(serde_json::from_str::<QobuzAlbum>(json).is_err(), "{json}");
        }
    }

    #[test]
    fn a_malformed_download_only_field_does_not_fail_the_sync_page() {
        let track: QobuzTrack = serde_json::from_value(serde_json::json!({
            "id": 1,
            "title": "Song",
            "bpm": 120.5,
            "parental_warning": "no",
            "album": { "id": "a", "media_count": "two", "goodies": {}, "release_date_original": 0 }
        }))
        .expect("the track is still usable");
        assert_eq!((track.bpm, track.parental_warning), (None, None));
        let album = track.album.expect("album");
        assert_eq!(
            (album.media_count, album.release_date_original),
            (None, None)
        );
        assert!(album.goodies.is_none());
    }

    #[test]
    fn sign_api_request_is_deterministic_and_sorts_params() {
        let mut params = vec![
            ("track_id", "12345".to_string()),
            ("app_id", "100000001".to_string()),
        ];
        sign_api_request("track/get", &mut params, "0123456789abcdef0123456789abcdef");
        assert_eq!(
            params,
            vec![
                ("app_id", "100000001".to_string()),
                ("track_id", "12345".to_string()),
                (
                    "request_sig",
                    "764960b5c04e414774084a59f5637313".to_string()
                ),
            ]
        );
    }

    #[test]
    fn build_request_signature_matches_pinned_digest() {
        assert_eq!(
            build_request_signature(
                "6",
                "12345",
                "1700000000",
                "0123456789abcdef0123456789abcdef"
            ),
            "0256fb7242f983f668c25e9b50813d36"
        );
    }
}
