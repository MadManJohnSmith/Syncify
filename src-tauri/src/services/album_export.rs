//! Exportación de un álbum a otros reproductores (0167): juntas en una carpeta
//! o separadas por edición, siempre con vista previa y deshacer.
//!
//! Aplicar y deshacer mueven en dos pasos (a un nombre temporal y de ahí al
//! destino) porque los números se intercambian dentro de una misma carpeta. La
//! operación se apunta entera antes de tocar el disco y cada fichero lleva su
//! estado, así que un corte a medias también se deshace. Del audio solo cambian
//! ALBUM, ALBUMARTIST, número de pista y de disco; nada se borra.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use id3::TagLike;
use serde::Serialize;
use syncify_core_domain::layout::sanitize_filename;

use crate::commands::full_album::{merge_tracklist, FullAlbumTrack, LocalAlbumTrack};
use crate::db::DbPool;
use crate::download::promotion::{move_verified_blocking, same_content_blocking};
use crate::services::album_editions::{
    load_context, same_song, EditionContext, PoolTrack, SongMatch, LAYOUTS,
};
use crate::services::catalog_search::CatalogAlbumTrack;
use crate::services::enriched_file_tags::{
    mp3_audio_hash, persist_file_fingerprint, refresh_file_fingerprint,
    replace_atomically_checking, FileFingerprint,
};
use crate::services::repair_guardrail::{
    compute_bytes_sha256, extract_audio_content_hash_from_bytes,
};

/// Una operación de disco a la vez.
static EXPORT_LOCK: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(Default::default);

const COVER_NAMES: [&str; 4] = ["cover.jpg", "cover.png", "cover.webp", "folder.jpg"];
/// Margen bajo el límite de 255 bytes por nombre, con sitio para el temporal.
const MAX_STEM_BYTES: usize = 180;

/// Las etiquetas que la exportación toca, con las claves que tenían.
pub type TagSnapshot = Vec<(String, Vec<String>)>;

/// Claves lógicas: ALBUM, ALBUMARTIST, TRACKNUMBER, DISCNUMBER.
const FLAC_KEYS: [&str; 6] = [
    "ALBUM",
    "ALBUMARTIST",
    "ALBUM ARTIST",
    "ALBUMARTISTS",
    "TRACKNUMBER",
    "DISCNUMBER",
];

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TagChange {
    pub tag: String,
    pub from: Option<String>,
    pub to: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExportItem {
    /// `audio`, `lyrics` o `cover` (la portada se copia; las demás se mueven).
    pub kind: String,
    pub download_id: Option<i64>,
    pub title: String,
    pub edition_title: String,
    pub old_path: String,
    pub new_path: String,
    pub disc_number: Option<i64>,
    pub track_number: Option<i64>,
    pub tag_changes: Vec<TagChange>,
    #[serde(skip)]
    pub old_tags: Option<TagSnapshot>,
    #[serde(skip)]
    pub new_tags: Option<TagSnapshot>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExportPlan {
    pub album_id: i64,
    pub layout: String,
    pub library_root: String,
    pub folders: Vec<String>,
    pub items: Vec<ExportItem>,
    /// Ficheros que ya están donde y como deben.
    pub unchanged: usize,
    pub warnings: Vec<String>,
    /// Aplicar exige el mismo plan que se enseñó.
    pub token: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ExportResult {
    pub operation_id: i64,
    pub files: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, sqlx::FromRow)]
#[serde(rename_all = "camelCase")]
pub struct ExportOperation {
    pub id: i64,
    pub layout: String,
    /// `applied`, o `applying` si se cortó a medias.
    pub status: String,
    pub created_at: String,
    pub files: i64,
}

fn db_error(e: sqlx::Error) -> String {
    format!("Database error during the album export: {e}")
}

async fn spawn_blocking_result<T, F>(label: &'static str, work: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| format!("{label}: {e}"))?
}

#[cfg(test)]
static REFRESH_FINGERPRINT_FALLBACK_CALLS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

async fn update_moved_fingerprints(
    db: &DbPool,
    moved: &[(i64, String)],
    fingerprints: &HashMap<i64, FileFingerprint>,
) {
    for (download_id, path) in moved {
        if let Some(fingerprint) = fingerprints.get(download_id) {
            persist_file_fingerprint(db, *download_id, fingerprint).await;
        } else {
            #[cfg(test)]
            REFRESH_FINGERPRINT_FALLBACK_CALLS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            refresh_file_fingerprint(db, *download_id, Path::new(path)).await;
        }
    }
}

/// La última exportación del álbum que se puede deshacer.
pub async fn last_operation(db: &DbPool, album_id: i64) -> Result<Option<ExportOperation>, String> {
    let group = load_context(db, album_id).await?.group_key;
    sqlx::query_as(
        "SELECT o.id, o.layout, o.status, o.created_at, \
                (SELECT COUNT(*) FROM album_export_items i WHERE i.operation_id = o.id) AS files \
         FROM album_export_operations o \
         WHERE o.group_key = ? AND o.status <> 'undone' ORDER BY o.id DESC LIMIT 1",
    )
    .bind(group)
    .fetch_optional(db)
    .await
    .map_err(db_error)
}

// ---------------------------------------------------------------- etiquetas

#[derive(Clone, Copy, PartialEq)]
enum Container {
    Flac,
    Mp4,
    Mp3,
}

fn container_of(path: &Path) -> Option<Container> {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("flac") => Some(Container::Flac),
        Some("m4a" | "mp4") => Some(Container::Mp4),
        Some("mp3") => Some(Container::Mp3),
        _ => None,
    }
}

fn entry(key: &str, value: Option<String>) -> (String, Vec<String>) {
    (key.to_string(), value.into_iter().collect())
}

/// Lee las etiquetas de `path` según el formato de `container`.
fn read_tags(path: &Path, container: Container) -> Result<TagSnapshot, String> {
    let fail = |e: String| format!("Could not read the tags of {}: {e}", path.display());
    match container {
        Container::Flac => {
            let tag = metaflac::Tag::read_from_path(path).map_err(|e| fail(e.to_string()))?;
            let mut snapshot: TagSnapshot = tag
                .vorbis_comments()
                .map(|comments| {
                    comments
                        .comments
                        .iter()
                        .filter(|(key, _)| FLAC_KEYS.iter().any(|k| key.eq_ignore_ascii_case(k)))
                        .map(|(key, values)| (key.clone(), values.clone()))
                        .collect()
                })
                .unwrap_or_default();
            snapshot.sort();
            Ok(snapshot)
        }
        Container::Mp4 => {
            let tag = mp4ameta::Tag::read_from_path(path).map_err(|e| fail(e.to_string()))?;
            Ok(vec![
                entry("ALBUM", tag.album().map(str::to_string)),
                (
                    "ALBUMARTIST".to_string(),
                    tag.album_artists().map(str::to_string).collect(),
                ),
                entry("TRACKNUMBER", tag.track_number().map(|n| n.to_string())),
                entry("DISCNUMBER", tag.disc_number().map(|n| n.to_string())),
            ])
        }
        Container::Mp3 => {
            let tag = match id3::Tag::read_from_path(path) {
                Ok(tag) => tag,
                Err(e) if matches!(e.kind, id3::ErrorKind::NoTag) => id3::Tag::new(),
                Err(e) => return Err(fail(e.to_string())),
            };
            let text = |id: &str| {
                tag.get(id)
                    .and_then(|f| f.content().text())
                    .map(str::to_string)
            };
            Ok(vec![
                entry("ALBUM", text("TALB")),
                entry("ALBUMARTIST", text("TPE2")),
                entry("TRACKNUMBER", text("TRCK")),
                entry("DISCNUMBER", text("TPOS")),
            ])
        }
    }
}

/// Deja exactamente `snapshot` en las claves que la exportación toca. El audio
/// se comprueba idéntico antes de sustituir el fichero.
fn write_tags(
    path: &Path,
    container: Container,
    snapshot: &TagSnapshot,
) -> Result<Option<FileFingerprint>, String> {
    let all = |key: &str| {
        snapshot
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, values)| values.as_slice())
            .unwrap_or_default()
    };
    let value = |key: &str| all(key).first();
    let apply = |tmp: &Path| -> Result<(), String> {
        match container {
            Container::Flac => {
                let mut tag = metaflac::Tag::read_from_path(tmp).map_err(|e| e.to_string())?;
                let comments = tag.vorbis_comments_mut();
                comments
                    .comments
                    .retain(|key, _| !FLAC_KEYS.iter().any(|k| key.eq_ignore_ascii_case(k)));
                for (key, values) in snapshot {
                    if !values.is_empty() {
                        comments.comments.insert(key.clone(), values.clone());
                    }
                }
                tag.save().map_err(|e| e.to_string())
            }
            Container::Mp4 => {
                let mut tag = mp4ameta::Tag::read_from_path(tmp).map_err(|e| e.to_string())?;
                match value("ALBUM") {
                    Some(v) => tag.set_album(v.as_str()),
                    None => tag.remove_album(),
                }
                match all("ALBUMARTIST") {
                    [] => tag.remove_album_artists(),
                    values => tag.set_album_artists(values.iter().cloned()),
                }
                match value("TRACKNUMBER").and_then(|v| v.parse().ok()) {
                    Some(v) => tag.set_track_number(v),
                    None => tag.remove_track_number(),
                }
                match value("DISCNUMBER").and_then(|v| v.parse().ok()) {
                    Some(v) => tag.set_disc_number(v),
                    None => tag.remove_disc_number(),
                }
                tag.write_to_path(tmp).map_err(|e| e.to_string())
            }
            Container::Mp3 => {
                let mut tag = match id3::Tag::read_from_path(tmp) {
                    Ok(tag) => tag,
                    Err(e) if matches!(e.kind, id3::ErrorKind::NoTag) => id3::Tag::new(),
                    Err(e) => return Err(e.to_string()),
                };
                for (key, frame) in [
                    ("ALBUM", "TALB"),
                    ("ALBUMARTIST", "TPE2"),
                    ("TRACKNUMBER", "TRCK"),
                    ("DISCNUMBER", "TPOS"),
                ] {
                    let wanted = value(key).map(String::as_str);
                    if tag.get(frame).and_then(|f| f.content().text()) == wanted {
                        continue;
                    }
                    tag.remove(frame);
                    if let Some(v) = wanted {
                        tag.set_text(frame, v);
                    }
                }
                // La versión de ID3 del fichero se respeta; la 2.2 no se escribe.
                let version = match tag.version() {
                    id3::Version::Id3v22 => id3::Version::Id3v23,
                    version => version,
                };
                tag.write_to_path(tmp, version).map_err(|e| e.to_string())
            }
        }
    };
    match container {
        Container::Mp3 => replace_atomically_checking(path, mp3_audio_hash, apply).map(Some),
        _ => replace_atomically_checking(path, extract_audio_content_hash_from_bytes, apply)
            .map(Some),
    }
}

