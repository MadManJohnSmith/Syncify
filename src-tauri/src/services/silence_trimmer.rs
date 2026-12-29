//! Recorte opcional del silencio digital de los bordes de una descarga
//! (ADR-0030). Apagado de fábrica: el audio se guarda como lo entrega el
//! servicio. Encendido, solo quita muestras a cero de un FLAC, sin recodificar;
//! un fundido o un ruido de fondo no lo son. Los demás formatos no se tocan.

use std::path::Path;

use sqlx::SqlitePool;
use syncify_flac_writer::silence_trim::{trim_digital_silence, DigitalSilenceLimits, TrimmedEdges};

/// Clave KV del ajuste (Settings › Downloads).
pub const TRIM_SETTING: &str = "dl_trim_digital_silence";

/// Una pausa corta al inicio o al final es parte de la canción.
const LIMITS: DigitalSilenceLimits = DigitalSilenceLimits {
    min_secs: 2.0,
    keep_secs: 0.15,
};

pub async fn is_enabled(db: &SqlitePool) -> Result<bool, sqlx::Error> {
    let value: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(TRIM_SETTING)
        .fetch_optional(db)
        .await?;
    Ok(matches!(value.as_deref(), Some("true" | "1")))
}

/// Recorta la descarga recién etiquetada si el ajuste está activo y devuelve lo
/// quitado. Nunca hace fallar la descarga: ante un error el fichero queda como
/// llegó.
pub async fn trim_new_download(db: &SqlitePool, path: &Path) -> TrimmedEdges {
    match is_enabled(db).await {
        Ok(true) => {}
        Ok(false) => return TrimmedEdges::default(),
        Err(error) => {
            tracing::warn!(%error, "Cannot read the silence trimming setting; the file is left as delivered");
            return TrimmedEdges::default();
        }
    }
    let is_flac = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("flac"));
    if !is_flac {
        return TrimmedEdges::default();
    }
    let target = path.to_path_buf();
    let trimmed = tokio::task::spawn_blocking(move || trim_digital_silence(&target, LIMITS))
        .await
        .unwrap_or_else(|error| Err(error.to_string()));
    match trimmed {
        Ok(Some(edges)) => {
            tracing::info!(
                path = %path.display(),
                start_ms = edges.start_ms,
                end_ms = edges.end_ms,
                "Digital silence trimmed"
            );
            edges
        }
        Ok(None) => TrimmedEdges::default(),
        Err(error) => {
            tracing::warn!(path = %path.display(), %error, "Silence trimming failed; the file is left as delivered");
            TrimmedEdges::default()
        }
    }
}
