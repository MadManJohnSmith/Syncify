//! Stateless SQLite catalog lookup and upsert helpers shared by the streaming
//! clients and `ImportCache`.

use sqlx::SqlitePool;

use crate::services::qobuz::{QobuzAlbum, QobuzTrack};
use crate::services::spotify::{SpotifyAlbum, SpotifyTrack};

/// Looks up a service ID by its canonical name in `services`.
pub async fn get_service_id(db: &SqlitePool, name: &str) -> Result<i64, String> {
    let (id,): (i64,) = sqlx::query_as("SELECT id FROM services WHERE name = ?")
        .bind(name)
        .fetch_one(db)
        .await
        .map_err(|e| format!("Service not found: {}", e))?;
    Ok(id)
}

#[derive(Debug, Clone, Copy)]
pub enum ArtistLookup {
    None,
    Exact,
    Nocase { propagate_error: bool },
    Lower,
}

#[derive(Debug, Clone, Copy)]
pub enum ArtistInsertMode {
    Plain(&'static str),
    OnConflictName(&'static str),
    OnConflictNocase(&'static str),
    InsertOrIgnoreSelectLower,
}

/// Provider-specific gates and SQL options for [`get_or_create_artist`].
#[derive(Debug, Clone, Copy)]
pub struct ArtistUpsertOptions {
    pub sanitize_name: bool,
    pub reject_technical_role_prefix: bool,
    pub lookup: ArtistLookup,
    pub insert_mode: ArtistInsertMode,
}

impl ArtistUpsertOptions {
    const fn new(
        sanitize_name: bool,
        reject_technical_role_prefix: bool,
        lookup: ArtistLookup,
        insert_mode: ArtistInsertMode,
    ) -> Self {
        Self {
            sanitize_name,
            reject_technical_role_prefix,
            lookup,
            insert_mode,
        }
    }

    pub const SPOTIFY: Self = Self::new(
        true,
        false,
        ArtistLookup::Nocase {
            propagate_error: false,
        },
        ArtistInsertMode::OnConflictNocase("Artist get_or_create failed"),
    );
    pub const QOBUZ: Self = Self::new(
        true,
        true,
        ArtistLookup::Nocase {
            propagate_error: false,
        },
        ArtistInsertMode::OnConflictName("Insert failed"),
    );
    pub const APPLE_MUSIC: Self = Self::new(
        true,
        false,
        ArtistLookup::Nocase {
            propagate_error: true,
        },
        ArtistInsertMode::OnConflictName("Failed to create artist"),
    );
    pub const DEEZER: Self = Self::new(
        false,
        false,
        ArtistLookup::Exact,
        ArtistInsertMode::Plain("Insert failed"),
    );
    pub const TIDAL: Self = Self::new(
        true,
        false,
        ArtistLookup::None,
        ArtistInsertMode::OnConflictName("Get/Create artist failed"),
    );
    pub const IMPORT_CACHE: Self = Self::new(
        false,
        false,
        ArtistLookup::Lower,
        ArtistInsertMode::InsertOrIgnoreSelectLower,
    );
}

/// Looks up or inserts an artist row according to `opts` on an open SQLite connection.
pub async fn get_or_create_artist_conn(
    conn: &mut sqlx::SqliteConnection,
    name: &str,
    opts: ArtistUpsertOptions,
) -> Result<i64, String> {
    let owned;
    let clean_name: &str = if opts.sanitize_name {
        owned = syncify_core_domain::metadata::sanitize_artist_name(name);
        if owned.is_empty() {
            return Err("Cannot create artist with empty name".to_string());
        }
        &owned
    } else {
        name
    };

    if opts.reject_technical_role_prefix
        && syncify_core_domain::metadata::has_technical_role_prefix(clean_name)
    {
        return Err(format!(
            "Rejected artist name with technical role prefix: {}",
            clean_name
        ));
    }

    let lookup_spec = match opts.lookup {
        ArtistLookup::None => None,
        ArtistLookup::Exact => Some(("SELECT id FROM artists WHERE name = ?", false)),
        ArtistLookup::Nocase { propagate_error } => Some((
            "SELECT id FROM artists WHERE name = ? COLLATE NOCASE LIMIT 1",
            propagate_error,
        )),
        ArtistLookup::Lower => Some(("SELECT id FROM artists WHERE LOWER(name) = LOWER(?)", true)),
    };
    if let Some((sql, propagate_error)) = lookup_spec {
        match sqlx::query_as::<_, (i64,)>(sql)
            .bind(clean_name)
            .fetch_optional(&mut *conn)
            .await
        {
            Ok(Some((id,))) => return Ok(id),
            Err(e) if propagate_error => return Err(format!("DB error: {}", e)),
            _ => {}
        }
    }

    let (sql, error_prefix) = match opts.insert_mode {
        ArtistInsertMode::Plain(p) => ("INSERT INTO artists (name) VALUES (?) RETURNING id", p),
        ArtistInsertMode::OnConflictName(p) => (
            "INSERT INTO artists (name) VALUES (?) ON CONFLICT(name) DO UPDATE SET id = id RETURNING id",
            p,
        ),
        ArtistInsertMode::OnConflictNocase(p) => (
            "INSERT INTO artists (name) VALUES (?) ON CONFLICT(name COLLATE NOCASE) DO UPDATE SET id = id RETURNING id",
            p,
        ),
        ArtistInsertMode::InsertOrIgnoreSelectLower => {
            let _ = crate::db::write_or_log(
                "cache_get_or_create_artist",
                sqlx::query("INSERT OR IGNORE INTO artists (name) VALUES (?)")
                    .bind(clean_name)
                    .execute(&mut *conn),
            )
            .await;
            let (id,): (i64,) =
                sqlx::query_as("SELECT id FROM artists WHERE LOWER(name) = LOWER(?)")
                    .bind(clean_name)
                    .fetch_one(&mut *conn)
                    .await
                    .map_err(|e| format!("Failed to get artist ID for '{}': {}", clean_name, e))?;
            return Ok(id);
        }
    };

    sqlx::query_scalar(sql)
        .bind(clean_name)
        .fetch_one(&mut *conn)
        .await
        .map_err(|e| format!("{}: {}", error_prefix, e))
}

/// Looks up or inserts an artist row according to `opts`.
pub async fn get_or_create_artist(
    db: &SqlitePool,
    name: &str,
    opts: ArtistUpsertOptions,
) -> Result<i64, String> {
    let mut conn = db.acquire().await.map_err(|e| format!("DB error: {}", e))?;
    get_or_create_artist_conn(&mut conn, name, opts).await
}

/// Looks up an artist by `tidal_id` or upserts by sanitized name without
/// overwriting an existing `tidal_id`.
pub async fn get_or_create_artist_by_tidal_id(
    db: &SqlitePool,
    name: &str,
    tidal_id: &str,
) -> Result<i64, String> {
    let clean_name = syncify_core_domain::metadata::sanitize_artist_name(name);
    if let Some((id,)) = sqlx::query_as::<_, (i64,)>("SELECT id FROM artists WHERE tidal_id = ?")
        .bind(tidal_id)
        .fetch_optional(db)
        .await
        .map_err(|e| e.to_string())?
    {
        return Ok(id);
    }

    sqlx::query(
        "INSERT INTO artists (name, tidal_id) VALUES (?, ?)
         ON CONFLICT(name) DO UPDATE SET tidal_id = COALESCE(artists.tidal_id, excluded.tidal_id)",
    )
    .bind(&clean_name)
    .bind(tidal_id)
    .execute(db)
    .await
    .map_err(|e| e.to_string())?;

    let (id,): (i64,) =
        sqlx::query_as("SELECT id FROM artists WHERE name = ? COLLATE NOCASE LIMIT 1")
            .bind(&clean_name)
            .fetch_one(db)
            .await
            .map_err(|e| e.to_string())?;
    Ok(id)
}

/// Links `artist_id` as a primary artist of `album_id` via `INSERT OR IGNORE`
/// on an open SQLite connection.
pub async fn link_album_primary_artist_conn(
    conn: &mut sqlx::SqliteConnection,
    log_context: &'static str,
    album_id: i64,
    artist_id: i64,
) {
    let _ = crate::db::write_or_log(
        log_context,
        sqlx::query(
            "INSERT OR IGNORE INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)",
        )
        .bind(album_id)
        .bind(artist_id)
        .execute(&mut *conn),
    )
    .await;
}

/// Links `artist_id` as a primary artist of `album_id` via `INSERT OR IGNORE`.
pub async fn link_album_primary_artist(
    db: &SqlitePool,
    log_context: &'static str,
    album_id: i64,
    artist_id: i64,
) {
    if let Ok(mut conn) = db.acquire().await {
        link_album_primary_artist_conn(&mut conn, log_context, album_id, artist_id).await;
    }
}

/// Lo que un servicio dice de una edición concreta. Sirve para no fundir dos
/// recopilatorios que solo comparten el nombre («Greatest Hits»).
#[derive(Debug, Clone, Copy, Default)]
pub struct ReleaseIdentity<'a> {
    pub spotify_id: Option<&'a str>,
    pub tidal_id: Option<i64>,
    pub upc: Option<&'a str>,
    pub release_date: Option<&'a str>,
    pub total_tracks: Option<i32>,
}

/// Datos de un álbum de la biblioteca que se cotejan con [`ReleaseIdentity`].
#[derive(sqlx::FromRow)]
struct ReleaseRow {
    id: i64,
    spotify_id: Option<String>,
    tidal_id: Option<String>,
    upc: Option<String>,
    release_date: Option<String>,
    declared_total: i64,
}

/// `Some(true)` si ambos lados dan el dato y coincide, `Some(false)` si se
/// contradicen y `None` si alguno no lo conoce.
fn agrees(ours: Option<&str>, theirs: Option<&str>) -> Option<bool> {
    let known = |value: Option<&str>| {
        value
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    Some(known(ours)? == known(theirs)?)
}

/// Año de una fecha en cualquier formato que sirvan los proveedores. Las fechas
/// completas no se cotejan: cambian de un país a otro para la misma edición.
fn release_year(date: Option<&str>) -> Option<String> {
    crate::services::library_values::release_date_opt(date)
        .and_then(|date| date.get(..4).map(str::to_string))
}

/// Álbum de la biblioteca que es esta misma recopilación de varios artistas.
///
/// Manda el identificador del servicio y después el UPC. Sin ellos, vale el
/// título solo entre los álbumes de «Various Artists» y si ningún dato conocido
/// (identificador, UPC, año, total de pistas) lo contradice: un dato que falta no
/// separa una recopilación de verdad, pero el título a secas no une dos.
pub async fn find_compilation_album(
    conn: &mut sqlx::SqliteConnection,
    title: &str,
    various_artists_id: i64,
    release: &ReleaseIdentity<'_>,
) -> Result<Option<i64>, sqlx::Error> {
    let tidal_id = release.tidal_id.map(|id| id.to_string());
    let upc = release.upc.map(str::trim).filter(|upc| !upc.is_empty());
    let rows: Vec<ReleaseRow> = sqlx::query_as(
        "SELECT a.id, CAST(a.spotify_id AS TEXT) AS spotify_id, CAST(a.tidal_id AS TEXT) AS tidal_id,
                a.upc, a.release_date, COALESCE(a.declared_total_tracks, 0) AS declared_total
         FROM albums a
         WHERE a.spotify_id = ? OR a.tidal_id = ? OR a.upc = ?
            OR (LOWER(a.title) = LOWER(?) AND EXISTS (
                    SELECT 1 FROM album_artists aa WHERE aa.album_id = a.id AND aa.artist_id = ?))
         ORDER BY a.is_compilation DESC,
                  (SELECT COUNT(*) FROM tracks WHERE tracks.album_id = a.id) DESC,
                  (SELECT COALESCE(SUM(duration_ms), 0) FROM tracks WHERE tracks.album_id = a.id) DESC,
                  a.id ASC",
    )
    .bind(release.spotify_id)
    .bind(tidal_id.as_deref())
    .bind(upc)
    .bind(title)
    .bind(various_artists_id)
    .fetch_all(conn)
    .await?;

    let year = release_year(release.release_date);
    let total = i64::from(release.total_tracks.unwrap_or(0));
    let rank = |row: &ReleaseRow| {
        let ids = [
            agrees(release.spotify_id, row.spotify_id.as_deref()),
            agrees(tidal_id.as_deref(), row.tidal_id.as_deref()),
        ];
        let same_upc = agrees(upc, row.upc.as_deref());
        if ids.contains(&Some(true)) {
            return Some(0);
        }
        if same_upc == Some(true) {
            return Some(1);
        }
        if same_upc == Some(false) || ids.contains(&Some(false)) {
            return None;
        }
        let same_year = agrees(
            year.as_deref(),
            release_year(row.release_date.as_deref()).as_deref(),
        );
        let other_total = total > 0 && row.declared_total > 0 && total != row.declared_total;
        (same_year != Some(false) && !other_total).then_some(2)
    };
    Ok(rows
        .iter()
        .filter_map(|row| rank(row).map(|rank| (rank, row.id)))
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, id)| id))
}

/// Looks up an album by exact title or inserts a minimal row and links the
/// primary artist, executing on an open SQLite connection.
pub async fn get_or_create_album_by_title_conn(
    conn: &mut sqlx::SqliteConnection,
    title: &str,
    primary_artist_id: i64,
    log_context: &'static str,
) -> Result<i64, String> {
    // El artista de una pista puede no ser el del álbum («A & B»), así que no
    // descarta a nadie; pero entre homónimos manda el álbum de ese artista.
    if let Ok((id,)) = sqlx::query_as::<_, (i64,)>(
        "SELECT a.id FROM albums a WHERE a.title = ?
         ORDER BY EXISTS (SELECT 1 FROM album_artists aa
                          WHERE aa.album_id = a.id AND aa.artist_id = ?) DESC, a.id ASC
         LIMIT 1",
    )
    .bind(title)
    .bind(primary_artist_id)
    .fetch_one(&mut *conn)
    .await
    {
        return Ok(id);
    }

    create_album_by_title_conn(conn, title, primary_artist_id, log_context).await
}

/// Looks up an album by exact title or inserts a minimal row and links the primary artist.
pub async fn get_or_create_album_by_title(
    db: &SqlitePool,
    title: &str,
    primary_artist_id: i64,
    log_context: &'static str,
) -> Result<i64, String> {
    let mut conn = db.acquire().await.map_err(|e| format!("DB error: {}", e))?;
    get_or_create_album_by_title_conn(&mut conn, title, primary_artist_id, log_context).await
}

async fn create_album_by_title_conn(
    conn: &mut sqlx::SqliteConnection,
    title: &str,
    primary_artist_id: i64,
    log_context: &'static str,
) -> Result<i64, String> {
    let album_id: i64 = sqlx::query_scalar("INSERT INTO albums (title) VALUES (?) RETURNING id")
        .bind(title)
        .fetch_one(&mut *conn)
        .await
        .map_err(|e| format!("Album insert failed: {}", e))?;

    link_album_primary_artist_conn(conn, log_context, album_id, primary_artist_id).await;
    Ok(album_id)
}

/// Looks up an album by UPC (falling back to exact title), then updates metadata,
/// executing on an open SQLite connection.
pub async fn get_or_create_album_by_upc_or_title_conn(
    conn: &mut sqlx::SqliteConnection,
    title: &str,
    primary_artist_id: i64,
    upc: Option<&str>,
    release_date: Option<&str>,
    total_tracks: Option<i32>,
) -> Result<i64, String> {
    let upc = upc.map(str::trim).filter(|u| !u.is_empty());
    let existing: Option<(i64,)> = if let Some(upc) = upc {
        sqlx::query_as("SELECT id FROM albums WHERE upc = ? LIMIT 1")
            .bind(upc)
            .fetch_optional(&mut *conn)
            .await
            .map_err(|e| format!("DB error: {}", e))?
    } else {
        None
    };

    let album_id = match existing {
        Some((id,)) => id,
        None => {
            let same_title: Option<(i64,)> = sqlx::query_as(
                "SELECT a.id FROM albums a
                 WHERE a.title = ?1
                   AND (?3 IS NULL OR COALESCE(a.upc, '') IN ('', ?3))
                   AND (EXISTS (SELECT 1 FROM album_artists aa
                                WHERE aa.album_id = a.id AND aa.artist_id = ?2)
                        OR (COALESCE(a.upc, '') = '' AND a.spotify_id IS NULL
                            AND a.tidal_id IS NULL AND a.qobuz_id IS NULL))
                 ORDER BY EXISTS (SELECT 1 FROM album_artists aa
                                  WHERE aa.album_id = a.id AND aa.artist_id = ?2) DESC, a.id ASC
                 LIMIT 1",
            )
            .bind(title)
            .bind(primary_artist_id)
            .bind(upc)
            .fetch_optional(&mut *conn)
            .await
            .map_err(|e| format!("DB error: {}", e))?;
            match same_title {
                Some((id,)) => id,
                None => {
                    create_album_by_title_conn(
                        conn,
                        title,
                        primary_artist_id,
                        "get_or_create_album",
                    )
                    .await?
                }
            }
        }
    };

    let _ = crate::db::write_or_log(
        "get_or_create_album_from_attrs",
        sqlx::query(
            "UPDATE albums SET release_date = COALESCE(?, release_date), total_tracks = COALESCE(?, total_tracks), upc = COALESCE(?, upc) WHERE id = ?",
        )
        .bind(crate::services::library_values::release_date_opt(release_date))
        .bind(total_tracks)
        .bind(upc)
        .bind(album_id)
        .execute(&mut *conn),
    )
    .await;

    Ok(album_id)
}

/// Looks up an album by UPC (falling back to exact title), then updates metadata.
///
/// Aquí el artista y el UPC son los del álbum: un homónimo de otro artista que ya
/// tiene identidad propia, o con otro UPC, es otro álbum. Una fila sin identidad
/// (la que deja la importación de una pista suelta) sí se adopta.
pub async fn get_or_create_album_by_upc_or_title(
    db: &SqlitePool,
    title: &str,
    primary_artist_id: i64,
    upc: Option<&str>,
    release_date: Option<&str>,
    total_tracks: Option<i32>,
) -> Result<i64, String> {
    let mut conn = db.acquire().await.map_err(|e| format!("DB error: {}", e))?;
    get_or_create_album_by_upc_or_title_conn(
        &mut conn,
        title,
        primary_artist_id,
        upc,
        release_date,
        total_tracks,
    )
    .await
}

/// Upserts a Spotify album by `spotify_id` (deduplicating compilations under
/// canonical Various Artists and recording `declared_total_tracks`).
pub async fn upsert_spotify_album(
    db: &SqlitePool,
    album: &SpotifyAlbum,
    primary_artist_id: i64,
) -> Result<i64, String> {
    let is_comp = album.is_compilation();
    let effective_artist_id = if is_comp {
        crate::import_cache::get_or_create_canonical_various_artists(db).await?
    } else {
        primary_artist_id
    };
    let cover_url = album.images.first().map(|i| i.url.as_str());
    let upc = album
        .external_ids
        .as_ref()
        .and_then(|ext| ext.upc.as_deref());

    if is_comp {
        let clean_name = syncify_core_domain::metadata::sanitize_album_title(&album.name);
        let mut conn = db.acquire().await.map_err(|e| format!("DB error: {}", e))?;
        let existing = find_compilation_album(
            &mut conn,
            &clean_name,
            effective_artist_id,
            &album.release_identity(),
        )
        .await
        .map_err(|e| format!("DB error: {}", e))?;
        drop(conn);

        if let Some(existing_id) = existing {
            let _ = crate::db::write_or_log(
                "get_or_create_album",
                sqlx::query(
                    "UPDATE albums SET is_compilation = 1, spotify_id = COALESCE(spotify_id, ?),
                        cover_art_url = COALESCE(cover_art_url, ?), total_tracks = COALESCE(?, total_tracks),
                        declared_total_tracks = CASE WHEN COALESCE(?, 0) > 0 THEN ? ELSE declared_total_tracks END,
                        label = COALESCE(label, ?), upc = COALESCE(upc, ?) WHERE id = ?",
                )
                .bind(&album.id)
                .bind(cover_url)
                .bind(album.total_tracks)
                .bind(album.total_tracks)
                .bind(album.total_tracks)
                .bind(&album.label)
                .bind(upc)
                .bind(existing_id)
                .execute(db),
            )
            .await;

            link_album_primary_artist(db, "get_or_create_album", existing_id, effective_artist_id)
                .await;
            return Ok(existing_id);
        }
    }

    let (album_id,): (i64,) = sqlx::query_as::<sqlx::Sqlite, (i64,)>(
        "INSERT INTO albums (title, release_date, total_tracks, cover_art_url, spotify_id, label, upc, is_compilation)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT(spotify_id) WHERE spotify_id IS NOT NULL DO UPDATE SET
            cover_art_url = COALESCE(albums.cover_art_url, excluded.cover_art_url),
            total_tracks = COALESCE(excluded.total_tracks, albums.total_tracks),
            declared_total_tracks = CASE WHEN COALESCE(excluded.total_tracks, 0) > 0 THEN excluded.total_tracks ELSE albums.declared_total_tracks END,
            label = COALESCE(albums.label, excluded.label),
            upc = COALESCE(albums.upc, excluded.upc),
            is_compilation = CASE WHEN excluded.is_compilation = 1 THEN 1 ELSE albums.is_compilation END
         RETURNING id",
    )
    .bind(&album.name)
    .bind(crate::services::library_values::release_date_opt(album.release_date.as_deref()))
    .bind(album.total_tracks)
    .bind(cover_url)
    .bind(&album.id)
    .bind(&album.label)
    .bind(upc)
    .bind(i64::from(is_comp))
    .fetch_one(db)
    .await
    .map_err(|e| format!("Album get_or_create failed: {}", e))?;

    link_album_primary_artist(db, "get_or_create_album", album_id, effective_artist_id).await;
    Ok(album_id)
}

/// Upserts a Qobuz album by `qobuz_id` and links the primary artist on an open
/// SQLite connection.
pub async fn upsert_qobuz_album_conn(
    conn: &mut sqlx::SqliteConnection,
    album: &QobuzAlbum,
    primary_artist_id: i64,
) -> Result<i64, String> {
    let cover_url = album
        .image
        .as_ref()
        .and_then(|i| i.large.as_deref().or(i.small.as_deref()));
    let release_date = album
        .released_at
        .and_then(crate::services::library_values::date_from_unix);
    let label_name = album.label.as_ref().and_then(|l| l.name.as_deref());

    let (album_id,): (i64,) = sqlx::query_as::<sqlx::Sqlite, (i64,)>(
        "INSERT INTO albums (title, cover_art_url, release_date, qobuz_id, label, upc)
         VALUES (?, ?, ?, ?, ?, ?)
         ON CONFLICT(qobuz_id) WHERE qobuz_id IS NOT NULL DO UPDATE SET
            cover_art_url = COALESCE(albums.cover_art_url, excluded.cover_art_url),
            label = COALESCE(albums.label, excluded.label),
            upc = COALESCE(albums.upc, excluded.upc)
         RETURNING id",
    )
    .bind(album.title.as_deref().unwrap_or_default())
    .bind(cover_url)
    .bind(&release_date)
    .bind(&album.id)
    .bind(label_name)
    .bind(&album.upc)
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| format!("Album upsert failed: {}", e))?;

