//! Import optimization utilities
//!
//! Provides caching and batch transaction support for efficient imports.

use crate::services::catalog_upsert::ReleaseIdentity;
use sqlx::SqlitePool;
use std::collections::HashMap;

pub const CANONICAL_VARIOUS_ARTISTS_ID: i64 = 30698;

/// Resolves or creates the canonical "Various Artists" artist record in the database using a connection.
pub async fn get_or_create_canonical_various_artists_conn(
    conn: &mut sqlx::SqliteConnection,
) -> Result<i64, String> {
    // 1. First check if "Various Artists" already exists (case-insensitive)
    if let Ok(Some((id,))) = sqlx::query_as::<_, (i64,)>(
        "SELECT id FROM artists WHERE LOWER(TRIM(name)) = 'various artists' ORDER BY id ASC LIMIT 1",
    )
    .fetch_optional(&mut *conn)
    .await
    {
        return Ok(id);
    }

    // 2. Try inserting with canonical ID 30698
    let id_opt: Option<i64> = sqlx::query_scalar(
        "INSERT INTO artists (id, name) VALUES (?, 'Various Artists')
         ON CONFLICT DO NOTHING
         RETURNING id",
    )
    .bind(CANONICAL_VARIOUS_ARTISTS_ID)
    .fetch_optional(&mut *conn)
    .await
    .ok()
    .flatten();

    if let Some(id) = id_opt {
        return Ok(id);
    }

    // 3. Fallback standard insert
    let id: i64 = sqlx::query_scalar(
        "INSERT INTO artists (name) VALUES ('Various Artists')
         ON CONFLICT(name COLLATE NOCASE) DO UPDATE SET id = id
         RETURNING id",
    )
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| format!("Failed to get/create Various Artists: {}", e))?;

    Ok(id)
}

/// Resolves or creates the canonical "Various Artists" artist record in the database pool.
pub async fn get_or_create_canonical_various_artists(db: &SqlitePool) -> Result<i64, String> {
    let mut conn = db.acquire().await.map_err(|e| e.to_string())?;
    get_or_create_canonical_various_artists_conn(&mut conn).await
}

/// Cache for artist and album IDs during import
/// Reduces redundant DB lookups when multiple tracks share artists/albums
#[derive(Default)]
pub struct ImportCache {
    artists: HashMap<String, i64>,
    albums: HashMap<String, i64>,
    service_ids: HashMap<String, i64>,
    various_artists_id: Option<i64>,
}

