//! Lo que deja en disco una entrega que el gate de verificación rechaza.
//!
//! Las rutas de descarga promueven el audio a la biblioteca, junto con sus
//! sidecars (portada, `.lrc`), y solo después verifica el worker (D05). Antes
//! un rechazo apartaba el audio a `<carpeta>/.syncify-quarantine/` y dejaba el
//! resto: carpetas de álbum que el usuario nunca pidió («Various Artists/[2019]
//! 50 Top Funk Classics/»), con su portada y la letra de una canción que no
//! está. Este módulo decide dónde va la cuarentena y recoge esos restos.
//!
//! Nada se borra: los sidecars van a la misma cuarentena que el audio, y solo
//! se eliminan carpetas que quedaron vacías (`remove_dir` falla si no lo
//! están, así que un fichero ajeno las conserva). La única excepción es el
//! audio que no se puede apartar de ninguna forma: se borra, porque la
//! biblioteca no debe indexarlo. Cuánto tiempo vive lo apartado lo decide
//! `rejection_retention`.

use std::path::{Path, PathBuf};

use syncify_core_domain::layout::{rejection_quarantine_dir, REJECTION_QUARANTINE_DIR_NAME};

use crate::download::promotion::{move_verified_blocking, same_content_blocking};

/// Extensiones que cuentan como audio de la biblioteca: si queda alguna en una
/// carpeta, la carpeta y sus portadas siguen siendo del usuario.
const AUDIO_EXTENSIONS: &[&str] = &[
    "flac", "m4a", "mp4", "mp3", "aac", "ogg", "opus", "wav", "aif", "aiff", "alac", "wv", "ape",
    "dsf", "dff", "wma",
];

/// Sidecars de carpeta que escriben las rutas de descarga (`tidal_pipeline`
/// §8 y equivalentes). Sin audio al lado no describen nada.
const FOLDER_SIDECARS: &[&str] = &[
    "cover.jpg",
    "cover.webp",
    "cover.animated.webp",
    "folder.jpg",
    "folder.webp",
    "animated.webp",
    "booklet.pdf",
    "artist.nfo",
    "biography.txt",
    "fanart.jpg",
    "artist.jpg",
];

/// Cuarentena de un fichero rechazado. Dentro de la biblioteca va a una sola
/// carpeta oculta en la raíz, replicando la ruta relativa, para que la
/// carpeta del álbum pueda desaparecer; fuera de ella (o sin raíz conocida)
/// sigue siendo la hermana de #338.
pub fn quarantine_dir_for(file: &Path, library_root: Option<&Path>) -> PathBuf {
    let parent = file.parent().unwrap_or_else(|| Path::new("."));
    match library_root.and_then(|root| relative_inside(parent, root).map(|rel| (root, rel))) {
        Some((root, rel)) => rejection_quarantine_dir(root).join(rel),
        None => rejection_quarantine_dir(parent),
    }
}

/// Aparta el audio de una entrega rechazada a la cuarentena y recoge sus
/// restos. Devuelve la ruta en cuarentena, o `None` si el fichero ya no estaba
/// o no se pudo apartar (y entonces se borró). `put_back_previous` devuelve lo
/// que la entrega había reemplazado (`previous_delivery`).
///
/// #891: los restos se recogen siempre. Antes solo si el rename del audio salía
/// bien, y un audio ya desaparecido o una cuarentena en otro volumen dejaban
/// `cover.jpg` y la carpeta del álbum.
pub fn quarantine_rejected_delivery(
    audio: &Path,
    queue_id: i64,
    library_root: Option<&Path>,
    put_back_previous: &dyn Fn(),
) -> Option<PathBuf> {
    let quarantine = quarantine_dir_for(audio, library_root);
    let target = if audio.exists() {
        quarantine_audio(audio, &quarantine, queue_id)
    } else {
        None
    };
    // Antes de recoger: con su audio de vuelta, la carpeta y sus portadas siguen
    // siendo del usuario. Y otra vez después, para la letra anterior.
    put_back_previous();
    let tidy = tidy_rejected_delivery(audio, &quarantine, queue_id, library_root);
    put_back_previous();
    if tidy != TidyReport::default() {
        tracing::info!(
            queue_id,
            sidecars = tidy.moved.len(),
            folders_removed = tidy.removed_dirs.len(),
            "[Worker] Rejected delivery's sidecars and empty folders cleared"
        );
    }
    target
}