    link_album_primary_artist_conn(conn, "get_or_create_album", album_id, primary_artist_id).await;
    Ok(album_id)
}

/// Upserts a Qobuz album by `qobuz_id` and links the primary artist.
pub async fn upsert_qobuz_album(
    db: &SqlitePool,
    album: &QobuzAlbum,
    primary_artist_id: i64,
) -> Result<i64, String> {
    let mut conn = db.acquire().await.map_err(|e| format!("DB error: {}", e))?;
    upsert_qobuz_album_conn(&mut conn, album, primary_artist_id).await
}

/// Looks up an existing album by title constrained to the SAME artist (or
/// canonical compilation identity via [`find_compilation_album`]). Never merges
/// homonymous titles from unrelated artists.
pub async fn find_album_by_title_and_artist(
    conn: &mut sqlx::SqliteConnection,
    title: &str,
    artist_id: i64,
    compilation: Option<&ReleaseIdentity<'_>>,
) -> Result<Option<i64>, sqlx::Error> {
    if let Some(release) = compilation {
        return find_compilation_album(conn, title, artist_id, release).await;
    }
    sqlx::query_scalar(
        "SELECT a.id FROM albums a JOIN album_artists aa ON aa.album_id = a.id
         WHERE LOWER(a.title) = LOWER(?) AND aa.artist_id = ?
         GROUP BY a.id
         ORDER BY MAX(aa.is_primary) DESC,
                  (SELECT COUNT(*) FROM tracks WHERE tracks.album_id = a.id) DESC,
                  (SELECT COALESCE(SUM(duration_ms), 0) FROM tracks WHERE tracks.album_id = a.id) DESC, a.id ASC
         LIMIT 1",
    )
    .bind(title)
    .bind(artist_id)
    .fetch_optional(conn)
    .await
}