/// Valor visible de una clave lógica, con las variantes de ALBUMARTIST.
fn shown_value(snapshot: &TagSnapshot, key: &str) -> Option<String> {
    let find = |name: &str| {
        snapshot
            .iter()
            .find(|(k, values)| k.eq_ignore_ascii_case(name) && !values.is_empty())
            .map(|(_, values)| values.join("; "))
    };
    find(key).or_else(|| {
        (key == "ALBUMARTIST")
            .then(|| find("ALBUM ARTIST").or_else(|| find("ALBUMARTISTS")))
            .flatten()
    })
}

fn tag_changes(
    old: &TagSnapshot,
    album: &str,
    artist: &str,
    track: i64,
    disc: i64,
) -> Vec<TagChange> {
    [
        ("ALBUM", album.to_string()),
        ("ALBUMARTIST", artist.to_string()),
        ("TRACKNUMBER", track.to_string()),
        ("DISCNUMBER", disc.to_string()),
    ]
    .into_iter()
    .filter_map(|(key, to)| {
        let from = shown_value(old, key);
        // «3/12» ya es la pista 3.
        let same = from.as_deref().is_some_and(|v| {
            v == to || (key.ends_with("NUMBER") && v.split('/').next() == Some(to.as_str()))
        });
        (!same).then(|| TagChange {
            tag: key.to_string(),
            from,
            to,
        })
    })
    .collect()
}

/// Las etiquetas de `current` con los cambios aplicados. Lo que no cambia se
/// queda tal cual («4/12», varios artistas de álbum).
fn retagged(current: &TagSnapshot, changes: &[TagChange]) -> TagSnapshot {
    let logical = |key: &str| match key.to_ascii_uppercase().as_str() {
        "ALBUM ARTIST" | "ALBUMARTISTS" => "ALBUMARTIST".to_string(),
        other => other.to_string(),
    };
    let mut tags = current.clone();
    for change in changes {
        tags.retain(|(key, _)| logical(key) != change.tag);
        tags.push(entry(&change.tag, Some(change.to.clone())));
    }
    tags
}

// -------------------------------------------------------------------- rutas

