//! Qobuz service - Authentication and library import
//!
//! Handles Qobuz user auth token and importing favorites.

use reqwest::Client;
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;
use std::time::Duration;
use tauri::{AppHandle, Emitter};

/// Credenciales PÚBLICAS del bundle de la API de Qobuz: son los identificadores
/// de aplicación que la propia Qobuz reconoce y que usan los clientes
/// open-source (verificados contra la API: sin ellos la API responde 400
/// "Invalid or missing app_id"; con ellos responde 401 solo pide login).
/// NO son credenciales personales de nadie y NO deben volver a sustituirse por
/// placeholders creyendo que son secretos privados (ocurrió dos veces).
/// Las credenciales PERSONALES del usuario (token/login) van por keychain o
/// por las variables de entorno, que tienen prioridad sobre estas constantes.
pub const QOBUZ_APP_ID_FALLBACK: &str = "798273057";
pub const QOBUZ_APP_SECRET_FALLBACK: &str = "abb21364945c0583309667d13ca3d93a";

// Kept for backward compatibility with callers referencing the constants,
// pointing to safe development fallback placeholders.
pub const QOBUZ_APP_ID: &str = QOBUZ_APP_ID_FALLBACK;
pub const QOBUZ_APP_SECRET: &str = QOBUZ_APP_SECRET_FALLBACK;
pub const QOBUZ_API_BASE: &str = "https://www.qobuz.com/api.json/0.2";

/// Costura de entorno para apuntar el cliente Qobuz a un proveedor simulado
/// (mismo molde que `SYNCIFY_DEEZER_API_BASE` / `SYNCIFY_SOUNDCLOUD_API_BASE`):
/// los tests de caracterización del brazo la fijan a un servidor HTTP en
/// 127.0.0.1 y así la red del brazo se ejercita sin salir de la máquina.
pub const QOBUZ_API_BASE_ENV: &str = "SYNCIFY_QOBUZ_API_BASE";

/// Base API efectiva: la variable de entorno manda, si no la constante.
fn qobuz_base_from_env() -> String {
    std::env::var(QOBUZ_API_BASE_ENV)
        .ok()
        .map(|base| base.trim().trim_end_matches('/').to_string())
        .filter(|base| !base.is_empty())
        .unwrap_or_else(|| QOBUZ_API_BASE.to_string())
}

/// Costura pública de la base API de Qobuz para los llamadores que construyen
/// sus endpoints a mano (p. ej. `download::qobuz`): respeta
/// `SYNCIFY_QOBUZ_API_BASE` igual que `QobuzClient`.
pub fn qobuz_api_base() -> String {
    qobuz_base_from_env()
}

/// Resolve Qobuz App ID dynamically from environment or fallback placeholder.
#[allow(dead_code)] // Cubierta por `tests/secrets_isolation_security_test.rs`.
pub fn get_qobuz_app_id() -> String {
    std::env::var("QOBUZ_APP_ID").unwrap_or_else(|_| QOBUZ_APP_ID.to_string())
}

/// Resolve Qobuz App Secret dynamically from environment or fallback placeholder.
#[allow(dead_code)] // Cubierta por `tests/secrets_isolation_security_test.rs`.
pub fn get_qobuz_app_secret() -> String {
    std::env::var("QOBUZ_APP_SECRET").unwrap_or_else(|_| QOBUZ_APP_SECRET.to_string())
}

/// Helper to deserialize ID as either string or integer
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

/// Helper to deserialize track ID as i64 from either integer or string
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

/// Helper to deserialize optional i64 from integer or string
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

/// Helper to deserialize track duration (seconds) from float, integer, or string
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

/// Helper to deserialize string from either raw string, object, or array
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

/// Helper to deserialize artist from object or string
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

/// Helper to deserialize label from object or string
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

/// Helper to deserialize tracks container from either { items: [...], total: ... } or [ ... ]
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

/// Puntuación de calidad de un track de Qobuz (FLAC base + profundidad de
/// bits + tasa de muestreo). Función libre para que la fase de favoritos del
/// contrato de sincronización (issue #65) la use sin instancia de cliente;
/// `QobuzClient::compute_quality_score` delega aquí.
pub fn compute_track_quality_score(track: &QobuzTrack) -> i32 {
    let mut score = 1000; // FLAC base

    if let Some(depth) = track.maximum_bit_depth {
        score += depth * 10;
    }

    if let Some(rate) = track.maximum_sampling_rate {
        score += (rate as i32).min(200);
    }

    score
}

