//! Caché negativa persistente de resolución de letras (LY03, issue #184).
//!
//! El motor no conoce la base de datos: devuelve, por Fuente de letras
//! sondeada, el motivo del fallo (`LyricsSourceFailure`). Este módulo traduce
//! esa evidencia a la tabla `lyrics_resolution_failures`: lee las Fuentes con
//! un fallo vigente para saltarlas en la siguiente resolución y escribe los
//! fallos nuevos con caducidad. El resultado positivo no se guarda aquí; se
//! persiste como letra/sidecar y limpia la evidencia negativa de la pista.
//!
//! La Marca de borrado (migración 0098) es voluntad del usuario, no un fallo:
//! las rutas que ya la respetan llegan aquí con `deletion_mark_standing` y no
//! escriben ninguna fila.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

static NEGATIVE_CACHE_GENERATION: AtomicU64 = AtomicU64::new(0);

use crate::download::lyrics::{LyricsDelivery, ReleaseHints};
use sqlx::{Sqlite, SqlitePool, Transaction};
use syncify_lyrics_domain::ResolutionStatus;
use syncify_lyrics_engine::{
    redact_failure_detail, LyricsCascadeReport, LyricsClient, LyricsResolutionReport,
    LyricsSourceFailure,
};

/// Caducidad de fábrica cuando la frecuencia de reintento no define una
/// ventana conocida: la misma semana del ajuste por defecto.
pub const DEFAULT_TTL_HOURS: i64 = 168;

/// Ventana de la caché negativa según la cadencia de reintento configurada
/// (`lyrics_config.retry_frequency`). `always` significa «no suprimir»: la fila
/// puede registrarse para auditoría, pero `expires_at > datetime('now')` no se
/// cumple y la Fuente se vuelve a sondear en el siguiente intento. `never` y
/// los valores desconocidos usan la semana de fábrica: desactivan el barrido
/// automático, no la evidencia.
pub fn ttl_hours(retry_frequency: &str) -> i64 {
    match retry_frequency.trim().to_ascii_lowercase().as_str() {
        "always" => 0,
        "hourly" => 1,
        "daily" => 24,
        "weekly" => DEFAULT_TTL_HOURS,
        _ => DEFAULT_TTL_HOURS,
    }
}

/// Fuentes cuyo último fallo para esta pista todavía no ha caducado.
///
/// Sin red o con la tasa limitada la Fuente no ha dicho nada de la pista: ese
/// fallo solo la aparta diez minutos, o lo que se escuchó una vez sin conexión
/// se quedaría sin letra una semana. `expires_at` no cambia: es la cadencia de
/// reintento elegida, que rige los barridos.
pub async fn active_failed_sources(
    db: &SqlitePool,
    track_id: i64,
) -> Result<HashSet<String>, String> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT provider_id FROM lyrics_resolution_failures \
         WHERE track_id = ? AND expires_at > datetime('now') \
           AND NOT (reason IN ('rate_limited', 'source_unavailable') \
                    AND recorded_at <= datetime('now', '-10 minutes'))",
    )
    .bind(track_id)
    .fetch_all(db)
    .await
    .map_err(|e| format!("lyrics negative cache read failed: {e}"))?;
    Ok(rows.into_iter().map(|(provider_id,)| provider_id).collect())
}

