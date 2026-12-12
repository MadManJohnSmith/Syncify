//! Identidad de fichero (#459): un fichero por `track_id`.
//!
//! El destino de una descarga se decide por quién ocupa la ruta en el ledger
//! `downloads`, no por si el disco ya tiene algo ahí:
//!
//! - la ruta es del mismo `track_id` → se sobrescribe (mejora de calidad, o la
//!   misma pista servida por otra cuenta);
//! - la ocupa otra pista, o un fichero que el ledger no conoce → se prueba la
//!   ruta con el desambiguador de edición (`tracks.file_disambiguator`) y luego
//!   la del servicio (`[Qobuz <id>]`), que es única por `TrackSource`.
//!
//! Nunca hay sufijos « (1)», « (2)»: el mismo par pista/edición produce
//! siempre la misma ruta.

use std::path::{Path, PathBuf};

use syncify_core_domain::layout::LibraryLayout;

/// Quién ocupa una ruta candidata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathOccupant {
    /// Ni el ledger ni el disco la tienen.
    Free,
    /// El ledger la asigna a la misma pista.
    SameTrack,
    /// El ledger la asigna a otra pista.
    OtherTrack,
    /// Hay un fichero que el ledger no asigna a nadie: puede ser del usuario.
    Unowned,
}

impl PathOccupant {
    fn is_writable(self) -> bool {
        matches!(self, PathOccupant::Free | PathOccupant::SameTrack)
    }
}

/// Rutas candidatas en orden de preferencia: la de la plantilla, la de la
/// edición y la del servicio. Se omiten desambiguadores vacíos o repetidos.
pub fn destination_candidates(
    layout: &LibraryLayout,
    raw_path: &Path,
    edition: Option<&str>,
    service_tag: Option<&str>,
) -> Vec<PathBuf> {
    let mut candidates = vec![raw_path.to_path_buf()];
    for dis in [edition, service_tag].into_iter().flatten() {
        if dis.trim().is_empty() {
            continue;
        }
        let candidate = layout.with_disambiguator(raw_path, dis);
        if !candidates.contains(&candidate) {
            candidates.push(candidate);
        }
    }
    candidates
}

/// Primera candidata que se puede escribir sin pisar otra pista. Si ninguna
/// lo es, la última: la ruta del servicio es la identidad de la fuente.
pub fn choose_destination(
    candidates: &[PathBuf],
    occupant: impl Fn(&Path) -> PathOccupant,
) -> PathBuf {
    candidates
        .iter()
        .find(|candidate| occupant(candidate).is_writable())
        .or_else(|| candidates.last())
        .cloned()
        .unwrap_or_default()
}