/// Qobuz track from API
#[derive(Debug, Clone, Deserialize)]
pub struct QobuzTrack {
    #[serde(deserialize_with = "deserialize_id_i64")]
    pub id: i64,
    #[serde(default)]
    pub title: Option<String>,
    /// Qobuz keeps "Live", "Acoustic", "Remastered"… apart from the title.
    #[serde(default, deserialize_with = "deserialize_string_or_stringify")]
    pub version: Option<String>,
    #[serde(default, deserialize_with = "deserialize_duration_secs")]
    pub duration: i64,
    #[serde(default)]
    pub isrc: Option<String>,
    #[serde(default, deserialize_with = "deserialize_string_or_stringify")]
    #[allow(dead_code)]
    // Campo del contrato de datos (serde/sqlx FromRow): lo puebla la deserialización de la respuesta, no el código Rust.
    pub copyright: Option<String>,
    #[serde(default, deserialize_with = "deserialize_string_or_stringify")]
    pub performers: Option<String>,
    #[serde(default, deserialize_with = "deserialize_artist")]
    pub composer: Option<QobuzArtist>,
    #[serde(default, deserialize_with = "deserialize_string_or_stringify")]
    #[allow(dead_code)]
    // Campo del contrato de datos (serde/sqlx FromRow): lo puebla la deserialización de la respuesta, no el código Rust.
    pub work: Option<String>,
    #[serde(default)]
    pub track_number: Option<i32>,
    #[serde(default)]
    pub media_number: Option<i32>, // This is the disc number in Qobuz API
    #[serde(default)]
    pub maximum_bit_depth: Option<i32>,
    #[serde(default)]
    pub maximum_sampling_rate: Option<f64>,
    #[serde(default, deserialize_with = "deserialize_artist")]
    pub performer: Option<QobuzArtist>,
    #[serde(default)]
    pub album: Option<QobuzAlbum>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct QobuzArtist {
    #[serde(default, deserialize_with = "deserialize_opt_id_i64")]
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct QobuzLabel {
    #[serde(default, deserialize_with = "deserialize_opt_id_i64")]
    #[allow(dead_code)]
    // Campo del contrato de datos (serde/sqlx FromRow): lo puebla la deserialización de la respuesta, no el código Rust.
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct QobuzAlbum {
    #[serde(deserialize_with = "deserialize_id")]
    pub id: String,
    #[serde(default)]
    pub title: Option<String>,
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
    // FIX 2026-08-25 (matriz de metadatos): la API de Qobuz trae el género del
    // álbum; antes ni se deserializaba y `tracks.genre` quedaba NULL al 100%.
    #[serde(default)]
    pub genre: Option<QobuzGenre>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct QobuzGenre {
    #[serde(default)]
    pub name: Option<String>,
}

impl QobuzAlbum {
    /// Nombre de género plano para `OriginTrackMetadata.genre`.
    pub fn genre_name(&self) -> Option<String> {
        // #875: Qobuz devuelve el nombre en el idioma de la cuenta; se lleva a su
        // forma canónica en inglés antes de que llegue a ningún tag.
        self.genre
            .as_ref()
            .and_then(|g| g.name.as_deref())
            .map(syncify_metadata_domain::canonicalize_genre)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct QobuzImage {
    #[serde(default)]
    pub small: Option<String>,
    #[serde(default)]
    pub large: Option<String>,
    #[serde(default)]
    #[allow(dead_code)]
    // Campo del contrato de datos (serde/sqlx FromRow): lo puebla la deserialización de la respuesta, no el código Rust.
    pub thumbnail: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct QobuzFavoritesResponse {
    pub tracks: QobuzTracksContainer,
}

/// Identity Qobuz reports for a stored token, as far as the endpoint reveals.
///
/// `user/get` shape is not documented for token-only sessions, so every field
/// is optional and callers must treat an Err as "identity unknown".
#[derive(Debug, Clone, Default)]
pub struct QobuzUserIdentity {
    pub login: Option<String>,
    pub email: Option<String>,
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct QobuzTracksContainer {
    #[serde(default)]
    pub items: Vec<QobuzTrack>,
    #[serde(default)]
    pub total: i32,
}

/// Qobuz albums favorites response (/favorite/getUserFavorites?type=albums)
#[derive(Debug, Clone, Deserialize)]
pub struct QobuzAlbumsResponse {
    pub albums: QobuzAlbumsContainer,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct QobuzAlbumsContainer {
    #[serde(default)]
    pub items: Vec<QobuzAlbum>,
    #[serde(default)]
    pub total: i32,
}

/// Qobuz purchases response (/purchase/getUserPurchases)
#[derive(Debug, Clone, Deserialize)]
pub struct QobuzPurchasesResponse {
    pub albums: QobuzAlbumsContainer,
}

/// Qobuz playlists response (/playlist/getUserPlaylists)
#[derive(Debug, Clone, Deserialize)]
pub struct QobuzPlaylistsResponse {
    pub playlists: QobuzPlaylistsContainer,
}

#[derive(Debug, Clone, Deserialize)]
pub struct QobuzPlaylistsContainer {
    pub items: Vec<QobuzPlaylistMeta>,
    pub total: i32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct QobuzPlaylistMeta {
    pub id: i64,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub is_public: Option<bool>,
    #[serde(default)]
    pub is_collaborative: Option<bool>,
    #[serde(default)]
    pub owner: Option<QobuzPlaylistOwner>,
    #[serde(default)]
    pub tracks_count: Option<i32>,
    #[serde(default)]
    pub images300: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct QobuzPlaylistOwner {
    #[serde(default)]
    #[allow(dead_code)]
    // Campo del contrato de datos (serde/sqlx FromRow): lo puebla la deserialización de la respuesta, no el código Rust.
    pub id: Option<i64>,
    #[serde(default)]
    pub name: Option<String>,
}

/// Qobuz playlist detail with tracks (/playlist/get?extra=tracks)
#[derive(Debug, Clone, Deserialize)]
pub struct QobuzPlaylistDetail {
    #[allow(dead_code)]
    // Campo del contrato de datos (serde/sqlx FromRow): lo puebla la deserialización de la respuesta, no el código Rust.
    pub id: i64,
    #[allow(dead_code)]
    // Campo del contrato de datos (serde/sqlx FromRow): lo puebla la deserialización de la respuesta, no el código Rust.
    pub name: String,
    #[serde(default)]
    pub tracks: Option<QobuzTracksContainer>,
}

/// Qobuz artists favorites response (/favorite/getUserFavorites?type=artists)
#[derive(Debug, Clone, Deserialize)]
pub struct QobuzArtistsResponse {
    pub artists: QobuzArtistsContainer,
}

#[derive(Debug, Clone, Deserialize)]
pub struct QobuzArtistsContainer {
    pub items: Vec<QobuzArtist>,
    // `artist/search` can omit the total; the favorites reader never needed it
    // to be optional, so the default only widens what parses.
    #[serde(default)]
    #[allow(dead_code)]
    // Campo del contrato de datos: el adaptador lee el total del JSON crudo; se conserva el tipo completo.
    pub total: i32,
}

/// Search result from Qobuz API
#[derive(Debug, Clone, Deserialize)]
pub struct QobuzSearchResponse {
    pub tracks: Option<QobuzTracksContainer>,
}

/// Simplified search result for migration matching
#[derive(Debug, Clone, Serialize)]
pub struct QobuzSearchResult {
    /// Tipo y artista del álbum según Qobuz (#664).
    pub release_type: Option<String>,
    pub release_artist: Option<String>,
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub isrc: Option<String>,
    pub duration_ms: i64,
    pub bit_depth: Option<i32>,
    pub sample_rate: Option<f64>,
    #[serde(default)]
    pub version: Option<String>,
}

/// Qobuz API client
pub struct QobuzClient {
    client: Client,
    app_id: String,
    app_secret: String,
    user_auth_token: Option<String>,
    base_url: String,
}

/// Mensaje de login fallido SIN reproducir la respuesta de la API.
///
/// El error anterior interpolaba el JSON completo (`No auth token in login
/// response: {…}`), y ese objeto trae `user` con `auth_token`, `display_name`,
/// `id` y en algunas rutas el `email`/`password` de la petición que devuelve la
/// propia Qobuz cuando las credenciales son inválidas. Ese texto sale por el
/// `Err` del login, lo envuelve `resolve_qobuz_user_auth_token_with` y acaba
/// persistido en `accounts.last_auth_error` —visible en la UI y en las
/// notificaciones— dejando el token/cookies del usuario fuera de su máquina.
///
/// Ahora se describe el fallo y, como pista diagnóstica, solo se reproducen
/// códigos de error y estados de nivel superior (`error_code`, `status`, …):
/// nunca el objeto `user` (donde vive el token) ni el texto libre del proveedor,
/// que puede incorporar valores enviados por el cliente.
pub fn qobuz_login_missing_token_message(_response: &serde_json::Value) -> String {
    // Fail closed: even short `error_code`/`status` fields can contain echoed
    // credentials. No value from an untrusted login response belongs in an
    // error that is persisted to last_auth_error or shown via IPC.
    "Qobuz login rejected: no user auth token in the response. Check the Qobuz credentials and reconnect in Settings > Accounts.".to_string()
}

impl QobuzClient {
    fn build_client() -> Client {
        Client::builder()
            .timeout(Duration::from_secs(30))
            .connect_timeout(Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| Client::new())
    }

    pub fn new(app_id: String, app_secret: String) -> Self {
        Self {
            client: Self::build_client(),
            app_id,
            app_secret,
            user_auth_token: None,
            base_url: qobuz_base_from_env(),
        }
    }

    pub fn new_with_token(app_id: String, app_secret: String, token: String) -> Self {
        Self {
            client: Self::build_client(),
            app_id,
            app_secret,
            user_auth_token: Some(token),
            base_url: qobuz_base_from_env(),
        }
    }

    #[allow(dead_code)] // Cubierta por `tests/service_import_pagination_and_purchases_test.rs`, `tests/songlink_native_engines_test.rs`.
    pub fn with_base_url(mut self, base_url: String) -> Self {
        self.base_url = base_url;
        self
    }

    /// Sign a Qobuz API request
    fn sign_request(&self, method: &str, params: &mut Vec<(&str, String)>) {
        // 1. Sort parameters alphabetically by key
        params.sort_by(|a, b| a.0.cmp(b.0));

        // 2. Concatenate: key1val1key2val2...
        // Qobuz signs the method WITHOUT slashes (e.g. "userlogin" instead of "user/login")
        let mut sig_base = method.replace('/', "").to_string();
        for (key, val) in params.iter() {
            sig_base.push_str(key);
            sig_base.push_str(val);
        }

        // 3. Append app secret
        sig_base.push_str(&self.app_secret);

        // 4. Calculate MD5 hash
        let digest = md5::compute(sig_base.as_bytes());
        let sig = format!("{:x}", digest);

        // 5. Add request_sig to params
        params.push(("request_sig", sig));
    }

    pub(crate) async fn api_request<T: for<'de> Deserialize<'de>>(
        &self,
        method: &str,
        params: Vec<(&str, String)>,
        require_auth: bool,
    ) -> Result<T, String> {
        let mut all_params = params;

        // Add app_id if not present
        if !all_params.iter().any(|(k, _)| *k == "app_id") {
            all_params.push(("app_id", self.app_id.clone()));
        }

        // Sign the request
        self.sign_request(method, &mut all_params);

        // Build URL
        let mut url = format!("{}/{}", self.base_url.trim_end_matches('/'), method);
        for (i, (key, val)) in all_params.iter().enumerate() {
            url.push(if i == 0 { '?' } else { '&' });
            url.push_str(key);
            url.push('=');
            url.push_str(&urlencoding::encode(val));
        }

        // 429 respeta `Retry-After` y reintenta con backoff, con el mismo
        // techo que `rate_limiter` (MAX_429_PENALTY). El login no se
        // reintenta: su cuerpo puede reflejar credenciales y el usuario
        // necesita el aviso inmediato.
        let max_rate_limit_attempts = crate::services::network_settings::max_attempts(3);
        let mut rate_limit_attempt = 0u32;
        loop {
            let mut request = self.client.get(&url);
            request = request.header("User-Agent", crate::download::http_client::get_user_agent());
            request = request.header("X-App-Id", &self.app_id);

            if let Some(token) = &self.user_auth_token {
                if !token.trim().is_empty() {
                    request = request.header("X-User-Auth-Token", token);
                } else if require_auth {
                    return Err("Authentication required".to_string());
                }
            } else if require_auth {
                return Err("Authentication required".to_string());
            }

            let response = request.send().await.map_err(|e| {
                if method == "user/login" {
                    // reqwest errors can embed the request URL, including the
                    // email and password passed as query parameters above.
                    "Qobuz login request failed; check your connection and reconnect.".to_string()
                } else {
                    format!("Request failed: {}", e)
                }
            })?;

            let status = response.status();
            if status == reqwest::StatusCode::TOO_MANY_REQUESTS
                && method != "user/login"
                && rate_limit_attempt + 1 < max_rate_limit_attempts
            {
                rate_limit_attempt += 1;
                let delay = crate::services::network_settings::rate_limit_delay(
                    crate::services::rate_limiter::retry_after_delay(
                        response.headers(),
                        std::time::Duration::from_millis(500),
                    ),
                );
                tracing::warn!(
                    "[QobuzClient] rate limited for {} (attempt {}/{}), retrying in {:?}",
                    method,
                    rate_limit_attempt,
                    max_rate_limit_attempts,
                    delay
                );
                tokio::time::sleep(delay).await;
                continue;
            }

            let text = response.text().await.map_err(|e| {
                if method == "user/login" {
                    "Failed to read Qobuz login response".to_string()
                } else {
                    format!("Failed to read response: {}", e)
                }
            })?;

            if !status.is_success() {
                if method == "user/login" {
                    // The provider may echo the submitted credentials or a token.
                    // Do not log or propagate the untrusted response body.
                    tracing::warn!("[QobuzClient] Login rejected (HTTP {})", status);
                    return Err(format!(
                        "Qobuz login rejected (HTTP {}); please reconnect.",
                        status
                    ));
                }
                tracing::warn!(
                    "[QobuzClient] API error for {} ({}): {}",
                    method,
                    status,
                    text
                );
                return Err(format!("Qobuz API error ({}): {}", status, text));
            }

            return serde_json::from_str(&text).map_err(|e| {
                if method == "user/login" {
                    // Parse errors can include slices of the response JSON.
                    tracing::warn!("[QobuzClient] Invalid login response format");
                    "Failed to parse Qobuz login response".to_string()
                } else {
                    tracing::error!(
                        "[QobuzClient] Deserialization failure for {}: {} (raw: {})",
                        method,
                        e,
                        &text[..text.len().min(300)]
                    );
                    format!(
                        "Failed to parse Qobuz response for {}: {} (raw: {})",
                        method,
                        e,
                        &text[..text.len().min(300)]
                    )
                }
            });
        }
    }

    /// Login with username/password to get user auth token.
    pub async fn login(&self, username: &str, password: &str) -> Result<String, String> {
        self.login_with_streaming_entitlement(username, password)
            .await
            .map(|(token, _)| token)
    }

    /// Split a `user/login` response into (token, streaming entitlement).
    ///
    /// `Ok` only when the provider handed back a token; the entitlement is
    /// `Some` only when `user.credential` carried at least one streaming flag.
    /// Both observed token layouts are accepted without assuming a subscription.
    fn parse_qobuz_login(result: &serde_json::Value) -> Result<(String, Option<bool>), String> {
        let token = result["user"]["auth_token"]
            .as_str()
            .or_else(|| result["user_auth_token"].as_str())
            .ok_or_else(|| qobuz_login_missing_token_message(result))?
            .to_string();

        let entitlement = crate::commands::accounts::qobuz_streaming_entitlement(&result["user"]);

        Ok((token, entitlement))
    }

    /// Login with username/password, returning the auth token together with the
    /// streaming entitlement reported in the SAME `user/login` response.
    ///
    /// The entitlement comes from `user.credential.lossless_streaming` /
    /// `hires_streaming` / `hires_purchases_streaming`. No separate Qobuz API
    /// method answers this: the earlier probe was rejected with HTTP 400
    /// (audit WF-QOB-01), and it cost one extra round-trip per account.
    ///
    /// `None` means the provider said nothing usable, which callers must store
    /// as unknown (`-1`) rather than "no subscription".
    pub async fn login_with_streaming_entitlement(
        &self,
        username: &str,
        password: &str,
    ) -> Result<(String, Option<bool>), String> {
        let params = vec![
            ("email", username.to_string()),
            ("password", password.to_string()),
        ];

        let result: serde_json::Value = self.api_request("user/login", params, false).await?;

        Self::parse_qobuz_login(&result)
    }

    /// Best-effort identity behind the stored `user_auth_token` (`user/get`).
    ///
    /// Identity refresh only: the accounts surface needs an email or a
    /// username. A failure here never touches the account.
    pub async fn get_user_profile(&self) -> Result<QobuzUserIdentity, String> {
        let result: serde_json::Value = self.api_request("user/get", Vec::new(), true).await?;

        let user = result.get("user").unwrap_or(&result);
        Ok(QobuzUserIdentity {
            login: user
                .get("login")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            email: user
                .get("email")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            display_name: user
                .get("display_name")
                .or_else(|| user.get("nickname"))
                .and_then(|v| v.as_str())
                .map(str::to_string),
        })
    }

    /// Raw `user/get` object behind the stored token, for the subscription
    /// refresh (#444): `subscription.end_date` and the `credential` flags are
    /// read by `commands::account_subscription_refresh`, never logged.
    pub async fn get_user_raw(&self) -> Result<serde_json::Value, String> {
        self.api_request("user/get", Vec::new(), true).await
    }

    /// Get user's favorite tracks (paginated)
    pub async fn get_favorites(
        &self,
        offset: i32,
        limit: i32,
    ) -> Result<QobuzFavoritesResponse, String> {
        let params = vec![
            ("type", "tracks".to_string()),
            ("offset", offset.to_string()),
            ("limit", limit.to_string()),
        ];

        self.api_request("favorite/getUserFavorites", params, true)
            .await
    }

    /// Get user's favorite albums (paginated)
    pub async fn get_favorite_albums(
        &self,
        offset: i32,
        limit: i32,
    ) -> Result<QobuzAlbumsResponse, String> {
        let params = vec![
            ("type", "albums".to_string()),
            ("offset", offset.to_string()),
            ("limit", limit.to_string()),
        ];

        self.api_request("favorite/getUserFavorites", params, true)
            .await
    }

    /// Get user's purchased albums (paginated)
    pub async fn get_purchases(
        &self,
        offset: i32,
        limit: i32,
    ) -> Result<QobuzPurchasesResponse, String> {
        let params = vec![("offset", offset.to_string()), ("limit", limit.to_string())];

        self.api_request("purchase/getUserPurchases", params, true)
            .await
    }

    /// Get user's playlists (paginated)
    pub async fn get_playlists(
        &self,
        offset: i32,
        limit: i32,
    ) -> Result<QobuzPlaylistsResponse, String> {
        let params = vec![("offset", offset.to_string()), ("limit", limit.to_string())];

        self.api_request("playlist/getUserPlaylists", params, true)
            .await
    }

    /// Get playlist tracks (paginated)
    pub async fn get_playlist_tracks(
        &self,
        playlist_id: i64,
        offset: i32,
        limit: i32,
    ) -> Result<QobuzPlaylistDetail, String> {
        let params = vec![
            ("playlist_id", playlist_id.to_string()),
            ("extra", "tracks".to_string()),
            ("offset", offset.to_string()),
            ("limit", limit.to_string()),
        ];

        self.api_request("playlist/get", params, true).await
    }

    /// Create a playlist on the user's Qobuz account and return its remote id.
    ///
    /// Used by the migration engine when `create_playlists` is on: the
    /// destination playlists mirror the source ones. Same API surface as the
    /// rest of the playlist methods (`playlist/create` with the user token).
    pub async fn create_playlist(&self, name: &str, description: &str) -> Result<i64, String> {
        let params = vec![
            ("name", name.to_string()),
            ("description", description.to_string()),
            ("is_public", "false".to_string()),
        ];

        let result: serde_json::Value = self.api_request("playlist/create", params, true).await?;

        result["id"].as_i64().ok_or_else(|| {
            format!(
                "No playlist id in Qobuz playlist/create response: {}",
                result
            )
        })
    }

    /// Add tracks to a Qobuz playlist (`playlist/addTracks`).
    ///
    /// `track_ids` are Qobuz track ids (the destination ids recorded by the
    /// migration, numeric strings); they go as one comma-separated value, the
    /// same shape `favorite/create` uses for `track_ids`.
    pub async fn add_playlist_tracks(
        &self,
        playlist_id: i64,
        track_ids: &[i64],
    ) -> Result<(), String> {
        if track_ids.is_empty() {
            return Ok(());
        }

        let joined = track_ids
            .iter()
            .map(|id| id.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let params = vec![
            ("playlist_id", playlist_id.to_string()),
            ("track_ids", joined),
        ];

        let _: serde_json::Value = self.api_request("playlist/addTracks", params, true).await?;
        Ok(())
    }

    /// Get user's favorite artists (paginated)
    pub async fn get_favorite_artists(
        &self,
        offset: i32,
        limit: i32,
    ) -> Result<QobuzArtistsResponse, String> {
        let params = vec![
            ("type", "artists".to_string()),
            ("offset", offset.to_string()),
            ("limit", limit.to_string()),
        ];

        self.api_request("favorite/getUserFavorites", params, true)
            .await
    }

    /// Search the Qobuz catalogue for albums (`album/search`). Used by the
    /// migration engine to resolve an album the local mirror does not know.
    pub async fn search_albums(
        &self,
        query: &str,
        limit: i32,
    ) -> Result<QobuzAlbumsResponse, String> {
        let params = vec![("query", query.to_string()), ("limit", limit.to_string())];
        self.api_request("album/search", params, true).await
    }

    /// Search the Qobuz catalogue for artists (`artist/search`). Used by the
    /// migration engine to resolve an artist the local mirror does not know.
    pub async fn search_artists(
        &self,
        query: &str,
        limit: i32,
    ) -> Result<QobuzArtistsResponse, String> {
        let params = vec![("query", query.to_string()), ("limit", limit.to_string())];
        self.api_request("artist/search", params, true).await
    }

    /// Add a track to Qobuz favorites (favorite/create?track_ids=...)
    pub async fn add_favorite_track(&self, track_id: i64) -> Result<(), String> {
        let params = vec![("track_ids", track_id.to_string())];
        let _: serde_json::Value = self.api_request("favorite/create", params, true).await?;
        Ok(())
    }

    /// Remove a track from Qobuz favorites (favorite/delete?track_ids=...)
    pub async fn remove_favorite_track(&self, track_id: i64) -> Result<(), String> {
        let params = vec![("track_ids", track_id.to_string())];
        let _: serde_json::Value = self.api_request("favorite/delete", params, true).await?;
        Ok(())
    }

    /// Add an album to Qobuz favorites (favorite/create?album_ids=...)
    pub async fn add_favorite_album(&self, album_id: &str) -> Result<(), String> {
        let params = vec![("album_ids", album_id.to_string())];
        let _: serde_json::Value = self.api_request("favorite/create", params, true).await?;
        Ok(())
    }

    /// Remove an album from Qobuz favorites (favorite/delete?album_ids=...)
    pub async fn remove_favorite_album(&self, album_id: &str) -> Result<(), String> {
        let params = vec![("album_ids", album_id.to_string())];
        let _: serde_json::Value = self.api_request("favorite/delete", params, true).await?;
        Ok(())
    }

    /// Add an artist to Qobuz favorites (favorite/create?artist_ids=...)
    pub async fn add_favorite_artist(&self, artist_id: i64) -> Result<(), String> {
        let params = vec![("artist_ids", artist_id.to_string())];
        let _: serde_json::Value = self.api_request("favorite/create", params, true).await?;
        Ok(())
    }

    /// Remove an artist from Qobuz favorites (favorite/delete?artist_ids=...)
    pub async fn remove_favorite_artist(&self, artist_id: i64) -> Result<(), String> {
        let params = vec![("artist_ids", artist_id.to_string())];
        let _: serde_json::Value = self.api_request("favorite/delete", params, true).await?;
        Ok(())
    }

    /// Metadatos de un ítem concreto, sin materializarlo en biblioteca.
    pub async fn get_track(&self, track_id: i64) -> Result<QobuzTrack, String> {
        self.api_request("track/get", vec![("track_id", track_id.to_string())], true)
            .await
    }

    /// Get full album details (album/get?album_id=...)
    pub async fn get_album_full(&self, album_id: &str) -> Result<QobuzAlbum, String> {
        let params = vec![("album_id", album_id.to_string())];

        self.api_request("album/get", params, false).await
    }

    /// Mass enrich album metadata (Sequential with rate limit)
    pub async fn enrich_albums(
        &self,
        db: &SqlitePool,
        window: Option<&tauri::Window>,
    ) -> Result<super::ImportResult, String> {
        // 1. Find candidate albums
        let candidates: Vec<(String,)> = sqlx::query_as(
            "SELECT qobuz_id FROM albums WHERE qobuz_id IS NOT NULL AND label IS NULL",
        )
        .fetch_all(db)
        .await
        .map_err(|e| e.to_string())?;

        let total = candidates.len();
        if total == 0 {
            return Ok(super::ImportResult {
                imported: 0,
                skipped: 0,
            });
        }

        tracing::info!("Qobuz: Starting enrichment for {} albums", total);
        if let Some(w) = window {
            crate::commands::emit_import_progress(
                w,
                "qobuz_enrichment",
                "started",
                0,
                total as u64,
                &format!("Enriching metadata for {} Qobuz albums...", total),
            );
        }

        let mut enriched = 0;
        let mut skipped = 0;

        // 2. Process sequentially (1 req/sec to be safe)
        for (i, (qobuz_id,)) in candidates.into_iter().enumerate() {
            match self.get_album_full(&qobuz_id).await {
                Ok(full_album) => {
                    let _ = crate::db::write_or_log(
                        "enrich_albums",
                        sqlx::query("UPDATE albums SET label = ?, upc = ? WHERE qobuz_id = ?")
                            .bind(full_album.label.as_ref().and_then(|l| l.name.as_deref()))
                            .bind(full_album.upc)
                            .bind(&qobuz_id)
                            .execute(db),
                    )
                    .await;

                    enriched += 1;
                }
                Err(e) => {
                    tracing::error!("Qobuz enrichment failed for {}: {}", qobuz_id, e);
                    skipped += 1;
                }
            }

            if let Some(w) = window {
                if (i + 1) % 5 == 0 || i + 1 == total {
                    crate::commands::emit_import_progress(
                        w,
                        "qobuz_enrichment",
                        "progress",
                        (i + 1) as u64,
                        total as u64,
                        &format!("Enriched {}/{} albums...", i + 1, total),
                    );
                }
            }

            // Rate limit: 1 second between requests
            tokio::time::sleep(tokio::time::Duration::from_secs(1)).await;
        }

        Ok(super::ImportResult {
            imported: enriched,
            skipped,
        })
    }

    pub async fn import_library(
        &self,
        db: &SqlitePool,
        account_id: i64,
    ) -> Result<super::ImportResult, String> {
        let mut offset = 0;
        let limit = 50;
        let mut imported = 0;
        let mut skipped = 0;

        let qobuz_service_id = self.get_service_id(db, "qobuz").await?;

        loop {
            let page = self.get_favorites(offset, limit).await?;

            if page.tracks.items.is_empty() {
                break;
            }

            for track in &page.tracks.items {
                // Get or create artist (TASK-68: isolate technical role prefixes from artist name)
                let raw_artist_name = track
                    .performer
                    .as_ref()
                    .and_then(|a| a.name.clone())
                    .unwrap_or_default();
                let (clean_artist_name, perf_role) =
                    syncify_core_domain::metadata::parse_credit_role_and_name(
                        &raw_artist_name,
                        "performer",
                    );
                let artist_name = if !clean_artist_name.is_empty() {
                    clean_artist_name
                } else {
                    syncify_core_domain::metadata::sanitize_artist_name(&raw_artist_name)
                };
                let artist_id = self.get_or_create_artist(db, &artist_name).await?;

                // Get or create album (if present)
                let album_id = if let Some(ref album) = track.album {
                    Some(self.get_or_create_album(db, album, artist_id).await?)
                } else {
                    None
                };

                // Get or create track
                let track_id = self.get_or_create_track(db, track, album_id).await?;
                // Beta #42/#43: si la pista ya estaba en otro álbum, la edición que llegó
                // se le liga y no queda vacía (reglas #44 para el disco original).
                if let (Some(album_db_id), Some(album)) = (album_id, track.album.as_ref()) {
                    let incoming_is_original = album
                        .release_type
                        .as_deref()
                        .is_some_and(|t| t.eq_ignore_ascii_case("album"));
                    crate::services::orphan_albums::settle_imported_track_album(
                        db,
                        track_id,
                        album_db_id,
                        incoming_is_original,
                    )
                    .await?;
                }

                // Link artist to track
                let _ = crate::db::write_or_log("import_library", sqlx::query(
                    "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')"
                )
                .bind(track_id)
                .bind(artist_id)
                .execute(db)).await;

                // TASK-68: If performer had an explicit technical role, register in track_credits
                if syncify_core_domain::metadata::is_technical_role(&perf_role) {
                    let _ = crate::db::write_or_log("import_library", sqlx::query(
                        "INSERT OR IGNORE INTO track_credits (track_id, artist_id, role) VALUES (?, ?, ?)"
                    )
                    .bind(track_id)
                    .bind(artist_id)
                    .bind(&perf_role)
                    .execute(db)).await;
                }

                // TASK-68: Register performers in track_credits
                if let Some(ref performers_str) = track.performers {
                    for (p_name, p_role) in syncify_core_domain::metadata::parse_credits_string(
                        performers_str,
                        "performer",
                    ) {
                        if let Ok(p_artist_id) = self.get_or_create_artist(db, &p_name).await {
                            let _ = crate::db::write_or_log("import_library", sqlx::query(
                                "INSERT OR IGNORE INTO track_credits (track_id, artist_id, role) VALUES (?, ?, ?)"
                            )
                            .bind(track_id)
                            .bind(p_artist_id)
                            .bind(&p_role)
                            .execute(db)).await;
                        }
                    }
                }

                // TASK-68: Register composer in track_credits
                if let Some(ref composer_obj) = track.composer {
                    if let Some(ref comp_name_raw) = composer_obj.name {
                        let (c_name, c_role) =
                            syncify_core_domain::metadata::parse_credit_role_and_name(
                                comp_name_raw,
                                "composer",
                            );
                        if let Ok(c_artist_id) = self.get_or_create_artist(db, &c_name).await {
                            let _ = crate::db::write_or_log("import_library", sqlx::query(
                                "INSERT OR IGNORE INTO track_credits (track_id, artist_id, role) VALUES (?, ?, ?)"
                            )
                            .bind(track_id)
                            .bind(c_artist_id)
                            .bind(&c_role)
                            .execute(db)).await;
                        }
                    }
                }

                // F4.3: Detect featured artists in track title and link with role = 'featured'
                let track_title = track.title.as_deref().unwrap_or("");
                for feat_name in
                    syncify_core_domain::metadata::extract_featured_artists(track_title)
                {
                    if let Ok(feat_artist_id) = self.get_or_create_artist(db, &feat_name).await {
                        if feat_artist_id != artist_id {
                            let _ = crate::db::write_or_log("import_library", sqlx::query(
                                "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'featured')"
                            )
                            .bind(track_id)
                            .bind(feat_artist_id)
                            .execute(db)).await;
                        }
                    }
                }

                // Add to library entry with normalized added_at (TASK-108: never NULL or 1970)
                let now_date = crate::services::import_pagination::normalize_added_at(None);
                let result = sqlx::query(
                    r#"
                    INSERT INTO library_entries (account_id, track_id, is_liked, is_purchased, added_at)
                    VALUES (?, ?, 1, 0, ?)
                    ON CONFLICT(account_id, track_id) DO UPDATE SET
                        is_liked = 1,
                        added_at = CASE
                            WHEN library_entries.added_at IS NULL OR library_entries.added_at LIKE '1970-01-01%' THEN excluded.added_at
                            ELSE library_entries.added_at
                        END
                    "#
                )
                .bind(account_id)
                .bind(track_id)
                .bind(&now_date)
                .execute(db)
                .await
                .map_err(|e| format!("DB error: {}", e))?;

                if result.rows_affected() > 0 {
                    imported += 1;
                } else {
                    skipped += 1;
                }

                // Add track source with quality info
                let quality_score = self.compute_quality_score(track);
                let _ = crate::db::write_or_log("import_library", sqlx::query(
                    r#"
                    INSERT OR REPLACE INTO track_sources
                    (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available)
                    VALUES (?, ?, ?, 'FLAC', ?, ?, ?, 1)
                    "#
                )
                .bind(track_id)
                .bind(qobuz_service_id)
                .bind(track.id.to_string())
                .bind(track.maximum_bit_depth)
                .bind(track.maximum_sampling_rate.map(|r| (r * 1000.0) as i32))
                .bind(quality_score)
                .execute(db)).await;
            }

            offset += limit;

            tracing::info!("Qobuz import: {} imported so far...", imported);

            if page.tracks.items.len() < limit as usize {
                break;
            }
        }

        Ok(super::ImportResult { imported, skipped })
    }

    /// Import user's purchased albums and tracks, persisting is_purchased = 1 (TASK-108)
    #[allow(dead_code)] // Cubierta por `tests/service_import_pagination_and_purchases_test.rs`.
    pub async fn import_purchases(
        &self,
        db: &SqlitePool,
        account_id: i64,
    ) -> Result<super::ImportResult, String> {
        let mut offset = 0;
        let limit = 50;
        let mut imported = 0;
        let mut skipped = 0;

        let qobuz_service_id = self.get_service_id(db, "qobuz").await?;

        loop {
            let page = self.get_purchases(offset, limit).await?;
            let items_len = page.albums.items.len();

            if items_len == 0 {
                break;
            }

            for album_item in page.albums.items {
                let full_album = if album_item
                    .tracks
                    .as_ref()
                    .map(|t| !t.items.is_empty())
                    .unwrap_or(false)
                {
                    album_item
                } else {
                    match self.get_album_full(&album_item.id).await {
                        Ok(alb) => alb,
                        Err(e) => {
                            tracing::warn!(
                                "Failed to expand Qobuz purchase album {}: {}",
                                album_item.id,
                                e
                            );
                            continue;
                        }
                    }
                };

                let primary_artist_name = full_album
                    .artist
                    .as_ref()
                    .and_then(|a| a.name.clone())
                    .unwrap_or_else(|| "Unknown".to_string());
                let album_artist_id = self
                    .get_or_create_artist(db, &primary_artist_name)
                    .await
                    .unwrap_or(0);
                let album_db_id = if album_artist_id > 0 {
                    self.get_or_create_album(db, &full_album, album_artist_id)
                        .await
                        .ok()
                } else {
                    None
                };

                if let Some(ref container) = full_album.tracks {
                    for track in &container.items {
                        if track.id <= 0 {
                            continue;
                        }

                        let raw_performer_name = track
                            .performer
                            .as_ref()
                            .and_then(|a| a.name.clone())
                            .unwrap_or_else(|| primary_artist_name.clone());

                        let (clean_performer, perf_role) =
                            syncify_core_domain::metadata::parse_credit_role_and_name(
                                &raw_performer_name,
                                "performer",
                            );
                        let is_tech_role =
                            syncify_core_domain::metadata::is_technical_role(&perf_role);
                        let performer_name = if !clean_performer.is_empty() {
                            clean_performer
                        } else {
                            primary_artist_name.clone()
                        };

                        let artist_id = self
                            .get_or_create_artist(db, &performer_name)
                            .await
                            .unwrap_or(album_artist_id);
                        let track_id = match self.get_or_create_track(db, track, album_db_id).await
                        {
                            Ok(id) => id,
                            Err(e) => {
                                tracing::warn!(
                                    "Failed to get or create Qobuz purchase track {}: {}",
                                    track.id,
                                    e
                                );
                                continue;
                            }
                        };

                        if artist_id > 0 {
                            let _ = crate::db::write_or_log("import_purchases", sqlx::query(
                                "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')"
                            )
                            .bind(track_id)
                            .bind(artist_id)
                            .execute(db)).await;

                            if is_tech_role {
                                let _ = crate::db::write_or_log("import_purchases", sqlx::query(
                                    "INSERT OR IGNORE INTO track_credits (track_id, artist_id, role) VALUES (?, ?, ?)"
                                )
                                .bind(track_id)
                                .bind(artist_id)
                                .bind(&perf_role)
                                .execute(db)).await;
                            }
                        }

                        // TASK-68: Register performers in track_credits
                        if let Some(ref performers_str) = track.performers {
                            for (p_name, p_role) in
                                syncify_core_domain::metadata::parse_credits_string(
                                    performers_str,
                                    "performer",
                                )
                            {
                                if let Ok(p_artist_id) =
                                    self.get_or_create_artist(db, &p_name).await
                                {
                                    let _ = crate::db::write_or_log("import_purchases", sqlx::query(
                                        "INSERT OR IGNORE INTO track_credits (track_id, artist_id, role) VALUES (?, ?, ?)"
                                    )
                                    .bind(track_id)
                                    .bind(p_artist_id)
                                    .bind(&p_role)
                                    .execute(db)).await;
                                }
                            }
                        }

                        // TASK-68: Register composer in track_credits
                        if let Some(ref composer_obj) = track.composer {
                            if let Some(ref comp_name_raw) = composer_obj.name {
                                let (c_name, c_role) =
                                    syncify_core_domain::metadata::parse_credit_role_and_name(
                                        comp_name_raw,
                                        "composer",
                                    );
                                if let Ok(c_artist_id) =
                                    self.get_or_create_artist(db, &c_name).await
                                {
                                    let _ = crate::db::write_or_log("import_purchases", sqlx::query(
                                        "INSERT OR IGNORE INTO track_credits (track_id, artist_id, role) VALUES (?, ?, ?)"
                                    )
                                    .bind(track_id)
                                    .bind(c_artist_id)
                                    .bind(&c_role)
                                    .execute(db)).await;
                                }
                            }
                        }

                        let now_date = crate::services::import_pagination::normalize_added_at(None);

                        let result = sqlx::query(
                            r#"
                            INSERT INTO library_entries (account_id, track_id, is_liked, is_purchased, added_at)
                            VALUES (?, ?, 0, 1, ?)
                            ON CONFLICT(account_id, track_id) DO UPDATE SET
                                is_purchased = 1,
                                added_at = CASE
                                    WHEN library_entries.added_at IS NULL OR library_entries.added_at LIKE '1970-01-01%' THEN excluded.added_at
                                    ELSE library_entries.added_at
                                END
                            "#
                        )
                        .bind(account_id)
                        .bind(track_id)
                        .bind(&now_date)
                        .execute(db)
                        .await
                        .map_err(|e| format!("DB error: {}", e))?;

                        if result.rows_affected() > 0 {
                            imported += 1;
                        } else {
                            skipped += 1;
                        }

                        let quality_score = self.compute_quality_score(track);
                        let _ = crate::db::write_or_log("import_purchases", sqlx::query(
                            r#"
                            INSERT OR REPLACE INTO track_sources
                            (track_id, service_id, service_track_id, format, bit_depth, sample_rate, quality_score, available)
                            VALUES (?, ?, ?, 'FLAC', ?, ?, ?, 1)
                            "#
                        )
                        .bind(track_id)
                        .bind(qobuz_service_id)
                        .bind(track.id.to_string())
                        .bind(track.maximum_bit_depth)
                        .bind(track.maximum_sampling_rate.map(|r| (r * 1000.0) as i32))
                        .bind(quality_score)
                        .execute(db)).await;
                    }
                }
            }

            offset += limit;
            if items_len < limit as usize || (page.albums.total > 0 && offset >= page.albums.total)
            {
                break;
            }
        }

        Ok(super::ImportResult { imported, skipped })
    }

    pub fn compute_quality_score(&self, track: &QobuzTrack) -> i32 {
        compute_track_quality_score(track)
    }

    pub async fn get_service_id(&self, db: &SqlitePool, name: &str) -> Result<i64, String> {
        let row: (i64,) = sqlx::query_as("SELECT id FROM services WHERE name = ?")
            .bind(name)
            .fetch_one(db)
            .await
            .map_err(|e| format!("Service not found: {}", e))?;
        Ok(row.0)
    }

    pub async fn get_or_create_artist(&self, db: &SqlitePool, name: &str) -> Result<i64, String> {
        let clean_name = syncify_core_domain::metadata::sanitize_artist_name(name);
        if clean_name.is_empty() {
            return Err("Cannot create artist with empty name".to_string());
        }
        if syncify_core_domain::metadata::has_technical_role_prefix(&clean_name) {
            return Err(format!(
                "Rejected artist name with technical role prefix: {}",
                clean_name
            ));
        }
        if let Ok(row) = sqlx::query_as::<_, (i64,)>(
            "SELECT id FROM artists WHERE name = ? COLLATE NOCASE LIMIT 1",
        )
        .bind(&clean_name)
        .fetch_one(db)
        .await
        {
            return Ok(row.0);
        }

        let artist_id: i64 =
            sqlx::query_scalar("INSERT INTO artists (name) VALUES (?) ON CONFLICT(name) DO UPDATE SET id=id RETURNING id")
            .bind(&clean_name)
            .fetch_one(db)
            .await
            .map_err(|e| format!("Insert failed: {}", e))?;

        Ok(artist_id)
    }

    pub async fn get_or_create_album(
        &self,
        db: &SqlitePool,
        album: &QobuzAlbum,
        primary_artist_id: i64,
    ) -> Result<i64, String> {
        // Get cover art URL (prefer large)
        let cover_url = album
            .image
            .as_ref()
            .and_then(|i| i.large.clone().or(i.small.clone()));

        let release_date = album
            .released_at
            .and_then(crate::services::library_values::date_from_unix);

        let label_name = album.label.as_ref().and_then(|l| l.name.as_deref());

        // Create or update album by qobuz_id
        let album_id: (i64,) = sqlx::query_as::<sqlx::Sqlite, (i64,)>(
            r#"
            INSERT INTO albums (title, cover_art_url, release_date, qobuz_id, label, upc)
            VALUES (?, ?, ?, ?, ?, ?)
            ON CONFLICT(qobuz_id) WHERE qobuz_id IS NOT NULL DO UPDATE SET
                cover_art_url = COALESCE(albums.cover_art_url, excluded.cover_art_url),
                label = COALESCE(albums.label, excluded.label),
                upc = COALESCE(albums.upc, excluded.upc)
            RETURNING id
            "#,
        )
        .bind(album.title.as_deref().unwrap_or_default())
        .bind(&cover_url)
        .bind(&release_date)
        .bind(&album.id)
        .bind(label_name)
        .bind(&album.upc)
        .fetch_one(db)
        .await
        .map_err(|e| format!("Album upsert failed: {}", e))?;

        let album_id = album_id.0;

        // Link album to artist
        let _ = crate::db::write_or_log("get_or_create_album", sqlx::query(
            "INSERT OR IGNORE INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)"
        )
        .bind(album_id)
        .bind(primary_artist_id)
        .execute(db)).await;

        Ok(album_id)
    }

    pub async fn get_or_create_track(
        &self,
        db: &SqlitePool,
        track: &QobuzTrack,
        album_id: Option<i64>,
    ) -> Result<i64, String> {
        let qobuz_id = track.id.to_string();

        // 1. Try to find by qobuz_id (Authoritative)
        if let Ok(row) = sqlx::query_as::<_, (i64,)>("SELECT id FROM tracks WHERE qobuz_id = ?")
            .bind(&qobuz_id)
            .fetch_one(db)
            .await
        {
            // Update missing metadata
            let _ = crate::db::write_or_log(
                "get_or_create_track",
                sqlx::query(
                    r#"
                UPDATE tracks SET
                    album_id = COALESCE(album_id, ?),
                    track_number = COALESCE(track_number, ?),
                    disc_number = COALESCE(disc_number, ?)
                WHERE id = ?
                "#,
                )
                .bind(album_id)
                .bind(track.track_number)
                .bind(track.media_number)
                .bind(row.0)
                .execute(db),
            )
            .await;

            return Ok(row.0);
        }

        // 2. Try to find by ISRC
        let isrc = crate::services::library_values::canonical_isrc(track.isrc.as_deref());
        if let Some(ref isrc) = isrc {
            if let Ok(row) =
                sqlx::query_as::<_, (i64,)>("SELECT id FROM tracks WHERE isrc IN (?, ?) LIMIT 1")
                    .bind(isrc)
                    .bind(track.isrc.as_deref())
                    .fetch_one(db)
                    .await
            {
                // Update qobuz_id and other metadata
                let _ = crate::db::write_or_log(
                    "get_or_create_track",
                    sqlx::query(
                        r#"
                    UPDATE tracks SET
                        qobuz_id = COALESCE(qobuz_id, ?),
                        album_id = COALESCE(album_id, ?),
                        track_number = COALESCE(track_number, ?),
                        disc_number = COALESCE(disc_number, ?)
                    WHERE id = ?
                    "#,
                    )
                    .bind(&qobuz_id)
                    .bind(album_id)
                    .bind(track.track_number)
                    .bind(track.media_number)
                    .bind(row.0)
                    .execute(db),
                )
                .await;

                return Ok(row.0);
            }
        }

        // 3. Validate title
        let title = track
            .title
            .as_ref()
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| format!("Track {} has no title, skipping", track.id))?;
        let clean_title = syncify_core_domain::metadata::sanitize_track_title(title);

        // 4. Create new track
        let track_id: i64 = sqlx::query_scalar(
            r#"
            INSERT INTO tracks (title, album_id, duration_ms, isrc, track_number, disc_number, qobuz_id)
            VALUES (?, ?, ?, ?, ?, ?, ?)
            RETURNING id
            "#,
        )
        .bind(&clean_title)
        .bind(album_id)
        .bind(track.duration * 1000)
        .bind(&isrc)
        .bind(track.track_number)
        .bind(track.media_number)
        .bind(&qobuz_id)
        .fetch_one(db)
        .await
        .map_err(|e| format!("Track insert failed: {}", e))?;

        Ok(track_id)
    }

    /// Search for tracks by query string (title, artist, etc.)
    pub async fn search_track(
        &self,
        query: &str,
        limit: i32,
    ) -> Result<Vec<QobuzSearchResult>, String> {
        let token = self
            .user_auth_token
            .as_ref()
            .ok_or("Not authenticated - call login() first")?;

        let url = format!("{}/track/search", self.base_url);

        let response = self
            .client
            .get(&url)
            .header("X-User-Auth-Token", token)
            .header("X-App-Id", &self.app_id)
            .query(&[("query", query), ("limit", &limit.to_string())])
            .send()
            .await
            .map_err(|e| format!("Search request failed: {}", e))?;

        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|e| format!("Read response: {}", e))?;

        if !status.is_success() {
            return Err(format!(
                "Qobuz search failed ({}): {}",
                status,
                &text[..text.len().min(200)]
            ));
        }

        let search_resp: QobuzSearchResponse =
            serde_json::from_str(&text).map_err(|e| format!("Parse search response: {}", e))?;

        let results = search_resp
            .tracks
            .map(|t| t.items)
            .unwrap_or_default()
            .into_iter()
            .map(|track| QobuzSearchResult {
                track_id: track.id.to_string(),
                title: track.title.clone().unwrap_or_default(),
                version: track.version.clone(),
                artist: track
                    .performer
                    .and_then(|p| p.name.clone())
                    .unwrap_or_default(),
                release_type: track.album.as_ref().and_then(|a| a.release_type.clone()),
                release_artist: track
                    .album
                    .as_ref()
                    .and_then(|a| a.artist.as_ref())
                    .and_then(|a| a.name.clone()),
                album: track.album.and_then(|a| a.title.clone()),
                isrc: track.isrc,
                duration_ms: track.duration * 1000,
                bit_depth: track.maximum_bit_depth,
                sample_rate: track.maximum_sampling_rate,
            })
            .collect();

        Ok(results)
    }

    /// All exact-ISRC hits, catalogue duplicates included.
    ///
    /// Qobuz has been observed serving two different recordings under one ISRC
    /// (observed live: Mang Dynasty "After Dark" and Mozez "Run River" both
    /// carrying `GB53R1200006`). Callers must disambiguate with the shared
    /// identity rules instead of trusting catalogue order.
    pub async fn search_isrc_candidates(
        &self,
        isrc: &str,
        limit: i32,
    ) -> Result<Vec<QobuzSearchResult>, String> {
        let results = self.search_track(isrc, limit).await?;
        Ok(results
            .into_iter()
            .filter(|r| {
                r.isrc
                    .as_ref()
                    .map(|i| i.eq_ignore_ascii_case(isrc))
                    .unwrap_or(false)
            })
            .collect())
    }

    /// Search for a track by ISRC code (most reliable matching method)
    pub async fn search_by_isrc(&self, isrc: &str) -> Result<Option<QobuzSearchResult>, String> {
        // Qobuz search API supports ISRC queries
        Ok(self
            .search_isrc_candidates(isrc, 5)
            .await?
            .into_iter()
            .next())
    }

    /// Add a track to user's favorites (for migration transfer)
    /// Includes retry logic with exponential backoff for rate limiting
    pub async fn add_to_favorites(&self, track_id: &str) -> Result<(), String> {
        let token = self
            .user_auth_token
            .as_ref()
            .ok_or("Not authenticated - call login() first")?;

        let url = format!("{}/favorite/create", self.base_url.trim_end_matches('/'));
        let options = crate::services::http_retry::ClientRetryOptions {
            service: "qobuz",
            operation: "Qobuz add_to_favorites",
            error_prefix: "Add to favorites",
            non_transient_format:
                crate::services::http_retry::NonTransientErrorFormat::FailedWithStatus {
                    prefix: "Add to favorites",
                    max_bytes: 200,
                },
        };

        crate::services::http_retry::send_with_retry(&options, || {
            self.client
                .get(&url)
                .header("X-User-Auth-Token", token)
                .header("X-App-Id", &self.app_id)
                .query(&[("track_ids", track_id)])
                .send()
        })
        .await?;

        tracing::info!("Added track {} to Qobuz favorites", track_id);
        Ok(())
    }

    /// Match a track from another service by metadata (fallback when no ISRC)
    pub async fn match_by_metadata(
        &self,
        title: &str,
        artist: &str,
    ) -> Result<Option<QobuzSearchResult>, String> {
        let query = format!("{} {}", artist, title);
        let results = self.search_track(&query, 10).await?;

        // Normalize for comparison
        let normalize = |s: &str| {
            s.to_lowercase()
                .chars()
                .filter(|c| c.is_alphanumeric() || c.is_whitespace())
                .collect::<String>()
        };
        let target_title = normalize(title);
        let target_artist = normalize(artist);

        // Find best match
        let best_match = results.into_iter().find(|r| {
            let r_title = normalize(r.title.as_str());
            let r_artist = normalize(&r.artist);
            r_title.contains(&target_title)
                || target_title.contains(&r_title)
                || (r_artist.contains(&target_artist) && !r_title.is_empty())
        });

        Ok(best_match)
    }

    /// Import user's playlists into the database
    pub async fn import_playlists(
        &self,
        db: &SqlitePool,
        account_id: i64,
        app_handle: &AppHandle,
    ) -> Result<crate::services::ImportResult, String> {
        tracing::info!("Qobuz: Starting playlist import for account {}", account_id);

        // Fetch user's playlists
        let response = self.get_playlists(0, 50).await?;
        let total = response.playlists.total;

        // Emit started event
        let _ = app_handle.emit(
            "import-progress",
            serde_json::json!({
                "service": "qobuz_playlists",
                "status": "started",
                "current": 0,
                "total": total,
                "message": format!("Found {} Qobuz playlists", total)
            }),
        );

        let mut imported = 0;
        let mut skipped = 0;

        for playlist in response.playlists.items {
            tracing::debug!(
                "Qobuz: Importing playlist '{}' ({})",
                playlist.name,
                playlist.id
            );

            let image_url = playlist
                .images300
                .as_ref()
                .and_then(|imgs| imgs.first().cloned());
            let pl_id_str = playlist.id.to_string();
            let res = crate::commands::upsert_playlist_and_source(
                db,
                account_id,
                &pl_id_str,
                &playlist.name,
                playlist.description.as_deref(),
                playlist.owner.as_ref().and_then(|o| o.name.as_deref()),
                playlist.is_public.unwrap_or(false) as i32,
                playlist.is_collaborative.unwrap_or(false) as i32,
                image_url.as_deref(),
                playlist.tracks_count.unwrap_or(0),
            )
            .await;

            match res {
                Ok(Some(pid)) => {
                    imported += 1;

                    let mut track_offset = 0i32;
                    let track_limit = 50i32;
                    let mut track_position = 0i32;
                    let mut expansion_failed = false;

                    loop {
                        let detail = match self
                            .get_playlist_tracks(playlist.id, track_offset, track_limit)
                            .await
                        {
                            Ok(d) => d,
                            Err(e) => {
                                expansion_failed = true;
                                tracing::warn!(
                                    "Qobuz: Failed to fetch tracks for playlist '{}': {}",
                                    playlist.name,
                                    e
                                );
                                break;
                            }
                        };

                        let tracks = match detail.tracks {
                            Some(t) if !t.items.is_empty() => t,
                            _ => break,
                        };

                        let page_len = tracks.items.len();
                        for track in &tracks.items {
                            let process = async {
                                let raw_artist_name = track
                                    .performer
                                    .as_ref()
                                    .and_then(|a| a.name.clone())
                                    .unwrap_or_else(|| "Unknown".to_string());
                                let (clean_artist_name, perf_role) =
                                    syncify_core_domain::metadata::parse_credit_role_and_name(
                                        &raw_artist_name,
                                        "performer",
                                    );
                                let is_tech_role =
                                    syncify_core_domain::metadata::is_technical_role(&perf_role);
                                let artist_name = if !clean_artist_name.is_empty() {
                                    clean_artist_name
                                } else {
                                    syncify_core_domain::metadata::sanitize_artist_name(
                                        &raw_artist_name,
                                    )
                                };
                                let artist_id = self.get_or_create_artist(db, &artist_name).await?;
                                let album_id = if let Some(ref album) = track.album {
                                    Some(self.get_or_create_album(db, album, artist_id).await?)
                                } else {
                                    None
                                };
                                let track_id =
                                    self.get_or_create_track(db, track, album_id).await?;
                                // Beta #42/#43: si la pista ya estaba en otro álbum, la edición que llegó
                                // se le liga y no queda vacía (reglas #44 para el disco original).
                                if let (Some(album_db_id), Some(album)) =
                                    (album_id, track.album.as_ref())
                                {
                                    let incoming_is_original = album
                                        .release_type
                                        .as_deref()
                                        .is_some_and(|t| t.eq_ignore_ascii_case("album"));
                                    crate::services::orphan_albums::settle_imported_track_album(
                                        db,
                                        track_id,
                                        album_db_id,
                                        incoming_is_original,
                                    )
                                    .await?;
                                }
                                let _ = crate::db::write_or_log("import_playlists", sqlx::query(
                                        "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')"
                                    ).bind(track_id).bind(artist_id).execute(db)).await;

                                if is_tech_role {
                                    let _ = crate::db::write_or_log("import_playlists", sqlx::query(
                                            "INSERT OR IGNORE INTO track_credits (track_id, artist_id, role) VALUES (?, ?, ?)"
                                        ).bind(track_id).bind(artist_id).bind(&perf_role).execute(db)).await;
                                }

                                // TASK-68: Register performers in track_credits
                                if let Some(ref performers_str) = track.performers {
                                    for (p_name, p_role) in
                                        syncify_core_domain::metadata::parse_credits_string(
                                            performers_str,
                                            "performer",
                                        )
                                    {
                                        if let Ok(p_artist_id) =
                                            self.get_or_create_artist(db, &p_name).await
                                        {
                                            let _ = crate::db::write_or_log("import_playlists", sqlx::query(
                                                    "INSERT OR IGNORE INTO track_credits (track_id, artist_id, role) VALUES (?, ?, ?)"
                                                ).bind(track_id).bind(p_artist_id).bind(&p_role).execute(db)).await;
                                        }
                                    }
                                }

                                // TASK-68: Register composer in track_credits
                                if let Some(ref composer_obj) = track.composer {
                                    if let Some(ref comp_name_raw) = composer_obj.name {
                                        let (c_name, c_role) = syncify_core_domain::metadata::parse_credit_role_and_name(comp_name_raw, "composer");
                                        if let Ok(c_artist_id) =
                                            self.get_or_create_artist(db, &c_name).await
                                        {
                                            let _ = crate::db::write_or_log("import_playlists", sqlx::query(
                                                    "INSERT OR IGNORE INTO track_credits (track_id, artist_id, role) VALUES (?, ?, ?)"
                                                ).bind(track_id).bind(c_artist_id).bind(&c_role).execute(db)).await;
                                        }
                                    }
                                }

                                // F4.3: Detect featured artists in track title and link with role = 'featured'
                                let track_title = track.title.as_deref().unwrap_or("");
                                for feat_name in
                                    syncify_core_domain::metadata::extract_featured_artists(
                                        track_title,
                                    )
                                {
                                    if let Ok(feat_artist_id) =
                                        self.get_or_create_artist(db, &feat_name).await
                                    {
                                        if feat_artist_id != artist_id {
                                            let _ = crate::db::write_or_log("import_playlists", sqlx::query(
                                                    "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'featured')"
                                                ).bind(track_id).bind(feat_artist_id).execute(db)).await;
                                        }
                                    }
                                }
                                let _ = crate::db::write_or_log("import_playlists", sqlx::query(
                                        "INSERT OR IGNORE INTO playlist_tracks (playlist_id, track_id, position) VALUES (?, ?, ?)"
                                    ).bind(pid).bind(track_id).bind(track_position).execute(db)).await;
                                Ok::<(), String>(())
                            };
                            if let Err(e) = process.await {
                                tracing::warn!(
                                    "Qobuz: Failed to import track in playlist '{}': {}",
                                    playlist.name,
                                    e
                                );
                            }
                            track_position += 1;
                        }

                        track_offset += track_limit;
                        if page_len < track_limit as usize {
                            break;
                        }
                    }

                    // #398: cierra la expansión para que la importación manual de
                    // playlists también alimente las canónicas.
                    crate::services::playlist_canonical::finish_playlist_expansion(
                        db,
                        pid,
                        expansion_failed,
                    )
                    .await;
                }
                Ok(None) => {
                    // PL01 (#154): tombstone del usuario; el sync no la recrea.
                    tracing::debug!(
                        "Qobuz: playlist {} tombstoneada; el sync la salta",
                        playlist.id
                    );
                    skipped += 1;
                }
                Err(e) => {
                    tracing::error!("Qobuz: Failed to insert playlist {}: {}", playlist.id, e);
                    skipped += 1;
                }
            }

            // Emit progress
            let _ = app_handle.emit(
                "import-progress",
                serde_json::json!({
                    "service": "qobuz_playlists",
                    "status": "progress",
                    "current": imported + skipped,
                    "total": total,
                    "message": format!("Importing: {}", playlist.name)
                }),
            );
        }

        // Emit complete
        let _ = app_handle.emit(
            "import-complete",
            serde_json::json!({
                "service": "qobuz_playlists",
                "imported": imported,
                "skipped": skipped,
                "message": format!("Successfully imported {} Qobuz playlists", imported)
            }),
        );

        Ok(crate::services::ImportResult { imported, skipped })
    }
}

#[cfg(test)]
mod login_entitlement_contract_tests {
    use super::QobuzClient;

    #[test]
    fn parses_both_sanitized_login_shapes_without_assuming_token_means_subscription() {
        let user_token = serde_json::json!({
            "user": {"auth_token": "fixture-token", "credential": {"lossless_streaming": true}}
        });
        assert_eq!(
            QobuzClient::parse_qobuz_login(&user_token),
            Ok(("fixture-token".into(), Some(true)))
        );

        let top_level_token = serde_json::json!({
            "user_auth_token": "fixture-token", "user": {"credential": {"lossless_streaming": false, "hires_streaming": false}}
        });
        assert_eq!(
            QobuzClient::parse_qobuz_login(&top_level_token),
            Ok(("fixture-token".into(), Some(false)))
        );

        let browser_token_only = serde_json::json!({"user_auth_token": "fixture-token"});
        assert_eq!(
            QobuzClient::parse_qobuz_login(&browser_token_only),
            Ok(("fixture-token".into(), None))
        );
    }

    #[tokio::test]
    async fn add_to_favorites_uses_base_url_and_retries_transient_errors() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_srv = hits.clone();

        tokio::spawn(async move {
            for i in 0..2 {
                if let Ok((mut stream, _)) = listener.accept().await {
                    hits_srv.fetch_add(1, Ordering::SeqCst);
                    let mut buf = [0u8; 1024];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    assert!(
                        req.starts_with("GET /favorite/create?track_ids=12345 "),
                        "unexpected request line: {req}"
                    );
                    let resp = if i == 0 {
                        "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 4\r\n\r\nbusy"
                    } else {
                        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}"
                    };
                    let _ = stream.write_all(resp.as_bytes()).await;
                }
            }
        });

        let client = QobuzClient::new_with_token(
            "test-app".to_string(),
            "test-secret".to_string(),
            "test-token".to_string(),
        )
        .with_base_url(format!("http://{}", addr));

        client
            .add_to_favorites("12345")
            .await
            .expect("should succeed against self.base_url after retrying 503");
        assert_eq!(hits.load(Ordering::SeqCst), 2);
    }
}