/// Dónde está de verdad `path`, exista ya o no. `None` si pasa por un enlace
/// que no se puede resolver. Solo sirve para comparar y para comprobar que algo
/// no se sale de la biblioteca: las rutas que se guardan conservan su forma.
fn real_location(path: &Path) -> Option<PathBuf> {
    if let Ok(real) = std::fs::canonicalize(path) {
        return Some(real);
    }
    if path.symlink_metadata().is_ok() {
        return None;
    }
    Some(real_location(path.parent()?)?.join(path.file_name()?))
}

/// La identidad de un fichero, se escriba su ruta como se escriba.
fn location(path: &Path) -> PathBuf {
    let is_link = path
        .symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink());
    if !is_link {
        if let Some(real) = real_location(path) {
            return real;
        }
    }
    match (path.parent().and_then(real_location), path.file_name()) {
        (Some(parent), Some(name)) => parent.join(name),
        _ => path.to_path_buf(),
    }
}

// --------------------------------------------------------------------- plan

struct Placement<'a> {
    track: &'a PoolTrack,
    folder: PathBuf,
    album_tag: String,
    disc: i64,
    number: i64,
    multi_disc: bool,
}

async fn album_artist(db: &DbPool, album_id: i64) -> Result<String, String> {
    let name: Option<String> = sqlx::query_scalar(
        "SELECT ar.name FROM artists ar JOIN album_artists aa ON aa.artist_id = ar.id \
         WHERE aa.album_id = ? ORDER BY aa.is_primary DESC, ar.id LIMIT 1",
    )
    .bind(album_id)
    .fetch_optional(db)
    .await
    .map_err(db_error)?;
    Ok(name.unwrap_or_else(|| "Unknown Artist".to_string()))
}

async fn replacement_for_spaces(db: &DbPool) -> Result<Option<String>, String> {
    let value: Option<Option<String>> =
        sqlx::query_scalar("SELECT replace_spaces_with FROM folder_settings WHERE id = 1")
            .fetch_optional(db)
            .await
            .map_err(db_error)?;
    Ok(value.flatten().filter(|v| !v.is_empty()))
}

fn component(name: &str, spaces: Option<&str>) -> String {
    let mut name = sanitize_filename(name);
    if let Some(with) = spaces {
        name = sanitize_filename(&name.replace(' ', with));
    }
    while name.len() > MAX_STEM_BYTES {
        name.pop();
    }
    name.trim_end_matches([' ', '.']).to_string()
}

/// Posiciones libres a partir de la pedida.
fn claim(used: &mut HashSet<(i64, i64)>, disc: i64, mut number: i64) -> i64 {
    while !used.insert((disc, number)) {
        number += 1;
    }
    number
}

fn local_clone(p: &PoolTrack) -> LocalAlbumTrack {
    LocalAlbumTrack {
        album_id: p.album_id,
        album_title: p.album_title.clone(),
        ..p.track.clone()
    }
}

/// La lista que da la numeración: la del servicio si llegó (la de la edición
/// base si se eligió una) o, sin ella, la edición propia de referencia.
fn reference_rows(
    context: &EditionContext,
    remote: Option<&[CatalogAlbumTrack]>,
) -> (i64, Vec<FullAlbumTrack>) {
    let chosen = context.base_album_id();
    let reference = chosen.unwrap_or_else(|| context.most_complete_edition());
    let local: Vec<LocalAlbumTrack> = context.pool.iter().map(local_clone).collect();
    let own_list: Vec<CatalogAlbumTrack>;
    let list = match remote.filter(|list| !list.is_empty()) {
        Some(list) => list,
        None => {
            let mut own: Vec<&LocalAlbumTrack> =
                local.iter().filter(|t| t.album_id == reference).collect();
            own.sort_by_key(|t| {
                (
                    t.disc_number.unwrap_or(1),
                    t.track_number.unwrap_or(i64::MAX),
                    t.id,
                )
            });
            own_list = own
                .into_iter()
                .map(|t| CatalogAlbumTrack {
                    id: t.id.to_string(),
                    title: t.title.clone(),
                    artist: t.artist.clone().unwrap_or_default(),
                    isrc: t.isrc.clone(),
                    duration_ms: t.duration_ms.unwrap_or(0),
                    track_number: t.track_number.and_then(|n| i32::try_from(n).ok()),
                    disc_number: t.disc_number.and_then(|n| i32::try_from(n).ok()),
                    explicit: Some(t.explicit),
                })
                .collect();
            &own_list
        }
    };
    let rows = merge_tracklist(reference, &local, list, Some(("reference", 0)));
    (reference, context.apply(rows))
}

async fn unified_placements<'a>(
    db: &DbPool,
    context: &'a EditionContext,
    movable: &HashSet<i64>,
    remote: Option<&[CatalogAlbumTrack]>,
    root: &Path,
    spaces: Option<&str>,
) -> Result<(i64, String, Vec<Placement<'a>>), String> {
    let (reference, rows) = reference_rows(context, remote);
    let edition = context
        .editions
        .iter()
        .find(|e| e.album_id == reference)
        .ok_or_else(|| "The base edition is no longer in the library".to_string())?;
    let artist = album_artist(db, reference).await?;
    let folder = root
        .join(component(&artist, spaces))
        .join(component(&edition.title, spaces));
    let by_id: HashMap<i64, &PoolTrack> = context.pool.iter().map(|p| (p.track.id, p)).collect();

    let slots: Vec<&FullAlbumTrack> = rows
        .iter()
        .filter(|r| r.service_track_id.is_some())
        .collect();
    let disc_of = |row: &FullAlbumTrack| row.disc_number.filter(|d| *d > 0).unwrap_or(1);
    let last_disc = slots.iter().map(|r| disc_of(r)).max().unwrap_or(1);
    let mut used = HashSet::new();
    let mut taken = HashSet::new();
    let mut chosen: Vec<(&PoolTrack, i64, i64)> = Vec::new();
    let mut position_on_disc: HashMap<i64, i64> = HashMap::new();
    let mut last_number = 0;
    for row in &slots {
        let disc = disc_of(row);
        let position = position_on_disc.entry(disc).or_insert(0);
        *position += 1;
        let number = row.track_number.filter(|n| *n > 0).unwrap_or(*position);
        // Un hueco de la lista conserva su número aunque no haya fichero.
        let number = claim(&mut used, disc, number);
        if disc == last_disc {
            last_number = last_number.max(number);
        }
        let Some(anchor) = row.library_track_id.and_then(|id| by_id.get(&id).copied()) else {
            continue;
        };
        // La copia del hueco o, sin fichero, otra confirmada como la misma.
        let file = std::iter::once(anchor)
            .chain(
                context
                    .pool
                    .iter()
                    .filter(|p| same_song(anchor, p) == SongMatch::Same),
            )
            .find(|p| movable.contains(&p.track.id) && !taken.contains(&p.track.id));
        if let Some(track) = file {
            taken.insert(track.track.id);
            chosen.push((track, disc, number));
        }
    }
    // Lo que no está en la base va al final.
    let declared = if last_disc == 1 {
        edition.declared_tracks
    } else {
        0
    };
    let mut next = last_number.max(declared) + 1;
    let mut extras: Vec<&PoolTrack> = context
        .pool
        .iter()
        .filter(|p| movable.contains(&p.track.id) && !taken.contains(&p.track.id))
        .collect();
    extras.sort_by_key(|p| {
        (
            p.album_id,
            p.track.disc_number.unwrap_or(1),
            p.track.track_number.unwrap_or(i64::MAX),
            p.track.id,
        )
    });
    for track in extras {
        let number = claim(&mut used, last_disc, next);
        next = number + 1;
        chosen.push((track, last_disc, number));
    }
    let multi_disc = last_disc > 1;
    let placements = chosen
        .into_iter()
        .map(|(track, disc, number)| Placement {
            track,
            folder: folder.clone(),
            album_tag: edition.title.clone(),
            disc,
            number,
            multi_disc,
        })
        .collect();
    Ok((reference, artist, placements))
}

