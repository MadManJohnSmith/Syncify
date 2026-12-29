//! Barrido de fondo de letras (#761, ADR-0017 decisión 7).
//!
//! Da efecto a dos ajustes de `lyrics_config` que antes solo se guardaban:
//!
//! - `auto_fetch_on_import`: busca letra para toda pista de la biblioteca que
//!   nunca se ha buscado: sin letra, sin fallo registrado y sin Marca de borrado
//!   total, las más recientes primero. No hay marca de agua: una pista deja de
//!   ser candidata en cuanto se intenta (letra guardada o fallo en la caché
//!   negativa). Sin ventana de antigüedad (decisión del dueño, 2026-12-11): con
//!   una importación grande y la app poco abierta, una ventana dejaba pistas sin
//!   buscar para siempre. El tope por tick limita el ritmo.
//! - `retry_failed` + `retry_frequency`: reintenta las pistas sin letra cuyo
//!   fallo en la caché negativa ya caducó (`expires_at <= ahora` en todas sus
//!   Fuentes). La cadencia es la ventana de la caché negativa
//!   (`lyrics_negative_cache::ttl_hours`); `never` apaga el barrido. Los más
//!   antiguos primero, así `always` rota en vez de repetir las mismas pistas.
//!
//! Va pista a pista y cede ante los lotes del usuario. Se cancela apagando el
//! ajuste. Informa de cuántas pistas quedan por [`SWEEP_PROGRESS_EVENT`], un
//! evento propio: `lyrics-fetch-progress` es del diálogo de lote del usuario.

use std::time::Duration;

use crate::DbPool;

/// Evento de avance hacia la UI (Ajustes → Letras).
pub const SWEEP_PROGRESS_EVENT: &str = "lyrics-sweep-progress";

/// Tope por categoría y tick: el barrido nunca monopoliza la red.
pub const SWEEP_BATCH_LIMIT: i64 = 25;
const TRACK_PAUSE: Duration = Duration::from_millis(500);
const FIRST_TICK_DELAY: Duration = Duration::from_secs(120);
const TICK_INTERVAL: Duration = Duration::from_secs(30 * 60);
const BACKLOG_INTERVAL: Duration = Duration::from_secs(60);

/// Con una categoría llena quedan pistas pendientes (una importación grande):
/// se sigue al minuto para que no salgan de la ventana sin haberse buscado.
fn next_delay(report: &SweepReport) -> Duration {
    let limit = SWEEP_BATCH_LIMIT as usize;
    if report.auto_fetch_candidates >= limit || report.retry_candidates >= limit {
        BACKLOG_INTERVAL
    } else {
        TICK_INTERVAL
    }
}

/// Pistas que el próximo tick intentaría, separadas por motivo.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SweepPlan {
    pub auto_fetch: Vec<i64>,
    pub retry: Vec<i64>,
}

impl SweepPlan {
    pub fn is_empty(&self) -> bool {
        self.auto_fetch.is_empty() && self.retry.is_empty()
    }
}

/// Avance del barrido: si hay un tick en marcha y cuántas pistas quedan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct SweepProgress {
    pub running: bool,
    pub remaining: i64,
}

/// Resultado de un tick que sí corrió.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SweepReport {
    pub auto_fetch_candidates: usize,
    pub retry_candidates: usize,
    pub fetched: i64,
    pub failed: i64,
    pub skipped: i64,
}

/// `FROM … WHERE` de las pistas nunca buscadas; lo comparten la selección y el
/// recuento de pendientes.
fn new_track_source() -> String {
    format!(
        r#"
        FROM tracks t
        WHERE NOT {exists}
          AND NOT EXISTS (SELECT 1 FROM lyrics_resolution_failures f WHERE f.track_id = t.id)
          AND {marks}
        "#,
        exists = crate::services::lyrics_versions::unified_lyrics_exists_sql("t.id", false),
        marks = crate::commands::lyrics::lyrics_total_mark_exclusion("t.id"),
    )
}

