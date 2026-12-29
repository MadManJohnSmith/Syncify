//! Cliente del motor: construcción inyectada (cliente HTTP + hooks),
//! política de fuentes y orquestación de la cascada de resolución.

use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use futures::stream::{FuturesUnordered, StreamExt};
use reqwest::Client;
use tokio::sync::Mutex as TokioMutex;
use tracing::debug;

use crate::config::{
    unavailable_source_reason, LyricsEngineConfig, LyricsSourceSetting, LYRICS_SOURCE_IDS,
};
use crate::failures::{
    classify_source_error, redact_failure_detail, LyricsCascadeReport, LyricsFailureKind,
    LyricsResolutionReport, LyricsSourceFailure,
};
use crate::hooks::EngineHooks;
use crate::quality::{
    delivered_quality, plan_probe_order, source_best_quality, CandidateScore, QualitySelection,
    SyncQuality,
};
use crate::refine::ProbeTarget;
use crate::sources::musixmatch::MxmToken;
use crate::types::{LyricsResponse, ReleaseHints};
use syncify_lyrics_domain::{
    censored_word_count, detect_language_heuristic, lyrics_query, ms_to_lrc_timestamp,
    restore_censored_words, wording, LyricsResolution, RecordingKind, SyncLevel, Wording,
    INSTRUMENTAL_PAUSE_MS, KARAOKE_SYLLABLE_SYNC_FORMAT, MIN_MATCH_PERCENT,
};

/// Límites de una cascada automática: la calidad cuesta peticiones, así que el
/// recorrido tiene presupuesto total y tope por Fuente. Al agotarse el
/// presupuesto se devuelve el mejor candidato visto.
#[derive(Debug, Clone, Copy)]
pub(crate) struct CascadeLimits {
    pub budget: Duration,
    pub per_source: Duration,
}

pub(crate) const CASCADE_LIMITS: CascadeLimits = CascadeLimits {
    budget: Duration::from_secs(45),
    per_source: Duration::from_secs(20),
};

/// Límites de una carrera (la pista que está sonando): todas las Fuentes a la
/// vez y, con el primer candidato en la mano, solo un margen corto para que
/// llegue uno mejor.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RaceLimits {
    pub budget: Duration,
    /// Margen tras la primera letra sincronizada.
    pub settle_synced: Duration,
    /// Margen mientras solo hay texto plano.
    pub settle_plain: Duration,
}

pub(crate) const RACE_LIMITS: RaceLimits = RaceLimits {
    budget: Duration::from_secs(15),
    settle_synced: Duration::from_millis(1200),
    settle_plain: Duration::from_secs(4),
};

/// Motivo de una resolución que no buscó letra porque la pista no la tiene.
const INSTRUMENTAL_TRACK: &str = "Instrumental track: no lyrics to look for";

/// Cómo recorre el cliente las Fuentes activas.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ProbeMode {
    /// Una tras otra: descargas y barridos, donde manda la calidad.
    #[default]
    Cascade,
    /// Todas a la vez: reproducción, donde manda el tiempo hasta la letra.
    Race,
}

/// Credenciales guardadas por el usuario en la BD para las Fuentes de letras.
/// Precedencia: valor guardado > variable de entorno.
#[derive(Clone, Default)]
pub struct LyricsSourceCredentials {
    pub spotify_sp_dc: Option<String>,
    pub musixmatch_usertoken: Option<String>,
}

