//! Calidad de sincronía y plan de sondeo de la cascada automática (#792).
//!
//! La cascada ya no se detiene en el primer resultado que alcanza
//! `min_sync_level`: persigue la mejor calidad (sílaba > palabra > línea >
//! plano). Para no pagar todas las Fuentes en cada pista:
//!
//! 1. el plan sondea primero las Fuentes que pueden entregar más calidad y,
//!    dentro de un mismo nivel, por prioridad de usuario;
//! 2. una Fuente se salta cuando ya no puede mejorar lo que se tiene: ni su
//!    nivel máximo supera al mejor candidato, ni empata con mejor prioridad;
//! 3. entre candidatos del mismo nivel gana la mejor prioridad de usuario.
//!
//! El módulo es puro: no hace E/S ni conoce HTTP.

use syncify_lyrics_domain::SyncLevel;

use crate::config::LyricsSourceSetting;

/// Calidad de sincronía con sílaba como nivel más fino. `SyncLevel` del
/// dominio agrupa palabra y sílaba (ambas son ELRC); aquí se separan porque el
/// plan de sondeo las ordena distinto.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SyncQuality {
    Plain,
    Line,
    Word,
    Syllable,
}

/// Nivel máximo que una Fuente puede entregar. Es una propiedad de la Fuente,
/// no de la respuesta: la conversión TTML → ELRC no conserva las fronteras de
/// sílaba, así que no se puede deducir del contenido.
///
/// `lyricsplus` agrega Apple Music, Spotify, Deezer, QQ y Musixmatch; `spotify_color`,
/// `kugou` y `netease_synced` (vía `yrc`) también pueden entregar marcas por sílaba.
/// En todas ellas el nivel real se detecta en el payload (`KARAOKE_SYLLABLE_SYNCED`):
/// un payload de palabra no detiene la cascada mientras quede otra fuente de sílaba.
pub fn source_best_quality(provider_id: &str) -> SyncQuality {
    match provider_id {
        "apple_music_ttml" | "ultrastar" | "spotify_color" | "lyricsplus" | "kugou"
        | "netease_synced" => SyncQuality::Syllable,
        "musixmatch_richsync" | "qqmusic" => SyncQuality::Word,
        "lrclib_synced" => SyncQuality::Line,
        _ => SyncQuality::Plain,
    }
}

/// Fuentes cuyo payload dice por sí mismo si es de sílaba: su techo es sílaba
/// pero un payload de palabra sigue siendo de palabra.
fn detects_syllables_in_payload(provider_id: &str) -> bool {
    matches!(
        provider_id,
        "lyricsplus" | "spotify_color" | "kugou" | "netease_synced"
    )
}

/// `true` si dos tokens consecutivos de una línea van pegados, sin espacio
/// entre ellos (`es`+`press`+`o`): el token parte una palabra, es decir, la
/// letra está sincronizada por sílaba. Solo cuenta el pegado de letra con
/// letra: un signo suelto (`(`, `,`, `'t`) no es una sílaba.
pub(crate) fn tokens_split_words<'a>(tokens: impl IntoIterator<Item = &'a str>) -> bool {
    let mut previous: Option<&str> = None;
    for token in tokens {
        if let Some(before) = previous {
            let glued = before
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric)
                && token.chars().next().is_some_and(char::is_alphanumeric);
            if glued {
                return true;
            }
        }
        previous = Some(token);
    }
    false
}

/// Calidad de lo que la Fuente entregó. Un payload de palabra de una Fuente
/// de sílaba es de sílaba; el resto conserva el nivel del payload.
///
/// `syllable_marked` es lo que dice el propio payload: las Fuentes que lo
/// detectan solo suben a sílaba con la marca.
pub fn delivered_quality(
    provider_id: &str,
    payload: SyncLevel,
    syllable_marked: bool,
) -> SyncQuality {
    match payload {
        SyncLevel::Word if syllable_marked => SyncQuality::Syllable,
        SyncLevel::Word if detects_syllables_in_payload(provider_id) => SyncQuality::Word,
        SyncLevel::Word if source_best_quality(provider_id) == SyncQuality::Syllable => {
            SyncQuality::Syllable
        }
        SyncLevel::Word => SyncQuality::Word,
        SyncLevel::Line => SyncQuality::Line,
        SyncLevel::Plain => SyncQuality::Plain,
    }
}