async fn edition_placements<'a>(
    db: &DbPool,
    context: &'a EditionContext,
    movable: &HashSet<i64>,
    root: &Path,
    spaces: Option<&str>,
) -> Result<(String, Vec<Placement<'a>>), String> {
    let artist = album_artist(db, context.album_id).await?;
    let artist_folder = root.join(component(&artist, spaces));
    let mut folders = HashSet::new();
    let mut placements = Vec::new();
    let editions: BTreeSet<i64> = context.pool.iter().map(|p| p.album_id).collect();
    for album_id in editions {
        let mut tracks: Vec<&PoolTrack> = context
            .pool
            .iter()
            .filter(|p| p.album_id == album_id && movable.contains(&p.track.id))
            .collect();
        let Some(first) = tracks.first() else {
            continue;
        };
        let title = first.album_title.clone();
        let explicit = tracks.iter().any(|p| p.track.explicit);
        let mut name = component(&title, spaces);
        // Dos ediciones con el mismo título no comparten carpeta.
        if !folders.insert(name.to_lowercase()) {
            let mark = if explicit { "Explicit" } else { "Clean" };
            name = component(&format!("{title} [{mark}]"), spaces);
            if !folders.insert(name.to_lowercase()) {
                name = component(&format!("{title} [{album_id}]"), spaces);
                folders.insert(name.to_lowercase());
            }
        }
        tracks.sort_by_key(|p| {
            (
                p.track.disc_number.unwrap_or(1),
                p.track.track_number.unwrap_or(i64::MAX),
                p.track.id,
            )
        });
        let multi_disc = tracks.iter().any(|p| p.track.disc_number.unwrap_or(1) > 1);
        let mut used = HashSet::new();
        for track in tracks {
            let disc = track.track.disc_number.filter(|d| *d > 0).unwrap_or(1);
            let number = claim(
                &mut used,
                disc,
                track.track.track_number.filter(|n| *n > 0).unwrap_or(1),
            );
            placements.push(Placement {
                track,
                folder: artist_folder.join(&name),
                album_tag: title.clone(),
                disc,
                number,
                multi_disc,
            });
        }
    }
    Ok((artist, placements))
}

/// Ficheros del grupo que se pueden mover: dentro de la biblioteca, presentes y
/// sin una descarga en curso.
async fn movable_files(
    db: &DbPool,
    context: &EditionContext,
    real_root: &Path,
    warnings: &mut Vec<String>,
) -> Result<HashMap<i64, (i64, PathBuf)>, String> {
    let mut files = HashMap::new();
    for track in &context.pool {
        let Some(path) = track.file_path.as_deref() else {
            continue;
        };
        let name = &track.track.title;
        let row: Option<(i64, bool)> = sqlx::query_as(
            "SELECT d.id, EXISTS (SELECT 1 FROM download_queue q \
                 WHERE q.track_id = d.track_id AND q.status IN ('queued', 'downloading')) \
             FROM downloads d WHERE d.track_id = ?",
        )
        .bind(track.track.id)
        .fetch_optional(db)
        .await
        .map_err(db_error)?;
        let Some((download_id, busy)) = row else {
            continue;
        };
        if busy {
            warnings.push(format!("{name}: a download is in progress, left in place"));
            continue;
        }
        let Ok(real) = tokio::fs::canonicalize(path).await else {
            warnings.push(format!("{name}: the file is missing on disk"));
            continue;
        };
        if !real.starts_with(real_root) {
            warnings.push(format!(
                "{name}: the file is outside your library folder, left in place"
            ));
            continue;
        }
        files.insert(track.track.id, (download_id, PathBuf::from(path)));
    }
    Ok(files)
}

/// `stem.ext` libre: ni repetido en el plan ni ocupado por un fichero ajeno.
fn free_target(
    folder: &Path,
    stem: &str,
    extension: &str,
    reserved: &mut HashSet<String>,
    moving: &HashSet<PathBuf>,
) -> PathBuf {
    let mut attempt = 1;
    loop {
        let name = match attempt {
            1 => format!("{stem}{extension}"),
            n => format!("{stem} ({n}){extension}"),
        };
        let path = folder.join(name);
        let taken = path.symlink_metadata().is_ok() && !moving.contains(&location(&path));
        if !taken && reserved.insert(path.to_string_lossy().to_lowercase()) {
            return path;
        }
        attempt += 1;
    }
}