/// Guarda los fallos observados en la cascada, refrescando la caducidad de las
/// Fuentes que ya tenían una fila.
pub async fn record_failures(
    db: &SqlitePool,
    track_id: i64,
    failures: &[LyricsSourceFailure],
    retry_frequency: &str,
) -> Result<(), String> {
    if failures.is_empty() {
        return Ok(());
    }
    let expiry_modifier = format!("+{} hours", ttl_hours(retry_frequency));
    let mut tx = db
        .begin()
        .await
        .map_err(|e| format!("lyrics negative cache write failed: {e}"))?;

    for failure in failures {
        // The engine already redacts credentials at the source of the message;
        // redacting again here guarantees the persistence boundary never stores
        // a URL with `usertoken`/`token` even if a future caller builds the
        // failure by hand.
        let detail = redact_failure_detail(&failure.detail);
        // A resolution can arrive with a track id that no longer exists (stale
        // UI row): the cache is derived data, so it is a no-op instead of
        // turning into an FK error on the resolution path.
        sqlx::query(
            "INSERT INTO lyrics_resolution_failures \
                 (track_id, provider_id, reason, detail, expires_at) \
             SELECT ?, ?, ?, ?, datetime('now', ?) \
             WHERE EXISTS (SELECT 1 FROM tracks WHERE id = ?) \
             ON CONFLICT(track_id, provider_id) DO UPDATE SET \
                 reason = excluded.reason, \
                 detail = excluded.detail, \
                 recorded_at = datetime('now'), \
                 expires_at = excluded.expires_at",
        )
        .bind(track_id)
        .bind(&failure.provider_id)
        .bind(failure.kind.as_str())
        .bind(&detail)
        .bind(&expiry_modifier)
        .bind(track_id)
        .execute(&mut *tx)
        .await
        .map_err(|e| format!("lyrics negative cache write failed: {e}"))?;
    }

    tx.commit()
        .await
        .map_err(|e| format!("lyrics negative cache write failed: {e}"))
}

/// Olvida toda la evidencia negativa: la causa de un fallo puede ser la
/// configuración o unas credenciales que acaban de cambiar, así que las filas
/// anteriores dejan de ser válidas. Se llama desde los comandos que cambian
/// esos ajustes y desde el reset completo.
pub async fn clear_all(db: &SqlitePool) -> Result<(), String> {
    clear_all_executor(db).await?;
    NEGATIVE_CACHE_GENERATION.fetch_add(1, Ordering::AcqRel);
    crate::download::lyrics::clear_lyrics_cache();
    Ok(())
}

/// Variante para una transacción abierta por el llamador: el reset de ajustes
/// y la invalidación de la caché son una sola unidad.
pub async fn clear_all_in_tx(tx: &mut Transaction<'_, Sqlite>) -> Result<(), String> {
    clear_all_executor(&mut **tx).await?;
    NEGATIVE_CACHE_GENERATION.fetch_add(1, Ordering::AcqRel);
    Ok(())
}

async fn clear_all_executor<'e, E>(executor: E) -> Result<(), String>
where
    E: sqlx::Executor<'e, Database = Sqlite>,
{
    sqlx::query("DELETE FROM lyrics_resolution_failures")
        .execute(executor)
        .await
        .map_err(|e| format!("lyrics negative cache clear failed: {e}"))?;
    Ok(())
}

/// Olvida la evidencia negativa de una pista: se llama cuando una resolución
/// positiva la deja obsoleta.
pub async fn clear_for_track(db: &SqlitePool, track_id: i64) -> Result<(), String> {
    sqlx::query("DELETE FROM lyrics_resolution_failures WHERE track_id = ?")
        .bind(track_id)
        .execute(db)
        .await
        .map_err(|e| format!("lyrics negative cache clear failed: {e}"))?;
    Ok(())
}

/// Olvida la evidencia negativa de varias pistas en bloque (chunked para
/// respetar el límite de parámetros de SQLite y en una sola consulta para
/// lotes de hasta 500 pistas).
pub async fn clear_for_tracks(db: &SqlitePool, track_ids: &[i64]) -> Result<(), String> {
    if track_ids.is_empty() {
        return Ok(());
    }
    let unique_ids: Vec<i64> = {
        let mut seen = HashSet::with_capacity(track_ids.len());
        track_ids
            .iter()
            .copied()
            .filter(|id| seen.insert(*id))
            .collect()
    };
    for chunk in unique_ids.chunks(500) {
        let mut qb = sqlx::QueryBuilder::<Sqlite>::new(
            "DELETE FROM lyrics_resolution_failures WHERE track_id IN (",
        );
        let mut separated = qb.separated(", ");
        for track_id in chunk {
            separated.push_bind(*track_id);
        }
        separated.push_unseparated(")");
        qb.build()
            .execute(db)
            .await
            .map_err(|e| format!("lyrics negative cache clear failed: {e}"))?;
    }
    Ok(())
}