/// Cada cuánto se insiste con una Fuente que no llegó a contestar. No espera a
/// la cadencia elegida, que es para las que dijeron que no hay letra; tampoco
/// tan seguido que castigue a un servicio caído durante días.
const TEMPORARY_RETRY: &str = "-6 hours";

/// `FROM … WHERE` de las pistas sin letra con todos sus fallos caducados, o con
/// alguno temporal de hace un rato. En este caso las Fuentes con un «no hay»
/// vigente se saltan: solo se pregunta a las que faltaron.
fn retry_source() -> String {
    format!(
        r#"
        FROM tracks t
        JOIN (
            SELECT track_id,
                   MAX(recorded_at) AS last_attempt,
                   MAX(expires_at) AS last_expiry,
                   MAX(CASE WHEN reason IN ('rate_limited', 'source_unavailable')
                            THEN recorded_at END) AS last_temporary
            FROM lyrics_resolution_failures
            GROUP BY track_id
        ) f ON f.track_id = t.id
        WHERE (f.last_expiry <= datetime('now')
               OR f.last_temporary <= datetime('now', '{TEMPORARY_RETRY}'))
          AND NOT {exists}
          AND {marks}
        "#,
        exists = crate::services::lyrics_versions::unified_lyrics_exists_sql("t.id", false),
        marks = crate::commands::lyrics::lyrics_total_mark_exclusion("t.id"),
    )
}