/// ISRC en forma comparable: sin espacios ni guiones y en mayúsculas.
fn normalize_isrc(isrc: &str) -> String {
    isrc.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// `true` si ambos ISRC existen y son la misma grabación. Sin ISRC de alguno
/// de los lados no se puede afirmar nada.
pub fn same_isrc(existing: Option<&str>, wanted: Option<&str>) -> bool {
    match (existing.map(normalize_isrc), wanted.map(normalize_isrc)) {
        (Some(a), Some(b)) => !a.is_empty() && a == b,
        _ => false,
    }
}

/// Si el fichero de `path` es la misma grabación que se va a escribir (mismo
/// ISRC en sus tags). Un fichero ilegible o sin ISRC cuenta como distinto.
fn file_is_same_recording(path: &Path, wanted_isrc: Option<&str>) -> bool {
    if wanted_isrc.is_none() {
        return false;
    }
    match syncify_flac_writer::read_flac_metadata(path) {
        Ok(meta) => same_isrc(meta.isrc.as_deref(), wanted_isrc),
        Err(_) => false,
    }
}

/// Clasifica `path` contra el ledger para la pista `track_id`.
///
/// Un fichero que el ledger no conoce pero cuyo ISRC es el de `wanted_isrc` es
/// la misma pista (#848): un crash entre dejar el FLAC en su sitio y anotarlo
/// en el ledger lo deja así, y reanudar no debe crear la variante `[Servicio id]`.
pub async fn path_occupant(
    db: &crate::DbPool,
    path: &Path,
    track_id: Option<i64>,
    wanted_isrc: Option<&str>,
) -> Result<PathOccupant, sqlx::Error> {
    let owners: Vec<(Option<i64>,)> =
        sqlx::query_as("SELECT track_id FROM downloads WHERE file_path = ?")
            .bind(path.to_string_lossy().as_ref())
            .fetch_all(db)
            .await?;
    if let Some((owner,)) = owners.first() {
        return Ok(match (owner, track_id) {
            (Some(owner), Some(track_id)) if *owner == track_id => PathOccupant::SameTrack,
            _ => PathOccupant::OtherTrack,
        });
    }
    if !path.exists() {
        return Ok(PathOccupant::Free);
    }
    let probe_path = path.to_path_buf();
    let wanted = wanted_isrc.map(str::to_string);
    let same =
        tokio::task::spawn_blocking(move || file_is_same_recording(&probe_path, wanted.as_deref()))
            .await
            .unwrap_or(false);
    Ok(if same {
        PathOccupant::SameTrack
    } else {
        PathOccupant::Unowned
    })
}

/// Edición de la pista para el nombre de fichero (`tracks.file_disambiguator`).
pub async fn track_edition_disambiguator(
    db: &crate::DbPool,
    track_id: i64,
) -> Result<Option<String>, sqlx::Error> {
    let value: Option<Option<String>> =
        sqlx::query_scalar("SELECT file_disambiguator FROM tracks WHERE id = ?")
            .bind(track_id)
            .fetch_optional(db)
            .await?;
    Ok(value.flatten().filter(|dis| !dis.trim().is_empty()))
}

/// Resuelve el destino de una descarga contra el ledger. Sin BD no se puede
/// saber de quién es un fichero existente, así que solo se escribe en la ruta
/// de la plantilla si está libre en disco; si no, en la del servicio.
///
/// `isrc` permite reconocer, entre los ficheros que el ledger no conoce, el que
/// ya es esta misma grabación (reanudación tras un crash) y reutilizar su ruta.
pub async fn resolve_destination(
    db: Option<&crate::DbPool>,
    layout: &LibraryLayout,
    raw_path: &Path,
    track_id: Option<i64>,
    service_tag: Option<&str>,
    isrc: Option<&str>,
) -> PathBuf {
    let Some(db) = db else {
        let candidates = destination_candidates(layout, raw_path, None, service_tag);
        return choose_destination(&candidates, |path| {
            if path.exists() {
                PathOccupant::Unowned
            } else {
                PathOccupant::Free
            }
        });
    };

    let edition = match track_id {
        Some(track_id) => track_edition_disambiguator(db, track_id)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(track_id, %error, "[FileIdentity] Could not read edition disambiguator");
                None
            }),
        None => None,
    };
    let candidates = destination_candidates(layout, raw_path, edition.as_deref(), service_tag);

    let mut occupants = Vec::with_capacity(candidates.len());
    for candidate in &candidates {
        let occupant = path_occupant(db, candidate, track_id, isrc)
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(path = %candidate.display(), %error, "[FileIdentity] Ledger lookup failed; treating path as taken");
                PathOccupant::OtherTrack
            });
        occupants.push((candidate.clone(), occupant));
    }
    let chosen = choose_destination(&candidates, |path| {
        occupants
            .iter()
            .find(|(candidate, _)| candidate == path)
            .map(|(_, occupant)| *occupant)
            .unwrap_or(PathOccupant::OtherTrack)
    });
    if let Some((_, occupant)) = occupants.iter().find(|(path, _)| *path == chosen) {
        if !occupant.is_writable() {
            tracing::warn!(
                path = %chosen.display(),
                ?occupant,
                track_id,
                "[FileIdentity] Every candidate path is taken; writing the service-keyed path"
            );
        }
    }
    chosen
}

/// Ruta del fichero que el ledger asigna hoy a la pista de la fila de cola.
pub async fn current_file_for_queue_row(
    db: &crate::DbPool,
    queue_id: i64,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT d.file_path FROM downloads d \
         JOIN download_queue q ON q.track_id = d.track_id \
         WHERE q.id = ?",
    )
    .bind(queue_id)
    .fetch_optional(db)
    .await
}