/// Orden de sondeo: mejor nivel máximo primero y, dentro de un nivel, la
/// prioridad de usuario (con el id como desempate determinista).
pub fn plan_probe_order(mut sources: Vec<LyricsSourceSetting>) -> Vec<LyricsSourceSetting> {
    sources.sort_by(|a, b| {
        source_best_quality(&b.provider_id)
            .cmp(&source_best_quality(&a.provider_id))
            .then_with(|| a.priority.cmp(&b.priority))
            .then_with(|| a.provider_id.cmp(&b.provider_id))
    });
    sources
}

/// Mejor candidato visto: calidad primero, prioridad de usuario como desempate.
#[derive(Debug)]
pub struct QualitySelection<T> {
    best: Option<Ranked<T>>,
}

#[derive(Debug)]
struct Ranked<T> {
    quality: SyncQuality,
    priority: i64,
    value: T,
}

impl<T> Default for QualitySelection<T> {
    fn default() -> Self {
        Self { best: None }
    }
}

impl<T> QualitySelection<T> {
    pub fn new() -> Self {
        Self::default()
    }

    /// Ofrece el candidato de una Fuente; solo reemplaza al actual si es de
    /// mejor calidad o, a igual calidad, de mejor prioridad (número menor).
    pub fn offer(&mut self, quality: SyncQuality, priority: i64, value: T) {
        let replaces = match &self.best {
            None => true,
            Some(best) => {
                quality > best.quality || (quality == best.quality && priority < best.priority)
            }
        };
        if replaces {
            self.best = Some(Ranked {
                quality,
                priority,
                value,
            });
        }
    }

    /// Si una Fuente con ese nivel máximo y prioridad aún podría desplazar al
    /// mejor candidato. Sin candidato, toda Fuente puede aportar.
    pub fn can_improve(&self, source_best: SyncQuality, priority: i64) -> bool {
        match &self.best {
            None => true,
            Some(best) => {
                source_best > best.quality
                    || (source_best == best.quality && priority < best.priority)
            }
        }
    }

    pub fn best_quality(&self) -> Option<SyncQuality> {
        self.best.as_ref().map(|best| best.quality)
    }

