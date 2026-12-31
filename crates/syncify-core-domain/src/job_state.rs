//! Política de programación de reintentos para jobs de descarga (`download_queue`).
//!
//! Solo el cálculo puro de reintentos (`JobState::retry_verdict_within`,
//! `RetryVerdict` y `MAX_AUTOMATIC_ATTEMPTS`) vive en este módulo; las
//! transiciones de estado de la cola se aplican mediante `UPDATE ... WHERE`
//! condicionales en `src-tauri` (ver nota de estado en ADR-0022).

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::errors::ErrorTaxonomy;

/// Intentos automáticos antes de declarar el fallo permanente.
pub const MAX_AUTOMATIC_ATTEMPTS: u32 = 5;

/// Backoff por intento (índice = intentos ya consumidos): 1m, 5m, 15m, 1h, 4h.
const BACKOFF_SCHEDULE: [Duration; 5] = [
    Duration::from_secs(60),
    Duration::from_secs(5 * 60),
    Duration::from_secs(15 * 60),
    Duration::from_secs(60 * 60),
    Duration::from_secs(4 * 60 * 60),
];

/// Jitter del backoff, como fracción del escalón: el delay efectivo cae en
/// `±BACKOFF_JITTER_FRACTION` del escalón. Sin jitter, todos los jobs que
/// fallaron en la misma ventana reintentan exactamente a la hora programada y
/// la tormenta vuelve sincronizada cada escalón.
const BACKOFF_JITTER_FRACTION: f64 = 0.25;

/// Estado de una fila de `download_queue`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum JobState {
    Queued,
    Downloading,
    Complete,
    Failed,
    Cancelled,
}

/// Veredicto de reintento para un job fallido.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryVerdict {
    /// No se reintenta: clase terminal o presupuesto agotado.
    Permanent,
    /// Se reintenta en ese instante (`next_attempt_at`).
    RetryAt(Instant),
}

impl JobState {
    /// Calcula el veredicto de reintento con jitter determinista por semilla y
    /// presupuesto configurable (`budget` reintentos automáticos; 0 desactiva
    /// el reintento, #782).
    ///
    /// Solo un `Failed` reintenta; una clase terminal fuerza `Permanent` sobre
    /// el presupuesto. La semilla — en la práctica el id de la fila — reparte
    /// el delay en `±BACKOFF_JITTER_FRACTION` del escalón de forma reproducible
    /// (misma semilla, mismo veredicto), repitiendo el último escalón si
    /// `attempts` supera la tabla. El suelo `retry_after` de `RateLimited` se
    /// aplica después del jitter, así que la directiva del servidor nunca se
    /// acorta.
    pub fn retry_verdict_within(
        &self,
        class: &ErrorTaxonomy,
        attempts: u32,
        budget: u32,
        now: Instant,
        seed: u64,
    ) -> RetryVerdict {
        if !self.has_retry(class, attempts, budget) {
            return RetryVerdict::Permanent;
        }
        let jittered = backoff_step(attempts).mul_f64(1.0 + jitter_fraction(seed));
        RetryVerdict::RetryAt(now + Self::effective_delay(class, jittered))
    }

    /// ¿Hay reintento para este estado con esta clase y este presupuesto?
    fn has_retry(&self, class: &ErrorTaxonomy, attempts: u32, budget: u32) -> bool {
        *self == JobState::Failed && class.is_retryable() && attempts < budget
    }

    /// Escalón efectivo: la directiva `retry_after` del servidor es un suelo
    /// y nunca se acorta por el jitter.
    fn effective_delay(class: &ErrorTaxonomy, step: Duration) -> Duration {
        match class {
            ErrorTaxonomy::RateLimited {
                retry_after_sec: Some(secs),
                ..
            } => step.max(Duration::from_secs(*secs)),
            _ => step,
        }
    }
}

/// Escalón del schedule para `attempts` intentos ya consumidos.
fn backoff_step(attempts: u32) -> Duration {
    BACKOFF_SCHEDULE[(attempts as usize).min(BACKOFF_SCHEDULE.len() - 1)]
}

