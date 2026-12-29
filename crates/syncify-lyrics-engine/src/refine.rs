//! Lo que el motor le hace a cada respuesta antes de elegir y de entregar
//! (ADR-0027 §3 y §4): coincidencia con la pista pedida, cabeceras fuera, fin de
//! línea y pausas, palabras censuradas y letra prestada para una karaoke.
//!
//! Las reglas viven en `syncify-lyrics-domain`; aquí solo se aplican a las tres
//! copias que lleva una respuesta (líneas, LRC mejorado y texto plano).

use serde_json::Value;
use syncify_lyrics_domain::{
    clean_lyrics_text, close_lines_and_mark_pauses, decode_html_entities, fits_the_audio,
    is_no_lyrics_notice, karaoke_timings_apply, match_percent, repair_word_times,
    restore_censored_words, song_header_lines, strip_lrc_timestamps, without_word_times,
    LyricsResolution, MatchedTrack, VocalLyrics,
};

use crate::native::synced_lines;
use crate::types::LyricsResponse;

/// La canción que se pide a las Fuentes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ProbeTarget<'a> {
    pub artist: &'a str,
    pub title: &'a str,
    pub duration_sec: f64,
    /// Duración de la karaoke que pide prestada la letra; `None` si la pista es
    /// la propia canción.
    pub karaoke_sec: Option<f64>,
}

/// El resultado de búsqueda que mejor coincide con la pista; a igualdad, el que
/// la Fuente puso antes. Las Fuentes mezclan en vivo, versiones y remezclas, así
/// que el primero que encaja por título no siempre es el bueno.
pub(crate) fn best_match<'a>(
    candidates: impl Iterator<Item = &'a Value>,
    describe: fn(&Value) -> MatchedTrack,
    target: &ProbeTarget<'_>,
) -> Option<&'a Value> {
    let mut best: Option<(u8, &Value)> = None;
    for candidate in candidates {
        let found = describe(candidate);
        let percent = match_percent(target.artist, target.title, target.duration_sec, &found)
            .unwrap_or_default();
        if best.is_none_or(|(other, _)| percent > other) {
            best = Some((percent, candidate));
        }
    }
    best.map(|(_, candidate)| candidate)
}

impl LyricsResponse {
    /// Porcentaje de coincidencia con la pista; `None` si la Fuente no dice qué
    /// encontró.
    pub(crate) fn match_with(&self, target: &ProbeTarget<'_>) -> Option<u8> {
        let matched = self.matched.as_ref()?;
        match_percent(target.artist, target.title, target.duration_sec, matched)
    }

    /// La copia más completa del texto, con o sin tiempos.
    pub(crate) fn full_text(&self) -> String {
        if let Some(elrc) = self.elrc_content.as_deref().filter(|e| !e.is_empty()) {
            return elrc.to_string();
        }
        if !self.lines.is_empty() {
            return self
                .lines
                .iter()
                .map(|line| line.words.as_str())
                .collect::<Vec<_>>()
                .join("\n");
        }
        self.plain_lyrics.clone().unwrap_or_default()
    }

    /// Deja la letra como se entrega: sin entidades HTML, cabecera ni créditos, y
    /// con tiempos coherentes con un audio de `duration_sec` (0 si no se sabe).
    /// En una por palabra, además, cierra las líneas y marca las pausas.
    pub(crate) fn refine(&mut self, artist: &str, title: &str, duration_sec: f64) {
        self.lines.sort_by_key(|line| line.start_time_ms);
        for line in &mut self.lines {
            line.words = decode_html_entities(&line.words);
        }
        let texts: Vec<&str> = self.lines.iter().map(|line| line.words.as_str()).collect();
        let header = song_header_lines(&texts, title, artist);
        let mut header = header.into_iter();
        self.lines
            .retain(|line| !header.next().unwrap_or(false) && !is_no_lyrics_notice(&line.words));

        self.repair_word_times(artist, title);
        let line_ends: Vec<(i64, i64)> = self
            .lines
            .iter()
            .filter_map(|line| Some((line.start_time_ms, line.end_time_ms?)))
            .collect();
        self.elrc_content = self
            .elrc_content
            .take()
            .map(|elrc| {
                close_lines_and_mark_pauses(&clean_lyrics_text(&elrc, title, artist), &line_ends)
            })
            .filter(|elrc| !elrc.trim().is_empty());
        self.plain_lyrics = self
            .plain_lyrics
            .take()
            .map(|plain| clean_lyrics_text(&plain, title, artist))
            .filter(|plain| !plain.trim().is_empty());

        // Con marcas más allá del final, los tiempos son de otra grabación: queda
        // el texto, y cualquier otra Fuente con tiempos buenos le gana.
        let last_start = self.lines.iter().map(|line| line.start_time_ms).max();
        if last_start.is_some_and(|last| !fits_the_audio(last, duration_sec)) {
            tracing::info!(
                source = %self.source,
                "[LyricsRefine] Timestamps run past the end of the audio; keeping only the text"
            );
            self.drop_times();
        }
    }