fn quarantine_audio(audio: &Path, quarantine: &Path, queue_id: i64) -> Option<PathBuf> {
    let stem = audio
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_else(|| "track".to_string());
    let name = match audio.extension() {
        Some(ext) => format!("{stem}.rejected-q{queue_id}.{}", ext.to_string_lossy()),
        None => format!("{stem}.rejected-q{queue_id}"),
    };
    let wanted = quarantine.join(name);
    let moved = std::fs::create_dir_all(quarantine)
        .map_err(anyhow::Error::from)
        .and_then(|()| {
            // El mismo fichero rechazado otra vez no ocupa sitio dos veces; uno
            // distinto (otro candidato de la misma fila) no pisa al anterior.
            if wanted.exists() && same_content_blocking(audio, &wanted) {
                std::fs::remove_file(audio)?;
                return Ok(wanted.clone());
            }
            let target = unique_target(&wanted)
                .ok_or_else(|| anyhow::anyhow!("no free name for {}", wanted.display()))?;
            move_verified_blocking(audio, &target)?;
            Ok(target)
        });
    match moved {
        Ok(target) => {
            tracing::warn!(
                queue_id,
                from = %audio.display(),
                to = %target.display(),
                "[Worker] Rejected delivery quarantined"
            );
            Some(target)
        }
        Err(error) => {
            tracing::warn!(
                queue_id,
                from = %audio.display(),
                to = %wanted.display(),
                error = format!("{error:#}"),
                "[Worker] Cannot quarantine the rejected delivery; removing it instead"
            );
            if let Err(error) = std::fs::remove_file(audio) {
                if error.kind() != std::io::ErrorKind::NotFound {
                    tracing::warn!(
                        queue_id,
                        path = %audio.display(),
                        %error,
                        "[Worker] Failed to remove a rejected promoted file"
                    );
                }
            }
            None
        }
    }
}

/// Qué recogió [`tidy_rejected_delivery`], para el log del worker.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct TidyReport {
    pub moved: Vec<PathBuf>,
    pub removed_dirs: Vec<PathBuf>,
}

/// Recoge lo que la entrega rechazada dejó alrededor de `audio_path` (que ya no
/// está ahí): su `.lrc` y, en cada carpeta hasta la raíz de la
/// biblioteca que se haya quedado sin audio, los sidecars de carpeta; después
/// elimina las carpetas vacías. Sin raíz conocida no sube ni elimina nada.
pub fn tidy_rejected_delivery(
    audio_path: &Path,
    quarantine: &Path,
    queue_id: i64,
    library_root: Option<&Path>,
) -> TidyReport {
    let mut report = TidyReport::default();
    let tag = format!("rejected-q{queue_id}");

    let lrc = audio_path.with_extension("lrc");
    if lrc.is_file() {
        let stem = audio_path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "track".to_string());
        move_into(
            &lrc,
            &quarantine.join(format!("{stem}.{tag}.lrc")),
            &mut report,
        );
    }

    let Some(mut dir) = audio_path.parent().map(Path::to_path_buf) else {
        return report;
    };
    loop {
        let inside_root = library_root.is_some_and(|root| relative_inside(&dir, root).is_some());
        // La raíz de la biblioteca, o cualquier cosa fuera de ella, no se toca.
        if library_root.is_some() && !inside_root {
            break;
        }
        if subtree_has_audio(&dir) {
            break;
        }
        for name in FOLDER_SIDECARS {
            let sidecar = dir.join(name);
            if sidecar.is_file() {
                move_into(
                    &sidecar,
                    &quarantine.join(format!("{tag}.{name}")),
                    &mut report,
                );
            }
        }
        // #675: sin audio en la carpeta, ninguna letra describe nada; las de
        // intentos anteriores con otro nombre impedían eliminarla.
        for lyrics in stray_lyrics(&dir) {
            if let Some(name) = lyrics.file_name().map(|n| n.to_string_lossy().into_owned()) {
                move_into(
                    &lyrics,
                    &quarantine.join(format!("{tag}.{name}")),
                    &mut report,
                );
            }
        }
        if !inside_root || std::fs::remove_dir(&dir).is_err() {
            break;
        }
        report.removed_dirs.push(dir.clone());
        match dir.parent() {
            Some(parent) => dir = parent.to_path_buf(),
            None => break,
        }
    }
    report
}

/// Ruta de `dir` relativa a `root` cuando está estrictamente dentro. Prueba la
/// forma literal y la canónica: la raíz llega de ajustes tal como la escribió
/// el usuario.
fn relative_inside(dir: &Path, root: &Path) -> Option<PathBuf> {
    let strict = |d: &Path, r: &Path| {
        d.strip_prefix(r)
            .ok()
            .filter(|rel| !rel.as_os_str().is_empty())
            .map(Path::to_path_buf)
    };
    strict(dir, root).or_else(|| {
        let dir = std::fs::canonicalize(dir).ok()?;
        let root = std::fs::canonicalize(root).ok()?;
        strict(&dir, &root)
    })
}

