// Fachada del motor de letras (ADR-0017): delega en `syncify-lyrics-engine`
// y conecta la infraestructura del núcleo que el crate no ve — cliente HTTP
// central, limitador global de peticiones, token de Apple Music (caché de
// sesión compartida con la portada animada) y configuración persistida en BD.

use futures::future::BoxFuture;
use syncify_lyrics_engine::EngineHooks;

// La superficie pública del motor viaja intacta para los consumidores del núcleo.
#[allow(unused_imports)]
pub use syncify_lyrics_engine::{
    clear_lyrics_cache, compete_with_native, generate_sidecar_lrc, is_valid_lyrics,
    parse_tidal_native_payload, set_cached_lyrics, validate_and_embed_flac_lyrics, LRCLibResponse,
    LyricsClient, LyricsEngineConfig, LyricsLine, LyricsPipelineService, LyricsResponse,
    LyricsSourceCredentials, LyricsSourceSetting, LYRICS_SOURCE_IDS, TIDAL_NATIVE_PROVIDER,
    TIDAL_NATIVE_SOURCE,
};

// El contrato de dominio sigue expuesto por la misma ruta que antes de la extracción.
#[allow(unused_imports)]
pub use syncify_lyrics_domain::{
    calculate_confidence_score, deduplicate_lines, detect_language_heuristic, detect_sync_type,
    ms_to_lrc_timestamp, parse_lrc_line, parse_time_str_to_ms, parse_ttml_to_elrc,
    parse_ultrastar_to_elrc, preserve_word_timestamps_exact, simplify_track_name,
    strip_lrc_timestamps, validate_lyrics_timestamps, LyricsLineDomain, LyricsResolution,
    LyricsSyncType, LyricsTagContract, ResolutionStatus,
};

/// Conecta el motor con la infraestructura del núcleo: el limitador global de
/// peticiones y el token de Apple Music compartido con la caché de sesión.
struct CoreHooks;

impl EngineHooks for CoreHooks {
    fn wait_rate_limit<'a>(&'a self, service: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            crate::services::rate_limiter::GLOBAL_RATE_LIMITER
                .acquire(service)
                .await
        })
    }

    fn penalize_rate_limit<'a>(
        &'a self,
        service: &'a str,
        duration: std::time::Duration,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            crate::services::rate_limiter::GLOBAL_RATE_LIMITER
                .penalize_service(service, duration)
                .await
        })
    }

    fn apple_music_token<'a>(
        &'a self,
        client: &'a reqwest::Client,
    ) -> BoxFuture<'a, Option<String>> {
        Box::pin(
            async move { crate::services::animated_cover::extract_apple_music_token(client).await },
        )
    }
}

/// Construye el motor con el cliente HTTP central y los hooks del núcleo.
pub fn new_lyrics_client() -> LyricsClient {
    LyricsClient::with_parts(
        crate::download::http_client::create_http_client(),
        std::sync::Arc::new(CoreHooks),
    )
}

/// Motor con la configuración persistida (comandos y búsqueda interactiva).
pub fn lyrics_client_with_config(config: LyricsEngineConfig) -> LyricsClient {
    LyricsClient::with_parts_and_config(
        crate::download::http_client::create_http_client(),
        std::sync::Arc::new(CoreHooks),
        config,
    )
}

/// Motor con la configuración persistida y credenciales guardadas en la BD.
pub async fn lyrics_client_from_db(db: &crate::DbPool) -> LyricsClient {
    lyrics_client_from_db_with_min_level(db, None).await
}

/// Igual que [`lyrics_client_from_db`], con un Nivel mínimo propio de una
/// corrida (PL-44): el modo elegido en un lote no reescribe el ajuste global.
pub async fn lyrics_client_from_db_with_min_level(
    db: &crate::DbPool,
    min_sync_level: Option<&str>,
) -> LyricsClient {
    let mut config = crate::commands::lyrics::load_lyrics_engine_config(db).await;
    if let Some(level) = min_sync_level {
        config.min_sync_level = level.to_string();
    }
    let credentials = crate::commands::lyrics::load_lyrics_source_credentials(db).await;
    LyricsClient::with_parts_config_and_credentials(
        crate::download::http_client::create_http_client(),
        std::sync::Arc::new(CoreHooks),
        config,
        credentials,
    )
}

/// Servicio de integración para pipelines de descarga con configuración por defecto.
pub fn pipeline_default() -> LyricsPipelineService {
    LyricsPipelineService::with_client(new_lyrics_client())
}

/// Download callers must use this constructor to consume the persisted source policy
/// and stored lyrics source credentials.
pub async fn pipeline_from_db(db: &crate::DbPool) -> LyricsPipelineService {
    LyricsPipelineService::with_client(lyrics_client_from_db(db).await)
}
