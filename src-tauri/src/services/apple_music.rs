//! Apple Music service - Authentication, library import and migration matching
//!
//! Handles Apple Music API access via MusicKit.

use reqwest::{Client, Method};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sqlx::SqlitePool;

use super::import_pagination::next_apple_music_offset;

const APPLE_MUSIC_API: &str = "https://amp-api.music.apple.com/v1";

/// Storefront used when the stored credentials carry none (or an unusable one).
pub const DEFAULT_APPLE_MUSIC_STOREFRONT: &str = "us";

/// Environment variable that overrides the storefront when the account
/// credentials were saved before the storefront was captured.
pub const APPLE_MUSIC_STOREFRONT_ENV: &str = "APPLE_MUSIC_STOREFRONT";

/// Environment variable that redirects every [`AppleMusicClient`] at a local
/// mock server. Test seam only (same pattern as `SYNCIFY_S197_TIDAL_BASE_URL`):
/// unset in production, where traffic always goes to the MusicKit API.
pub const APPLE_MUSIC_BASE_URL_ENV: &str = "SYNCIFY_APPLE_MUSIC_BASE_URL";

/// Base URL every client starts from: the mock server when the test seam is
/// set, the public MusicKit API otherwise.
///
/// Público porque el adaptador de búsqueda de catálogo (`services::
/// catalog_search`) firma sus propias peticiones con la misma costura, igual
/// que el resto de adaptadores: así el mock de los tests sirve a ambos.
pub fn base_url_from_env() -> String {
    std::env::var(APPLE_MUSIC_BASE_URL_ENV)
        .ok()
        .map(|base| base.trim().trim_end_matches('/').to_string())
        .filter(|base| !base.is_empty())
        .unwrap_or_else(|| APPLE_MUSIC_API.to_string())
}

/// Page size used by the paginated catalog/library requests.
const PAGE_LIMIT: i32 = 100;

/// Apple Music pagination and metadata container
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct AppleMusicMeta {
    pub total: Option<i64>,
}

/// Apple Music track from API
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AppleMusicTrack {
    pub id: String,
    pub attributes: Option<AppleMusicTrackAttributes>,
}

impl AppleMusicTrack {
    /// Apple Music answers library collections with **library** ids (`i.…`)
    /// while the catalog exposes numeric ids. The catalog id rides in
    /// `attributes.playParams.catalogId` for library items.
    pub fn catalog_id(&self) -> Option<&str> {
        self.attributes
            .as_ref()?
            .play_params
            .as_ref()?
            .catalog_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
    }