impl std::fmt::Debug for LyricsSourceCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LyricsSourceCredentials")
            .field(
                "spotify_sp_dc",
                &self.spotify_sp_dc.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "musixmatch_usertoken",
                &self.musixmatch_usertoken.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

fn non_empty_trimmed(value: Option<String>) -> Option<String> {
    value
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Lyrics client with caching + Musixmatch token management + Spotify Color Lyrics direct access
pub struct LyricsClient {
    // Campos compartidos con los módulos de fuente: el struct vive aquí pero
    // cada Fuente accede al cliente HTTP, hooks y tokens por `pub(crate)`.
    pub(crate) client: Client,
    pub(crate) hooks: Arc<dyn EngineHooks>,
    pub(crate) mxm_user_token: Option<String>,
    pub(crate) mxm_token: TokioMutex<Option<MxmToken>>,
    pub(crate) spotify_sp_dc: TokioMutex<Option<String>>,
    pub(crate) spotify_access_token: TokioMutex<Option<(String, Instant)>>,
    pub(crate) config: RwLock<LyricsEngineConfig>,
    probe_mode: ProbeMode,
}

impl LyricsClient {
    /// Motor con cliente HTTP y hooks de infraestructura inyectados por la
    /// fachada (`src-tauri`): limitador global y token de Apple Music.
    pub fn with_parts(client: Client, hooks: Arc<dyn EngineHooks>) -> Self {
        Self::with_parts_config_and_credentials(
            client,
            hooks,
            LyricsEngineConfig::default(),
            LyricsSourceCredentials::default(),
        )
    }

    /// Como `with_parts`, con la configuración persistida por el núcleo.
    pub fn with_parts_and_config(
        client: Client,
        hooks: Arc<dyn EngineHooks>,
        config: LyricsEngineConfig,
    ) -> Self {
        Self::with_parts_config_and_credentials(
            client,
            hooks,
            config,
            LyricsSourceCredentials::default(),
        )
    }

    /// Como `with_parts_and_config`, inyectando credenciales guardadas en la BD
    /// con precedencia «guardada > entorno».
    pub fn with_parts_config_and_credentials(
        client: Client,
        hooks: Arc<dyn EngineHooks>,
        config: LyricsEngineConfig,
        credentials: LyricsSourceCredentials,
    ) -> Self {
        let sp_dc = non_empty_trimmed(credentials.spotify_sp_dc)
            .or_else(|| non_empty_trimmed(std::env::var("SPOTIFY_SP_DC").ok()));
        let mxm_user_token = non_empty_trimmed(credentials.musixmatch_usertoken);
        Self {
            client,
            hooks,
            mxm_user_token,
            mxm_token: TokioMutex::new(None),
            spotify_sp_dc: TokioMutex::new(sp_dc),
            spotify_access_token: TokioMutex::new(None),
            config: RwLock::new(config),
            probe_mode: ProbeMode::default(),
        }
    }

    /// Para la pista que suena: consulta las Fuentes a la vez y responde en
    /// cuanto hay una letra buena, en vez de recorrerlas de una en una.
    pub fn racing(mut self) -> Self {
        self.probe_mode = ProbeMode::Race;
        self
    }

    pub fn config(&self) -> LyricsEngineConfig {
        self.config.read().map(|c| c.clone()).unwrap_or_default()
    }

    /// Source policy shared by interactive search and automatic downloads.
    /// Las Fuentes fuera de servicio (`UNAVAILABLE_SOURCES`) nunca se contactan.
    pub(crate) fn ordered_sources(&self) -> Vec<LyricsSourceSetting> {
        let mut sources = self.config().sources;
        sources.retain(|s| {
            s.enabled
                && LYRICS_SOURCE_IDS.contains(&s.provider_id.as_str())
                && unavailable_source_reason(&s.provider_id).is_none()
        });
        sources.sort_by(|a, b| {
            a.priority
                .cmp(&b.priority)
                .then_with(|| a.provider_id.cmp(&b.provider_id))
        });
        sources
    }

    /// Content policy shared by interactive search, automatic download and the
    /// sequential cascade: genuine payload plus the language preference. The
    /// sync level is decided by the caller (`policy_accepts` filters by the
    /// user's target; the cascade uses it to keep probing for improvement).
    pub(crate) fn content_matches_policy(
        lyrics: &LyricsResponse,
        title: &str,
        config: &LyricsEngineConfig,
    ) -> bool {
        if !is_valid_lyrics(lyrics, title) {
            return false;
        }
        let lang = config.preferred_language.trim();
        // Unknown languages cannot prove a requested language; original accepts any
        // language. `multi` names none and no source says it delivers
        // translations, so it cannot filter.
        if lang.is_empty()
            || ["original", "any", "multi"]
                .iter()
                .any(|open| lang.eq_ignore_ascii_case(open))
        {
            return true;
        }
        // Las respuestas solo por líneas (Spotify) se juzgan con todas ellas.
        let all_lines = lyrics
            .lines
            .iter()
            .map(|line| line.words.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let content = lyrics
            .plain_lyrics
            .as_deref()
            .or(lyrics.elrc_content.as_deref())
            .or_else(|| (!all_lines.is_empty()).then_some(all_lines.as_str()));
        // S-08: `match` rejects only when both the title and the lyrics show a
        // language on their own evidence and the two differ.
        if lang.eq_ignore_ascii_case("match") {
            let track = syncify_lyrics_domain::detect_language_confident(title);
            let found = content.and_then(syncify_lyrics_domain::detect_language_confident);
            return track.zip(found).is_none_or(|(track, found)| track == found);
        }
        content
            .and_then(detect_language_heuristic)
            .is_some_and(|detected| detected.eq_ignore_ascii_case(lang))
    }

    pub(crate) fn policy_accepts(&self, lyrics: &LyricsResponse, title: &str) -> bool {
        let config = self.config();
        Self::content_matches_policy(lyrics, title, &config)
            && response_sync_level(lyrics)
                >= SyncLevel::target_from_min_sync_level(&config.min_sync_level)
            // S-08: `SyncLevel` junta palabra y sílaba; pedir sílaba exige la
            // marca de sílaba del payload.
            && (config.min_sync_level != "syllable"
                || lyrics.sync_type == KARAOKE_SYLLABLE_SYNC_FORMAT)
    }

    pub(crate) async fn fetch_source(
        &self,
        id: &str,
        artist: &str,
        track: &str,
        release: ReleaseHints<'_>,
        duration: f64,
    ) -> Result<LyricsResponse> {
        match id {
            "apple_music_ttml" => self.fetch_apple_music_ttml(artist, track, duration).await,
            "spotify_color" => self.fetch_spotify_lyrics(artist, track, duration).await,
            "musixmatch_richsync" => {
                self.fetch_musixmatch_richsync(artist, track, duration)
                    .await
            }
            "ultrastar" => self.fetch_ultrastar_karaoke(artist, track).await,
            "kugou" => self.fetch_kugou_karaoke(artist, track, duration).await,
            "qqmusic" => self.fetch_qqmusic_lyrics(artist, track, duration).await,
            "netease_synced" => self.fetch_netease_lyrics(artist, track, duration).await,
            "lyricsplus" => {
                self.fetch_lyricsplus_with_album(artist, track, release, duration)
                    .await
            }
            "unison" => self.fetch_unison(artist, track, release, duration).await,
            "lrclib_synced" => self.search_lyrics_for_track(artist, track, duration).await,
            "musixmatch_plain" => self.fetch_musixmatch_plain(artist, track, duration).await,
            "lrclib_plain" => self.fetch_lrclib_plain(artist, track).await,
            "tekstowo_plain" => self.fetch_tekstowo_plain(artist, track).await,
            _ => Err(anyhow!("Unknown lyrics source")),
        }
    }

    /// All enabled candidates, ordered by user priority; disabled sources are never contacted.
    pub async fn search_all_providers<'a>(
        &self,
        artist: &str,
        track: &str,
        release: impl Into<ReleaseHints<'a>>,
        duration_sec: f64,
    ) -> Vec<LyricsResponse> {
        // La búsqueda la pide el usuario: una instrumental también se busca. Una
        // karaoke busca la letra de la original, de cualquier duración.
        let query = lyrics_query(artist, track);
        let karaoke = query.kind == RecordingKind::Karaoke;
        let release = if karaoke {
            ReleaseHints::default()
        } else {
            release.into()
        };
        let target = ProbeTarget {
            artist: &query.artist,
            title: &query.title,
            duration_sec: if karaoke { 0.0 } else { duration_sec },
            karaoke_sec: karaoke.then_some(duration_sec),
        };
        let mut results: Vec<LyricsResponse> = Vec::new();
        for source in self.ordered_sources() {
            let Ok(mut lyrics) = self
                .fetch_source(
                    &source.provider_id,
                    target.artist,
                    target.title,
                    release,
                    target.duration_sec,
                )
                .await
            else {
                continue;
            };
            if lyrics
                .match_with(&target)
                .is_some_and(|percent| percent < MIN_MATCH_PERCENT)
            {
                continue;
            }
            lyrics.refine(target.artist, target.title, target.duration_sec);
            // Antes de la política: prestada sin tiempos es letra plana.
            if let Some(karaoke_sec) = target.karaoke_sec {
                lyrics.lend_to_karaoke(karaoke_sec);
            }
            if self.policy_accepts(&lyrics, target.title) {
                results.push(lyrics);
            }
        }
        let texts: Vec<String> = results.iter().map(LyricsResponse::full_text).collect();
        for (index, lyrics) in results.iter_mut().enumerate() {
            let others: Vec<&str> = texts
                .iter()
                .enumerate()
                .filter(|(other, _)| *other != index)
                .map(|(_, text)| text.as_str())
                .collect();
            lyrics.restore_censored(&others);
        }
        results
    }

    /// Automatic fetch uses the same enabled/language policy as search, but it
    /// chases quality instead of stopping at `min_sync_level` (#792): sources are
    /// probed finest-first (syllable > word > line > plain) and, inside one
    /// level, by user priority. It stops early only on an uncensored syllable
    /// result of the right song, skips the sources that can no longer improve the
    /// best candidate, and is bounded by [`CASCADE_LIMITS`]. At exhaustion the
    /// best candidate seen is returned, with its censored words restored from the
    /// other candidates when they say them (#852).
    pub async fn fetch_all_sources(
        &self,
        artist: &str,
        track: &str,
        duration_sec: f64,
    ) -> Result<LyricsResponse> {
        let report = self
            .fetch_all_sources_skipping(artist, track, duration_sec, &HashSet::new())
            .await;
        report
            .response
            .ok_or_else(|| anyhow!(report.error.unwrap_or_default()))
    }

    /// Same cascade as `fetch_all_sources`, but `skip` names the Fuentes whose
    /// known failure is still fresh in the persistent negative cache: they are
    /// not contacted and the report says which ones were skipped. Every probed
    /// Fuente that does not yield an acceptable candidate leaves a classified
    /// failure in the report for the caller to persist.
    pub async fn fetch_all_sources_skipping(
        &self,
        artist: &str,
        track: &str,
        duration_sec: f64,
        skip: &HashSet<String>,
    ) -> LyricsCascadeReport {
        self.fetch_all_sources_skipping_with_album(artist, track, None, duration_sec, skip)
            .await
    }

    pub async fn fetch_all_sources_skipping_with_album<'a>(
        &self,
        artist: &str,
        track: &str,
        release: impl Into<ReleaseHints<'a>>,
        duration_sec: f64,
        skip: &HashSet<String>,
    ) -> LyricsCascadeReport {
        let release = release.into();
        let query = lyrics_query(artist, track);
        let target = ProbeTarget {
            artist: &query.artist,
            title: &query.title,
            duration_sec,
            karaoke_sec: (query.kind == RecordingKind::Karaoke).then_some(duration_sec),
        };
        match query.kind {
            RecordingKind::Song => self.probe_sources(target, release, skip).await,
            RecordingKind::Instrumental => LyricsCascadeReport {
                error: Some(INSTRUMENTAL_TRACK.to_string()),
                ..LyricsCascadeReport::default()
            },
            // La letra de la original. Primero una que dure lo mismo, que presta
            // también sus tiempos; si no la hay, cualquiera, solo el texto. El
            // álbum y el ISRC son los de la karaoke: no ayudan a encontrar la
            // original.
            RecordingKind::Karaoke => {
                let mut report = self
                    .probe_sources(target, ReleaseHints::default(), skip)
                    .await;
                if report.response.is_none() && duration_sec > 0.0 {
                    let any_length = ProbeTarget {
                        duration_sec: 0.0,
                        ..target
                    };
                    report = self
                        .probe_sources(any_length, ReleaseHints::default(), skip)
                        .await;
                }
                report
            }
        }
    }

    async fn probe_sources(
        &self,
        target: ProbeTarget<'_>,
        release: ReleaseHints<'_>,
        skip: &HashSet<String>,
    ) -> LyricsCascadeReport {
        let config = self.config();
        let sources = self.ordered_sources();
        let fetch = |provider_id: String| async move {
            self.fetch_source(
                &provider_id,
                target.artist,
                target.title,
                release,
                target.duration_sec,
            )
            .await
        };
        match self.probe_mode {
            ProbeMode::Cascade => {
                Self::run_cascade(&config, sources, &target, skip, CASCADE_LIMITS, fetch).await
            }
            ProbeMode::Race => {
                Self::run_race(&config, sources, &target, skip, RACE_LIMITS, fetch).await
            }
        }
    }

    /// Aparta las Fuentes con un fallo vigente en la caché negativa, en orden
    /// de prioridad de usuario.
    fn without_skipped(
        sources: Vec<LyricsSourceSetting>,
        skip: &HashSet<String>,
        track: &str,
        report: &mut LyricsCascadeReport,
    ) -> Vec<LyricsSourceSetting> {
        let mut candidates = Vec::with_capacity(sources.len());
        for source in sources {
            if skip.contains(&source.provider_id) {
                debug!(
                    "[LyricsCascade] Skipping '{}' for '{}': fresh failure in the negative cache",
                    source.provider_id, track
                );
                report.skipped.push(source.provider_id);
            } else {
                candidates.push(source);
            }
        }
        candidates
    }

    /// Juzga lo que respondió una Fuente: ofrece el candidato si pasa la
    /// política o deja su fallo clasificado en el informe.
    fn judge_probe(
        config: &LyricsEngineConfig,
        target: &ProbeTarget<'_>,
        source: &LyricsSourceSetting,
        probe: Result<LyricsResponse>,
        selection: &mut QualitySelection<LyricsResponse>,
        report: &mut LyricsCascadeReport,
    ) {
        // A genuine payload rejected by policy is negative evidence too:
        // re-probing the same Fuente would only reach the same verdict until the
        // preference or the payload changes.
        let mut reject = |detail: String| {
            report.failures.push(LyricsSourceFailure {
                provider_id: source.provider_id.clone(),
                kind: LyricsFailureKind::PolicyRejected,
                detail,
            });
        };
        match probe {
            Ok(mut lyrics) => {
                let match_percent = lyrics.match_with(target);
                if let Some(percent) = match_percent.filter(|p| *p < MIN_MATCH_PERCENT) {
                    reject(format!("lyrics of another song ({percent}% match)"));
                    return;
                }
                lyrics.refine(target.artist, target.title, target.duration_sec);
                // Antes de puntuar: una por sílaba que no dura lo mismo presta
                // solo el texto, y no debe ganar a una por línea que sí encaja.
                if let Some(karaoke_sec) = target.karaoke_sec {
                    lyrics.lend_to_karaoke(karaoke_sec);
                }
                if !Self::content_matches_policy(&lyrics, target.title, config) {
                    reject("lyrics rejected by the configured content policy".to_string());
                    return;
                }
                let score = CandidateScore {
                    quality: delivered_quality(
                        &source.provider_id,
                        response_sync_level(&lyrics),
                        lyrics.sync_type == KARAOKE_SYLLABLE_SYNC_FORMAT,
                    ),
                    match_percent,
                    vocal_roles: lyrics.has_vocal_roles(),
                    wording: wording(&lyrics.full_text()),
                    priority: source.priority,
                };
                selection.offer(score, lyrics);
            }
            // Per-source failures (rate limits, HTTP/network/parse errors,
            // auth) only skip that source: the cascade never aborts.
            // Classification of the final failure stays in
            // `orchestrate_resolution`.
            Err(error) => {
                report.failures.push(LyricsSourceFailure {
                    provider_id: source.provider_id.clone(),
                    kind: classify_source_error(&error),
                    // The error can embed the request URL (Musixmatch puts
                    // the `usertoken` in the query string): never let a
                    // credential reach the report or the database.
                    detail: redact_failure_detail(&error.to_string()),
                });
            }
        }
    }

    /// Sin letra, una Fuente a la que no dio tiempo a contestar es un fallo
    /// temporal: si no quedara escrito, nadie volvería a preguntarle.
    fn record_unanswered(pending: &[LyricsSourceSetting], report: &mut LyricsCascadeReport) {
        report
            .failures
            .extend(pending.iter().map(|source| LyricsSourceFailure {
                provider_id: source.provider_id.clone(),
                kind: LyricsFailureKind::SourceUnavailable,
                detail: "no answer within the time budget".to_string(),
            }));
    }

    /// Si la mejor letra sigue con palabras tapadas después de cruzarla con las
    /// demás: entonces merece la pena preguntar a otra Fuente solo por ellas.
    fn needs_words(selection: &QualitySelection<LyricsResponse>) -> bool {
        if selection.best_score().map(|best| best.wording) != Some(Wording::Censored) {
            return false;
        }
        selection.best_and_rest().is_some_and(|(best, rest)| {
            let rest: Vec<String> = rest.map(LyricsResponse::full_text).collect();
            let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
            censored_word_count(&restore_censored_words(&best.full_text(), &rest)) > 0
        })
    }

    /// Nada puede mejorar ya la elegida: por sílaba, de la canción pedida, sin
    /// palabras tapadas y sin otra Fuente pendiente que pueda añadirle voces.
    fn is_settled(
        selection: &QualitySelection<LyricsResponse>,
        pending: &[LyricsSourceSetting],
    ) -> bool {
        selection.best_score().is_some_and(|best| {
            best.quality == SyncQuality::Syllable
                && best.is_exact()
                && best.wording != Wording::Censored
        }) && !pending
            .iter()
            .any(|source| selection.can_add_roles(&source.provider_id))
    }

    fn close_report(
        mut report: LyricsCascadeReport,
        selection: QualitySelection<LyricsResponse>,
    ) -> LyricsCascadeReport {
        let others: Vec<String> = selection
            .best_and_rest()
            .map(|(_, rest)| rest.map(LyricsResponse::full_text).collect())
            .unwrap_or_default();
        let others: Vec<&str> = others.iter().map(String::as_str).collect();
        report.response = selection.finish().map(|mut best| {
            best.restore_censored(&others);
            best
        });
        if report.response.is_none() {
            report.error = Some("No lyrics matched enabled sources and lyrics policy".to_string());
        }
        report
    }

    /// Núcleo de la carrera, sin red: sondea todas las Fuentes a la vez. Acaba
    /// cuando ninguna pendiente puede mejorar el mejor candidato, cuando vence
    /// el margen abierto por el primero o al agotarse el presupuesto. Las
    /// Fuentes que siguen pendientes se abandonan sin contarlas como fallo:
    /// no llegaron a responder.
    pub(crate) async fn run_race<F, Fut>(
        config: &LyricsEngineConfig,
        sources: Vec<LyricsSourceSetting>,
        target: &ProbeTarget<'_>,
        skip: &HashSet<String>,
        limits: RaceLimits,
        fetch: F,
    ) -> LyricsCascadeReport
    where
        F: Fn(String) -> Fut,
        Fut: Future<Output = Result<LyricsResponse>>,
    {
        let mut report = LyricsCascadeReport::default();
        let mut selection = QualitySelection::new();
        let mut waiting = Self::without_skipped(sources, skip, target.title, &mut report);
        let mut probes: FuturesUnordered<_> = waiting
            .iter()
            .cloned()
            .map(|source| {
                let probe = fetch(source.provider_id.clone());
                async move { (source, probe.await) }
            })
            .collect();

        let mut deadline = tokio::time::Instant::now() + limits.budget;
        while let Ok(Some((source, probe))) = tokio::time::timeout_at(deadline, probes.next()).await
        {
            waiting.retain(|pending| pending.provider_id != source.provider_id);
            Self::judge_probe(config, target, &source, probe, &mut selection, &mut report);

            let Some(best) = selection.best_score() else {
                continue;
            };
            let needs_words = Self::needs_words(&selection);
            let improvable = needs_words
                || waiting.iter().any(|pending| {
                    selection
                        .can_improve(source_best_quality(&pending.provider_id), pending.priority)
                        || selection.can_add_roles(&pending.provider_id)
                });
            if Self::is_settled(&selection, &waiting) || !improvable {
                break;
            }
            let settle = if best.quality == SyncQuality::Plain || needs_words {
                limits.settle_plain
            } else {
                limits.settle_synced
            };
            deadline = deadline.min(tokio::time::Instant::now() + settle);
        }
        if selection.best_score().is_none() {
            Self::record_unanswered(&waiting, &mut report);
        }
        Self::close_report(report, selection)
    }

    /// Cascade core, independent of the network: `fetch` turns a `provider_id`
    /// into a candidate. `sources` arrive in user priority order.
    pub(crate) async fn run_cascade<F, Fut>(
        config: &LyricsEngineConfig,
        sources: Vec<LyricsSourceSetting>,
        target: &ProbeTarget<'_>,
        skip: &HashSet<String>,
        limits: CascadeLimits,
        fetch: F,
    ) -> LyricsCascadeReport
    where
        F: Fn(String) -> Fut,
        Fut: Future<Output = Result<LyricsResponse>>,
    {
        let started = Instant::now();
        let mut report = LyricsCascadeReport::default();
        let mut selection = QualitySelection::new();

        // The negative cache is reported in user priority order, before the
        // plan reorders what is left to probe.
        let probe_candidates = Self::without_skipped(sources, skip, target.title, &mut report);

        let plan = plan_probe_order(probe_candidates);
        for (index, source) in plan.iter().enumerate() {
            let ceiling = source_best_quality(&source.provider_id);
            if !selection.can_improve(ceiling, source.priority)
                && !selection.can_add_roles(&source.provider_id)
                && !Self::needs_words(&selection)
            {
                debug!(
                    "[LyricsCascade] '{}' cannot improve the best candidate for '{}'",
                    source.provider_id, target.title
                );
                continue;
            }
            let remaining = limits.budget.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                debug!(
                    "[LyricsCascade] Budget of {}ms spent for '{}': keeping the best candidate",
                    limits.budget.as_millis(),
                    target.title
                );
                if selection.best_score().is_none() {
                    Self::record_unanswered(&plan[index..], &mut report);
                }
                break;
            }
            let timeout = limits.per_source.min(remaining);

            let probe = match tokio::time::timeout(timeout, fetch(source.provider_id.clone())).await
            {
                Ok(result) => result,
                // Seconds with a decimal: a bare millisecond count such as
                // `4031` would trip the failure classifier's `403` pattern.
                Err(_) => Err(anyhow!(
                    "{} request timed out after {:.1}s",
                    source.provider_id,
                    timeout.as_secs_f64()
                )),
            };

            Self::judge_probe(config, target, source, probe, &mut selection, &mut report);

            // The only early exit: nothing finer than syllable exists.
            if Self::is_settled(&selection, &plan[index + 1..]) {
                break;
            }
        }

        Self::close_report(report, selection)
    }

    /// Convert to LRC format string (line timestamps only)
    ///
    /// PL-59: cuando la Fuente dice dónde acaba una línea y hasta la siguiente
    /// quedan [`INSTRUMENTAL_PAUSE_MS`] o más, el fin se guarda como una línea
    /// vacía con su marca (la forma habitual en LRC), que los lectores pintan
    /// como pausa. La línea `…` sigue siendo solo de las letras por palabra.
    pub fn to_lrc_string(lyrics: &LyricsResponse) -> String {
        let mut lrc = String::new();
        for (index, line) in lyrics.lines.iter().enumerate() {
            let timestamp = ms_to_lrc_timestamp(line.start_time_ms);
            lrc.push_str(&format!("{}{}\n", timestamp, line.words));
            let next = lyrics.lines.get(index + 1);
            if let Some(end) = line.end_time_ms.filter(|end| {
                !line.words.is_empty()
                    && *end > line.start_time_ms
                    && next.is_some_and(|next| {
                        next.start_time_ms.saturating_sub(*end) >= INSTRUMENTAL_PAUSE_MS
                    })
            }) {
                lrc.push_str(&ms_to_lrc_timestamp(end));
                lrc.push('\n');
            }
        }
        lrc
    }

    /// The best synced text a response carries: the Enhanced LRC when the
    /// payload has word/syllable timings, the line LRC otherwise. Anything that
    /// stores or offers the lyric must go through here so a karaoke payload is
    /// never flattened to line timing (#792).
    pub fn to_synced_string(lyrics: &LyricsResponse) -> String {
        match lyrics.elrc_content.as_deref() {
            Some(elrc) if elrc.contains('<') && elrc.contains('>') => elrc.to_string(),
            _ => Self::to_lrc_string(lyrics),
        }
    }

    /// Orchestrate resolution across the full multi-tier priority cascade (16 tiers)
    /// Returns (LyricsResolution, elapsed_ms).
    pub async fn orchestrate_resolution<'a>(
        &self,
        artist: &str,
        track: &str,
        release: impl Into<ReleaseHints<'a>>,
        duration_sec: f64,
    ) -> (LyricsResolution, u64) {
        let report = self
            .orchestrate_resolution_reporting(artist, track, release, duration_sec, &HashSet::new())
            .await;
        (report.resolution, report.elapsed_ms)
    }

    /// Same orchestration, returning the per-Fuente evidence the persistent
    /// negative cache needs. `skip` carries the Fuentes with a fresh failure:
    /// they are not contacted and appear in `skipped`.
    pub async fn orchestrate_resolution_reporting<'a>(
        &self,
        artist: &str,
        track: &str,
        release: impl Into<ReleaseHints<'a>>,
        duration_sec: f64,
        skip: &HashSet<String>,
    ) -> LyricsResolutionReport {
        let start = Instant::now();

        // 1. Try full multi-tier priority resolution cascade
        let cascade = self
            .fetch_all_sources_skipping_with_album(artist, track, release, duration_sec, skip)
            .await;
        let elapsed_ms = start.elapsed().as_millis() as u64;

        let resolution = match cascade.response {
            Some(response) => response.to_domain_resolution(),
            None if cascade.error.as_deref() == Some(INSTRUMENTAL_TRACK) => LyricsResolution {
                is_instrumental: true,
                ..LyricsResolution::new_not_found("Orchestrator", "instrumental_track")
            },
            None => {
                let err_str = cascade.error.unwrap_or_default();
                if err_str.contains("401") || err_str.contains("auth") || err_str.contains("sp_dc")
                {
                    LyricsResolution::new_requires_auth("Spotify", "color_lyrics", err_str)
                } else if err_str.contains("failed")
                    || err_str.contains("timed out")
                    || err_str.contains("network")
                {
                    LyricsResolution::new_source_unavailable(
                        "Orchestrator",
                        "multi_provider_cascade",
                        err_str,
                    )
                } else {
                    LyricsResolution::new_not_found("Orchestrator", "multi_provider_cascade")
                }
            }
        };

        LyricsResolutionReport {
            resolution,
            elapsed_ms,
            failures: cascade.failures,
            skipped: cascade.skipped,
        }
    }
}

