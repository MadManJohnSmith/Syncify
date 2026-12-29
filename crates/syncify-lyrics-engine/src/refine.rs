//! Lo que el motor le hace a cada respuesta antes de elegir y de entregar
//! (ADR-0027 §3 y §4): coincidencia con la pista pedida, cabeceras fuera, fin de
//! línea y pausas, palabras censuradas y letra prestada para una karaoke.
//!
//! Las reglas viven en `syncify-lyrics-domain`; aquí solo se aplican a las tres
//! copias que lleva una respuesta (líneas, LRC mejorado y texto plano).

use serde_json::Value;
use syncify_lyrics_domain::{
    close_lines_and_mark_pauses, is_no_lyrics_notice, karaoke_timings_apply, match_percent,
    restore_censored_words, song_header_lines, strip_lrc_timestamps, strip_song_header,
    LyricsResolution, MatchedTrack, VocalLyrics,
};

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

    /// Quita la cabecera y, en una letra por palabra, cierra las líneas y marca
    /// las pausas.
    pub(crate) fn refine(&mut self, artist: &str, title: &str) {
        let texts: Vec<&str> = self.lines.iter().map(|line| line.words.as_str()).collect();
        let header = song_header_lines(&texts, title, artist);
        let mut header = header.into_iter();
        self.lines
            .retain(|line| !header.next().unwrap_or(false) && !is_no_lyrics_notice(&line.words));

        let line_ends: Vec<(i64, i64)> = self
            .lines
            .iter()
            .filter_map(|line| Some((line.start_time_ms, line.end_time_ms?)))
            .collect();
        self.elrc_content = self
            .elrc_content
            .take()
            .map(|elrc| {
                close_lines_and_mark_pauses(&strip_song_header(&elrc, title, artist), &line_ends)
            })
            .filter(|elrc| !elrc.trim().is_empty());
        self.plain_lyrics = self
            .plain_lyrics
            .take()
            .map(|plain| strip_song_header(&plain, title, artist))
            .filter(|plain| !plain.trim().is_empty());
        if let Some(vocals) = self.vocals.as_mut() {
            vocals.strip_header(title, artist);
        }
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
        if karaoke_timings_apply(track_sec, original_sec) {
            return;
        }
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
