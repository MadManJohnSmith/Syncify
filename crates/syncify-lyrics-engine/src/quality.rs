//! Calidad de sincronía y plan de sondeo de la cascada automática (#792).
//!
//! La cascada ya no se detiene en el primer resultado que alcanza
//! `min_sync_level`: persigue la mejor calidad (sílaba > palabra > línea >
//! plano). Para no pagar todas las Fuentes en cada pista:
//!
//! 1. el plan sondea primero las Fuentes que pueden entregar más calidad y,
//!    dentro de un mismo nivel, por prioridad de usuario;
//! 2. una Fuente se salta cuando ya no puede mejorar lo que se tiene: ni su
//!    nivel máximo supera al mejor candidato, ni empata con algo a su favor;
//! 3. entre candidatos del mismo nivel gana la mejor coincidencia con la pista;
//!    después la que distingue voces y coros (ADR-0030); después la explícita
//!    sobre la censurada; al final, la prioridad de usuario (ADR-0027 §4.1). Una coincidencia dudosa pierde contra cualquier fiable,
//!    aunque tenga mejor sincronía: es probable que sea otra canción.
//!
//! El módulo es puro: no hace E/S ni conoce HTTP.

use std::cmp::Reverse;

use syncify_lyrics_domain::{SyncLevel, Wording, EXACT_MATCH_PERCENT, TRUSTED_MATCH_PERCENT};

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
        "apple_music_ttml" | "ultrastar" | "spotify_color" | "lyricsplus" | "unison" | "kugou"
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
        "lyricsplus" | "unison" | "spotify_color" | "kugou" | "netease_synced"
    )
}

/// Fuentes que distinguen cantantes y coros (ADR-0030).
pub fn source_has_vocal_roles(provider_id: &str) -> bool {
    matches!(provider_id, "lyricsplus" | "unison")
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

/// Todo lo que decide entre dos candidatos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CandidateScore {
    pub quality: SyncQuality,
    /// Coincidencia con la pista pedida; `None` si la Fuente no dice qué encontró,
    /// y entonces no cuenta en contra.
    pub match_percent: Option<u8>,
    /// Distingue cantantes o coros: gana a igual calidad de sincronía.
    pub vocal_roles: bool,
    pub wording: Wording,
    /// Prioridad de usuario: menor gana.
    pub priority: i64,
}

impl CandidateScore {
    fn matches_at_least(&self, percent: u8) -> bool {
        self.match_percent.is_none_or(|found| found >= percent)
    }

    /// Es la canción pedida con seguridad suficiente para no buscar otra.
    pub fn is_trusted(&self) -> bool {
        self.matches_at_least(TRUSTED_MATCH_PERCENT)
    }

    /// Dos coincidencias exactas empatan aunque difieran en un par de puntos: si
    /// no, una errata en el título pesaría más que la censura o la prioridad.
    pub fn is_exact(&self) -> bool {
        self.matches_at_least(EXACT_MATCH_PERCENT)
    }

    fn rank(&self) -> (bool, SyncQuality, bool, bool, Wording, Reverse<i64>) {
        (
            self.is_trusted(),
            self.quality,
            self.is_exact(),
            self.vocal_roles,
            self.wording,
            Reverse(self.priority),
        )
    }
}

/// Candidatos vistos, con el mejor siempre localizado. Guarda también los demás:
/// si la elegida trae palabras tapadas, son las que pueden decirlas.
#[derive(Debug)]
pub struct QualitySelection<T> {
    /// Ordenados del mejor al peor; a igualdad total, por orden de llegada.
    candidates: Vec<(CandidateScore, T)>,
}

impl<T> Default for QualitySelection<T> {
    fn default() -> Self {
        Self {
            candidates: Vec::new(),
        }
    }
}