/// Sync level of a fetched response, shared by search filtering and the
/// sequential cascade so both rank payloads the same way.
pub(crate) fn response_sync_level(lyrics: &LyricsResponse) -> SyncLevel {
    if lyrics.elrc_content.as_ref().is_some_and(|s| !s.is_empty())
        || matches!(
            lyrics.sync_type.as_str(),
            "KARAOKE_WORD_SYNCED" | "WORD_SYNCED" | KARAOKE_SYLLABLE_SYNC_FORMAT
        )
    {
        SyncLevel::Word
    } else if lyrics.sync_type == "LINE_SYNCED"
        || (lyrics.sync_type != "UNSYNCED" && !lyrics.lines.is_empty())
    {
        SyncLevel::Line
    } else {
        SyncLevel::Plain
    }
}

/// Validate lyrics response quality (ensures content is genuine and not just title/artist placeholder)
pub fn is_valid_lyrics(lyrics: &LyricsResponse, expected_title: &str) -> bool {
    if lyrics.lines.is_empty()
        && lyrics
            .plain_lyrics
            .as_deref()
            .unwrap_or("")
            .trim()
            .is_empty()
    {
        return false;
    }

    let title_clean = expected_title.to_lowercase().trim().to_string();
    let non_title_lines = lyrics
        .lines
        .iter()
        .filter(|l| {
            let line_clean = l.words.to_lowercase().trim().to_string();
            !line_clean.is_empty()
                && line_clean != title_clean
                && !line_clean.starts_with("作词")
                && !line_clean.starts_with("作曲")
        })
        .count();

    if non_title_lines < 1
        && lyrics
            .plain_lyrics
            .as_deref()
            .unwrap_or("")
            .trim()
            .is_empty()
    {
        debug!(
            "[LyricsValidation] Rejected lyrics for '{}': placeholder title-only content",
            expected_title
        );
        return false;
    }

    true
}