/// Lo que haría la exportación. No escribe nada.
pub async fn plan_export(
    db: &DbPool,
    album_id: i64,
    layout: &str,
    library_root: &Path,
    remote: Option<&[CatalogAlbumTrack]>,
) -> Result<ExportPlan, String> {
    if !LAYOUTS.contains(&layout) {
        return Err(format!("Unknown export layout: {layout}"));
    }
    let root_to_canonicalize = library_root.to_path_buf();
    let real_root = spawn_blocking_result("Failed to resolve library folder", move || {
        std::fs::canonicalize(&root_to_canonicalize)
            .map_err(|e| format!("The library folder is not available: {e}"))
    })
    .await?;
    let context = load_context(db, album_id).await?;
    let spaces = replacement_for_spaces(db).await?;
    let spaces = spaces.as_deref();
    let mut warnings = Vec::new();
    // Los destinos se construyen desde la raíz tal como está configurada.
    let root = library_root.to_path_buf();
    let files = movable_files(db, &context, &real_root, &mut warnings).await?;
    let movable: HashSet<i64> = files.keys().copied().collect();

    let unnumbered = remote.is_none_or(<[_]>::is_empty);
    if layout == "unified" && context.base_album_id().is_some() && unnumbered {
        warnings.push(
            "The base edition's tracklist could not be loaded: tracks you do not own there \
             are numbered at the end"
                .to_string(),
        );
    }
    let (cover_album, artist, mut placements) = if layout == "unified" {
        let (reference, artist, placements) =
            unified_placements(db, &context, &movable, remote, &root, spaces).await?;
        (Some(reference), artist, placements)
    } else {
        let (artist, placements) =
            edition_placements(db, &context, &movable, &root, spaces).await?;
        (None, artist, placements)
    };

    // Una carpeta enlazada fuera de la biblioteca no recibe ficheros.
    placements.retain(|placement| {
        let inside =
            real_location(&placement.folder).is_some_and(|folder| folder.starts_with(&real_root));
        if !inside && files.contains_key(&placement.track.track.id) {
            warnings.push(format!(
                "{}: the destination folder points outside your library folder, left in place",
                placement.track.track.title
            ));
        }
        inside
    });

    let moving: HashSet<PathBuf> = placements
        .iter()
        .filter_map(|p| files.get(&p.track.track.id))
        .flat_map(|(_, path)| [location(path), location(&path.with_extension("lrc"))])
        .collect();
    let mut reserved = HashSet::new();
    let mut items = Vec::new();
    let mut unchanged = 0;
    // Dos formatos con el mismo nombre comparten letra.
    let mut moved_lyrics = HashSet::new();
    let mut folders = BTreeSet::new();
    for placement in &placements {
        let Some((download_id, old)) = files.get(&placement.track.track.id) else {
            continue;
        };
        let number = if placement.multi_disc {
            format!("{}-{:02}", placement.disc, placement.number)
        } else {
            format!("{:02}", placement.number)
        };
        let title = &placement.track.track.title;
        let stem = component(&format!("{number} - {title}"), spaces);
        let extension = old
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let new = free_target(&placement.folder, &stem, &extension, &mut reserved, &moving);
        // Ya está en su sitio: su ruta no se reescribe.
        let new = if location(&new) == location(old) {
            old.clone()
        } else {
            new
        };
        folders.insert(placement.folder.to_string_lossy().into_owned());

        let (old_tags, new_tags, changes) = match container_of(old) {
            Some(container) => {
                let old_path = old.clone();
                match spawn_blocking_result(
                    "Failed to read audio tags during export plan",
                    move || read_tags(&old_path, container),
                )
                .await
                {
                    Ok(current) => {
                        let changes = tag_changes(
                            &current,
                            &placement.album_tag,
                            &artist,
                            placement.number,
                            placement.disc,
                        );
                        let new_tags = (!changes.is_empty()).then(|| retagged(&current, &changes));
                        (new_tags.is_some().then_some(current), new_tags, changes)
                    }
                    Err(error) => {
                        warnings.push(error);
                        (None, None, Vec::new())
                    }
                }
            }
            None => {
                warnings.push(format!("{title}: this format is moved without retagging"));
                (None, None, Vec::new())
            }
        };

        let lyrics = old.with_extension("lrc");
        let lyrics_target = new.with_extension("lrc");
        if lyrics.is_file()
            && location(&lyrics) != location(&lyrics_target)
            && moved_lyrics.insert(location(&lyrics))
        {
            if lyrics_target.exists() && !moving.contains(&location(&lyrics_target)) {
                warnings.push(format!(
                    "{title}: another lyrics file is in the way, lyrics left in place"
                ));
            } else {
                items.push(ExportItem {
                    kind: "lyrics".into(),
                    download_id: None,
                    title: title.clone(),
                    edition_title: placement.track.album_title.clone(),
                    old_path: lyrics.to_string_lossy().into_owned(),
                    new_path: lyrics_target.to_string_lossy().into_owned(),
                    disc_number: None,
                    track_number: None,
                    tag_changes: Vec::new(),
                    old_tags: None,
                    new_tags: None,
                });
            }
        }
        if *old == new && new_tags.is_none() {
            unchanged += 1;
            continue;
        }
        items.push(ExportItem {
            kind: "audio".into(),
            download_id: Some(*download_id),
            title: title.clone(),
            edition_title: placement.track.album_title.clone(),
            old_path: old.to_string_lossy().into_owned(),
            new_path: new.to_string_lossy().into_owned(),
            disc_number: Some(placement.disc),
            track_number: Some(placement.number),
            tag_changes: changes,
            old_tags,
            new_tags,
        });
    }

    // Una sola portada: la de la edición base (o la de cada edición).
    let mut covers: Vec<(PathBuf, PathBuf, String)> = Vec::new();
    let mut done = HashSet::new();
    for placement in &placements {
        if !done.insert(placement.folder.clone()) {
            continue;
        }
        let source_album = cover_album.unwrap_or(placement.track.album_id);
        let source = context
            .pool
            .iter()
            .filter(|p| p.album_id == source_album)
            .filter_map(|p| files.get(&p.track.id))
            .filter_map(|(_, path)| path.parent())
            .find_map(|dir| {
                COVER_NAMES
                    .iter()
                    .map(|name| dir.join(name))
                    .find(|path| path.is_file())
            });
        let Some(source) = source else { continue };
        let Some(name) = source.file_name() else {
            continue;
        };
        let target = placement.folder.join(name);
        if location(&source) == location(&target) {
            continue;
        }
        if target.exists() {
            let source_cmp = source.clone();
            let target_cmp = target.clone();
            let same = tokio::task::spawn_blocking(move || {
                same_content_blocking(&source_cmp, &target_cmp)
            })
            .await
            .map_err(|e| format!("Failed to compare cover files: {e}"))?;
            if !same {
                warnings.push(format!(
                    "{} already has another cover, kept",
                    target.display()
                ));
            }
            continue;
        }
        covers.push((source, target, placement.album_tag.clone()));
    }
    for (source, target, album) in covers {
        items.push(ExportItem {
            kind: "cover".into(),
            download_id: None,
            title: "Cover".into(),
            edition_title: album,
            old_path: source.to_string_lossy().into_owned(),
            new_path: target.to_string_lossy().into_owned(),
            disc_number: None,
            track_number: None,
            tag_changes: Vec::new(),
            old_tags: None,
            new_tags: None,
        });
    }

    let fingerprint = serde_json::to_vec(&(&items, layout)).map_err(|e| e.to_string())?;
    Ok(ExportPlan {
        album_id,
        layout: layout.to_string(),
        library_root: root.to_string_lossy().into_owned(),
        folders: folders.into_iter().collect(),
        items,
        unchanged,
        warnings,
        token: compute_bytes_sha256(&fingerprint),
    })
}

