//! Título que se escribe en el fichero cuando el proveedor sirve la versión
//! aparte («Canción» + «2009 Remaster»).

use crate::services::catalog_search::title_with_version;
use syncify_core_domain::metadata::strip_redundant_remaster;

/// Título del proveedor con su versión, si no contradice al catálogo.
///
/// El gate de entrega compara `TITLE` con el título de la biblioteca: acepta un
/// calificativo de máster de más, pero «Canción (Live)» frente a «Canción» es
/// para él otra toma y retiene la descarga. Esa versión solo entra en `TITLE` si
/// el catálogo también la nombra (o no hay catálogo); si no, queda en la
/// etiqueta `VERSION`. El remaster que el álbum ya declara no se repite.
pub(crate) fn tag_title(
    title: &str,
    version: Option<&str>,
    album: &str,
    catalog_title: &str,
) -> String {
    let full = title_with_version(title.to_string(), version);
    let version_words = words(version.unwrap_or_default());
    if full == title || version_words.is_empty() {
        return title.to_string();
    }
    if is_master_qualifier(&version_words) {
        return strip_redundant_remaster(&full, album);
    }
    let catalog_words = words(catalog_title);
    let named = catalog_words.is_empty()
        || catalog_words
            .windows(version_words.len())
            .any(|window| window == version_words);
    if named {
        full
    } else {
        title.to_string()
    }
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

/// ¿Todas las palabras describen el máster («2009 Remaster», «Remastered
/// Version»)? Una que no («Live Remastered») identifica otra toma.
fn is_master_qualifier(version: &[String]) -> bool {
    let names_master = |word: &str| matches!(word, "remaster" | "remastered");
    version.iter().any(|word| names_master(word))
        && version.iter().all(|word| {
            names_master(word)
                || matches!(word.as_str(), "digital" | "digitally" | "version")
                || (word.len() == 4 && word.bytes().all(|b| b.is_ascii_digit()))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::verification::{verify_delivery, ExpectedDelivery};
    use syncify_flac_writer::{apply_flac_tags, FlacMetadata};

    #[test]
    fn a_remaster_version_reaches_the_title() {
        for (version, expected) in [
            ("2009 Remaster", "Canción (2009 Remaster)"),
            ("Remastered Version", "Canción (Remastered Version)"),
        ] {
            assert_eq!(
                tag_title("Canción", Some(version), "Álbum", "Canción"),
                expected
            );
        }
        assert_eq!(
            tag_title(
                "Canción (2009 Remaster)",
                Some("2009 Remaster"),
                "Álbum",
                "Canción"
            ),
            "Canción (2009 Remaster)"
        );
        // El álbum ya lo dice: no se repite en cada pista.
        assert_eq!(
            tag_title(
                "Canción",
                Some("2009 Remaster"),
                "Álbum (2009 Remaster)",
                "Canción"
            ),
            "Canción"
        );
        assert_eq!(tag_title("Canción", None, "Álbum", "Canción"), "Canción");
    }

    #[test]
    fn another_take_is_named_only_when_the_catalog_names_it() {
        let title = |catalog| tag_title("Canción", Some("Radio Edit"), "Álbum", catalog);
        assert_eq!(title("Canción - Radio Edit"), "Canción (Radio Edit)");
        assert_eq!(title(""), "Canción (Radio Edit)");
        assert_eq!(title("Canción"), "Canción");
        assert_eq!(
            tag_title("Canción", Some("Live Remastered"), "Álbum", "Canción"),
            "Canción"
        );
    }

    /// Fallos de título que el gate de entrega ve en un FLAC con `title`.
    fn gate_title_failures(title: &str, catalog: &str) -> Vec<String> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.flac");
        let mut flac = b"fLaC\x80\x00\x00\x22\x10\x00\x10\x00".to_vec();
        flac.extend_from_slice(&[0; 6]);
        flac.extend_from_slice(&[0x0A, 0xC4, 0x42, 0xF0]);
        flac.extend_from_slice(&[0; 20]);
        flac.extend_from_slice(&[0xFF, 0xF8, 0x69, 0x18, 1, 2, 3, 4]);
        std::fs::write(&path, flac).unwrap();
        let meta = FlacMetadata {
            title: title.into(),
            artist: "Artista".into(),
            album: "Álbum".into(),
            ..Default::default()
        };
        apply_flac_tags(&path, &meta).unwrap();
        let expected = ExpectedDelivery {
            title: catalog.into(),
            artist: "Artista".into(),
            album: Some("Álbum".into()),
            ..Default::default()
        };
        verify_delivery(&path, &expected, false, 0.0)
            .err()
            .unwrap_or_default()
            .into_iter()
            .filter(|failure| failure.contains("title"))
            .collect()
    }

    /// El gate lee después lo que decide [`tag_title`]: tiene que aceptarlo.
    #[test]
    fn the_delivery_gate_accepts_every_title_it_writes() {
        assert!(!gate_title_failures("Canción (Live)", "Canción").is_empty());
        for (version, catalog) in [
            ("2009 Remaster", "Canción"),
            ("Digitally Remastered Version", "Canción"),
            ("Radio Edit", "Canción - Radio Edit"),
            ("Radio Edit", "Canción"),
            ("Live", "Canción"),
        ] {
            let title = tag_title("Canción", Some(version), "Álbum", catalog);
            assert_eq!(
                gate_title_failures(&title, catalog),
                Vec::<String>::new(),
                "{version} / {catalog}"
            );
        }
    }
}