/// Ficheros `.lrc` directamente en `dir`.
fn stray_lyrics(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("lrc"))
        })
        .collect()
}

fn subtree_has_audio(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        // Sin poder leerla no hay prueba de que esté vacía: se conserva.
        return true;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        match entry.file_type() {
            Ok(ft) if ft.is_dir() => {
                entry.file_name() != REJECTION_QUARANTINE_DIR_NAME && subtree_has_audio(&path)
            }
            Ok(_) => path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str())),
            Err(_) => true,
        }
    })
}

fn move_into(from: &Path, to: &Path, report: &mut TidyReport) {
    if let Some(parent) = to.parent() {
        if let Err(e) = std::fs::create_dir_all(parent) {
            tracing::warn!(dir = %parent.display(), error = %e, "[Worker] Cannot create quarantine for a rejected sidecar");
            return;
        }
    }
    // Un reintento reutiliza el `queue_id`, así que el destino puede existir ya
    // con los restos del intento anterior. La cuarentena es evidencia: no se
    // sobrescribe ni se borra, el nuevo sidecar entra con otro nombre.
    let Some(target) = unique_target(to) else {
        tracing::warn!(
            from = %from.display(),
            to = %to.display(),
            "[Worker] Cannot find a free name in the rejection quarantine; keeping the sidecar"
        );
        return;
    };
    match move_verified_blocking(from, &target) {
        Ok(()) => report.moved.push(target),
        Err(e) => tracing::warn!(
            from = %from.display(),
            to = %target.display(),
            error = format!("{e:#}"),
            "[Worker] Cannot quarantine a rejected delivery's sidecar"
        ),
    }
}