async fn record_outcome(
    db: &SqlitePool,
    track_id: i64,
    deletion_mark_standing: bool,
    resolved: bool,
    failures: &[LyricsSourceFailure],
    retry_frequency: &str,
    started_generation: u64,
) -> Result<(), String> {
    if deletion_mark_standing {
        return Ok(());
    }
    if resolved {
        return clear_for_track(db, track_id).await;
    }
    // A credential/config invalidation happened while probing: do not persist
    // failures gathered under the superseded configuration.
    if NEGATIVE_CACHE_GENERATION.load(Ordering::Acquire) != started_generation {
        return Ok(());
    }
    record_failures(db, track_id, failures, retry_frequency).await
}

/// La búsqueda de letra de una descarga. La pista puede no estar en la BD hasta
/// que la descarga termina, así que lo que contestó cada Fuente se guarda aparte
/// y se escribe cuando ya se sabe de quién es.
#[derive(Debug)]
pub struct DownloadLyricsAttempt {
    generation: u64,
    outcome: Option<(bool, Vec<LyricsSourceFailure>)>,
}

impl DownloadLyricsAttempt {
    /// Se llama antes de preguntar: si los ajustes cambian mientras tanto, lo que
    /// contesten las Fuentes ya no vale.
    pub fn start() -> Self {
        Self {
            generation: NEGATIVE_CACHE_GENERATION.load(Ordering::Acquire),
            outcome: None,
        }
    }

    pub fn observe(&mut self, delivery: &LyricsDelivery) {
        self.outcome = Some((
            delivery.resolution.status == ResolutionStatus::Resolved,
            delivery.failures.clone(),
        ));
    }

    /// Escribe el motivo por Fuente, o lo borra si hubo letra. La descarga sigue
    /// aunque falle: solo se pierde el diagnóstico, y queda en el registro.
    pub async fn record(self, db: &SqlitePool, track_id: i64) {
        let Some((resolved, failures)) = self.outcome else {
            return;
        };
        let result = async {
            let marked = crate::commands::lyrics::lyrics_track_blocked(db, track_id).await?;
            let config = crate::commands::lyrics::load_lyrics_engine_config(db).await;
            record_outcome(
                db,
                track_id,
                marked,
                resolved,
                &failures,
                &config.retry_frequency,
                self.generation,
            )
            .await
        }
        .await;
        if let Err(error) = result {
            tracing::warn!(track_id, %error, "the reason a download got no lyrics was not saved");
        }
    }
}

async fn failing_sources(
    db: &SqlitePool,
    track_id: Option<i64>,
) -> Result<HashSet<String>, String> {
    match track_id {
        Some(track_id) => active_failed_sources(db, track_id).await,
        None => Ok(HashSet::new()),
    }
}

/// Orquestación con caché negativa para la resolución on-demand y los barridos
/// que producen una `LyricsResolution`.
#[allow(clippy::too_many_arguments)]
pub async fn resolve_with_negative_cache<'a>(
    db: &SqlitePool,
    client: &LyricsClient,
    track_id: Option<i64>,
    artist: &str,
    title: &str,
    release: impl Into<ReleaseHints<'a>>,
    duration_sec: f64,
    deletion_mark_standing: bool,
) -> Result<LyricsResolutionReport, String> {
    let skip = match failing_sources(db, track_id).await {
        Ok(skip) => skip,
        Err(error) => {
            tracing::warn!(
                track_id,
                error = %error,
                "no se pudo leer la caché negativa de letras; se resuelve sin saltar Fuentes"
            );
            HashSet::new()
        }
    };
    let started_generation = NEGATIVE_CACHE_GENERATION.load(Ordering::Acquire);
    let report = client
        .orchestrate_resolution_reporting(artist, title, release, duration_sec, &skip)
        .await;
    if let Some(track_id) = track_id {
        let outcome = record_outcome(
            db,
            track_id,
            deletion_mark_standing,
            report.resolution.status == ResolutionStatus::Resolved,
            &report.failures,
            &client.config().retry_frequency,
            started_generation,
        )
        .await;
        if let Err(error) = outcome {
            tracing::warn!(
                track_id,
                error = %error,
                "no se pudo actualizar la caché negativa de letras; la resolución sigue"
            );
        }
    }
    Ok(report)
}

