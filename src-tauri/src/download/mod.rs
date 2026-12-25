// Download service module for Syncify
// Implements credential-free downloads from Qobuz, Tidal, Amazon Music

pub mod amazon;
pub mod audio_inspector;
// Q4 (#87): pausa compartida por proveedor para tormentas de transporte.
pub mod breaker;
// DLX-02 (#43): portada y letra en paralelo con la transferencia.
pub mod complements;
// DLX-05 (#46): caché acotada de portada estática con single-flight.
pub mod cover_art;
// #623: decisión única de la portada FLAC (estática vs. WebP animado opt-in).
pub mod cover_embed;
// #939 (puntos 3 y 4): entregas dudosas que una persona decide en Reviews.
pub mod delivery_review;
// #664: identidad y edición de todo resultado de búsqueda en catálogo.
pub mod edition_gate;
// D04 (#116): evidencia de entrega por cuenta (granted/denied/stale).
pub mod entitlements;
// #459: un fichero por `track_id`; destino y retirada del fichero anterior.
pub mod file_identity;
// #586: lecturas y escrituras de la entrega en el pool de blocking.
pub mod file_io;
pub mod http_client;
pub mod identity;
// D16 (#128): escritor ID3v2 compartido para entregas MP3.
pub mod id3_writer;
pub mod job;
pub mod job_events;
pub mod jobs;
pub mod lyrics;
pub mod orchestrator;
pub mod progress;
// #891: promoción staging → biblioteca (rename o copia verificada en streaming).
pub mod previous_delivery;
pub mod promotion;
pub mod providers;
pub mod quality_reconcile;
// Provider gateway (D01/D02): el orquestador despacha por este registro toda
// descarga de proveedor; la provenance del sitio viaja en `ProviderRouting`.
pub mod provider_gateway;
pub mod qobuz;
pub mod rejection_cleanup;
// #891/#675: límites de edad y tamaño de la cuarentena, apagados de fábrica.
pub mod rejection_retention;
// `edition_gate` usa ED-03 (`select_edition`); el resto de la API de
// descubrimiento sigue sin cablear en el binario, que compila estos módulos
// aparte de lib.rs.
#[allow(dead_code)]
pub mod resolver;
pub mod songlink;
pub mod soundcloud;
// #829/#830: corrección de la fuente del plan (prioridad de proveedor y
// lanzamiento original frente a compilación).
pub mod source_refinement;
// #891: staging por descarga dentro de `.staging`, con borrado al soltarlo.
pub mod sidecars;
pub mod staging;
pub mod tidal;
// DLX-01 (#42): cronología por pista como artefacto de medición.
pub mod timeline;
// D05 (#117): gate de verificación de entrega (duración, tags, portada)
// antes de promocionar la fila a `complete` y escribir el ledger.
pub mod verification;

#[allow(unused_imports)]
pub use audio_inspector::{
    classify_physical_audio_quality, enforce_post_download_quality_gate,
    inspect_physical_audio_file, populate_flac_streaminfo_md5, verify_flac_stream_integrity,
    PhysicalAudioMetadata,
};

#[allow(unused_imports)]
pub use entitlements::{
    expire_stale, load_track_evidence, record_denied, record_granted, EntitlementState,
    TrackEvidence, DENIED_TTL_HOURS, GRANTED_TTL_DAYS,
};
#[allow(unused_imports)]
pub use job::{recover_interrupted_jobs, CancellationGuard, CancellationRegistry};
#[allow(unused_imports)]
pub use lyrics::LyricsClient;
#[allow(unused_imports)]
pub use orchestrator::{DownloadOrchestrator, SongLinkEngineTarget};
pub use progress::*;
#[allow(unused_imports)]
pub use provider_gateway::{
    AmazonProvider, DownloadProvider, ProviderCapabilities, ProviderDelivery, ProviderError,
    ProviderRequest, ProviderRouting, QobuzProvider, TidalProvider,
};
pub use resolver::{
    classify_attempt_failure, exclusions_for_failure, expand_attempt_sequence,
    resolve_download_plan, resolve_locked_track_source_id, DownloadIntent, DownloadPlan,
    ReResolutionTrigger, ResolutionExclusions,
};
#[allow(unused_imports)]
pub use resolver::{
    AttemptStep, CandidateAccount, CandidateIdentity, PlanCandidate, ResolutionError,
    ResolutionLog, ResolvedQuality, MAX_PLAN_CANDIDATES,
};
#[allow(unused_imports)]
pub use songlink::{SongLinkAvailability, SongLinkClient, TrackAvailability};