    pub fn finish(self) -> Option<T> {
        self.best.map(|best| best.value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn setting(provider_id: &str, priority: i64) -> LyricsSourceSetting {
        LyricsSourceSetting {
            provider_id: provider_id.to_string(),
            enabled: true,
            priority,
        }
    }

    fn ids(sources: &[LyricsSourceSetting]) -> Vec<&str> {
        sources.iter().map(|s| s.provider_id.as_str()).collect()
    }

    #[test]
    fn quality_orders_syllable_over_word_over_line_over_plain() {
        assert!(SyncQuality::Syllable > SyncQuality::Word);
        assert!(SyncQuality::Word > SyncQuality::Line);
        assert!(SyncQuality::Line > SyncQuality::Plain);
    }

    #[test]
    fn every_catalog_source_has_a_declared_ceiling() {
        use SyncQuality::*;
        let expected = [
            ("apple_music_ttml", Syllable),
            ("spotify_color", Syllable),
            ("ultrastar", Syllable),
            ("musixmatch_richsync", Word),
            ("kugou", Syllable),
            ("lyricsplus", Syllable),
            ("qqmusic", Word),
            ("netease_synced", Syllable),
            ("lrclib_synced", Line),
            ("musixmatch_plain", Plain),
            ("lrclib_plain", Plain),
            ("tekstowo_plain", Plain),
        ];
        assert_eq!(expected.len(), crate::config::LYRICS_SOURCE_IDS.len());
        for (id, quality) in expected {
            assert!(crate::config::LYRICS_SOURCE_IDS.contains(&id), "{id}");
            assert_eq!(source_best_quality(id), quality, "{id}");
        }
        assert_eq!(source_best_quality("desconocida"), Plain);
    }

    #[test]
    fn delivered_quality_promotes_word_payloads_of_syllable_sources_only() {
        assert_eq!(
            delivered_quality("ultrastar", SyncLevel::Word, false),
            SyncQuality::Syllable
        );
        assert_eq!(
            delivered_quality("kugou", SyncLevel::Word, false),
            SyncQuality::Word
        );
        assert_eq!(
            delivered_quality("kugou", SyncLevel::Word, true),
            SyncQuality::Syllable
        );
        assert_eq!(
            delivered_quality("spotify_color", SyncLevel::Word, false),
            SyncQuality::Word
        );
        assert_eq!(
            delivered_quality("netease_synced", SyncLevel::Word, true),
            SyncQuality::Syllable
        );
        // Una fuente de sílaba que solo entrega línea no sube de nivel.
        assert_eq!(
            delivered_quality("spotify_color", SyncLevel::Line, false),
            SyncQuality::Line
        );
        assert_eq!(
            delivered_quality("lrclib_plain", SyncLevel::Plain, false),
            SyncQuality::Plain
        );
    }

    #[test]
    fn lyricsplus_is_syllable_only_when_its_payload_says_so() {
        // Techo de sílaba, pero un payload de palabra de LyricsPlus (Deezer,
        // Musixmatch…) sigue siendo de palabra (#818).
        assert_eq!(
            delivered_quality("lyricsplus", SyncLevel::Word, true),
            SyncQuality::Syllable
        );
        assert_eq!(
            delivered_quality("lyricsplus", SyncLevel::Word, false),
            SyncQuality::Word
        );
        assert_eq!(
            delivered_quality("lyricsplus", SyncLevel::Line, false),
            SyncQuality::Line
        );
    }

    #[test]
    fn plan_puts_finer_sources_first_and_keeps_user_priority_within_a_level() {
        // Prioridades de la BD del dueño: LRCLIB 2 y NetEase 3 por delante de
        // todo lo demás, que es justo lo que tapaba a las fuentes de palabra.
        let planned = plan_probe_order(vec![
            setting("lrclib_synced", 2),
            setting("netease_synced", 3),
            setting("spotify_color", 5),
            setting("musixmatch_richsync", 6),
            setting("ultrastar", 7),
            setting("kugou", 8),
            setting("qqmusic", 9),
            setting("lyricsplus", 10),
            setting("musixmatch_plain", 11),
            setting("lrclib_plain", 12),
        ]);
        assert_eq!(
            ids(&planned),
            [
                "netease_synced",
                "spotify_color",
                "ultrastar",
                "kugou",
                "lyricsplus",
                "musixmatch_richsync",
                "qqmusic",
                "lrclib_synced",
                "musixmatch_plain",
                "lrclib_plain",
            ]
        );
    }

    #[test]
    fn plan_breaks_equal_priority_by_provider_id() {
        let planned = plan_probe_order(vec![setting("qqmusic", 1), setting("kugou", 1)]);
        assert_eq!(ids(&planned), ["kugou", "qqmusic"]);
    }

    #[test]
    fn a_higher_priority_line_never_beats_a_lower_priority_syllable() {
        let mut selection = QualitySelection::new();
        selection.offer(SyncQuality::Line, 1, "lrclib");
        selection.offer(SyncQuality::Syllable, 99, "ultrastar");
        assert_eq!(selection.best_quality(), Some(SyncQuality::Syllable));
        assert_eq!(selection.finish(), Some("ultrastar"));
    }

    #[test]
    fn equal_quality_goes_to_the_better_user_priority_regardless_of_offer_order() {
        let mut selection = QualitySelection::new();
        selection.offer(SyncQuality::Line, 3, "netease");
        selection.offer(SyncQuality::Line, 2, "lrclib");
        selection.offer(SyncQuality::Line, 9, "qq");
        assert_eq!(selection.finish(), Some("lrclib"));
    }

    #[test]
    fn can_improve_skips_only_sources_that_cannot_displace_the_best() {
        let mut selection = QualitySelection::new();
        assert!(selection.can_improve(SyncQuality::Plain, 100));

        selection.offer(SyncQuality::Word, 8, "kugou");
        // Mismo nivel y peor prioridad: solo empataría y perdería.
        assert!(!selection.can_improve(SyncQuality::Word, 9));
        assert!(!selection.can_improve(SyncQuality::Word, 8));
        // Mismo nivel y mejor prioridad: podría ganar el desempate.
        assert!(selection.can_improve(SyncQuality::Word, 6));
        // Techo inferior: nunca mejora.
        assert!(!selection.can_improve(SyncQuality::Line, 1));
        // Techo superior: siempre merece el sondeo.
        assert!(selection.can_improve(SyncQuality::Syllable, 99));
    }

    #[test]
    fn nothing_improves_a_syllable_found_from_the_best_ranked_syllable_source() {
        let mut selection = QualitySelection::new();
        selection.offer(SyncQuality::Syllable, 5, "spotify");
        // Las Fuentes de sílaba restantes van detrás en el plan: peor prioridad.
        assert!(!selection.can_improve(SyncQuality::Syllable, 7));
        assert!(!selection.can_improve(SyncQuality::Word, 1));
        assert!(!selection.can_improve(SyncQuality::Line, 1));
    }
}