// -------------------------------------------------------- aplicar y deshacer

#[derive(Debug, Clone, sqlx::FromRow)]
struct JournalItem {
    id: i64,
    kind: String,
    download_id: Option<i64>,
    old_path: String,
    new_path: String,
    state: String,
    old_tags: Option<String>,
}

fn temp_path(path: &str, item_id: i64) -> PathBuf {
    let path = Path::new(path);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!(".syncify-export-{item_id}-{}", truncated(&name)))
}

fn truncated(name: &str) -> &str {
    let mut end = name.len().min(MAX_STEM_BYTES);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    &name[..end]
}

/// Mueve sin pisar nunca un fichero.
fn move_file(from: &Path, to: &Path) -> Result<(), String> {
    if to.exists() {
        return Err(format!("{} already exists", to.display()));
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create {}: {e}", parent.display()))?;
    }
    move_verified_blocking(from, to)
        .map_err(|e| format!("Could not move {} to {}: {e}", from.display(), to.display()))
}

/// Quita las carpetas que quedaron vacías, sin salir de la biblioteca.
fn prune_empty(paths: impl Iterator<Item = String>, root: &Path) {
    let Some(root) = real_location(root) else {
        return;
    };
    for path in paths {
        let mut dir = Path::new(&path).parent();
        while let Some(current) = dir {
            // `remove_dir` solo borra carpetas vacías.
            let inside =
                real_location(current).is_some_and(|real| real != root && real.starts_with(&root));
            if !inside || std::fs::remove_dir(current).is_err() {
                break;
            }
            dir = current.parent();
        }
    }
}

async fn set_state(db: &DbPool, item: &mut JournalItem, state: &str) -> Result<(), String> {
    sqlx::query("UPDATE album_export_items SET state = ? WHERE id = ?")
        .bind(state)
        .bind(item.id)
        .execute(db)
        .await
        .map_err(db_error)?;
    item.state = state.to_string();
    Ok(())
}

/// Apunta en `downloads` las rutas pedidas. En dos pasos: las rutas se cruzan y
/// `file_path` es único.
async fn repoint_downloads(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    paths: &[(i64, String)],
) -> Result<(), String> {
    for (download_id, _) in paths {
        sqlx::query("UPDATE downloads SET file_path = 'syncify-export:' || id WHERE id = ?")
            .bind(download_id)
            .execute(&mut **tx)
            .await
            .map_err(db_error)?;
    }
    for (download_id, path) in paths {
        sqlx::query(
            "UPDATE downloads SET file_path = ?, updated_at = CURRENT_TIMESTAMP WHERE id = ?",
        )
        .bind(path)
        .bind(download_id)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    }
    Ok(())
}

/// Las playlists con `.m3u8` en la biblioteca que citan alguna de estas
/// descargas. Se mira antes de mover: el reconocimiento usa las rutas de ahora.
async fn affected_playlists(
    db: &DbPool,
    download_ids: &[i64],
    root: &Path,
    warnings: &mut Vec<String>,
) -> Result<Vec<i64>, String> {
    let mut playlists = BTreeSet::new();
    for download_id in download_ids {
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT DISTINCT pt.playlist_id FROM playlist_tracks pt \
             JOIN downloads d ON d.track_id = pt.track_id WHERE d.id = ?",
        )
        .bind(download_id)
        .fetch_all(db)
        .await
        .map_err(db_error)?;
        playlists.extend(ids);
    }
    let mut with_file = Vec::new();
    for playlist_id in playlists {
        match crate::commands::playlists::current_playlist_m3u8(db, playlist_id, root).await {
            Ok(Some(_)) => with_file.push(playlist_id),
            Ok(None) => {}
            Err(error) => warnings.push(format!("Could not check a playlist file: {error}")),
        }
    }
    Ok(with_file)
}

async fn rewrite_playlists(
    db: &DbPool,
    playlists: &[i64],
    root: &Path,
    warnings: &mut Vec<String>,
) {
    for playlist_id in playlists {
        if let Err(error) =
            crate::commands::playlists::write_playlist_m3u8_to_library(db, *playlist_id, root).await
        {
            warnings.push(format!("Could not update a playlist file: {error}"));
        }
    }
}

async fn journal_items(db: &DbPool, operation_id: i64) -> Result<Vec<JournalItem>, String> {
    sqlx::query_as(
        "SELECT id, kind, download_id, old_path, new_path, state, old_tags \
         FROM album_export_items WHERE operation_id = ? ORDER BY id",
    )
    .bind(operation_id)
    .fetch_all(db)
    .await
    .map_err(db_error)
}