/// El primer nombre libre para `to`: el propio `to` o, si ya existe,
/// `<stem>.<n>.<ext>` con el menor `n`. `None` si no hay ninguno.
fn unique_target(to: &Path) -> Option<PathBuf> {
    if !to.exists() {
        return Some(to.to_path_buf());
    }
    let stem = to.file_stem()?.to_string_lossy().into_owned();
    let ext = to.extension().map(|ext| ext.to_string_lossy().into_owned());
    (1..=1000u32)
        .map(|n| match &ext {
            Some(ext) => to.with_file_name(format!("{stem}.{n}.{ext}")),
            None => to.with_file_name(format!("{stem}.{n}")),
        })
        .find(|candidate| !candidate.exists())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn touch(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, b"x").unwrap();
    }

    /// Caso real (2026-12-01): una recopilación rechazada dejaba
    /// «Various Artists/[2019] 50 Top Funk Classics/» con portada y letra.
    #[test]
    fn rejected_compilation_leaves_no_folders_behind() {
        let root = tempfile::tempdir().unwrap();
        let album = root
            .path()
            .join("Various Artists/[2019] 50 Top Funk Classics");
        let audio = album.join("21 - We Got More Soul.m4a");
        touch(&audio);
        touch(&album.join("21 - We Got More Soul.lrc"));
        touch(&album.join("cover.jpg"));
        touch(&root.path().join("Other Artist/[2001] Kept/01 - Song.flac"));

        let quarantine = quarantine_dir_for(&audio, Some(root.path()));
        assert_eq!(
            quarantine,
            root.path()
                .join(".syncify-quarantine/Various Artists/[2019] 50 Top Funk Classics")
        );
        fs::create_dir_all(&quarantine).unwrap();
        fs::rename(
            &audio,
            quarantine.join("21 - We Got More Soul.rejected-q7.m4a"),
        )
        .unwrap();

        let report = tidy_rejected_delivery(&audio, &quarantine, 7, Some(root.path()));

        assert!(!root.path().join("Various Artists").exists());
        assert_eq!(report.removed_dirs.len(), 2);
        assert!(quarantine
            .join("21 - We Got More Soul.rejected-q7.lrc")
            .is_file());
        assert!(quarantine.join("rejected-q7.cover.jpg").is_file());
        assert!(root
            .path()
            .join("Other Artist/[2001] Kept/01 - Song.flac")
            .is_file());
        assert!(
            root.path().is_dir(),
            "the library root itself is never removed"
        );
    }

    /// Un álbum que ya tenía otras pistas conserva carpeta y portada: solo sale
    /// la letra de la pista rechazada.
    #[test]
    fn folder_with_other_tracks_keeps_its_cover() {
        let root = tempfile::tempdir().unwrap();
        let album = root.path().join("Goldfrapp/[2005] Supernature");
        let audio = album.join("11 - Number 1.flac");
        touch(&audio);
        touch(&album.join("11 - Number 1.lrc"));
        touch(&album.join("cover.jpg"));
        touch(&album.join("01 - Ooh La La.flac"));

        let quarantine = quarantine_dir_for(&audio, Some(root.path()));
        fs::create_dir_all(&quarantine).unwrap();
        fs::rename(&audio, quarantine.join("11 - Number 1.rejected-q3.flac")).unwrap();

        let report = tidy_rejected_delivery(&audio, &quarantine, 3, Some(root.path()));

        assert_eq!(
            report.moved,
            vec![quarantine.join("11 - Number 1.rejected-q3.lrc")]
        );
        assert!(report.removed_dirs.is_empty());
        assert!(album.join("cover.jpg").is_file());
    }

    /// Un fichero que no conocemos detiene la limpieza: la carpeta no se toca.
    #[test]
    fn unknown_files_keep_the_folder() {
        let root = tempfile::tempdir().unwrap();
        let album = root.path().join("Artist/[2000] Album");
        let audio = album.join("01 - Song.m4a");
        touch(&audio);
        touch(&album.join("notes.txt"));

        let quarantine = quarantine_dir_for(&audio, Some(root.path()));
        fs::create_dir_all(&quarantine).unwrap();
        fs::rename(&audio, quarantine.join("01 - Song.rejected-q1.m4a")).unwrap();

        let report = tidy_rejected_delivery(&audio, &quarantine, 1, Some(root.path()));
        assert!(report.removed_dirs.is_empty());
        assert!(album.join("notes.txt").is_file());
    }

    /// #625: un reintento reutiliza la fila de cola, así que la cuarentena ya
    /// tiene los sidecars del primer rechazo. La segunda entrega debe salir de
    /// la biblioteca igual: nada de restos ni de carpetas huérfanas, y la
    /// cuarentena conserva (no sobrescribe ni borra) los dos intentos.
    #[test]
    fn repeated_rejection_of_the_same_queue_id_clears_the_library() {
        let root = tempfile::tempdir().unwrap();
        let album = root.path().join("Radiohead/[1993] Pablo Honey");
        let audio = album.join("01 - You.flac");
        let quarantine = quarantine_dir_for(&audio, Some(root.path()));

        // Cada intento vuelve a dejar la entrega en la biblioteca y la rechaza.
        // El audio entra con nombre propio para no colisionar entre intentos:
        // lo que se prueba es la colisión de los sidecars.
        let reject = |attempt: u32| {
            touch(&audio);
            touch(&album.join("01 - You.lrc"));
            touch(&album.join("cover.jpg"));
            fs::create_dir_all(&quarantine).unwrap();
            fs::rename(
                &audio,
                quarantine.join(format!("01 - You.rejected-q273.a{attempt}.flac")),
            )
            .unwrap();
            tidy_rejected_delivery(&audio, &quarantine, 273, Some(root.path()))
        };

        let first = reject(1);
        assert_eq!(first.moved.len(), 2);
        assert!(!album.exists());

        let second = reject(2);
        assert_eq!(
            second.moved.len(),
            2,
            "the retry must quarantine its sidecars instead of stopping at the name collision"
        );
        assert!(!album.exists(), "no folder may survive the retry");

        let names: Vec<String> = fs::read_dir(&quarantine)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names.iter().filter(|name| name.ends_with(".lrc")).count(),
            2,
            "both attempts' lyrics stay in quarantine: {names:?}"
        );
        assert_eq!(
            names.iter().filter(|name| name.contains("cover")).count(),
            2,
            "both attempts' cover stays in quarantine: {names:?}"
        );
    }

    /// #675: una carpeta que se queda sin audio puede tener otras letras
    /// sueltas (de un intento anterior con otro nombre de fichero). Sin audio
    /// no describen nada: van a la cuarentena como el resto y la carpeta sale.
    #[test]
    fn stray_lyrics_in_a_folder_left_without_audio_are_quarantined() {
        let root = tempfile::tempdir().unwrap();
        let album = root.path().join("Artist/[2010] Album");
        let audio = album.join("02 - Song.flac");
        touch(&audio);
        touch(&album.join("02 - Song.lrc"));
        touch(&album.join("02 - Song (Remastered).lrc"));
        touch(&album.join("cover.jpg"));

        let quarantine = quarantine_dir_for(&audio, Some(root.path()));
        fs::create_dir_all(&quarantine).unwrap();
        fs::rename(&audio, quarantine.join("02 - Song.rejected-q5.flac")).unwrap();

        let report = tidy_rejected_delivery(&audio, &quarantine, 5, Some(root.path()));

        assert!(!album.exists(), "the folder without audio is removed");
        assert!(quarantine
            .join("rejected-q5.02 - Song (Remastered).lrc")
            .is_file());
        assert_eq!(report.moved.len(), 3, "{:?}", report.moved);
    }

    /// Las letras sueltas solo salen de una carpeta SIN audio: junto a otras
    /// pistas del usuario no se tocan.
    #[test]
    fn stray_lyrics_next_to_remaining_audio_stay() {
        let root = tempfile::tempdir().unwrap();
        let album = root.path().join("Artist/[2010] Album");
        let audio = album.join("02 - Song.flac");
        touch(&audio);
        touch(&album.join("01 - Kept.flac"));
        touch(&album.join("01 - Kept.lrc"));
        touch(&album.join("03 - Other.lrc"));

        let quarantine = quarantine_dir_for(&audio, Some(root.path()));
        fs::create_dir_all(&quarantine).unwrap();
        fs::rename(&audio, quarantine.join("02 - Song.rejected-q6.flac")).unwrap();

        let report = tidy_rejected_delivery(&audio, &quarantine, 6, Some(root.path()));

        assert!(report.moved.is_empty(), "{:?}", report.moved);
        assert!(album.join("01 - Kept.lrc").is_file());
        assert!(album.join("03 - Other.lrc").is_file());
    }

    /// Sin raíz de biblioteca se conserva la cuarentena hermana de #338 y no
    /// se elimina ninguna carpeta.
    /// #891: el audio ya no está (lo quitó otra limpieza), pero sus restos sí.
    #[test]
    fn leftovers_are_cleared_even_when_the_audio_is_already_gone() {
        let root = tempfile::tempdir().unwrap();
        let album = root.path().join("Artist/Album");
        touch(&album.join("cover.jpg"));
        touch(&album.join("01 - Song.lrc"));

        let target = quarantine_rejected_delivery(
            &album.join("01 - Song.flac"),
            4,
            Some(root.path()),
            &|| {},
        );

        assert_eq!(target, None);
        assert!(!root.path().join("Artist").exists());
        let quarantine = root.path().join(".syncify-quarantine/Artist/Album");
        assert!(quarantine.join("rejected-q4.cover.jpg").is_file());
        assert!(quarantine.join("01 - Song.rejected-q4.lrc").is_file());
    }

    /// #891: sin cuarentena posible el audio se borra (invariante de #338) y la
    /// portada, que no se pudo mover, se conserva.
    #[test]
    fn an_impossible_quarantine_removes_the_audio_and_keeps_the_cover() {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join(".syncify-quarantine"), b"not a folder").unwrap();
        let album = root.path().join("Artist/Album");
        let audio = album.join("01 - Song.flac");
        touch(&audio);
        touch(&album.join("cover.jpg"));

        assert_eq!(
            quarantine_rejected_delivery(&audio, 4, Some(root.path()), &|| {}),
            None
        );

        assert!(!audio.exists());
        assert!(album.join("cover.jpg").exists());
    }

    /// Dos candidatos de la misma fila (#939) son ficheros distintos: el segundo
    /// no pisa al primero. El mismo fichero repetido sí ocupa una sola plaza.
    #[test]
    fn a_retry_keeps_different_audio_and_reuses_the_identical_one() {
        let root = tempfile::tempdir().unwrap();
        let audio = root.path().join("Artist/Album/01 - Song.flac");
        let reject = |content: &[u8]| {
            fs::create_dir_all(audio.parent().unwrap()).unwrap();
            fs::write(&audio, content).unwrap();
            quarantine_rejected_delivery(&audio, 9, Some(root.path()), &|| {}).unwrap()
        };

        let first = reject(b"first candidate");
        let second = reject(b"second candidate");
        let again = reject(b"first candidate");

        assert_eq!(fs::read(&first).unwrap(), b"first candidate");
        assert_eq!(fs::read(&second).unwrap(), b"second candidate");
        assert_ne!(first, second);
        assert_eq!(again, first);
        assert_eq!(fs::read_dir(first.parent().unwrap()).unwrap().count(), 2);
    }

    #[test]
    fn outside_the_library_quarantine_stays_beside_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let audio = dir.path().join("song.flac");
        assert_eq!(
            quarantine_dir_for(&audio, None),
            dir.path().join(".syncify-quarantine")
        );
        let other_root = tempfile::tempdir().unwrap();
        assert_eq!(
            quarantine_dir_for(&audio, Some(other_root.path())),
            dir.path().join(".syncify-quarantine")
        );
    }
}