impl ImportCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Resolves canonical Various Artists ID with caching
    pub async fn get_or_create_various_artists(&mut self, db: &SqlitePool) -> Result<i64, String> {
        if let Some(id) = self.various_artists_id {
            return Ok(id);
        }
        let id = get_or_create_canonical_various_artists(db).await?;
        self.various_artists_id = Some(id);
        self.artists.insert(
            syncify_core_domain::metadata::CANONICAL_VARIOUS_ARTISTS.to_string(),
            id,
        );
        self.artists.insert("various artists".to_string(), id);
        Ok(id)
    }

    /// Get or create artist with caching
    pub async fn get_or_create_artist(
        &mut self,
        db: &SqlitePool,
        name: &str,
    ) -> Result<i64, String> {
        let clean_name = syncify_core_domain::metadata::sanitize_artist_name(name);
        if clean_name.is_empty() {
            return Err("Cannot create artist with empty name".to_string());
        }
        // Check cache first
        if let Some(&id) = self.artists.get(&clean_name) {
            return Ok(id);
        }

        let id = crate::services::catalog_upsert::get_or_create_artist(
            db,
            &clean_name,
            crate::services::catalog_upsert::ArtistUpsertOptions::IMPORT_CACHE,
        )
        .await?;

        // Cache the result
        self.artists.insert(clean_name, id);
        Ok(id)
    }

    /// Get or create album with compilation detection and caching - fully lock-free.
    /// If `is_compilation` is true (or artist is Various Artists), assigns album_artist to
    /// canonical Various Artists (id 30698), marks `albums.is_compilation = 1`, and deduplicates
    /// across all tracks sharing the normalized title under Various Artists.
    pub async fn get_or_create_album_with_compilation(
        &mut self,
        db: &SqlitePool,
        album_key: &str,
        album_name: &str,
        primary_artist_id: i64,
        release_date: Option<&str>,
        image_url: Option<&str>,
        is_compilation: bool,
    ) -> Result<i64, String> {
        self.get_or_create_release_album(
            db,
            album_key,
            album_name,
            primary_artist_id,
            &ReleaseIdentity {
                release_date,
                ..Default::default()
            },
            image_url,
            is_compilation,
        )
        .await
    }

    /// Igual que [`Self::get_or_create_album_with_compilation`], con todo lo que el
    /// servicio dice de la edición: dos recopilatorios de varios artistas con el
    /// mismo título y distinta identidad son dos álbumes.
    pub async fn get_or_create_release_album(
        &mut self,
        db: &SqlitePool,
        album_key: &str,
        album_name: &str,
        primary_artist_id: i64,
        release: &ReleaseIdentity<'_>,
        image_url: Option<&str>,
        is_compilation: bool,
    ) -> Result<i64, String> {
        let clean_name = syncify_core_domain::metadata::sanitize_album_title(album_name);
        if clean_name.is_empty() {
            return Err("Cannot create album with empty title".to_string());
        }

        let va_id = if is_compilation {
            Some(self.get_or_create_various_artists(db).await?)
        } else {
            self.various_artists_id
                .filter(|&known_va| primary_artist_id == known_va)
        };

        let effective_is_compilation = is_compilation || va_id.is_some();
        let effective_artist_id = va_id.unwrap_or(primary_artist_id);
        let canonical_key = if effective_is_compilation {
            // La edición forma parte de la clave: con el título solo, el segundo
            // «Greatest Hits» de la importación heredaba el álbum del primero.
            // Entra todo lo que identifique la edición: con un solo dato, dos
            // recopilaciones sin UPC y con la misma fecha compartían la entrada.
            // Si dos claves son el mismo álbum, la base de datos las reúne.
            format!(
                "va:{}:{}:{}:{}:{}:{}",
                clean_name.to_lowercase(),
                release.spotify_id.unwrap_or_default(),
                release.tidal_id.unwrap_or_default(),
                release.upc.unwrap_or_default(),
                release.release_date.unwrap_or_default(),
                release.total_tracks.unwrap_or_default(),
            )
        } else {
            format!("{}:{}", primary_artist_id, clean_name.to_lowercase())
        };

        // Check cache first
        if let Some(&id) = self.albums.get(&canonical_key).or_else(|| {
            if effective_is_compilation {
                None
            } else {
                self.albums.get(album_key)
            }
        }) {
            return Ok(id);
        }

        // Ítem 22: match the album by edition identity (title normalized + artist
        // link), not by title alone.
        let id = crate::services::catalog_upsert::get_or_create_album_with_compilation(
            db,
            &clean_name,
            effective_artist_id,
            release,
            image_url,
            effective_is_compilation,
        )
        .await?;

        self.albums.insert(canonical_key, id);
        if !album_key.is_empty() && !effective_is_compilation {
            self.albums.insert(album_key.to_string(), id);
        }
        Ok(id)
    }

    /// Get service ID with caching
    pub async fn get_service_id(&mut self, db: &SqlitePool, name: &str) -> Result<i64, String> {
        if let Some(&id) = self.service_ids.get(name) {
            return Ok(id);
        }

        let id = crate::services::catalog_upsert::get_service_id(db, name).await?;
        self.service_ids.insert(name.to_string(), id);
        Ok(id)
    }

    /// Get cache statistics (for logging)
    pub fn stats(&self) -> (usize, usize) {
        (self.artists.len(), self.albums.len())
    }
}

/// Helper to sanitize track title and purge redundant remaster suffixes when the album title declares a remaster edition.
#[cfg(any(test, feature = "test-helpers"))]
pub fn process_track_title(track_title: &str, album_title: Option<&str>) -> String {
    let clean_title = syncify_core_domain::metadata::sanitize_track_title(track_title);
    if let Some(album) = album_title {
        syncify_core_domain::metadata::strip_redundant_remaster(&clean_title, album)
    } else {
        clean_title
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn homonymous_compilations_are_told_apart_by_any_provider_identity() {
        let db = crate::db::test_migrated_memory_pool().await;
        let mut cache = ImportCache::new();
        let release = |tidal_id| ReleaseIdentity {
            tidal_id: Some(tidal_id),
            release_date: Some("2001-05-04"),
            ..Default::default()
        };
        let mut ids = Vec::new();
        for tidal_id in [111, 222, 111] {
            ids.push(
                cache
                    .get_or_create_release_album(
                        &db,
                        "",
                        "Greatest Hits",
                        0,
                        &release(tidal_id),
                        None,
                        true,
                    )
                    .await
                    .unwrap(),
            );
        }
        assert_ne!(ids[0], ids[1]);
        assert_eq!(ids[0], ids[2]);
    }
}