/// Aplica el plan que se enseñó; si cambió, no toca nada. Un fallo a medias
/// devuelve todo a como estaba.
pub async fn apply_export(
    db: &DbPool,
    album_id: i64,
    layout: &str,
    library_root: &Path,
    remote: Option<&[CatalogAlbumTrack]>,
    token: &str,
) -> Result<ExportResult, String> {
    let _guard = EXPORT_LOCK.lock().await;
    let plan = plan_export(db, album_id, layout, library_root, remote).await?;
    if plan.token != token {
        return Err("The library changed since the preview. Preview again.".to_string());
    }
    if plan.items.is_empty() {
        return Err("There is nothing to move or retag".to_string());
    }
    let group = load_context(db, album_id).await?.group_key;
    let root = PathBuf::from(&plan.library_root);
    let mut warnings = plan.warnings.clone();
    let download_ids: Vec<i64> = plan.items.iter().filter_map(|i| i.download_id).collect();
    let playlists = affected_playlists(db, &download_ids, &root, &mut warnings).await?;

    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(db_error)?;
    let operation_id: i64 = sqlx::query_scalar(
        "INSERT INTO album_export_operations (group_key, album_id, layout, library_root) \
         VALUES (?, ?, ?, ?) RETURNING id",
    )
    .bind(&group)
    .bind(album_id)
    .bind(layout)
    .bind(&plan.library_root)
    .fetch_one(&mut *tx)
    .await
    .map_err(db_error)?;
    for item in &plan.items {
        let json = |tags: &Option<TagSnapshot>| {
            tags.as_ref()
                .map(serde_json::to_string)
                .transpose()
                .map_err(|e| e.to_string())
        };
        sqlx::query(
            "INSERT INTO album_export_items \
             (operation_id, kind, download_id, old_path, new_path, old_tags, new_tags) \
             VALUES (?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(operation_id)
        .bind(&item.kind)
        .bind(item.download_id)
        .bind(&item.old_path)
        .bind(&item.new_path)
        .bind(json(&item.old_tags)?)
        .bind(json(&item.new_tags)?)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    }
    tx.commit().await.map_err(db_error)?;

    if let Err(error) = perform_apply(db, operation_id, &plan).await {
        return Err(match restore(db, operation_id).await {
            Ok(_) => format!("{error}. Nothing was changed."),
            Err(undo) => format!("{error}. Restoring also failed ({undo}); use Undo."),
        });
    }
    rewrite_playlists(db, &playlists, &root, &mut warnings).await;
    let old_paths: Vec<String> = plan.items.iter().map(|i| i.old_path.clone()).collect();
    let prune_root = root.clone();
    let _ =
        tokio::task::spawn_blocking(move || prune_empty(old_paths.into_iter(), &prune_root)).await;
    Ok(ExportResult {
        operation_id,
        files: plan.items.len(),
        warnings,
    })
}

async fn perform_apply(db: &DbPool, operation_id: i64, plan: &ExportPlan) -> Result<(), String> {
    let mut items = journal_items(db, operation_id).await?;
    for item in items.iter_mut().filter(|i| i.kind != "cover") {
        let from = PathBuf::from(&item.old_path);
        let to = temp_path(&item.old_path, item.id);
        spawn_blocking_result("Failed to stage export file", move || move_file(&from, &to)).await?;
        set_state(db, item, "staged").await?;
    }
    // Las filas del diario se insertaron en el orden del plan.
    let mut fingerprints: HashMap<i64, FileFingerprint> = HashMap::new();
    for (item, planned) in items.iter_mut().zip(&plan.items) {
        let new = PathBuf::from(&item.new_path);
        if item.kind == "cover" {
            let old_cover = PathBuf::from(&item.old_path);
            let new_cover = new.clone();
            spawn_blocking_result("Failed to copy export cover", move || {
                if let Some(parent) = new_cover.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                if new_cover.exists() {
                    return Err(format!("{} already exists", new_cover.display()));
                }
                crate::download::promotion::copy_verified_uncancelled(&old_cover, &new_cover)
                    .map_err(|e| format!("Could not copy the cover: {e}"))
            })
            .await?;
        } else {
            let staged = temp_path(&item.old_path, item.id);
            let target = new.clone();
            spawn_blocking_result("Failed to move export file", move || {
                move_file(&staged, &target)
            })
            .await?;
        }
        set_state(db, item, "moved").await?;
        if let (Some(tags), Some(container)) = (&planned.new_tags, container_of(&new)) {
            let target = new.clone();
            let tags_to_write = tags.clone();
            let fingerprint = spawn_blocking_result("Failed to write export tags", move || {
                write_tags(&target, container, &tags_to_write)
            })
            .await?;
            if let (Some(download_id), Some(fp)) = (item.download_id, fingerprint) {
                fingerprints.insert(download_id, fp);
            }
        }
    }
    let moved: Vec<(i64, String)> = items
        .iter()
        .filter_map(|i| Some((i.download_id?, i.new_path.clone())))
        .collect();
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(db_error)?;
    repoint_downloads(&mut tx, &moved).await?;
    sqlx::query("UPDATE album_export_operations SET status = 'applied' WHERE id = ?")
        .bind(operation_id)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    update_moved_fingerprints(db, &moved, &fingerprints).await;
    Ok(())
}

/// Dónde está ahora el fichero de una fila del diario.
fn current_location(item: &JournalItem) -> PathBuf {
    let temp = temp_path(&item.old_path, item.id);
    if temp.exists() {
        return temp;
    }
    match item.state.as_str() {
        // Con `staged` sin temporal, el movimiento al destino llegó a hacerse.
        "staged" | "moved" => PathBuf::from(&item.new_path),
        _ => PathBuf::from(&item.old_path),
    }
}

/// Devuelve los ficheros, sus etiquetas y `downloads` a como estaban. Antes de
/// tocar nada comprueba que se puede entero.
async fn restore(db: &DbPool, operation_id: i64) -> Result<usize, String> {
    let root: String =
        sqlx::query_scalar("SELECT library_root FROM album_export_operations WHERE id = ?")
            .bind(operation_id)
            .fetch_one(db)
            .await
            .map_err(db_error)?;
    let mut items = journal_items(db, operation_id).await?;
    let leaving: HashSet<PathBuf> = items
        .iter()
        .filter(|i| i.kind != "cover")
        .map(|item| location(&current_location(item)))
        .collect();
    let mut blocked = Vec::new();
    for item in items.iter().filter(|i| i.kind != "cover") {
        let now = current_location(item);
        let old = Path::new(&item.old_path);
        if !now.is_file() {
            blocked.push(format!("{} is missing", now.display()));
        } else if location(&now) != location(old)
            && old.exists()
            && !leaving.contains(&location(old))
        {
            blocked.push(format!("{} is occupied by another file", old.display()));
        }
        if let Some(download_id) = item.download_id {
            let path: Option<String> =
                sqlx::query_scalar("SELECT file_path FROM downloads WHERE id = ?")
                    .bind(download_id)
                    .fetch_optional(db)
                    .await
                    .map_err(db_error)?;
            if path.is_some_and(|p| p != item.old_path && p != item.new_path) {
                blocked.push(format!(
                    "{} was downloaded or moved again since",
                    item.new_path
                ));
            }
        }
    }
    if !blocked.is_empty() {
        return Err(format!("Cannot undo: {}", blocked.join("; ")));
    }

    let mut fingerprints: HashMap<i64, FileFingerprint> = HashMap::new();
    for item in items.iter_mut() {
        if item.kind == "cover" {
            // Solo se retira la copia que hizo la exportación, sin cambios.
            if item.state == "moved" {
                let old_cover = PathBuf::from(&item.old_path);
                let new_cover = PathBuf::from(&item.new_path);
                spawn_blocking_result("Failed to remove exported cover during undo", move || {
                    if new_cover.is_file() && same_content_blocking(&old_cover, &new_cover) {
                        std::fs::remove_file(&new_cover).map_err(|e| e.to_string())?;
                    }
                    Ok(())
                })
                .await?;
            }
            set_state(db, item, "restored").await?;
            continue;
        }
        let now = current_location(item);
        if let Some(tags) = &item.old_tags {
            let tags: TagSnapshot = serde_json::from_str(tags).map_err(|e| e.to_string())?;
            if let Some(container) = container_of(Path::new(&item.old_path)) {
                let target = now.clone();
                let fingerprint =
                    spawn_blocking_result("Failed to restore audio tags during undo", move || {
                        if read_tags(&target, container)? != tags {
                            write_tags(&target, container, &tags)
                        } else {
                            Ok(None)
                        }
                    })
                    .await?;
                if let (Some(download_id), Some(fp)) = (item.download_id, fingerprint) {
                    fingerprints.insert(download_id, fp);
                }
            }
        }
        let temp = temp_path(&item.old_path, item.id);
        if now != temp && now != Path::new(&item.old_path) {
            let from = now.clone();
            let to = temp.clone();
            spawn_blocking_result("Failed to stage file during export undo", move || {
                move_file(&from, &to)
            })
            .await?;
            set_state(db, item, "returning").await?;
        }
    }
    for item in items.iter_mut().filter(|i| i.kind != "cover") {
        let temp = temp_path(&item.old_path, item.id);
        let old_path = PathBuf::from(&item.old_path);
        spawn_blocking_result("Failed to restore file during export undo", move || {
            if temp.exists() {
                move_file(&temp, &old_path)?;
            }
            Ok(())
        })
        .await?;
        set_state(db, item, "restored").await?;
    }

    let restored: Vec<(i64, String)> = items
        .iter()
        .filter_map(|i| Some((i.download_id?, i.old_path.clone())))
        .collect();
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.map_err(db_error)?;
    repoint_downloads(&mut tx, &restored).await?;
    sqlx::query(
        "UPDATE album_export_operations SET status = 'undone', undone_at = datetime('now') \
         WHERE id = ?",
    )
    .bind(operation_id)
    .execute(&mut *tx)
    .await
    .map_err(db_error)?;
    tx.commit().await.map_err(db_error)?;
    update_moved_fingerprints(db, &restored, &fingerprints).await;
    let new_paths: Vec<String> = items.iter().map(|i| i.new_path.clone()).collect();
    let prune_root = PathBuf::from(&root);
    let _ =
        tokio::task::spawn_blocking(move || prune_empty(new_paths.into_iter(), &prune_root)).await;
    Ok(items.len())
}

pub async fn undo_export(db: &DbPool, operation_id: i64) -> Result<ExportResult, String> {
    let _guard = EXPORT_LOCK.lock().await;
    let operation: Option<(String, String)> =
        sqlx::query_as("SELECT status, library_root FROM album_export_operations WHERE id = ?")
            .bind(operation_id)
            .fetch_optional(db)
            .await
            .map_err(db_error)?;
    let Some((status, root)) = operation else {
        return Err("That export does not exist".to_string());
    };
    if status == "undone" {
        return Err("That export was already undone".to_string());
    }
    let later: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM album_export_items mine \
             JOIN album_export_items other ON other.download_id = mine.download_id \
             JOIN album_export_operations o ON o.id = other.operation_id \
             WHERE mine.operation_id = ?1 AND o.id > ?1 AND o.status <> 'undone')",
    )
    .bind(operation_id)
    .fetch_one(db)
    .await
    .map_err(db_error)?;
    if later {
        return Err("Undo the later export of these files first".to_string());
    }
    let root = PathBuf::from(root);
    let mut warnings = Vec::new();
    let download_ids: Vec<i64> = journal_items(db, operation_id)
        .await?
        .iter()
        .filter_map(|i| i.download_id)
        .collect();
    let playlists = affected_playlists(db, &download_ids, &root, &mut warnings).await?;
    let files = restore(db, operation_id).await?;
    rewrite_playlists(db, &playlists, &root, &mut warnings).await;
    Ok(ExportResult {
        operation_id,
        files,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[tokio::test]
    async fn update_moved_fingerprints_reuses_precomputed_fingerprint_without_refresh() {
        let pool = crate::db::test_migrated_memory_pool().await;
        let dir = tempfile::tempdir().expect("tempdir");

        let retagged_path = dir.path().join("retagged.flac");
        let moved_only_path = dir.path().join("moved_only.flac");
        std::fs::write(&retagged_path, b"retagged-audio-payload").expect("write retagged");
        std::fs::write(&moved_only_path, b"moved-only-audio-payload").expect("write moved_only");

        let t1: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('T1') RETURNING id")
            .fetch_one(&pool)
            .await
            .expect("t1");
        let t2: i64 = sqlx::query_scalar("INSERT INTO tracks (title) VALUES ('T2') RETURNING id")
            .fetch_one(&pool)
            .await
            .expect("t2");

        let d1: i64 = sqlx::query_scalar(
            "INSERT INTO downloads (track_id, file_path, file_format, file_size_bytes, file_hash) \
             VALUES (?, ?, 'FLAC', 1, 'old-hash-1') RETURNING id",
        )
        .bind(t1)
        .bind(retagged_path.to_string_lossy().as_ref())
        .fetch_one(&pool)
        .await
        .expect("d1");
        let d2: i64 = sqlx::query_scalar(
            "INSERT INTO downloads (track_id, file_path, file_format, file_size_bytes, file_hash) \
             VALUES (?, ?, 'FLAC', 1, 'old-hash-2') RETURNING id",
        )
        .bind(t2)
        .bind(moved_only_path.to_string_lossy().as_ref())
        .fetch_one(&pool)
        .await
        .expect("d2");

        let precomputed = FileFingerprint {
            size_bytes: 22,
            sha256: "precomputed-sha256".to_string(),
        };
        let mut fingerprints = HashMap::new();
        fingerprints.insert(d1, precomputed.clone());

        let before_calls = REFRESH_FINGERPRINT_FALLBACK_CALLS.load(Ordering::SeqCst);
        update_moved_fingerprints(
            &pool,
            &[
                (d1, retagged_path.to_string_lossy().into_owned()),
                (d2, moved_only_path.to_string_lossy().into_owned()),
            ],
            &fingerprints,
        )
        .await;
        let after_calls = REFRESH_FINGERPRINT_FALLBACK_CALLS.load(Ordering::SeqCst);

        assert_eq!(
            after_calls - before_calls,
            1,
            "refresh_file_fingerprint must only run for tracks without a precomputed FileFingerprint"
        );

        let (d1_size, d1_hash): (i64, String) =
            sqlx::query_as("SELECT file_size_bytes, file_hash FROM downloads WHERE id = ?")
                .bind(d1)
                .fetch_one(&pool)
                .await
                .expect("d1 row");
        assert_eq!(d1_size, precomputed.size_bytes);
        assert_eq!(d1_hash, precomputed.sha256);

        let expected_d2_bytes = std::fs::read(&moved_only_path).expect("read moved_only");
        let (d2_size, d2_hash): (i64, String) =
            sqlx::query_as("SELECT file_size_bytes, file_hash FROM downloads WHERE id = ?")
                .bind(d2)
                .fetch_one(&pool)
                .await
                .expect("d2 row");
        assert_eq!(d2_size, expected_d2_bytes.len() as i64);
        assert_eq!(d2_hash, compute_bytes_sha256(&expected_d2_bytes));
    }
}
