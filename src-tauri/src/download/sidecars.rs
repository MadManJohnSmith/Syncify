//! Ficheros que acompañan al audio en la biblioteca: letra, portadas y booklet.
//!
//! Que falte uno no invalida la entrega, pero la persona tiene que saberlo: el
//! error viaja con la descarga en `DownloadResult::unsaved_files` hasta la fila
//! de la cola y el aviso (#660).

use std::path::{Path, PathBuf};

use super::promotion::promote_by_verified_copy;

/// Lo que una entrega no pudo guardar además del audio.
#[derive(Debug, Default)]
pub struct UnsavedSidecars {
    files: Vec<(PathBuf, String)>,
    lyrics: Option<String>,
}

impl UnsavedSidecars {
    /// Copia `staged` a `dest` salvo que `dest` ya sea válido. El destino
    /// aparece entero o no aparece: una copia a medias pasaría por buena en la
    /// siguiente pista del álbum.
    pub async fn copy(&mut self, staged: &Path, dest: &Path, is_valid: fn(&Path) -> bool) {
        if is_valid(dest) {
            return;
        }
        if let Err(error) = promote_by_verified_copy(staged, dest).await {
            tracing::warn!(from = %staged.display(), to = %dest.display(), error = %format!("{error:#}"), "[660] A file next to the track could not be saved");
            self.record(dest, error.root_cause());
        }
    }

    pub fn record(&mut self, dest: &Path, error: impl std::fmt::Display) {
        self.files.retain(|(known, _)| known != dest);
        self.files.push((dest.to_path_buf(), error.to_string()));
    }

    /// La letra se perdió antes de tener un destino en la biblioteca.
    pub fn record_lyrics(&mut self, error: impl std::fmt::Display) {
        self.lyrics = Some(format!("Lyrics could not be saved: {error}"));
    }

    /// Un mensaje por fichero que sigue faltando: la portada incrustada puede
    /// haber regenerado después lo que no se pudo copiar. Sin la carpeta, que
    /// está en el log, porque el texto se pega en informes.
    pub fn into_messages(self) -> Vec<String> {
        self.files
            .into_iter()
            .filter(|(dest, _)| !is_non_empty_file(dest))
            .map(|(dest, error)| {
                let name = dest.file_name().unwrap_or_default().to_string_lossy();
                format!("{name} could not be saved next to the track: {error}")
            })
            .chain(self.lyrics)
            .collect()
    }
}

pub fn is_non_empty_file(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() > 0)
}

/// Raíz del álbum cuando `target_dir` es una subcarpeta de disco.
pub fn album_root_of_disc(target_dir: &Path) -> Option<&Path> {
    let name = target_dir.file_name()?.to_str()?;
    (name.starts_with("Disc") || name.starts_with("CD"))
        .then(|| target_dir.parent())
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_failed_copy_is_named_with_its_cause_and_leaves_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("staged.jpg");
        std::fs::write(&staged, b"cover").unwrap();
        let dest = dir.path().join("cover.jpg");
        std::fs::create_dir(&dest).unwrap();

        let mut unsaved = UnsavedSidecars::default();
        unsaved.copy(&staged, &dest, is_non_empty_file).await;

        let messages = unsaved.into_messages();
        assert_eq!(messages.len(), 1, "{messages:?}");
        assert!(messages[0].starts_with("cover.jpg could not be saved next to the track: "));
        assert!(!messages[0].contains(&*dir.path().to_string_lossy()));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[tokio::test]
    async fn a_file_restored_afterwards_is_not_reported() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("cover.jpg");
        let mut unsaved = UnsavedSidecars::default();
        unsaved
            .copy(&dir.path().join("missing"), &dest, is_non_empty_file)
            .await;
        std::fs::write(&dest, b"restored from the tag").unwrap();
        assert!(unsaved.into_messages().is_empty());
    }

    #[test]
    fn only_disc_folders_have_an_album_root() {
        assert_eq!(
            album_root_of_disc(Path::new("/m/Album/Disc 1")),
            Some(Path::new("/m/Album"))
        );
        assert_eq!(album_root_of_disc(Path::new("/m/Artist/Album")), None);
    }
}