    /// Id stored as the downloadable provider item (`track_sources`): the
    /// catalog id when the library item exposes it, because SongLink and the
    /// catalog APIs address songs by catalog id. The library id (`track.id`)
    /// stays as the library identity of the resource.
    pub fn source_track_id(&self) -> &str {
        self.catalog_id().unwrap_or(&self.id)
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AppleMusicTrackAttributes {
    pub name: String,
    pub artist_name: String,
    pub album_name: Option<String>,
    pub duration_in_millis: Option<i64>,
    pub isrc: Option<String>,
    pub date_added: Option<String>,
    pub track_number: Option<i32>,
    pub play_params: Option<AppleMusicPlayParams>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AppleMusicPlayParams {
    pub catalog_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct AppleMusicResponse {
    pub data: Option<Vec<AppleMusicTrack>>,
    pub next: Option<String>,
    pub meta: Option<AppleMusicMeta>,
}

/// Library Albums response
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct AppleMusicAlbumsResponse {
    pub data: Option<Vec<AppleMusicAlbum>>,
    pub next: Option<String>,
    pub meta: Option<AppleMusicMeta>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AppleMusicAlbum {
    pub id: String,
    pub attributes: Option<AppleMusicAlbumAttributes>,
    pub relationships: Option<AppleMusicAlbumRelationships>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AppleMusicAlbumAttributes {
    pub name: String,
    pub artist_name: String,
    pub track_count: Option<i32>,
    pub date_added: Option<String>,
    pub release_date: Option<String>,
    pub upc: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct AppleMusicAlbumRelationships {
    pub tracks: Option<AppleMusicResponse>,
}

/// Library Playlists response
#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct AppleMusicPlaylistsResponse {
    pub data: Option<Vec<AppleMusicPlaylist>>,
    pub next: Option<String>,
    pub meta: Option<AppleMusicMeta>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct AppleMusicPlaylist {
    pub id: String,
    pub attributes: Option<AppleMusicPlaylistAttributes>,
    pub relationships: Option<AppleMusicPlaylistRelationships>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct AppleMusicPlaylistAttributes {
    pub name: String,
    pub description: Option<AppleMusicPlaylistDescription>,
    pub date_added: Option<String>,
    pub can_edit: Option<bool>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct AppleMusicPlaylistDescription {
    pub standard: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct AppleMusicPlaylistRelationships {
    pub tracks: Option<AppleMusicResponse>,
}

/// Search response from catalog API
#[derive(Debug, Clone, Deserialize)]
pub struct AppleMusicSearchResponse {
    pub results: Option<AppleMusicSearchResults>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AppleMusicSearchResults {
    pub songs: Option<AppleMusicResponse>,
}

/// Simplified search result for migration matching
#[derive(Debug, Clone, Serialize)]
pub struct AppleMusicSearchResult {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub isrc: Option<String>,
    pub duration_ms: i64,
}

/// Normalize a storefront id (Apple uses lowercase ISO 3166-1 alpha-2 codes).
/// Returns `None` for anything that is not a usable storefront id, so callers
/// can fall back to [`DEFAULT_APPLE_MUSIC_STOREFRONT`] instead of building a
/// bogus `/catalog/<garbage>/` URL.
pub fn normalize_storefront(raw: Option<&str>) -> Option<String> {
    let candidate = raw?.trim().to_ascii_lowercase();
    if candidate.len() == 2 && candidate.chars().all(|c| c.is_ascii_alphabetic()) {
        Some(candidate)
    } else {
        None
    }
}

/// Resolve the storefront for a client: stored credentials first, then
/// `APPLE_MUSIC_STOREFRONT`, then the Apple default (`us`).
pub fn resolve_storefront(credentials_value: Option<&str>) -> String {
    if let Some(value) = credentials_value {
        if let Some(storefront) = normalize_storefront(Some(value)) {
            return storefront;
        }
        tracing::warn!(
            "Apple Music: ignoring unusable storefront '{}' from credentials, falling back",
            value
        );
    }

    let from_env = std::env::var(APPLE_MUSIC_STOREFRONT_ENV).ok();
    if from_env.is_some() {
        if let Some(storefront) = normalize_storefront(from_env.as_deref()) {
            return storefront;
        }
        tracing::warn!(
            "Apple Music: ignoring unusable {} value, falling back to {}",
            APPLE_MUSIC_STOREFRONT_ENV,
            DEFAULT_APPLE_MUSIC_STOREFRONT
        );
    }

    DEFAULT_APPLE_MUSIC_STOREFRONT.to_string()
}

/// Outcome of importing one Apple Music entity collection (albums or
/// playlists): the track counters plus how many entities of that kind landed.
/// `reported_total` is the collection size Apple declared once (`meta.total`),
/// never a page count.
#[derive(Debug, Clone, Copy, Default)]
pub struct AppleMusicEntityImport {
    pub imported: i32,
    pub skipped: i32,
    pub entities: i32,
    pub reported_total: Option<i64>,
}

/// Progress of one entity collection (albums or playlists) for the unified
/// engine: how many entities landed and how many tracks they pulled in.
#[derive(Debug, Clone, Copy, Default)]
pub struct AppleMusicEntityProgress {
    pub entities_seen: u64,
    pub tracks_imported: u64,
    pub reported_total: Option<i64>,
}

/// Query Apple Music uses to page through a library collection.
///
/// Never appends an `include` parameter: Apple Music answers a collection
/// request that activates a relationship with the terminal `40005` "tracks
/// relationship may only be activated with a single resource fetch". Tracks of
/// each album/playlist are therefore fetched afterwards, one resource at a
/// time, by [`AppleMusicClient::fetch_all_album_tracks`] /
/// [`AppleMusicClient::fetch_all_playlist_tracks`].
fn library_query(resource: &str, offset: i32, limit: i32) -> String {
    format!("me/library/{}?offset={}&limit={}", resource, offset, limit)
}

/// Query that reads the `tracks` relationship of ONE library resource (an album
/// or a playlist) — the only shape Apple Music accepts for that relationship, so
/// the `40005` the collection dialect triggers never appears here.
///
/// `resource` is the library path of the parent, e.g. `albums/my.album.id`.
fn library_tracks_query(resource: &str, offset: i32, limit: i32) -> String {
    format!(
        "me/library/{}/tracks?offset={}&limit={}",
        resource, offset, limit
    )
}

/// Apple Music API client
pub struct AppleMusicClient {
    client: Client,
    music_user_token: String,
    developer_token: String,
    base_url: String,
    storefront: String,
}

impl AppleMusicClient {
    pub fn new(developer_token: String, music_user_token: String) -> Self {
        Self {
            client: Client::new(),
            music_user_token,
            developer_token,
            base_url: base_url_from_env(),
            storefront: DEFAULT_APPLE_MUSIC_STOREFRONT.to_string(),
        }
    }

    // Seam de test explícito: redirige la API en tests de integración.
    #[cfg(any(test, feature = "test-helpers"))]
    pub fn with_base_url(mut self, base_url: String) -> Self {
        self.base_url = base_url;
        self
    }

    /// Set the storefront (catalog) used by every `/catalog/{storefront}/` call.
    /// Unusable values keep the previous storefront instead of building a broken URL.
    pub fn with_storefront(mut self, storefront: &str) -> Self {
        if let Some(value) = normalize_storefront(Some(storefront)) {
            self.storefront = value;
        } else {
            tracing::warn!(
                "Apple Music: ignoring unusable storefront '{}', keeping '{}'",
                storefront,
                self.storefront
            );
        }
        self
    }

    /// Build a client whose storefront comes from the stored account credentials
    /// (`credentials["storefront"]`), then from `APPLE_MUSIC_STOREFRONT`, then `us`.
    pub fn from_credentials(
        developer_token: String,
        music_user_token: String,
        creds: &Value,
    ) -> Self {
        let storefront = resolve_storefront(creds.get("storefront").and_then(|v| v.as_str()));
        Self::new(developer_token, music_user_token).with_storefront(&storefront)
    }

    /// Storefront currently used for catalog lookups.
    pub fn storefront(&self) -> &str {
        &self.storefront
    }

    /// Absolute URL of a catalog resource (`/catalog/{storefront}/{resource}`).
    fn catalog_url(&self, resource: &str) -> String {
        format!(
            "{}/catalog/{}/{}",
            self.base_url.trim_end_matches('/'),
            self.storefront,
            resource
        )
    }

    fn absolute_url(&self, path_or_url: &str) -> String {
        if path_or_url.starts_with("http://") || path_or_url.starts_with("https://") {
            path_or_url.to_string()
        } else {
            let p = path_or_url.strip_prefix("/v1/").unwrap_or(path_or_url);
            let p = p.strip_prefix('/').unwrap_or(p);
            format!("{}/{}", self.base_url.trim_end_matches('/'), p)
        }
    }

    /// Generic JSON request helper supporting relative paths and full URLs
    pub async fn request_json<T: for<'de> Deserialize<'de>>(
        &self,
        path_or_url: &str,
    ) -> Result<T, String> {
        self.request_json_with(Method::GET, path_or_url, None).await
    }

    /// Same as [`Self::request_json`] for the write verbs Apple Music needs
    /// (adding a track to the library) and an optional JSON body.
    async fn request_json_with<T: for<'de> Deserialize<'de>>(
        &self,
        method: Method,
        path_or_url: &str,
        body: Option<&Value>,
    ) -> Result<T, String> {
        let response = self.send(method, path_or_url, body).await?;

        response
            .json()
            .await
            .map_err(|e| format!("Failed to parse Apple Music JSON: {}", e))
    }

    /// Fire a request and discard the response body (Apple Music answers some
    /// writes with an empty payload).
    async fn send_no_content(
        &self,
        method: Method,
        path_or_url: &str,
        body: Option<&Value>,
    ) -> Result<(), String> {
        self.send(method, path_or_url, body).await.map(|_| ())
    }

    /// Authenticated request with the MusicKit headers Apple requires; returns
    /// the raw response for the caller to read (or discard).
    ///
    /// Every Apple Music call funnels through here, so this is where the shared
    /// retryability criterion (`http_retry::is_transient_status`) and the shared
    /// limiter meet: `429`/`408`/`5xx` and transport hiccups are retried with
    /// backoff, while `401`/`403`/`404` reach the caller immediately — a token
    /// or a missing resource is not fixed by trying again.
    async fn send(
        &self,
        method: Method,
        path_or_url: &str,
        body: Option<&Value>,
    ) -> Result<reqwest::Response, String> {
        let url = self.absolute_url(path_or_url);
        let options = crate::services::http_retry::ClientRetryOptions {
            service: "apple_music",
            operation: "Apple Music request",
            error_prefix: "Apple Music request",
            non_transient_format: crate::services::http_retry::NonTransientErrorFormat::ApiError {
                prefix: "Apple Music API error",
            },
        };

        crate::services::http_retry::send_with_retry(&options, || {
            let mut request = self
                .client
                .request(method.clone(), &url)
                .header("Authorization", format!("Bearer {}", self.developer_token))
                .header("media-user-token", &self.music_user_token)
                .header("Origin", "https://music.apple.com")
                .header(
                    "User-Agent",
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36",
                );

            if let Some(body) = body {
                request = request.json(body);
            }

            request.send()
        })
        .await
    }

    /// Get user's library songs (paginated)
    pub async fn get_library_songs(
        &self,
        offset: i32,
        limit: i32,
    ) -> Result<AppleMusicResponse, String> {
        let path = format!("me/library/songs?offset={}&limit={}", offset, limit);
        self.request_json(&path).await
    }

    /// Get user's library albums (paginated), without activating any
    /// relationship: the `include` dialect is a collection request, which Apple
    /// Music answers with `40005`.
    pub async fn get_library_albums(
        &self,
        offset: i32,
        limit: i32,
    ) -> Result<AppleMusicAlbumsResponse, String> {
        self.request_json(&library_query("albums", offset, limit))
            .await
    }

    /// Get user's library playlists (paginated), without activating any
    /// relationship (same `40005` reason as [`Self::get_library_albums`]): the
    /// tracks of each playlist are read afterwards through the single-resource
    /// [`Self::fetch_all_playlist_tracks`].
    pub async fn get_library_playlists(
        &self,
        offset: i32,
        limit: i32,
    ) -> Result<AppleMusicPlaylistsResponse, String> {
        self.request_json(&library_query("playlists", offset, limit))
            .await
    }

    /// Get playlist tracks (paginated)
    pub async fn get_playlist_tracks(
        &self,
        playlist_id: &str,
        offset: i32,
        limit: i32,
    ) -> Result<AppleMusicResponse, String> {
        self.request_json(&library_tracks_query(
            &format!("playlists/{}", playlist_id),
            offset,
            limit,
        ))
        .await
    }

    /// Get album tracks (paginated)
    pub async fn get_album_tracks(
        &self,
        album_id: &str,
        offset: i32,
        limit: i32,
    ) -> Result<AppleMusicResponse, String> {
        self.request_json(&library_tracks_query(
            &format!("albums/{}", album_id),
            offset,
            limit,
        ))
        .await
    }

    /// Every track of a library playlist, following the API `next` cursor until
    /// the playlist is exhausted (a single page caps at `limit` items).
    pub async fn fetch_all_playlist_tracks(
        &self,
        playlist_id: &str,
        limit: i32,
    ) -> Result<Vec<AppleMusicTrack>, String> {
        let mut offset = 0;
        let mut collected = Vec::new();

        loop {
            let page = self.get_playlist_tracks(playlist_id, offset, limit).await?;
            let batch = page.data.clone().unwrap_or_default();
            let batch_len = batch.len() as i32;
            collected.extend(batch);

            match next_apple_music_offset(
                offset,
                batch_len,
                limit,
                page.next.as_deref(),
                page.meta.as_ref().and_then(|m| m.total),
            ) {
                Some(next) => offset = next,
                None => break,
            }
        }

        Ok(collected)
    }

    /// Every track of a library album, following the API `next` cursor.
    pub async fn fetch_all_album_tracks(
        &self,
        album_id: &str,
        limit: i32,
    ) -> Result<Vec<AppleMusicTrack>, String> {
        let mut offset = 0;
        let mut collected = Vec::new();

        loop {
            let page = self.get_album_tracks(album_id, offset, limit).await?;
            let batch = page.data.clone().unwrap_or_default();
            let batch_len = batch.len() as i32;
            collected.extend(batch);

            match next_apple_music_offset(
                offset,
                batch_len,
                limit,
                page.next.as_deref(),
                page.meta.as_ref().and_then(|m| m.total),
            ) {
                Some(next) => offset = next,
                None => break,
            }
        }

        Ok(collected)
    }

    /// Tracks embedded in an album/playlist relationship, but only when Apple
    /// delivered the whole set (`next` absent). A truncated embedded page is
    /// discarded so the caller expands it through the paginated endpoints above.
    fn complete_relationship_tracks(
        relationship_tracks: Option<&AppleMusicResponse>,
    ) -> Option<Vec<AppleMusicTrack>> {
        let page = relationship_tracks?;
        if page.next.is_some() {
            return None;
        }
        let data = page.data.clone().unwrap_or_default();
        if data.is_empty() {
            None
        } else {
            Some(data)
        }
    }

    /// Import all library songs to database
    pub async fn import_library(
        &self,
        db: &SqlitePool,
        account_id: i64,
    ) -> Result<super::ImportResult, String> {
        let mut offset = 0;
        let limit = 100;
        let mut imported = 0;
        let mut skipped = 0;

        let service_id = self.get_service_id(db, "apple_music").await?;

        loop {
            let page = self.get_library_songs(offset, limit).await?;

            let tracks = page.data.clone().unwrap_or_default();
            if tracks.is_empty() {
                break;
            }

            for track in &tracks {
                let attrs = match &track.attributes {
                    Some(a) => a,
                    None => continue,
                };

                // Get or create artist
                let artist_id = self.get_or_create_artist(db, &attrs.artist_name).await?;

                // Get or create album (if present)
                let album_id = if let Some(ref album_name) = attrs.album_name {
                    Some(self.get_or_create_album(db, album_name, artist_id).await?)
                } else {
                    None
                };

                // Get or create track using ISRC-first matching
                let track_id = self.get_or_create_track(db, attrs, album_id).await?;
                // Beta #42/#43: si la pista ya estaba en otro álbum, la edición que llegó
                // se le liga y no queda vacía (reglas #44 para el disco original).
                if let Some(album_db_id) = album_id {
                    crate::services::orphan_albums::settle_imported_track_album(
                        db,
                        track_id,
                        album_db_id,
                        false,
                    )
                    .await?;
                }

                // Link artist to track
                let _ = crate::db::write_or_log("import_library", sqlx::query(
                    "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')"
                )
                .bind(track_id)
                .bind(artist_id)
                .execute(db)
                )
                .await;

                // Add to library entry with normalized added_at (TASK-108: never NULL or 1970)
                let normalized_date = crate::services::import_pagination::normalize_added_at(
                    attrs.date_added.as_deref(),
                );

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
                .bind(&normalized_date)
                .execute(db)
                .await
                .map_err(|e| format!("DB error: {}", e))?;

                // L00 (#97): pertenencia de la colección favorito, con el
                // ítem del proveedor y el added_at crudo de Apple Music.
                let _ = crate::db::write_or_log(
                    "import_library",
                    crate::services::library_membership::record_membership(
                        db,
                        &crate::services::library_membership::MembershipWrite {
                            account_id,
                            track_id,
                            collection:
                                crate::services::library_membership::MembershipCollection::Favorite,
                            collection_id: None,
                            provider_item: Some(track.id.clone()),
                            added_at: attrs.date_added.clone(),
                        },
                    ),
                )
                .await;

                if result.rows_affected() > 0 {
                    imported += 1;
                } else {
                    skipped += 1;
                }

                // Add track source (Apple Music is typically 256kbps AAC)
                let _ = crate::db::write_or_log("import_library", sqlx::query(
                    r#"
                    INSERT OR REPLACE INTO track_sources
                    (track_id, service_id, service_track_id, format, bitrate, quality_score, available)
                    VALUES (?, ?, ?, 'AAC', 256, NULL, 1)
                    "#,
                )
                .bind(track_id)
                .bind(service_id)
                .bind(track.source_track_id())
                .execute(db)
                )
                .await;
            }

            let next_decision = crate::services::import_pagination::next_apple_music_offset(
                offset,
                tracks.len() as i32,
                limit,
                page.next.as_deref(),
                page.meta.as_ref().and_then(|m| m.total),
            );

            match next_decision {
                Some(next_off) => {
                    offset = next_off;
                }
                None => break,
            }

            tracing::info!("Apple Music import: {} imported so far...", imported);
        }

        Ok(super::ImportResult { imported, skipped })
    }

    /// Import user's library albums and their constituent tracks
    pub async fn import_albums(
        &self,
        db: &SqlitePool,
        account_id: i64,
    ) -> Result<AppleMusicEntityImport, String> {
        self.import_albums_with_progress(db, account_id, |_| {})
            .await
    }

    /// Same as [`Self::import_albums`] while reporting one progress step per
    /// album: the unified engine shows the album phase advancing instead of a
    /// silent multi-minute fetch.
    pub async fn import_albums_with_progress<F>(
        &self,
        db: &SqlitePool,
        account_id: i64,
        mut on_progress: F,
    ) -> Result<AppleMusicEntityImport, String>
    where
        F: FnMut(AppleMusicEntityProgress) + Send,
    {
        let mut offset = 0;
        let limit = 50;
        let mut imported = 0;
        let mut skipped = 0;
        let mut entities = 0;
        let mut reported_total = None;
        let service_id = self.get_service_id(db, "apple_music").await?;

        loop {
            let page = self.get_library_albums(offset, limit).await?;
            if reported_total.is_none() {
                reported_total = page.meta.as_ref().and_then(|m| m.total);
            }
            let albums = page.data.clone().unwrap_or_default();
            if albums.is_empty() {
                break;
            }

            for album in &albums {
                let attrs = match &album.attributes {
                    Some(a) => a,
                    None => continue,
                };
                entities += 1;
                let (artist_id, album_id) = crate::sync::batch::run_immediate_tx_with_retry(
                    db,
                    "apple_music_import_album_header",
                    &(self, attrs),
                    |conn, &(client, attrs)| {
                        Box::pin(async move {
                            let artist_id = client
                                .get_or_create_artist_conn(conn, &attrs.artist_name)
                                .await?;
                            let album_id =
                                crate::services::catalog_upsert::get_or_create_album_by_upc_or_title_conn(
                                    conn,
                                    &attrs.name,
                                    artist_id,
                                    attrs.upc.as_deref(),
                                    attrs.release_date.as_deref(),
                                    attrs.track_count,
                                )
                                .await?;
                            Ok((artist_id, album_id))
                        })
                    },
                )
                .await?;

                let tracks = match Self::complete_relationship_tracks(
                    album.relationships.as_ref().and_then(|r| r.tracks.as_ref()),
                ) {
                    Some(embedded) => embedded,
                    // Either no relationship at all or a truncated page: expand
                    // the album through the paginated endpoint so no track is
                    // silently dropped.
                    None => self.fetch_all_album_tracks(&album.id, PAGE_LIMIT).await?,
                };

                let outcomes = crate::sync::batch::run_chunked_immediate_tx(
                    db,
                    "apple_music_import_albums",
                    crate::sync::batch::ENRICHMENT_CHUNK_SIZE,
                    &(self, attrs),
                    &tracks,
                    |conn, &(client, attrs), _idx, track| {
                        Box::pin(async move {
                            let track_attrs = match &track.attributes {
                                Some(a) => a,
                                None => return Ok(None),
                            };
                            let track_id = client
                                .get_or_create_track_conn(conn, track_attrs, Some(album_id))
                                .await?;
                            let _ = crate::db::write_or_log(
                                "import_albums",
                                sqlx::query(
                                    "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
                                )
                                .bind(track_id)
                                .bind(artist_id)
                                .execute(&mut *conn),
                            )
                            .await;

                            let normalized_date =
                                crate::services::import_pagination::normalize_added_at(
                                    track_attrs
                                        .date_added
                                        .as_deref()
                                        .or(attrs.date_added.as_deref()),
                                );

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
                                "#,
                            )
                            .bind(account_id)
                            .bind(track_id)
                            .bind(&normalized_date)
                            .execute(&mut *conn)
                            .await
                            .map_err(|e| format!("DB error: {}", e))?;

                            // L00 (#97): pertenencia de la colección álbum (los
                            // álbumes de biblioteca de Apple Music son favoritos)
                            // con la fila local del álbum, y la de favorito espejo
                            // de library_entries (is_liked=1); ambas con el
                            // added_at crudo del proveedor.
                            let raw_added_at = track_attrs
                                .date_added
                                .clone()
                                .or_else(|| attrs.date_added.clone());
                            let _ = crate::db::write_or_log(
                                "import_albums",
                                crate::services::library_membership::insert_membership(
                                    &mut *conn,
                                    &crate::services::library_membership::MembershipWrite {
                                        account_id,
                                        track_id,
                                        collection: crate::services::library_membership::MembershipCollection::Album,
                                        collection_id: Some(album_id),
                                        provider_item: Some(track.id.clone()),
                                        added_at: raw_added_at.clone(),
                                    },
                                ),
                            )
                            .await;
                            let _ = crate::db::write_or_log(
                                "import_albums",
                                crate::services::library_membership::insert_membership(
                                    &mut *conn,
                                    &crate::services::library_membership::MembershipWrite {
                                        account_id,
                                        track_id,
                                        collection: crate::services::library_membership::MembershipCollection::Favorite,
                                        collection_id: None,
                                        provider_item: Some(track.id.clone()),
                                        added_at: raw_added_at,
                                    },
                                ),
                            )
                            .await;
                            let _ = crate::db::write_or_log(
                                "import_albums",
                                crate::services::library_membership::refresh_track_library_added_at(
                                    &mut *conn,
                                    track_id,
                                ),
                            )
                            .await;

                            let _ = crate::db::write_or_log(
                                "import_albums",
                                sqlx::query(
                                    r#"
                                    INSERT OR REPLACE INTO track_sources
                                    (track_id, service_id, service_track_id, format, bitrate, quality_score, available)
                                    VALUES (?, ?, ?, 'AAC', 256, NULL, 1)
                                    "#,
                                )
                                .bind(track_id)
                                .bind(service_id)
                                .bind(track.source_track_id())
                                .execute(&mut *conn),
                            )
                            .await;

                            Ok(Some(result.rows_affected() > 0))
                        })
                    },
                )
                .await?;

                for outcome in outcomes {
                    match outcome {
                        Ok(Some(true)) => imported += 1,
                        Ok(Some(false)) => skipped += 1,
                        Ok(None) => {}
                        Err(e) => {
                            tracing::warn!(
                                "Apple Music: Failed to import track in album '{}': {}",
                                attrs.name,
                                e
                            );
                            skipped += 1;
                        }
                    }
                }

                on_progress(AppleMusicEntityProgress {
                    entities_seen: entities.max(0) as u64,
                    tracks_imported: imported.max(0) as u64,
                    reported_total,
                });
            }

            let next_decision = crate::services::import_pagination::next_apple_music_offset(
                offset,
                albums.len() as i32,
                limit,
                page.next.as_deref(),
                page.meta.as_ref().and_then(|m| m.total),
            );

            match next_decision {
                Some(next_off) => offset = next_off,
                None => break,
            }
        }

        Ok(AppleMusicEntityImport {
            imported,
            skipped,
            entities,
            reported_total,
        })
    }

    /// Import user's library playlists and their tracks
    pub async fn import_playlists(
        &self,
        db: &SqlitePool,
        account_id: i64,
    ) -> Result<AppleMusicEntityImport, String> {
        self.import_playlists_with_progress(db, account_id, |_| {})
            .await
    }

    /// Same as [`Self::import_playlists`] while reporting one progress step per
    /// playlist, so the unified engine's playlist phase advances visibly.
    pub async fn import_playlists_with_progress<F>(
        &self,
        db: &SqlitePool,
        account_id: i64,
        mut on_progress: F,
    ) -> Result<AppleMusicEntityImport, String>
    where
        F: FnMut(AppleMusicEntityProgress) + Send,
    {
        let mut offset = 0;
        let limit = 50;
        let mut imported = 0;
        let mut reported_total = None;
        let mut skipped = 0;
        let mut entities = 0;
        let service_id = self.get_service_id(db, "apple_music").await?;

        loop {
            let page = self.get_library_playlists(offset, limit).await?;
            if reported_total.is_none() {
                reported_total = page.meta.as_ref().and_then(|m| m.total);
            }
            let playlists = page.data.clone().unwrap_or_default();
            if playlists.is_empty() {
                break;
            }

            for playlist in &playlists {
                let attrs = match &playlist.attributes {
                    Some(a) => a,
                    None => continue,
                };
                entities += 1;

                let playlist_name = &attrs.name;
                let desc = attrs.description.as_ref().and_then(|d| d.standard.clone());

                let tracks = match Self::complete_relationship_tracks(
                    playlist
                        .relationships
                        .as_ref()
                        .and_then(|r| r.tracks.as_ref()),
                ) {
                    Some(embedded) => embedded,
                    // Truncated or absent relationship: expand through the
                    // paginated endpoint so the whole playlist is imported.
                    None => {
                        self.fetch_all_playlist_tracks(&playlist.id, PAGE_LIMIT)
                            .await?
                    }
                };

                // PL01 (#154): un tombstone del usuario bloquea la reimportación
                // (deletion wins, igual que upsert_playlist_and_source); sin el
                // guard, el ON CONFLICT actualizaría en silencio la fila oculta.
                let tombstone: Option<i64> = sqlx::query_scalar(
                    "SELECT id FROM playlists WHERE account_id = ? AND service_playlist_id = ? AND deleted_at IS NOT NULL LIMIT 1",
                )
                .bind(account_id)
                .bind(&playlist.id)
                .fetch_optional(db)
                .await
                .map_err(|e| format!("Failed to check playlist tombstone: {}", e))?;
                if tombstone.is_some() {
                    tracing::debug!(
                        "AppleMusic: playlist {} tombstoneada; el sync la salta",
                        playlist.id
                    );
                    skipped += 1;
                    on_progress(AppleMusicEntityProgress {
                        entities_seen: entities.max(0) as u64,
                        tracks_imported: imported.max(0) as u64,
                        reported_total,
                    });
                    continue;
                }

                // Upsert playlist
                let playlist_db_id: i64 = sqlx::query_scalar(
                    r#"
                    INSERT INTO playlists (account_id, service_playlist_id, name, description, is_public, track_count, last_synced)
                    VALUES (?, ?, ?, ?, 0, ?, CURRENT_TIMESTAMP)
                    ON CONFLICT(account_id, service_playlist_id) DO UPDATE SET
                        name = excluded.name,
                        description = excluded.description,
                        track_count = excluded.track_count,
                        last_synced = CURRENT_TIMESTAMP
                    RETURNING id
                    "#
                )
                .bind(account_id)
                .bind(&playlist.id)
                .bind(playlist_name)
                .bind(&desc)
                .bind(tracks.len() as i32)
                .fetch_one(db)
                .await
                .map_err(|e| format!("Failed to upsert playlist: {}", e))?;

                // Register the remote identity so playlist cross-service sync and
                // the collision guards of migration 0075 can see this playlist.
                sqlx::query(
                    r#"
                    INSERT INTO playlist_sources (playlist_id, account_id, service_id, service_playlist_id)
                    VALUES (?, ?, ?, ?)
                    ON CONFLICT(account_id, service_playlist_id) DO UPDATE SET
                        playlist_id = excluded.playlist_id,
                        synced_at = CURRENT_TIMESTAMP
                    "#,
                )
                .bind(playlist_db_id)
                .bind(account_id)
                .bind(service_id)
                .bind(&playlist.id)
                .execute(db)
                .await
                .map_err(|e| format!("Failed to upsert playlist source: {}", e))?;

                let mut provider_tracks: Vec<(i64, Option<String>)> = Vec::new();
                let outcomes = crate::sync::batch::run_chunked_immediate_tx(
                    db,
                    "apple_music_import_playlists",
                    crate::sync::batch::ENRICHMENT_CHUNK_SIZE,
                    &(self, attrs),
                    &tracks,
                    |conn, &(client, attrs), idx, track| {
                        Box::pin(async move {
                            let track_attrs = match &track.attributes {
                                Some(a) => a,
                                None => return Ok(None),
                            };
                            let artist_id = client
                                .get_or_create_artist_conn(conn, &track_attrs.artist_name)
                                .await?;
                            let album_id = if let Some(ref alb) = track_attrs.album_name {
                                Some(client.get_or_create_album_conn(conn, alb, artist_id).await?)
                            } else {
                                None
                            };

                            let track_id = client
                                .get_or_create_track_conn(conn, track_attrs, album_id)
                                .await?;

                            // Beta #42/#43: si la pista ya estaba en otro álbum, la edición que llegó
                            // se le liga y no queda vacía (reglas #44 para el disco original).
                            if let Some(album_db_id) = album_id {
                                crate::services::orphan_albums::settle_imported_track_album_conn(
                                    conn,
                                    track_id,
                                    album_db_id,
                                    false,
                                )
                                .await?;
                            }
                            let _ = crate::db::write_or_log(
                                "import_playlists",
                                sqlx::query(
                                    "INSERT OR IGNORE INTO track_artists (track_id, artist_id, role) VALUES (?, ?, 'primary')",
                                )
                                .bind(track_id)
                                .bind(artist_id)
                                .execute(&mut *conn),
                            )
                            .await;

                            // Link to playlist_tracks (preserve real track dateAdded if present; never fabricate)
                            let playlist_added_at =
                                crate::services::import_pagination::normalize_optional_added_at(
                                    track_attrs.date_added.as_deref(),
                                );
                            let _ = crate::db::write_or_log(
                                "import_playlists",
                                sqlx::query(
                                    "INSERT INTO playlist_tracks (playlist_id, track_id, position, added_at)
                                     VALUES (?, ?, ?, ?)
                                     ON CONFLICT(playlist_id, position) DO UPDATE SET
                                         added_at = excluded.added_at
                                     WHERE playlist_tracks.track_id = excluded.track_id
                                       AND playlist_tracks.added_at IS NULL
                                       AND excluded.added_at IS NOT NULL",
                                )
                                .bind(playlist_db_id)
                                .bind(track_id)
                                .bind(idx as i32)
                                .bind(playlist_added_at.as_deref())
                                .execute(&mut *conn),
                            )
                            .await;

                            // L00 (#97): pertenencia de la colección playlist con su
                            // id local, el ítem del proveedor y el added_at crudo de
                            // Apple Music.
                            let raw_added_at = track_attrs
                                .date_added
                                .clone()
                                .or_else(|| attrs.date_added.clone());
                            let _ = crate::db::write_or_log(
                                "import_playlists",
                                crate::services::library_membership::insert_membership(
                                    &mut *conn,
                                    &crate::services::library_membership::MembershipWrite {
                                        account_id,
                                        track_id,
                                        collection: crate::services::library_membership::MembershipCollection::Playlist,
                                        collection_id: Some(playlist_db_id),
                                        provider_item: Some(track.id.clone()),
                                        added_at: raw_added_at.clone(),
                                    },
                                ),
                            )
                            .await;

                            let normalized_date =
                                crate::services::import_pagination::normalize_added_at(
                                    track_attrs
                                        .date_added
                                        .as_deref()
                                        .or(attrs.date_added.as_deref()),
                                );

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
                                "#,
                            )
                            .bind(account_id)
                            .bind(track_id)
                            .bind(&normalized_date)
                            .execute(&mut *conn)
                            .await
                            .map_err(|e| format!("DB error: {}", e))?;

                            // L00 (#97): pertenencia de favorito espejo de la
                            // library_entries (is_liked=1) que este importador
                            // escribe para cada pista de playlist.
                            let _ = crate::db::write_or_log(
                                "import_playlists",
                                crate::services::library_membership::insert_membership(
                                    &mut *conn,
                                    &crate::services::library_membership::MembershipWrite {
                                        account_id,
                                        track_id,
                                        collection: crate::services::library_membership::MembershipCollection::Favorite,
                                        collection_id: None,
                                        provider_item: Some(track.id.clone()),
                                        added_at: raw_added_at,
                                    },
                                ),
                            )
                            .await;
                            let _ = crate::db::write_or_log(
                                "import_playlists",
                                crate::services::library_membership::refresh_track_library_added_at(
                                    &mut *conn,
                                    track_id,
                                ),
                            )
                            .await;

                            let _ = crate::db::write_or_log(
                                "import_playlists",
                                sqlx::query(
                                    r#"
                                    INSERT OR REPLACE INTO track_sources
                                    (track_id, service_id, service_track_id, format, bitrate, quality_score, available)
                                    VALUES (?, ?, ?, 'AAC', 256, NULL, 1)
                                    "#,
                                )
                                .bind(track_id)
                                .bind(service_id)
                                .bind(track.source_track_id())
                                .execute(&mut *conn),
                            )
                            .await;

                            Ok(Some((
                                track_id,
                                playlist_added_at,
                                result.rows_affected() > 0,
                            )))
                        })
                    },
                )
                .await?;

                for outcome in outcomes {
                    match outcome {
                        Ok(Some((track_id, playlist_added_at, is_imported))) => {
                            provider_tracks.push((track_id, playlist_added_at));
                            if is_imported {
                                imported += 1;
                            } else {
                                skipped += 1;
                            }
                        }
                        Ok(None) => {}
                        Err(e) => {
                            tracing::warn!(
                                "Apple Music: Failed to import track in playlist '{}': {}",
                                playlist_name,
                                e
                            );
                            skipped += 1;
                        }
                    }
                }

                if let Err(error) =
                    crate::services::playlist_canonical::backfill_null_playlist_track_added_at(
                        db,
                        playlist_db_id,
                        &provider_tracks,
                    )
                    .await
                {
                    tracing::warn!(
                        playlist_id = playlist_db_id,
                        %error,
                        "Apple Music import_playlists: added_at backfill failed"
                    );
                }

                // #398: la relación de la playlist ya se recorrió entera; se
                // certifica su total declarado y se recalcula su canónica.
                crate::services::playlist_canonical::finish_playlist_expansion(
                    db,
                    playlist_db_id,
                    false,
                )
                .await;

                on_progress(AppleMusicEntityProgress {
                    entities_seen: entities.max(0) as u64,
                    tracks_imported: imported.max(0) as u64,
                    reported_total,
                });
            }

            let next_decision = crate::services::import_pagination::next_apple_music_offset(
                offset,
                playlists.len() as i32,
                limit,
                page.next.as_deref(),
                page.meta.as_ref().and_then(|m| m.total),
            );

            match next_decision {
                Some(next_off) => offset = next_off,
                None => break,
            }
        }

        Ok(AppleMusicEntityImport {
            imported,
            skipped,
            entities,
            reported_total,
        })
    }

    /// Search for a track by ISRC code
    pub async fn search_by_isrc(
        &self,
        isrc: &str,
    ) -> Result<Option<AppleMusicSearchResult>, String> {
        // Apple Music supports ISRC filtering
        let url = self.catalog_url(&format!("songs?filter[isrc]={}", urlencoding::encode(isrc)));

        let resp: AppleMusicResponse = match self.request_json(&url).await {
            Ok(resp) => resp,
            Err(e) => {
                // The ISRC filter is not always available for every storefront or
                // token: fall back to a text search on the same storefront.
                tracing::warn!(
                    "Apple Music ISRC filter failed ({}), falling back to search",
                    e
                );
                let results = self.search_track(isrc, 5).await?;
                return Ok(results.into_iter().find(|r| {
                    r.isrc
                        .as_ref()
                        .map(|i| i.eq_ignore_ascii_case(isrc))
                        .unwrap_or(false)
                }));
            }
        };

        Ok(Self::to_search_results(resp.data.unwrap_or_default())
            .into_iter()
            .next())
    }

    /// Search the Apple Music catalog, following the `next` cursor until
    /// `limit` results are collected.
    pub async fn search_track(
        &self,
        query: &str,
        limit: i32,
    ) -> Result<Vec<AppleMusicSearchResult>, String> {
        if limit <= 0 {
            return Ok(Vec::new());
        }

        let url = self.catalog_url(&format!(
            "search?term={}&types=songs&limit={}",
            urlencoding::encode(query),
            limit
        ));

        let page: AppleMusicSearchResponse = self
            .request_json(&url)
            .await
            .map_err(|e| format!("Apple Music search failed: {}", e))?;

        let mut songs = page.results.and_then(|r| r.songs).unwrap_or_default();
        let mut results = Self::to_search_results(songs.data.take().unwrap_or_default());
        let mut next_url = songs.next.take();
        let mut visited: std::collections::HashSet<String> = std::collections::HashSet::new();

        // A search page holds fewer songs than the caller may ask for: walk the
        // `next` cursor until the quota is met or the catalog runs out. A cursor
        // repeated by the API would loop forever, so already-seen cursors stop
        // the walk.
        while results.len() < limit as usize {
            let Some(cursor) = next_url.as_deref().map(str::trim).filter(|u| !u.is_empty()) else {
                break;
            };
            if !visited.insert(cursor.to_string()) {
                tracing::warn!(
                    "Apple Music search pagination stopped: cursor '{}' repeated",
                    cursor
                );
                break;
            }
            let cursor = cursor.to_string();

            let next_page: AppleMusicSearchResponse = match self.request_json(&cursor).await {
                Ok(p) => p,
                Err(e) => {
                    tracing::warn!(
                        "Apple Music search pagination stopped at '{}': {}",
                        cursor,
                        e
                    );
                    break;
                }
            };

            songs = next_page.results.and_then(|r| r.songs).unwrap_or_default();
            let batch = songs.data.take().unwrap_or_default();
            if batch.is_empty() {
                break;
            }
            results.extend(Self::to_search_results(batch));
            next_url = songs.next.take();
        }

        results.truncate(limit as usize);
        Ok(results)
    }

    /// Flatten Apple Music song resources into the migration matching shape.
    fn to_search_results(tracks: Vec<AppleMusicTrack>) -> Vec<AppleMusicSearchResult> {
        tracks
            .into_iter()
            .filter_map(|t| {
                let attrs = t.attributes?;
                Some(AppleMusicSearchResult {
                    track_id: t.id,
                    title: attrs.name,
                    artist: attrs.artist_name,
                    album: attrs.album_name,
                    isrc: attrs.isrc,
                    duration_ms: attrs.duration_in_millis.unwrap_or(0),
                })
            })
            .collect()
    }

    /// Add a catalog track to the account's Apple Music library — the migration
    /// engine's transfer step for Apple Music as a destination.
    ///
    /// Apple Music exposes no "favorite" endpoint: `POST /v1/me/library` with
    /// `ids[songs]` is the documented way to add a song to the user's library.
    /// Tracks already in the library are detected first so a re-run does not
    /// depend on how the API answers a repeated insert.
    pub async fn add_to_favorites(&self, track_id: &str) -> Result<(), String> {
        let trimmed = track_id.trim();
        if trimmed.is_empty() {
            return Err("Apple Music track id is empty".to_string());
        }

        let already_in_library: AppleMusicResponse = self
            .request_json(&format!(
                "me/library/songs?ids[i]={}&limit=1",
                urlencoding::encode(trimmed)
            ))
            .await
            .map_err(|e| format!("Apple Music library lookup failed: {}", e))?;

        if already_in_library
            .data
            .unwrap_or_default()
            .iter()
            .any(|t| t.id == trimmed)
        {
            tracing::info!("Apple Music track {} already in the library", trimmed);
            return Ok(());
        }

        self.send_no_content(
            Method::POST,
            &format!("me/library?ids[songs]={}", urlencoding::encode(trimmed)),
            None,
        )
        .await
        .map_err(|e| format!("Apple Music add to library failed: {}", e))?;

        tracing::info!("Added Apple Music track {} to the library", trimmed);
        Ok(())
    }

    /// Remove a track from the user's library (`DELETE me/library?ids[songs]=…`),
    /// the documented counterpart of [`Self::add_to_favorites`].
    pub async fn remove_from_favorites(&self, track_id: &str) -> Result<(), String> {
        self.change_library("songs", Method::DELETE, track_id, "track")
            .await
    }

    /// Add an album to the user's library (`POST me/library?ids[albums]=…`).
    /// Same `ids[…]` shape as [`Self::add_to_favorites`], different collection.
    pub async fn add_album_to_library(&self, album_id: &str) -> Result<(), String> {
        self.change_library("albums", Method::POST, album_id, "album")
            .await
    }

    /// Remove an album from the user's library (`DELETE me/library?ids[albums]=…`).
    pub async fn remove_album_from_library(&self, album_id: &str) -> Result<(), String> {
        self.change_library("albums", Method::DELETE, album_id, "album")
            .await
    }

    /// Shared `POST`/`DELETE me/library?ids[{collection}]=` path.
    async fn change_library(
        &self,
        collection: &str,
        method: Method,
        id: &str,
        kind: &str,
    ) -> Result<(), String> {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return Err(format!("Apple Music {} id is empty", kind));
        }

        self.send_no_content(
            method.clone(),
            &format!(
                "me/library?ids[{}]={}",
                collection,
                urlencoding::encode(trimmed)
            ),
            None,
        )
        .await
        .map_err(|e| {
            format!(
                "Apple Music {} {} failed: {}",
                if method == Method::POST {
                    "add"
                } else {
                    "remove"
                },
                kind,
                e
            )
        })?;

        tracing::info!(
            "Apple Music {} {} {}ed in the library",
            kind,
            trimmed,
            if method == Method::POST {
                "add"
            } else {
                "remov"
            }
        );
        Ok(())
    }

    /// Match a track by metadata (fallback when no ISRC)
    pub async fn match_by_metadata(
        &self,
        title: &str,
        artist: &str,
    ) -> Result<Option<AppleMusicSearchResult>, String> {
        let query = format!("{} {}", artist, title);
        let results = self.search_track(&query, 10).await?;
        Ok(super::track_matcher::select_best_metadata_match(
            results,
            title,
            artist,
            |r| (&r.title, &r.artist),
        ))
    }

    // Helper methods for database operations
    pub async fn get_service_id(&self, db: &SqlitePool, name: &str) -> Result<i64, String> {
        crate::services::catalog_upsert::get_service_id(db, name).await
    }

    pub async fn get_or_create_artist_conn(
        &self,
        conn: &mut sqlx::SqliteConnection,
        name: &str,
    ) -> Result<i64, String> {
        crate::services::catalog_upsert::get_or_create_artist_conn(
            conn,
            name,
            crate::services::catalog_upsert::ArtistUpsertOptions::APPLE_MUSIC,
        )
        .await
    }

    pub async fn get_or_create_artist(&self, db: &SqlitePool, name: &str) -> Result<i64, String> {
        crate::services::catalog_upsert::get_or_create_artist(
            db,
            name,
            crate::services::catalog_upsert::ArtistUpsertOptions::APPLE_MUSIC,
        )
        .await
    }

    pub async fn get_or_create_album_conn(
        &self,
        conn: &mut sqlx::SqliteConnection,
        title: &str,
        primary_artist_id: i64,
    ) -> Result<i64, String> {
        crate::services::catalog_upsert::get_or_create_album_by_title_conn(
            conn,
            title,
            primary_artist_id,
            "get_or_create_album",
        )
        .await
    }

    pub async fn get_or_create_album(
        &self,
        db: &SqlitePool,
        title: &str,
        primary_artist_id: i64,
    ) -> Result<i64, String> {
        crate::services::catalog_upsert::get_or_create_album_by_title(
            db,
            title,
            primary_artist_id,
            "get_or_create_album",
        )
        .await
    }

    /// Album upsert that also carries the Apple album identity: the UPC is the
    /// cross-service album key, and `release_date`/`total_tracks` come straight
    /// from the library album attributes.
    pub async fn get_or_create_album_from_attrs(
        &self,
        db: &SqlitePool,
        title: &str,
        primary_artist_id: i64,
        attrs: &AppleMusicAlbumAttributes,
    ) -> Result<i64, String> {
        crate::services::catalog_upsert::get_or_create_album_by_upc_or_title(
            db,
            title,
            primary_artist_id,
            attrs.upc.as_deref(),
            attrs.release_date.as_deref(),
            attrs.track_count,
        )
        .await
    }

    pub async fn get_or_create_track_conn(
        &self,
        conn: &mut sqlx::SqliteConnection,
        attrs: &AppleMusicTrackAttributes,
        album_id: Option<i64>,
    ) -> Result<i64, String> {
        let clean_track_title = syncify_core_domain::metadata::sanitize_track_title(&attrs.name);
        crate::services::catalog_upsert::get_or_create_basic_track_by_isrc_conn(
            conn,
            &clean_track_title,
            album_id,
            attrs.duration_in_millis,
            attrs.isrc.as_deref(),
            None,
        )
        .await
    }

    pub async fn get_or_create_track(
        &self,
        db: &SqlitePool,
        attrs: &AppleMusicTrackAttributes,
        album_id: Option<i64>,
    ) -> Result<i64, String> {
        let clean_track_title = syncify_core_domain::metadata::sanitize_track_title(&attrs.name);
        crate::services::catalog_upsert::get_or_create_basic_track_by_isrc(
            db,
            &clean_track_title,
            album_id,
            attrs.duration_in_millis,
            attrs.isrc.as_deref(),
            None,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parameters a library query may carry: nothing else — and above all no
    /// `include`, in any spelling or case — is valid. Apple Music answers a
    /// collection request that activates a relationship with the terminal
    /// `40005` "tracks relationship may only be activated with a single resource
    /// fetch".
    fn assert_no_include_parameter(query: &str) {
        let (_, query_part) = query.split_once('?').expect("query must have parameters");
        for pair in query_part.split('&').filter(|p| !p.is_empty()) {
            let key = pair
                .split('=')
                .next()
                .unwrap_or_default()
                .trim()
                .to_lowercase();
            assert!(
                key == "offset" || key == "limit",
                "unexpected parameter '{}' in '{}'",
                key,
                query
            );
            assert_ne!(
                key, "include",
                "'{}' activates a forbidden relationship parameter (40005)",
                query
            );
        }
    }

    /// The single-resource `tracks` page of one album/playlist is the only
    /// dialect Apple accepts for reading the relationship, so its query must
    /// stay `offset`/`limit` too — an `include` there would be equally rejected.
    #[test]
    fn single_resource_track_queries_stay_relationship_free() {
        let album_page = library_tracks_query("albums/album_1", 0, 100);
        assert_eq!(
            album_page,
            "me/library/albums/album_1/tracks?offset=0&limit=100"
        );
        assert_no_include_parameter(&album_page);

        let playlist_page = library_tracks_query("playlists/pl_1", 0, 100);
        assert_eq!(
            playlist_page,
            "me/library/playlists/pl_1/tracks?offset=0&limit=100"
        );
        assert_no_include_parameter(&playlist_page);
    }

    #[test]
    fn complete_relationship_tracks_only_accepts_a_whole_embedded_page() {
        let whole = AppleMusicResponse {
            data: Some(vec![AppleMusicTrack {
                id: "t1".into(),
                attributes: None,
            }]),
            next: None,
            meta: None,
        };
        assert_eq!(
            AppleMusicClient::complete_relationship_tracks(Some(&whole)).map(|t| t.len()),
            Some(1)
        );

        // A cursor on the embedded page means Apple truncated it: the caller
        // must fall through to the single-resource expansion instead.
        let truncated = AppleMusicResponse {
            data: Some(vec![AppleMusicTrack {
                id: "t1".into(),
                attributes: None,
            }]),
            next: Some("/v1/me/library/albums/album_1/tracks?offset=1&limit=100".into()),
            meta: None,
        };
        assert!(
            AppleMusicClient::complete_relationship_tracks(Some(&truncated)).is_none(),
            "a truncated embedded page must never be trusted as complete"
        );

        let empty = AppleMusicResponse {
            data: Some(vec![]),
            next: None,
            meta: None,
        };
        assert!(AppleMusicClient::complete_relationship_tracks(Some(&empty)).is_none());
        assert!(AppleMusicClient::complete_relationship_tracks(None).is_none());
    }
}