async fn find_album_candidates(
    db: &SqlitePool,
    title: &str,
    artist_id: i64,
    compilation: Option<&ReleaseIdentity<'_>>,
) -> Result<Vec<(i64,)>, String> {
    if let Some(release) = compilation {
        let mut conn = db.acquire().await.map_err(|e| format!("DB error: {}", e))?;
        return find_compilation_album(&mut conn, title, artist_id, release)
            .await
            .map(|found| found.into_iter().map(|id| (id,)).collect())
            .map_err(|e| format!("DB error: {}", e));
    }
    sqlx::query_as(
        "SELECT a.id FROM albums a JOIN album_artists aa ON aa.album_id = a.id
         WHERE LOWER(a.title) = LOWER(?) AND aa.artist_id = ?
         GROUP BY a.id
         ORDER BY MAX(aa.is_primary) DESC,
                  (SELECT COUNT(*) FROM tracks WHERE tracks.album_id = a.id) DESC,
                  (SELECT COALESCE(SUM(duration_ms), 0) FROM tracks WHERE tracks.album_id = a.id) DESC, a.id ASC",
    )
    .bind(title)
    .bind(artist_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("DB error: {}", e))
}

async fn insert_cache_album(
    db: &SqlitePool,
    clean_name: &str,
    release_date: Option<&str>,
    image_url: Option<&str>,
    is_comp_flag: i32,
) -> Result<i64, sqlx::Error> {
    sqlx::query_scalar(
        "INSERT INTO albums (title, release_date, cover_art_url, is_compilation) VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(clean_name)
    .bind(release_date)
    .bind(image_url)
    .bind(is_comp_flag)
    .fetch_one(db)
    .await
}

/// Anota en la recopilación los identificadores de su edición, para que la
/// siguiente importación la reconozca por ellos y no por el título.
async fn record_release_ids(db: &SqlitePool, album_id: i64, release: &ReleaseIdentity<'_>) {
    if release.spotify_id.is_none() && release.tidal_id.is_none() && release.upc.is_none() {
        return;
    }
    let _ = crate::db::write_or_log(
        "record_release_ids",
        sqlx::query(
            "UPDATE albums SET spotify_id = COALESCE(spotify_id, ?),
                 tidal_id = COALESCE(tidal_id, ?), upc = COALESCE(upc, ?)
             WHERE id = ?",
        )
        .bind(release.spotify_id)
        .bind(release.tidal_id)
        .bind(release.upc)
        .bind(album_id)
        .execute(db),
    )
    .await;
}

/// Stateless SQLite lookup/insert for `ImportCache::get_or_create_album_with_compilation`.
pub async fn get_or_create_album_with_compilation(
    db: &SqlitePool,
    clean_name: &str,
    effective_artist_id: i64,
    release: &ReleaseIdentity<'_>,
    image_url: Option<&str>,
    effective_is_compilation: bool,
) -> Result<i64, String> {
    let release_date = release.release_date;
    let compilation = effective_is_compilation.then_some(release);
    let candidates =
        find_album_candidates(db, clean_name, effective_artist_id, compilation).await?;
    if candidates.len() > 1 {
        tracing::warn!(
            album_title = %clean_name,
            artist_id = effective_artist_id,
            candidates = candidates.len(),
            chosen_album_id = candidates[0].0,
            "Album title collision for the same edition identity: resolved by imported track count and total duration; all candidate rows kept, tie recorded in this log entry"
        );
    }

    if let Some(&(id,)) = candidates.first() {
        if effective_is_compilation {
            let _ = crate::db::write_or_log(
                "cache_get_or_create_album",
                sqlx::query(
                    "UPDATE albums SET is_compilation = 1 WHERE id = ? AND is_compilation != 1",
                )
                .bind(id)
                .execute(db),
            )
            .await;
            record_release_ids(db, id, release).await;
            link_album_primary_artist(db, "cache_get_or_create_album", id, effective_artist_id)
                .await;
        }
        return Ok(id);
    }

    let is_comp_flag = i32::from(effective_is_compilation);
    let mut created =
        insert_cache_album(db, clean_name, release_date, image_url, is_comp_flag).await;
    if created.is_err() {
        created = match find_album_candidates(db, clean_name, effective_artist_id, compilation)
            .await
        {
            Ok(retry) if !retry.is_empty() => Ok(retry[0].0),
            _ => insert_cache_album(db, clean_name, release_date, image_url, is_comp_flag).await,
        };
    }

    let id = created.map_err(|e| format!("Failed to create album '{}': {}", clean_name, e))?;
    if effective_is_compilation {
        record_release_ids(db, id, release).await;
    }
    link_album_primary_artist(db, "cache_get_or_create_album", id, effective_artist_id).await;
    Ok(id)
}

/// Looks up a track ID via `track_sources`.
pub async fn find_track_by_source(
    db: &SqlitePool,
    service_id: i64,
    service_track_id: &str,
) -> Option<i64> {
    sqlx::query_as::<_, (i64,)>(
        "SELECT track_id FROM track_sources WHERE service_id = ? AND service_track_id = ? LIMIT 1",
    )
    .bind(service_id)
    .bind(service_track_id)
    .fetch_optional(db)
    .await
    .ok()
    .flatten()
    .map(|(id,)| id)
}

/// Looks up a track ID by canonical ISRC (and optionally raw ISRC) on an open
/// SQLite connection.
pub async fn find_track_by_isrc_conn(
    conn: &mut sqlx::SqliteConnection,
    isrc: &str,
    raw_isrc: Option<&str>,
) -> Option<i64> {
    let row = if let Some(raw) = raw_isrc {
        sqlx::query_as::<_, (i64,)>("SELECT id FROM tracks WHERE isrc IN (?, ?) LIMIT 1")
            .bind(isrc)
            .bind(raw)
            .fetch_optional(&mut *conn)
            .await
    } else {
        sqlx::query_as::<_, (i64,)>("SELECT id FROM tracks WHERE isrc = ? LIMIT 1")
            .bind(isrc)
            .fetch_optional(&mut *conn)
            .await
    };
    row.ok().flatten().map(|(id,)| id)
}

/// Looks up a track ID by canonical ISRC (and optionally raw ISRC).
pub async fn find_track_by_isrc(
    db: &SqlitePool,
    isrc: &str,
    raw_isrc: Option<&str>,
) -> Option<i64> {
    let mut conn = db.acquire().await.ok()?;
    find_track_by_isrc_conn(&mut conn, isrc, raw_isrc).await
}

/// Backfills `tracks.album_id` when it is currently `NULL` on an open SQLite
/// connection.
pub async fn backfill_track_album_id_conn(
    conn: &mut sqlx::SqliteConnection,
    track_id: i64,
    album_id: Option<i64>,
) {
    if let Some(alb_id) = album_id {
        let _ = crate::db::write_or_log(
            "get_or_create_track",
            sqlx::query("UPDATE tracks SET album_id = ? WHERE id = ? AND album_id IS NULL")
                .bind(alb_id)
                .bind(track_id)
                .execute(&mut *conn),
        )
        .await;
    }
}

/// Backfills `tracks.album_id` when it is currently `NULL`.
pub async fn backfill_track_album_id(db: &SqlitePool, track_id: i64, album_id: Option<i64>) {
    if let Ok(mut conn) = db.acquire().await {
        backfill_track_album_id_conn(&mut conn, track_id, album_id).await;
    }
}

/// Looks up a track by ISRC (backfilling `album_id` if unset) or inserts a
/// basic track row on an open SQLite connection.
pub async fn get_or_create_basic_track_by_isrc_conn(
    conn: &mut sqlx::SqliteConnection,
    title: &str,
    album_id: Option<i64>,
    duration_ms: Option<i64>,
    isrc: Option<&str>,
    raw_isrc: Option<&str>,
) -> Result<i64, String> {
    if let Some(isrc) = isrc {
        if let Some(existing_id) = find_track_by_isrc_conn(conn, isrc, raw_isrc).await {
            backfill_track_album_id_conn(conn, existing_id, album_id).await;
            return Ok(existing_id);
        }
    }

    sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms, isrc) VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(title)
    .bind(album_id)
    .bind(duration_ms)
    .bind(isrc)
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| format!("Insert failed: {}", e))
}