    /// Quita los tiempos de las líneas con palabras fuera de orden; si son
    /// muchas, la letra pasa a ser por línea y compite como tal.
    fn repair_word_times(&mut self, artist: &str, title: &str) {
        let vocals = self.vocals.as_mut().map(|vocals| {
            let check = vocals.clean(title, artist);
            (check, vocals.to_elrc())
        });
        let check = match (vocals, self.elrc_content.as_mut()) {
            (Some((check, elrc)), _) => {
                if check.broken > 0 {
                    self.elrc_content = elrc;
                }
                check
            }
            (None, Some(elrc)) => {
                let (repaired, check) = repair_word_times(elrc);
                *elrc = repaired;
                check
            }
            (None, None) => return,
        };
        if !check.is_unreliable() {
            return;
        }
        tracing::info!(
            source = %self.source,
            broken = check.broken,
            timed = check.timed,
            "[LyricsRefine] Word times out of order; keeping line times only"
        );
        if let Some(elrc) = self.elrc_content.take().filter(|_| self.lines.is_empty()) {
            let by_line = clean_lyrics_text(&without_word_times(&elrc), title, artist);
            self.lines = synced_lines(&by_line)
                .map(|(lines, _)| lines)
                .unwrap_or_default();
        }
        self.sync_type = "LINE_SYNCED".to_string();
    }

    /// Restaura las palabras tapadas con lo que digan las demás letras.
    pub(crate) fn restore_censored(&mut self, references: &[&str]) {
        if references.is_empty() {
            return;
        }
        if let Some(elrc) = self.elrc_content.as_mut() {
            *elrc = restore_censored_words(elrc, references);
        }
        if let Some(plain) = self.plain_lyrics.as_mut() {
            *plain = restore_censored_words(plain, references);
        }
        // Las líneas juntas, para que el contexto cruce de una a otra.
        let joined = self
            .lines
            .iter()
            .map(|line| line.words.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let restored = restore_censored_words(&joined, references);
        if restored != joined && restored.split('\n').count() == self.lines.len() {
            for (line, words) in self.lines.iter_mut().zip(restored.split('\n')) {
                line.words = words.to_string();
            }
        }
        if let Some(vocals) = self.vocals.as_mut() {
            vocals.restore_censored(references);
        }
    }

    /// Una karaoke toma la letra de la original: con sus tiempos solo si las dos
    /// duran lo mismo; si no, sin tiempos.
    pub(crate) fn lend_to_karaoke(&mut self, track_sec: f64) {
        let original_sec = self.matched.as_ref().and_then(|m| m.duration_sec);
        if !karaoke_timings_apply(track_sec, original_sec) {
            self.drop_times();
        }
    }

    /// Deja solo el texto.
    fn drop_times(&mut self) {
        // Sin tiempos no hay TTML, y con él se iría el crédito que la Fuente
        // obliga a mostrar: esa letra no se presta.
        if self.vocals.take().is_some_and(|v| v.credit.is_some()) {
            self.lines.clear();
            self.elrc_content = None;
            self.plain_lyrics = None;
            return;
        }
        let plain = self
            .plain_lyrics
            .take()
            .unwrap_or_else(|| strip_lrc_timestamps(&self.full_text()));
        // `[offset:…]` solo sirve con tiempos: aquí se leería como un verso, y
        // sola haría pasar por letra una respuesta vacía.
        let plain = plain
            .lines()
            .filter(|line| !line.trim().to_lowercase().starts_with("[offset:"))
            .collect::<Vec<_>>()
            .join("\n");
        self.plain_lyrics = Some(plain).filter(|plain| !plain.trim().is_empty());
        self.lines.clear();
        self.elrc_content = None;
        self.sync_type = "UNSYNCED".to_string();
    }
}

/// Lo mismo que [`LyricsResponse::restore_censored`] sobre una resolución ya
/// entregada, para cruzarla con la letra propia del servicio.
pub(crate) fn restore_censored_resolution(resolution: &mut LyricsResolution, reference: &str) {
    for text in [&mut resolution.synced_content, &mut resolution.plain_text]
        .into_iter()
        .flatten()
    {
        *text = restore_censored_words(text, &[reference]);
    }
    if let Some(mut vocals) = resolution
        .vocal_ttml
        .as_deref()
        .and_then(|ttml| VocalLyrics::parse_ttml(ttml).ok())
    {
        vocals.restore_censored(&[reference]);
        resolution.vocal_ttml = Some(vocals.to_ttml());
    }
    let joined = resolution
        .lines
        .iter()
        .map(|line| line.words.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let restored = restore_censored_words(&joined, &[reference]);
    if restored != joined && restored.split('\n').count() == resolution.lines.len() {
        for (line, words) in resolution.lines.iter_mut().zip(restored.split('\n')) {
            line.words = words.to_string();
        }
    }
}