impl<T> QualitySelection<T> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn offer(&mut self, score: CandidateScore, value: T) {
        let at = self
            .candidates
            .partition_point(|(other, _)| other.rank() >= score.rank());
        self.candidates.insert(at, (score, value));
    }

    /// Si una Fuente con ese nivel máximo y prioridad aún podría desplazar al
    /// mejor candidato. Sin candidato, o con uno dudoso, toda Fuente puede.
    pub fn can_improve(&self, source_best: SyncQuality, priority: i64) -> bool {
        self.best_score().is_none_or(|best| {
            !best.is_trusted()
                || source_best > best.quality
                || (source_best == best.quality
                    && (!best.is_exact()
                        || best.wording == Wording::Censored
                        || priority < best.priority))
        })
    }

    /// Si una Fuente que distingue voces aún podría dar esta misma calidad con
    /// ellas. [`Self::can_improve`] no lo mira: compara sincronía y prioridad.
    pub fn can_add_roles(&self, provider_id: &str) -> bool {
        source_has_vocal_roles(provider_id)
            && self.best_score().is_some_and(|best| {
                !best.vocal_roles && source_best_quality(provider_id) >= best.quality
            })
    }

    pub fn best_score(&self) -> Option<CandidateScore> {
        self.candidates.first().map(|(score, _)| *score)
    }

    /// El mejor candidato y los demás, del mejor al peor.
    pub fn best_and_rest(&self) -> Option<(&T, impl Iterator<Item = &T>)> {
        let (best, rest) = self.candidates.split_first()?;
        Some((&best.1, rest.iter().map(|(_, value)| value)))
    }

    pub fn finish(self) -> Option<T> {
        self.candidates.into_iter().next().map(|(_, value)| value)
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

    fn score(quality: SyncQuality, priority: i64) -> CandidateScore {
        CandidateScore {
            quality,
            match_percent: Some(100),
            vocal_roles: false,
            wording: Wording::Neutral,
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
            ("unison", Syllable),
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
        selection.offer(score(SyncQuality::Line, 1), "lrclib");
        selection.offer(score(SyncQuality::Syllable, 99), "ultrastar");
        assert_eq!(
            selection.best_score().map(|best| best.quality),
            Some(SyncQuality::Syllable)
        );
        assert_eq!(selection.finish(), Some("ultrastar"));
    }

    #[test]
    fn equal_quality_goes_to_the_better_user_priority_regardless_of_offer_order() {
        let mut selection = QualitySelection::new();
        selection.offer(score(SyncQuality::Line, 3), "netease");
        selection.offer(score(SyncQuality::Line, 2), "lrclib");
        selection.offer(score(SyncQuality::Line, 9), "qq");
        assert_eq!(selection.finish(), Some("lrclib"));
    }

    #[test]
    fn can_improve_skips_only_sources_that_cannot_displace_the_best() {
        let mut selection = QualitySelection::new();
        assert!(selection.can_improve(SyncQuality::Plain, 100));

        selection.offer(score(SyncQuality::Word, 8), "kugou");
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
        selection.offer(score(SyncQuality::Syllable, 5), "spotify");
        // Las Fuentes de sílaba restantes van detrás en el plan: peor prioridad.
        assert!(!selection.can_improve(SyncQuality::Syllable, 7));
        assert!(!selection.can_improve(SyncQuality::Word, 1));
        assert!(!selection.can_improve(SyncQuality::Line, 1));
    }

    /// Elige entre candidatos ofrecidos en los dos órdenes: el resultado no puede
    /// depender de quién respondió antes.
    fn winner(
        a: (CandidateScore, &'static str),
        b: (CandidateScore, &'static str),
    ) -> &'static str {
        let pick = |first: (CandidateScore, &'static str),
                    second: (CandidateScore, &'static str)| {
            let mut selection = QualitySelection::new();
            selection.offer(first.0, first.1);
            selection.offer(second.0, second.1);
            selection.finish().unwrap()
        };
        let forward = pick(a, b);
        assert_eq!(forward, pick(b, a));
        forward
    }

    #[test]
    fn quality_then_match_then_wording_then_priority() {
        use SyncQuality::*;
        let base = score(Line, 5);

        // Calidad por encima de coincidencia exacta y de explícita.
        let finer = CandidateScore {
            quality: Syllable,
            match_percent: Some(75),
            vocal_roles: false,
            wording: Wording::Censored,
            priority: 9,
        };
        let explicit = CandidateScore {
            wording: Wording::Explicit,
            priority: 1,
            ..base
        };
        assert_eq!(winner((finer, "fina"), (explicit, "explicita")), "fina");

        // A igual calidad, la que mejor coincide aunque la otra sea explícita.
        let loose = CandidateScore {
            match_percent: Some(80),
            ..explicit
        };
        assert_eq!(winner((base, "exacta"), (loose, "explicita")), "exacta");

        // A igual calidad y coincidencia, la explícita aunque tenga peor prioridad.
        let explicit_last = CandidateScore {
            match_percent: Some(92),
            wording: Wording::Explicit,
            priority: 9,
            ..base
        };
        assert_eq!(
            winner((base, "neutra"), (explicit_last, "explicita")),
            "explicita"
        );
        let censored = CandidateScore {
            wording: Wording::Censored,
            priority: 1,
            ..base
        };
        assert_eq!(winner((censored, "tapada"), (base, "neutra")), "neutra");

        // Y al final, la prioridad.
        assert_eq!(
            winner((base, "quinta"), (score(Line, 2), "segunda")),
            "segunda"
        );
    }

    #[test]
    fn a_doubtful_match_loses_to_any_trusted_one() {
        let doubtful = CandidateScore {
            match_percent: Some(60),
            ..score(SyncQuality::Syllable, 1)
        };
        let trusted = CandidateScore {
            match_percent: Some(95),
            ..score(SyncQuality::Plain, 9)
        };
        assert_eq!(
            winner((doubtful, "otra"), (trusted, "la misma")),
            "la misma"
        );

        let mut selection = QualitySelection::new();
        selection.offer(doubtful, "otra");
        assert!(selection.can_improve(SyncQuality::Plain, 99));
        assert_eq!(selection.finish(), Some("otra"), "peor es no tener ninguna");
    }

    #[test]
    fn an_unknown_match_does_not_count_against_the_source() {
        let unknown = CandidateScore {
            match_percent: None,
            ..score(SyncQuality::Syllable, 1)
        };
        assert_eq!(
            winner(
                (unknown, "sin datos"),
                (score(SyncQuality::Syllable, 2), "exacta")
            ),
            "sin datos"
        );
    }

    #[test]
    fn a_censored_or_loose_best_keeps_equal_sources_in_play() {
        for best in [
            CandidateScore {
                wording: Wording::Censored,
                ..score(SyncQuality::Word, 1)
            },
            CandidateScore {
                match_percent: Some(80),
                ..score(SyncQuality::Word, 1)
            },
        ] {
            let mut selection = QualitySelection::new();
            selection.offer(best, "x");
            assert!(selection.can_improve(SyncQuality::Word, 9));
            assert!(!selection.can_improve(SyncQuality::Line, 1));
        }
    }
}