/// Fracción de jitter en `[-FRACTION, FRACTION)` para una semilla, vía
/// splitmix64. El hash hace que ids contiguos (1, 2, 3…) no produzcan
/// fracciones contiguas: la manada se reparte aunque las filas sean vecinas.
fn jitter_fraction(seed: u64) -> f64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    let unit = (z >> 11) as f64 / (1u64 << 53) as f64;
    (unit * 2.0 - 1.0) * BACKOFF_JITTER_FRACTION
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_presupuesto_elegido_sustituye_al_automatico() {
        let now = tick();
        let verdict = |attempts, budget| {
            JobState::Failed.retry_verdict_within(&retryable(), attempts, budget, now, 7)
        };
        // 0 reintentos: ni el primero.
        assert_eq!(verdict(0, 0), RetryVerdict::Permanent);
        assert!(matches!(verdict(1, 2), RetryVerdict::RetryAt(_)));
        assert_eq!(verdict(2, 2), RetryVerdict::Permanent);
        // Por encima del schedule, el último escalón se repite.
        assert!(matches!(
            verdict(MAX_AUTOMATIC_ATTEMPTS, MAX_AUTOMATIC_ATTEMPTS + 1),
            RetryVerdict::RetryAt(_)
        ));
    }

    fn tick() -> Instant {
        Instant::now()
    }

    fn retryable() -> ErrorTaxonomy {
        ErrorTaxonomy::TemporaryNetworkFailure {
            endpoint: "qobuz".into(),
            message: "reset".into(),
        }
    }

    fn terminal() -> ErrorTaxonomy {
        ErrorTaxonomy::AuthInvalid {
            message: "bad credentials".into(),
        }
    }

    #[test]
    fn retryable_failures_follow_the_declared_backoff() {
        let expected = [60u64, 300, 900, 3600, 14400];
        for (attempts, secs) in expected.iter().enumerate() {
            assert_eq!(
                backoff_step(attempts as u32).as_secs(),
                *secs,
                "attempt {attempts}"
            );
        }
        assert_eq!(
            backoff_step(expected.len() as u32).as_secs(),
            *expected.last().unwrap(),
            "attempts beyond schedule repeat the last step"
        );
    }

    #[test]
    fn budget_exhaustion_is_permanent() {
        assert_eq!(
            JobState::Failed.retry_verdict_within(
                &retryable(),
                MAX_AUTOMATIC_ATTEMPTS,
                MAX_AUTOMATIC_ATTEMPTS,
                tick(),
                0
            ),
            RetryVerdict::Permanent
        );
    }

    #[test]
    fn terminal_class_is_permanent_regardless_of_attempts() {
        assert_eq!(
            JobState::Failed.retry_verdict_within(
                &terminal(),
                0,
                MAX_AUTOMATIC_ATTEMPTS,
                tick(),
                0
            ),
            RetryVerdict::Permanent
        );
    }

    #[test]
    fn rate_limit_directive_is_a_floor_for_backoff() {
        let now = tick();
        let big = ErrorTaxonomy::RateLimited {
            provider: "qobuz".into(),
            retry_after_sec: Some(9000),
        };
        match JobState::Failed.retry_verdict_within(&big, 0, MAX_AUTOMATIC_ATTEMPTS, now, 7) {
            RetryVerdict::RetryAt(at) => assert_eq!((at - now).as_secs(), 9000),
            RetryVerdict::Permanent => panic!("rate limited must retry"),
        }
        let small = ErrorTaxonomy::RateLimited {
            provider: "qobuz".into(),
            retry_after_sec: Some(5),
        };
        let baseline =
            JobState::Failed.retry_verdict_within(&retryable(), 0, MAX_AUTOMATIC_ATTEMPTS, now, 7);
        assert_eq!(
            JobState::Failed.retry_verdict_within(&small, 0, MAX_AUTOMATIC_ATTEMPTS, now, 7),
            baseline,
            "jittered backoff wins over smaller retry_after_sec"
        );
    }

    #[test]
    fn jittered_verdict_stays_within_the_step_bounds() {
        let now = tick();
        for attempts in 0..BACKOFF_SCHEDULE.len() as u32 {
            let step = BACKOFF_SCHEDULE[attempts as usize];
            for seed in 0..500u64 {
                match JobState::Failed.retry_verdict_within(
                    &retryable(),
                    attempts,
                    MAX_AUTOMATIC_ATTEMPTS,
                    now,
                    seed,
                ) {
                    RetryVerdict::RetryAt(at) => {
                        let delay = at - now;
                        let lower = step.mul_f64(1.0 - BACKOFF_JITTER_FRACTION);
                        let upper = step.mul_f64(1.0 + BACKOFF_JITTER_FRACTION);
                        assert!(
                            delay >= lower - Duration::from_millis(1)
                                && delay <= upper + Duration::from_millis(1),
                            "seed {seed} attempt {attempts}: {delay:?} outside {lower:?}..{upper:?}"
                        );
                    }
                    RetryVerdict::Permanent => panic!("attempt {attempts} must retry"),
                }
            }
        }
    }

    #[test]
    fn jitter_is_deterministic_per_seed() {
        let now = tick();
        let a =
            JobState::Failed.retry_verdict_within(&retryable(), 0, MAX_AUTOMATIC_ATTEMPTS, now, 42);
        let b =
            JobState::Failed.retry_verdict_within(&retryable(), 0, MAX_AUTOMATIC_ATTEMPTS, now, 42);
        assert_eq!(a, b, "same seed must reproduce the same verdict");
    }

    #[test]
    fn contiguous_seeds_spread_the_herd() {
        let now = tick();
        let delays: Vec<u64> = (1..=64u64)
            .map(|seed| {
                match JobState::Failed.retry_verdict_within(
                    &retryable(),
                    0,
                    MAX_AUTOMATIC_ATTEMPTS,
                    now,
                    seed,
                ) {
                    RetryVerdict::RetryAt(at) => (at - now).as_secs(),
                    RetryVerdict::Permanent => panic!("must retry"),
                }
            })
            .collect();
        // El escalón de 60 s con ±25 % cubre 30 valores de segundo (45..75);
        // sin jitter, los 64 vecinos caerían en UNO. El hash debe repartirlos
        // por la ventana, no concentrarlos.
        let distinct = delays
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len();
        assert!(
            distinct >= 15,
            "64 vecinos produjeron solo {distinct} delays distintos (techo físico: 30): la manada no se reparte"
        );
    }

    #[test]
    fn rate_limit_floor_survives_the_jitter() {
        let now = tick();
        let big = ErrorTaxonomy::RateLimited {
            provider: "qobuz".into(),
            retry_after_sec: Some(9000),
        };
        for seed in 0..100u64 {
            match JobState::Failed.retry_verdict_within(&big, 0, MAX_AUTOMATIC_ATTEMPTS, now, seed)
            {
                RetryVerdict::RetryAt(at) => assert_eq!(
                    (at - now).as_secs(),
                    9000,
                    "the server directive is a floor, jitter must not shorten it"
                ),
                RetryVerdict::Permanent => panic!("rate limited must retry"),
            }
        }
    }

    #[test]
    fn permanent_verdicts_ignore_the_seed() {
        let now = tick();
        for seed in [0u64, 1, 12345] {
            assert_eq!(
                JobState::Failed.retry_verdict_within(
                    &terminal(),
                    0,
                    MAX_AUTOMATIC_ATTEMPTS,
                    now,
                    seed
                ),
                RetryVerdict::Permanent
            );
            assert_eq!(
                JobState::Failed.retry_verdict_within(
                    &retryable(),
                    MAX_AUTOMATIC_ATTEMPTS,
                    MAX_AUTOMATIC_ATTEMPTS,
                    now,
                    seed
                ),
                RetryVerdict::Permanent
            );
        }
    }

    #[test]
    fn only_failed_jobs_have_a_retry_verdict() {
        for state in [
            JobState::Queued,
            JobState::Downloading,
            JobState::Complete,
            JobState::Cancelled,
        ] {
            assert_eq!(
                state.retry_verdict_within(&retryable(), 0, MAX_AUTOMATIC_ATTEMPTS, tick(), 0),
                RetryVerdict::Permanent
            );
        }
    }
}