/// Tras sobrescribir la ruta de la pista en el ledger, retira el fichero
/// anterior si la ruta cambió y ninguna otra fila lo reclama. Su `.lrc`
/// hermano se retira solo si no es también el de la ruta nueva.
/// Devuelve si se borró el audio anterior.
pub async fn retire_replaced_file(
    db: &crate::DbPool,
    previous_path: &str,
    new_path: &str,
) -> Result<bool, std::io::Error> {
    if previous_path.trim().is_empty() || previous_path == new_path {
        return Ok(false);
    }
    let previous = Path::new(previous_path);
    let new = Path::new(new_path);
    if previous == new {
        return Ok(false);
    }

    let still_claimed: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM downloads WHERE file_path = ?")
            .bind(previous_path)
            .fetch_one(db)
            .await
            .map_err(std::io::Error::other)?;
    if still_claimed > 0 {
        return Ok(false);
    }

    let removed = match tokio::fs::remove_file(previous).await {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };

    let previous_lrc = previous.with_extension("lrc");
    if previous_lrc != new.with_extension("lrc") {
        match tokio::fs::remove_file(&previous_lrc).await {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use syncify_core_domain::layout::FolderFileTemplateConfig;

    async fn ledger_db() -> crate::DbPool {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query("CREATE TABLE tracks (id INTEGER PRIMARY KEY, file_disambiguator TEXT)")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "CREATE TABLE downloads (id INTEGER PRIMARY KEY, track_id INTEGER UNIQUE, file_path TEXT NOT NULL UNIQUE)",
        )
        .execute(&pool)
        .await
        .unwrap();
        sqlx::query("CREATE TABLE download_queue (id INTEGER PRIMARY KEY, track_id INTEGER)")
            .execute(&pool)
            .await
            .unwrap();
        pool
    }

    fn layout_for(dir: &Path) -> LibraryLayout {
        LibraryLayout::with_config(dir, FolderFileTemplateConfig::default())
    }

    async fn own(db: &crate::DbPool, track_id: i64, path: &Path) {
        sqlx::query("INSERT INTO downloads (track_id, file_path) VALUES (?, ?)")
            .bind(track_id)
            .bind(path.to_string_lossy().as_ref())
            .execute(db)
            .await
            .unwrap();
    }

    #[test]
    fn candidates_never_use_numeric_suffixes() {
        let dir = tempfile::tempdir().unwrap();
        let layout = layout_for(dir.path());
        let raw = dir.path().join("Artist").join("01 - Song.flac");
        let candidates =
            destination_candidates(&layout, &raw, Some("Deluxe Edition"), Some("Qobuz 42"));
        let names: Vec<String> = candidates
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            [
                "01 - Song.flac",
                "01 - Song [Deluxe Edition].flac",
                "01 - Song [Qobuz 42].flac"
            ]
        );
        assert!(names.iter().all(|n| !n.contains(" (1)")));
    }

    #[tokio::test]
    async fn same_track_overwrites_its_own_path_without_suffix() {
        let db = ledger_db().await;
        let dir = tempfile::tempdir().unwrap();
        let layout = layout_for(dir.path());
        let raw = dir.path().join("Song.flac");
        std::fs::write(&raw, b"old").unwrap();
        own(&db, 1, &raw).await;

        // Una segunda cuenta sirve la misma pista: misma ruta, sin « (1)».
        let chosen =
            resolve_destination(Some(&db), &layout, &raw, Some(1), Some("Qobuz 9"), None).await;
        assert_eq!(chosen, raw);
    }

    #[tokio::test]
    async fn other_track_collision_uses_stable_edition_disambiguator() {
        let db = ledger_db().await;
        let dir = tempfile::tempdir().unwrap();
        let layout = layout_for(dir.path());
        let raw = dir.path().join("Song.flac");
        std::fs::write(&raw, b"edition A").unwrap();
        own(&db, 1, &raw).await;
        sqlx::query("INSERT INTO tracks (id, file_disambiguator) VALUES (2, 'Remastered 2011')")
            .execute(&db)
            .await
            .unwrap();

        let first =
            resolve_destination(Some(&db), &layout, &raw, Some(2), Some("Qobuz 22"), None).await;
        assert_eq!(first, dir.path().join("Song [Remastered 2011].flac"));

        // Tras registrar la edición B, repetirla vuelve a la misma ruta.
        std::fs::write(&first, b"edition B").unwrap();
        own(&db, 2, &first).await;
        let again =
            resolve_destination(Some(&db), &layout, &raw, Some(2), Some("Qobuz 22"), None).await;
        assert_eq!(again, first);
        assert_eq!(std::fs::read(&raw).unwrap(), b"edition A");
    }

    #[tokio::test]
    async fn unowned_file_is_not_overwritten() {
        let db = ledger_db().await;
        let dir = tempfile::tempdir().unwrap();
        let layout = layout_for(dir.path());
        let raw = dir.path().join("Song.flac");
        std::fs::write(&raw, b"user file").unwrap();

        let chosen =
            resolve_destination(Some(&db), &layout, &raw, Some(3), Some("Qobuz 3"), None).await;
        assert_eq!(chosen, dir.path().join("Song [Qobuz 3].flac"));
    }

    /// Escribe un FLAC mínimo (solo marca + comentarios Vorbis) con ISRC.
    fn write_flac_with_isrc(path: &Path, isrc: &str) {
        let mut tag = metaflac::Tag::new();
        tag.set_vorbis("ISRC", vec![isrc]);
        let mut bytes = Vec::new();
        tag.write_to(&mut bytes).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn same_isrc_ignores_case_and_hyphens_and_needs_both_sides() {
        assert!(same_isrc(Some("US-RC1-76-07839"), Some("usrc17607839")));
        assert!(!same_isrc(Some("USRC17607839"), Some("USRC17607840")));
        assert!(!same_isrc(None, Some("USRC17607839")));
        assert!(!same_isrc(Some("USRC17607839"), None));
        assert!(!same_isrc(Some("--"), Some("")));
    }

    /// #848: tras un crash el FLAC final quedó en su ruta sin fila en el
    /// ledger; reanudar la misma pista (mismo ISRC) reutiliza la ruta en vez de
    /// crear `Song [Qobuz 77].flac`.
    #[tokio::test]
    async fn resumed_track_reuses_unowned_file_with_same_isrc() {
        let db = ledger_db().await;
        let dir = tempfile::tempdir().unwrap();
        let layout = layout_for(dir.path());
        let raw = dir.path().join("Song.flac");
        write_flac_with_isrc(&raw, "USRC17607839");

        let chosen = resolve_destination(
            Some(&db),
            &layout,
            &raw,
            Some(5),
            Some("Qobuz 77"),
            Some("US-RC1-76-07839"),
        )
        .await;
        assert_eq!(chosen, raw, "sin duplicado con sufijo de servicio");
    }

    #[tokio::test]
    async fn unowned_file_with_other_isrc_still_gets_the_service_path() {
        let db = ledger_db().await;
        let dir = tempfile::tempdir().unwrap();
        let layout = layout_for(dir.path());
        let raw = dir.path().join("Song.flac");
        write_flac_with_isrc(&raw, "GBAAA0000001");

        let chosen = resolve_destination(
            Some(&db),
            &layout,
            &raw,
            Some(5),
            Some("Qobuz 77"),
            Some("USRC17607839"),
        )
        .await;
        assert_eq!(chosen, dir.path().join("Song [Qobuz 77].flac"));
    }

    #[tokio::test]
    async fn upgrade_with_new_path_retires_previous_file_and_sidecar() {
        let db = ledger_db().await;
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("Song.mp3");
        let old_lrc = dir.path().join("Song.lrc");
        let new = dir.path().join("Song [Deluxe].flac");
        std::fs::write(&old, b"lossy").unwrap();
        std::fs::write(&old_lrc, b"[00:00]").unwrap();
        std::fs::write(&new, b"lossless").unwrap();
        // El ledger ya apunta a la ruta nueva (upsert por track_id).
        own(&db, 1, &new).await;

        let removed = retire_replaced_file(&db, old.to_str().unwrap(), new.to_str().unwrap())
            .await
            .unwrap();
        assert!(removed);
        assert!(!old.exists());
        assert!(!old_lrc.exists());
        assert!(new.exists());
    }

    #[tokio::test]
    async fn retire_keeps_shared_lrc_and_same_path() {
        let db = ledger_db().await;
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("Song.mp3");
        let new = dir.path().join("Song.flac");
        let lrc = dir.path().join("Song.lrc");
        std::fs::write(&old, b"lossy").unwrap();
        std::fs::write(&new, b"lossless").unwrap();
        std::fs::write(&lrc, b"[00:00]").unwrap();
        own(&db, 1, &new).await;

        assert!(
            retire_replaced_file(&db, old.to_str().unwrap(), new.to_str().unwrap())
                .await
                .unwrap()
        );
        assert!(lrc.exists(), "the .lrc is also the new file's sidecar");

        assert!(
            !retire_replaced_file(&db, new.to_str().unwrap(), new.to_str().unwrap())
                .await
                .unwrap()
        );
        assert!(new.exists());
    }

    #[tokio::test]
    async fn retire_never_deletes_a_path_another_row_claims() {
        let db = ledger_db().await;
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("Song.flac");
        let new = dir.path().join("Song [Qobuz 2].flac");
        std::fs::write(&old, b"track 1").unwrap();
        std::fs::write(&new, b"track 2").unwrap();
        own(&db, 1, &old).await;
        own(&db, 2, &new).await;

        assert!(
            !retire_replaced_file(&db, old.to_str().unwrap(), new.to_str().unwrap())
                .await
                .unwrap()
        );
        assert!(old.exists());
    }
}
