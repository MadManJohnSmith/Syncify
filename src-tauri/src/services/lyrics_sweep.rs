//! Barrido de fondo de letras (#761, ADR-0017 decisión 7).
//!
//! Da efecto a dos ajustes de `lyrics_config` que antes solo se guardaban:
//!
//! - `auto_fetch_on_import`: busca letra para las pistas **nuevas** de la
//!   biblioteca, es decir, creadas en los últimos [`NEW_TRACK_WINDOW_DAYS`] días
//!   que no tienen letra, ni fallo registrado, ni Marca de borrado total. No hay
//!   marca de agua: una pista deja de ser candidata en cuanto se intenta (letra
//!   guardada o fallo en la caché negativa) o cuando envejece. Una biblioteca
//!   existente no se rellena de golpe al activar el ajuste; para eso está
//!   «Fetch missing lyrics».
//! - `retry_failed` + `retry_frequency`: reintenta las pistas sin letra cuyo
//!   fallo en la caché negativa ya caducó (`expires_at <= ahora` en todas sus
//!   Fuentes). La cadencia es la ventana de la caché negativa
//!   (`lyrics_negative_cache::ttl_hours`); `never` apaga el barrido. Los más
//!   antiguos primero, así `always` rota en vez de repetir las mismas pistas.
//!
//! Va pista a pista y cede ante los lotes del usuario. Se cancela apagando el
//! ajuste, y no emite `lyrics-fetch-progress` para no mezclarse con el diálogo
//! de lote del usuario.

use std::time::Duration;

use crate::DbPool;

/// Una pista cuenta como «nueva» durante este número de días desde que entró a
/// la base local.
pub const NEW_TRACK_WINDOW_DAYS: i64 = 7;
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

/// Resultado de un tick que sí corrió.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SweepReport {
    pub auto_fetch_candidates: usize,
    pub retry_candidates: usize,
    pub fetched: i64,
    pub failed: i64,
    pub skipped: i64,
}

async fn new_track_candidates(db: &DbPool, limit: i64) -> Result<Vec<i64>, String> {
    let sql = format!(
        r#"
        SELECT t.id
        FROM tracks t
        WHERE t.created_at >= datetime('now', '-{days} days')
          AND NOT {exists}
          AND NOT EXISTS (SELECT 1 FROM lyrics_resolution_failures f WHERE f.track_id = t.id)
          AND {marks}
        ORDER BY t.id
        LIMIT ?
        "#,
        days = NEW_TRACK_WINDOW_DAYS,
        exists = crate::services::lyrics_versions::unified_lyrics_exists_sql("t.id", false),
        marks = crate::commands::lyrics::lyrics_total_mark_exclusion("t.id"),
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
        r#"
        SELECT t.id
        FROM tracks t
        JOIN (
            SELECT track_id,
                   MAX(recorded_at) AS last_attempt,
                   MAX(expires_at) AS last_expiry
            FROM lyrics_resolution_failures
            GROUP BY track_id
        ) f ON f.track_id = t.id
        WHERE f.last_expiry <= datetime('now')
          AND NOT {exists}
          AND {marks}
        ORDER BY f.last_attempt ASC, t.id ASC
        LIMIT ?
        "#,
        exists = crate::services::lyrics_versions::unified_lyrics_exists_sql("t.id", false),
        marks = crate::commands::lyrics::lyrics_total_mark_exclusion("t.id"),
    );
    let rows: Vec<(i64,)> = sqlx::query_as(&sql)
        .bind(limit)
        .fetch_all(db)
        .await
        .map_err(|e| format!("lyrics sweep (retry) failed: {e}"))?;
    Ok(rows.into_iter().map(|(id,)| id).collect())
}

/// Qué intentaría un tick ahora mismo, según los ajustes persistidos.
pub async fn plan_sweep(db: &DbPool, limit: i64) -> Result<SweepPlan, String> {
    let config = crate::commands::lyrics::load_lyrics_engine_config(db).await;
    let auto_fetch = if config.auto_fetch_on_import {
        new_track_candidates(db, limit).await?
    } else {
        Vec::new()
    };
    let retry_enabled =
        config.retry_failed && !config.retry_frequency.trim().eq_ignore_ascii_case("never");
    let retry = if retry_enabled {
        retry_candidates(db, limit).await?
    } else {
        Vec::new()
    };
    Ok(SweepPlan { auto_fetch, retry })
}

/// Un tick: planifica y busca pista a pista. Cede en cuanto el usuario tiene un
/// lote en marcha (no ocupa su ranura, así que nunca lo rechaza) y para en
/// cuanto se apagan los dos ajustes.
pub async fn run_sweep_once(db: &DbPool) -> Result<SweepReport, String> {
    use crate::commands::lyrics::BatchTrackOutcome;

    let plan = plan_sweep(db, SWEEP_BATCH_LIMIT).await?;
    let mut report = SweepReport {
        auto_fetch_candidates: plan.auto_fetch.len(),
        retry_candidates: plan.retry.len(),
        ..Default::default()
    };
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
        tokio::time::sleep(TRACK_PAUSE).await;
    }
    Ok(report)
}

/// Lanza el barrido periódico: primer tick tras un respiro de arranque, luego
/// cada media hora (cada minuto mientras haya cola). Los ajustes se leen en cada
/// tick, así que un cambio en Ajustes → Letras aplica sin reiniciar.
pub fn spawn_background_sweep(db: DbPool) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_TICK_DELAY).await;
        loop {
            let delay = match run_sweep_once(&db).await {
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
    async fn auto_fetch_on_import_selects_only_new_tracks_that_need_lyrics() {
        let pool = pool().await;
        let recent = at(&pool, "-1 hours").await;
        track(&pool, 1, &recent).await; // nueva y sin letra: candidata
        track(&pool, 2, &recent).await; // nueva pero con letra
        lyric(&pool, 2).await;
        track(&pool, 3, &recent).await; // nueva pero ya se intentó
        failure(&pool, 3, &recent, &at(&pool, "+3 days").await).await;
        track(&pool, 4, "2020-01-01 00:00:00").await; // antigua: biblioteca existente
        track(&pool, 5, &recent).await; // nueva pero con Marca de borrado total
        sqlx::query("INSERT INTO lyrics_deletion_marks (track_id, format) VALUES (5, '*')")
            .execute(&pool)
            .await
            .unwrap();

        set_config(&pool, true, false, "weekly").await;
        let plan = plan_sweep(&pool, 50).await.unwrap();
        assert_eq!(plan.auto_fetch, vec![1]);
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

    #[tokio::test]
    async fn a_tick_fetches_every_planned_track() {
        let pool = pool().await;
        let recent = at(&pool, "-1 hours").await;
        let expired = at(&pool, "-1 days").await;
        track(&pool, 1, &recent).await;
        track(&pool, 2, "2020-01-01 00:00:00").await;
        failure(&pool, 2, &expired, &expired).await;
        set_config(&pool, true, true, "daily").await;

        let report = run_sweep_once(&pool).await.unwrap();
        assert_eq!(report.auto_fetch_candidates, 1);
        assert_eq!(report.retry_candidates, 1);
        assert_eq!(
            report.fetched + report.failed + report.skipped,
            2,
            "cada candidata se intentó: {report:?}"
        );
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