async fn new_track_candidates(db: &DbPool, limit: i64) -> Result<Vec<i64>, String> {
    let sql = format!(
        "SELECT t.id {} ORDER BY t.created_at DESC, t.id DESC LIMIT ?",
        new_track_source()
    );
    let rows: Vec<(i64,)> = sqlx::query_as(&sql)
        .bind(limit)
        .fetch_all(db)
        .await
        .map_err(|e| format!("lyrics sweep (new tracks) failed: {e}"))?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

async fn retry_candidates(db: &DbPool, limit: i64) -> Result<Vec<i64>, String> {
    let sql = format!(
        "SELECT t.id {} ORDER BY f.last_attempt ASC, t.id ASC LIMIT ?",
        retry_source()
    );
    let rows: Vec<(i64,)> = sqlx::query_as(&sql)
        .bind(limit)
        .fetch_all(db)
        .await
        .map_err(|e| format!("lyrics sweep (retry) failed: {e}"))?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

/// Qué categorías están activas según los ajustes: (auto-fetch, reintentos).
fn enabled_categories(config: &crate::download::lyrics::LyricsEngineConfig) -> (bool, bool) {
    let retry = config.retry_failed && !config.retry_frequency.trim().eq_ignore_ascii_case("never");
    (config.auto_fetch_on_import, retry)
}

/// Todas las pistas que faltan por intentar, sin el tope por tick.
async fn pending_count(db: &DbPool) -> Result<i64, String> {
    let config = crate::commands::lyrics::load_lyrics_engine_config(db).await;
    let (auto_fetch, retry) = enabled_categories(&config);
    let mut total = 0;
    for (enabled, source) in [(auto_fetch, new_track_source()), (retry, retry_source())] {
        if enabled {
            let count: i64 = sqlx::query_scalar(&format!("SELECT COUNT(*) {source}"))
                .fetch_one(db)
                .await
                .map_err(|e| format!("lyrics sweep (pending count) failed: {e}"))?;
            total += count;
        }
    }
    Ok(total)
}

/// Qué intentaría un tick ahora mismo, según los ajustes persistidos.
pub async fn plan_sweep(db: &DbPool, limit: i64) -> Result<SweepPlan, String> {
    let config = crate::commands::lyrics::load_lyrics_engine_config(db).await;
    let (auto_enabled, retry_enabled) = enabled_categories(&config);
    let auto_fetch = if auto_enabled {
        new_track_candidates(db, limit).await?
    } else {
        Vec::new()
    };
    let retry = if retry_enabled {
        retry_candidates(db, limit).await?
    } else {
        Vec::new()
    };
    Ok(SweepPlan { auto_fetch, retry })
}

/// Un tick: planifica y busca pista a pista. Cede en cuanto el usuario tiene un
/// lote en marcha (no ocupa su ranura, así que nunca lo rechaza) y para en
/// cuanto se apagan los dos ajustes. `on_progress` recibe las pistas que
/// quedan antes de la primera, tras cada una y al terminar.
pub async fn run_sweep_once(
    db: &DbPool,
    on_progress: &(dyn Fn(SweepProgress) + Send + Sync),
) -> Result<SweepReport, String> {
    use crate::commands::lyrics::BatchTrackOutcome;

    let plan = plan_sweep(db, SWEEP_BATCH_LIMIT).await?;
    let mut report = SweepReport {
        auto_fetch_candidates: plan.auto_fetch.len(),
        retry_candidates: plan.retry.len(),
        ..Default::default()
    };
    let mut remaining = if plan.is_empty() {
        0
    } else {
        pending_count(db).await?
    };
    if remaining > 0 {
        on_progress(SweepProgress {
            running: true,
            remaining,
        });
    }
    let candidates = plan
        .auto_fetch
        .iter()
        .map(|id| (*id, false))
        .chain(plan.retry.iter().map(|id| (*id, true)));
    for (track_id, is_retry) in candidates {
        if crate::commands::lyrics::lyrics_batch_is_running() {
            break;
        }
        let config = crate::commands::lyrics::load_lyrics_engine_config(db).await;
        let still_enabled = if is_retry {
            config.retry_failed
        } else {
            config.auto_fetch_on_import
        };
        if !still_enabled {
            continue;
        }
        match crate::commands::lyrics::batch_fetch_track(db, track_id).await {
            Ok(BatchTrackOutcome::Saved) => report.fetched += 1,
            Ok(BatchTrackOutcome::NotFound) => report.failed += 1,
            Ok(BatchTrackOutcome::BlockedByMark | BatchTrackOutcome::AlreadyPresent) => {
                report.skipped += 1
            }
            Err(error) => {
                tracing::warn!(track_id, error = %error, "lyrics sweep: track failed");
                report.failed += 1;
            }
        }
        remaining = (remaining - 1).max(0);
        on_progress(SweepProgress {
            running: true,
            remaining,
        });
        tokio::time::sleep(TRACK_PAUSE).await;
    }
    on_progress(SweepProgress {
        running: false,
        remaining,
    });
    Ok(report)
}

/// Lanza el barrido periódico: primer tick tras un respiro de arranque, luego
/// cada media hora (cada minuto mientras haya cola). Los ajustes se leen en cada
/// tick, así que un cambio en Ajustes → Letras aplica sin reiniciar.
pub fn spawn_background_sweep(db: DbPool, app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        use tauri::Emitter;
        let emit = move |progress: SweepProgress| {
            // Literal a propósito: la puerta de simetría de eventos lo lee.
            if let Err(error) = app.emit("lyrics-sweep-progress", progress) {
                tracing::warn!(error = %error, "lyrics sweep: progress event failed");
            }
        };
        tokio::time::sleep(FIRST_TICK_DELAY).await;
        loop {
            let delay = match run_sweep_once(&db, &emit).await {
                Ok(report) => {
                    if report.auto_fetch_candidates + report.retry_candidates > 0 {
                        tracing::info!(?report, "lyrics background sweep finished");
                    }
                    next_delay(&report)
                }
                Err(error) => {
                    tracing::warn!(error = %error, "lyrics background sweep skipped");
                    TICK_INTERVAL
                }
            };
            tokio::time::sleep(delay).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn pool() -> DbPool {
        let pool = crate::db::test_migrated_memory_pool().await;
        // Sin Fuentes habilitadas el motor no sale a la red: los tests del
        // barrido ejercitan la selección y la cola, no los proveedores.
        sqlx::query("UPDATE lyrics_provider_settings SET enabled = 0")
            .execute(&pool)
            .await
            .unwrap();
        pool
    }

    async fn set_config(pool: &DbPool, auto: bool, retry: bool, frequency: &str) {
        sqlx::query(
            "UPDATE lyrics_config SET auto_fetch_on_import = ?, retry_failed = ?, retry_frequency = ? WHERE id = 1",
        )
        .bind(auto)
        .bind(retry)
        .bind(frequency)
        .execute(pool)
        .await
        .unwrap();
    }

    async fn track(pool: &DbPool, id: i64, created: &str) {
        sqlx::query("INSERT INTO tracks (id, title, created_at) VALUES (?, ?, ?)")
            .bind(id)
            .bind(format!("Song {id}"))
            .bind(created)
            .execute(pool)
            .await
            .unwrap();
    }

    async fn failure(pool: &DbPool, track_id: i64, recorded: &str, expires: &str) {
        sqlx::query(
            "INSERT INTO lyrics_resolution_failures (track_id, provider_id, reason, detail, recorded_at, expires_at) \
             VALUES (?, 'lrclib_synced', 'not_found', 'x', ?, ?)",
        )
        .bind(track_id)
        .bind(recorded)
        .bind(expires)
        .execute(pool)
        .await
        .unwrap();
    }

    async fn lyric(pool: &DbPool, track_id: i64) {
        sqlx::query("INSERT INTO lyrics (track_id, format, content) VALUES (?, 'plain', 'la la')")
            .bind(track_id)
            .execute(pool)
            .await
            .unwrap();
    }

    async fn at(pool: &DbPool, modifier: &str) -> String {
        sqlx::query_scalar(&format!("SELECT datetime('now', '{modifier}')"))
            .fetch_one(pool)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn auto_fetch_on_import_selects_every_never_searched_track_newest_first() {
        let pool = pool().await;
        let recent = at(&pool, "-1 hours").await;
        track(&pool, 1, &recent).await; // nueva y sin letra: candidata
        track(&pool, 2, &recent).await; // nueva pero con letra
        lyric(&pool, 2).await;
        track(&pool, 3, &recent).await; // nueva pero ya se intentó
        failure(&pool, 3, &recent, &at(&pool, "+3 days").await).await;
        track(&pool, 4, "2020-01-01 00:00:00").await; // antigua y nunca buscada: también candidata
        track(&pool, 5, &recent).await; // nueva pero con Marca de borrado total
        sqlx::query("INSERT INTO lyrics_deletion_marks (track_id, format) VALUES (5, '*')")
            .execute(&pool)
            .await
            .unwrap();

        set_config(&pool, true, false, "weekly").await;
        let plan = plan_sweep(&pool, 50).await.unwrap();
        assert_eq!(plan.auto_fetch, vec![1, 4], "las recientes primero");
        assert!(plan.retry.is_empty());

        set_config(&pool, false, false, "weekly").await;
        let plan = plan_sweep(&pool, 50).await.unwrap();
        assert!(plan.is_empty(), "con el ajuste apagado no se busca nada");
    }

    #[tokio::test]
    async fn retry_failed_selects_expired_failures_oldest_attempt_first() {
        let pool = pool().await;
        let old = at(&pool, "-10 days").await;
        let older = at(&pool, "-20 days").await;
        let expired = at(&pool, "-1 days").await;
        let future = at(&pool, "+2 days").await;
        track(&pool, 1, &old).await;
        failure(&pool, 1, &old, &expired).await; // caducó, intento más reciente
        track(&pool, 2, &old).await;
        failure(&pool, 2, &older, &expired).await; // caducó, intento más antiguo
        track(&pool, 3, &old).await;
        failure(&pool, 3, &old, &future).await; // todavía vigente
        track(&pool, 4, &old).await;
        failure(&pool, 4, &old, &expired).await; // caducó pero ahora tiene letra
        lyric(&pool, 4).await;
        track(&pool, 5, &old).await; // nunca se intentó: no es un reintento

        set_config(&pool, false, true, "weekly").await;
        let plan = plan_sweep(&pool, 50).await.unwrap();
        assert!(plan.auto_fetch.is_empty());
        assert_eq!(plan.retry, vec![2, 1]);

        set_config(&pool, false, false, "weekly").await;
        assert!(plan_sweep(&pool, 50).await.unwrap().is_empty());

        set_config(&pool, false, true, "never").await;
        assert!(
            plan_sweep(&pool, 50).await.unwrap().is_empty(),
            "`never` apaga el barrido de reintentos"
        );
    }

    /// Una Fuente que contestó «no hay» y otra caída: la segunda no espera a la
    /// cadencia semanal de la primera.
    #[tokio::test]
    async fn a_temporary_failure_is_retried_before_the_chosen_cadence() {
        let pool = pool().await;
        let recent = at(&pool, "-1 hours").await;
        let earlier = at(&pool, "-7 hours").await;
        let future = at(&pool, "+6 days").await;
        for (id, attempt, reason) in [
            (1, &earlier, "source_unavailable"),
            (2, &recent, "rate_limited"),
            (3, &earlier, "policy_rejected"),
        ] {
            track(&pool, id, &earlier).await;
            failure(&pool, id, attempt, &future).await;
            sqlx::query(
                "INSERT INTO lyrics_resolution_failures (track_id, provider_id, reason, detail, recorded_at, expires_at) \
                 VALUES (?, 'kugou', ?, 'x', ?, ?)",
            )
            .bind(id)
            .bind(reason)
            .bind(attempt)
            .bind(&future)
            .execute(&pool)
            .await
            .unwrap();
        }
        set_config(&pool, false, true, "weekly").await;
        assert_eq!(plan_sweep(&pool, 50).await.unwrap().retry, vec![1]);
        let skipped = crate::services::lyrics_negative_cache::active_failed_sources(&pool, 1)
            .await
            .unwrap();
        assert!(
            skipped.contains("lrclib_synced") && !skipped.contains("kugou"),
            "solo se vuelve a preguntar a la que no contestó: {skipped:?}"
        );
    }

    #[tokio::test]
    async fn a_tick_fetches_every_planned_track() {
        let pool = pool().await;
        let recent = at(&pool, "-1 hours").await;
        let expired = at(&pool, "-1 days").await;
        track(&pool, 1, &recent).await;
        track(&pool, 2, "2020-01-01 00:00:00").await;
        failure(&pool, 2, &expired, &expired).await;
        set_config(&pool, true, true, "daily").await;

        let seen = std::sync::Mutex::new(Vec::new());
        let report = run_sweep_once(&pool, &|p| seen.lock().unwrap().push(p))
            .await
            .unwrap();
        let seen = seen.into_inner().unwrap();
        assert_eq!(
            seen.iter().map(|p| p.remaining).collect::<Vec<_>>(),
            vec![2, 1, 0, 0],
            "antes de la primera, tras cada una y al terminar"
        );
        assert!(
            !seen.last().unwrap().running,
            "el último aviso cierra el tick"
        );
        assert_eq!(report.auto_fetch_candidates, 1);
        assert_eq!(report.retry_candidates, 1);
        assert_eq!(
            report.fetched + report.failed + report.skipped,
            2,
            "cada candidata se intentó: {report:?}"
        );
    }

    #[tokio::test]
    async fn pending_count_covers_the_whole_backlog_and_follows_the_switches() {
        let pool = pool().await;
        let recent = at(&pool, "-1 hours").await;
        for id in 1..=SWEEP_BATCH_LIMIT + 5 {
            track(&pool, id, &recent).await;
        }
        set_config(&pool, true, true, "weekly").await;
        assert_eq!(pending_count(&pool).await.unwrap(), SWEEP_BATCH_LIMIT + 5);
        set_config(&pool, false, true, "weekly").await;
        assert_eq!(pending_count(&pool).await.unwrap(), 0);
    }

    #[test]
    fn a_full_batch_comes_back_within_a_minute() {
        let mut report = SweepReport {
            auto_fetch_candidates: SWEEP_BATCH_LIMIT as usize,
            ..Default::default()
        };
        assert_eq!(next_delay(&report), BACKLOG_INTERVAL);
        report.auto_fetch_candidates = 3;
        assert_eq!(next_delay(&report), TICK_INTERVAL);
    }
}