/// Datos de pista para la ruta batch de la caché negativa.
pub struct LyricsFetchTarget<'a> {
    pub track_id: Option<i64>,
    pub artist: &'a str,
    pub title: &'a str,
    pub release: ReleaseHints<'a>,
    pub duration_sec: f64,
}

/// Lo mismo para la ruta batch, que consume la respuesta cruda del motor.
#[allow(clippy::too_many_arguments)]
pub async fn fetch_with_negative_cache(
    db: &SqlitePool,
    client: &LyricsClient,
    track_id: Option<i64>,
    artist: &str,
    title: &str,
    duration_sec: f64,
    deletion_mark_standing: bool,
) -> Result<LyricsCascadeReport, String> {
    fetch_with_negative_cache_and_album(
        db,
        client,
        &LyricsFetchTarget {
            track_id,
            artist,
            title,
            release: ReleaseHints::default(),
            duration_sec,
        },
        deletion_mark_standing,
    )
    .await
}

/// Variante de [`fetch_with_negative_cache`] con álbum e ISRC para
/// desambiguar grabaciones en las Fuentes que lo soportan (LyricsPlus, Unison).
pub async fn fetch_with_negative_cache_and_album(
    db: &SqlitePool,
    client: &LyricsClient,
    target: &LyricsFetchTarget<'_>,
    deletion_mark_standing: bool,
) -> Result<LyricsCascadeReport, String> {
    let LyricsFetchTarget {
        track_id,
        artist,
        title,
        release,
        duration_sec,
    } = *target;
    let skip = match failing_sources(db, track_id).await {
        Ok(skip) => skip,
        Err(error) => {
            tracing::warn!(
                track_id,
                error = %error,
                "no se pudo leer la caché negativa de letras; se resuelve sin saltar Fuentes"
            );
            HashSet::new()
        }
    };
    let started_generation = NEGATIVE_CACHE_GENERATION.load(Ordering::Acquire);
    let report = client
        .fetch_all_sources_skipping_with_album(artist, title, release, duration_sec, &skip)
        .await;
    if let Some(track_id) = track_id {
        let outcome = record_outcome(
            db,
            track_id,
            deletion_mark_standing,
            report.response.is_some(),
            &report.failures,
            &client.config().retry_frequency,
            started_generation,
        )
        .await;
        if let Err(error) = outcome {
            tracing::warn!(
                track_id,
                error = %error,
                "no se pudo actualizar la caché negativa de letras; la resolución sigue"
            );
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un resultado positivo deja obsoleta toda la evidencia negativa de la
    /// pista: `record_outcome` es la rama que lo hace y debe limpiar, no
    /// refrescar la fila. La migración real se aplica para que la tabla y la FK
    /// sean las de producción.
    #[tokio::test]
    async fn positive_resolution_clears_the_track_failure_rows() {
        let pool = crate::db::test_migrated_memory_pool().await;
        sqlx::query("INSERT INTO tracks (id, title) VALUES (1, 'Song')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO lyrics_resolution_failures \
                 (track_id, provider_id, reason, detail, expires_at) \
             VALUES (1, 'lrclib_synced', 'not_found', 'stale', datetime('now', '+1 day'))",
        )
        .execute(&pool)
        .await
        .unwrap();

        let generation = NEGATIVE_CACHE_GENERATION.load(Ordering::Acquire);
        record_outcome(&pool, 1, false, true, &[], "weekly", generation)
            .await
            .expect("la limpieza positiva no falla");

        let remaining: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM lyrics_resolution_failures WHERE track_id = 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            remaining, 0,
            "una resolución positiva limpia la evidencia negativa de la pista"
        );
    }

    #[tokio::test]
    async fn a_transient_failure_only_sets_the_source_aside_for_minutes() {
        let pool = crate::db::test_migrated_memory_pool().await;
        sqlx::query("INSERT INTO tracks (id, title) VALUES (1, 'Song')")
            .execute(&pool)
            .await
            .unwrap();
        for (provider, reason, recorded) in [
            ("kugou", "source_unavailable", "-1 hour"),
            ("qqmusic", "rate_limited", "-1 hour"),
            ("netease_synced", "source_unavailable", "-1 minute"),
            ("lrclib_synced", "not_found", "-1 hour"),
        ] {
            sqlx::query(
                "INSERT INTO lyrics_resolution_failures \
                     (track_id, provider_id, reason, recorded_at, expires_at) \
                 VALUES (1, ?, ?, datetime('now', ?), datetime('now', '+7 days'))",
            )
            .bind(provider)
            .bind(reason)
            .bind(recorded)
            .execute(&pool)
            .await
            .unwrap();
        }

        assert_eq!(
            active_failed_sources(&pool, 1).await.unwrap(),
            HashSet::from(["netease_synced".to_string(), "lrclib_synced".to_string()])
        );
    }

    #[tokio::test]
    async fn superseded_generation_does_not_persist_stale_failure() {
        let pool = crate::db::test_migrated_memory_pool().await;
        sqlx::query("INSERT INTO tracks (id, title) VALUES (1, 'Song')")
            .execute(&pool)
            .await
            .unwrap();
        let started_generation = NEGATIVE_CACHE_GENERATION.load(Ordering::Acquire);
        clear_all(&pool).await.unwrap();

        let failure = LyricsSourceFailure {
            provider_id: "spotify_color".to_string(),
            kind: syncify_lyrics_engine::LyricsFailureKind::RequiresAuth,
            detail: "missing credential".to_string(),
        };
        record_outcome(
            &pool,
            1,
            false,
            false,
            &[failure],
            "weekly",
            started_generation,
        )
        .await
        .unwrap();

        let remaining: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM lyrics_resolution_failures WHERE track_id = 1",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            remaining, 0,
            "a failure gathered before clear_all must not pollute the new generation"
        );
    }

    #[tokio::test]
    async fn clear_for_tracks_deletes_only_targeted_tracks() {
        let pool = crate::db::test_migrated_memory_pool().await;
        sqlx::query("INSERT INTO tracks (id, title) VALUES (1, 'A'), (2, 'B'), (3, 'C')")
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO lyrics_resolution_failures \
                 (track_id, provider_id, reason, detail, expires_at) \
             VALUES \
                 (1, 'lrclib_synced', 'not_found', 'stale', datetime('now', '+1 day')), \
                 (2, 'lrclib_synced', 'not_found', 'stale', datetime('now', '+1 day')), \
                 (3, 'lrclib_synced', 'not_found', 'keep', datetime('now', '+1 day'))",
        )
        .execute(&pool)
        .await
        .unwrap();

        // Empty slice is a no-op.
        clear_for_tracks(&pool, &[]).await.unwrap();
        let before: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM lyrics_resolution_failures")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(before, 3);

        // Deduplicates IDs and deletes only tracks 1 and 2.
        clear_for_tracks(&pool, &[1, 2, 1]).await.unwrap();
        let remaining: Vec<i64> =
            sqlx::query_scalar("SELECT track_id FROM lyrics_resolution_failures ORDER BY track_id")
                .fetch_all(&pool)
                .await
                .unwrap();
        assert_eq!(remaining, vec![3]);
    }
}