/// Looks up a track by ISRC (backfilling `album_id` if unset) or inserts a basic track row.
pub async fn get_or_create_basic_track_by_isrc(
    db: &SqlitePool,
    title: &str,
    album_id: Option<i64>,
    duration_ms: Option<i64>,
    isrc: Option<&str>,
    raw_isrc: Option<&str>,
) -> Result<i64, String> {
    let mut conn = db.acquire().await.map_err(|e| format!("DB error: {}", e))?;
    get_or_create_basic_track_by_isrc_conn(&mut conn, title, album_id, duration_ms, isrc, raw_isrc)
        .await
}

/// Looks up or inserts a Spotify track via `track_sources`, `spotify_id`, and validated ISRC.
pub async fn get_or_create_spotify_track(
    db: &SqlitePool,
    track: &SpotifyTrack,
    isrc: Option<&str>,
    album_id: Option<i64>,
) -> Result<i64, String> {
    let spotify_service_id = get_service_id(db, "spotify").await.unwrap_or(1);

    if let Some(existing_id) = find_track_by_source(db, spotify_service_id, &track.id).await {
        backfill_track_album_id(db, existing_id, album_id).await;
        return Ok(existing_id);
    }
    if let Ok(Some((existing_id,))) =
        sqlx::query_as::<_, (i64,)>("SELECT id FROM tracks WHERE spotify_id = ? LIMIT 1")
            .bind(&track.id)
            .fetch_optional(db)
            .await
    {
        backfill_track_album_id(db, existing_id, album_id).await;
        return Ok(existing_id);
    }

    let sanitized_isrc = isrc.and_then(|c| {
        let t = c.trim().replace('-', "").to_uppercase();
        syncify_core_domain::metadata::is_valid_isrc(&t).then_some(t)
    });
    if let Some(ref valid_isrc) = sanitized_isrc {
        if let Some(existing_id) = find_track_by_isrc(db, valid_isrc, None).await {
            if let Some(alb_id) = album_id {
                let _ = crate::db::write_or_log(
                    "get_or_create_track",
                    sqlx::query(
                        "UPDATE tracks SET album_id = COALESCE(album_id, ?), spotify_id = COALESCE(spotify_id, ?) WHERE id = ?",
                    )
                    .bind(alb_id)
                    .bind(&track.id)
                    .bind(existing_id)
                    .execute(db),
                )
                .await;
            }
            return Ok(existing_id);
        }
    }

    let clean_track_title = syncify_core_domain::metadata::sanitize_track_title(&track.name);
    let (id,): (i64,) = sqlx::query_as::<sqlx::Sqlite, (i64,)>(
        "INSERT INTO tracks (title, album_id, duration_ms, isrc, explicit, spotify_id, popularity, track_number, disc_number, preview_url)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&clean_track_title)
    .bind(album_id)
    .bind(track.duration_ms)
    .bind(sanitized_isrc.as_deref())
    .bind(track.explicit)
    .bind(&track.id)
    .bind(track.popularity)
    .bind(track.track_number)
    .bind(track.disc_number)
    .bind(&track.preview_url)
    .fetch_one(db)
    .await
    .map_err(|e| format!("Track get_or_create failed: {}", e))?;
    Ok(id)
}

async fn backfill_qobuz_track_metadata_conn(
    conn: &mut sqlx::SqliteConnection,
    track_id: i64,
    qobuz_id: &str,
    track: &QobuzTrack,
    album_id: Option<i64>,
) {
    let _ = crate::db::write_or_log(
        "get_or_create_track",
        sqlx::query(
            "UPDATE tracks SET qobuz_id = COALESCE(qobuz_id, ?), album_id = COALESCE(album_id, ?),
                track_number = COALESCE(track_number, ?), disc_number = COALESCE(disc_number, ?) WHERE id = ?",
        )
        .bind(qobuz_id)
        .bind(album_id)
        .bind(track.track_number)
        .bind(track.media_number)
        .bind(track_id)
        .execute(&mut *conn),
    )
    .await;
}

/// Looks up or inserts a Qobuz track via `qobuz_id` and canonical/raw ISRC on
/// an open SQLite connection.
pub async fn get_or_create_qobuz_track_conn(
    conn: &mut sqlx::SqliteConnection,
    track: &QobuzTrack,
    album_id: Option<i64>,
) -> Result<i64, String> {
    let qobuz_id = track.id.to_string();

    if let Ok((existing_id,)) =
        sqlx::query_as::<_, (i64,)>("SELECT id FROM tracks WHERE qobuz_id = ?")
            .bind(&qobuz_id)
            .fetch_one(&mut *conn)
            .await
    {
        backfill_qobuz_track_metadata_conn(conn, existing_id, &qobuz_id, track, album_id).await;
        return Ok(existing_id);
    }

    let isrc = crate::services::library_values::canonical_isrc(track.isrc.as_deref());
    if let Some(ref canonical) = isrc {
        if let Some(existing_id) =
            find_track_by_isrc_conn(conn, canonical, track.isrc.as_deref()).await
        {
            backfill_qobuz_track_metadata_conn(conn, existing_id, &qobuz_id, track, album_id).await;
            return Ok(existing_id);
        }
    }

    let title = track
        .title
        .as_ref()
        .filter(|t| !t.trim().is_empty())
        .ok_or_else(|| format!("Track {} has no title, skipping", track.id))?;
    let clean_title = syncify_core_domain::metadata::sanitize_track_title(title);

    sqlx::query_scalar(
        "INSERT INTO tracks (title, album_id, duration_ms, isrc, track_number, disc_number, qobuz_id)
         VALUES (?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(&clean_title)
    .bind(album_id)
    .bind(track.duration * 1000)
    .bind(&isrc)
    .bind(track.track_number)
    .bind(track.media_number)
    .bind(&qobuz_id)
    .fetch_one(&mut *conn)
    .await
    .map_err(|e| format!("Track insert failed: {}", e))
}

/// Looks up or inserts a Qobuz track via `qobuz_id` and canonical/raw ISRC.
pub async fn get_or_create_qobuz_track(
    db: &SqlitePool,
    track: &QobuzTrack,
    album_id: Option<i64>,
) -> Result<i64, String> {
    let mut conn = db.acquire().await.map_err(|e| format!("DB error: {}", e))?;
    get_or_create_qobuz_track_conn(&mut conn, track, album_id).await
}
