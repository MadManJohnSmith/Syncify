//! Reintentos de red según Ajustes → Advanced → Network (#782).
//!
//! `advanced_settings.max_retries` y `retry_delay_seconds` los consumen los
//! clientes de servicio, la transferencia de la descarga y el reintento
//! automático de la cola. La app los carga al arrancar y cada escritor de
//! `advanced_settings` vuelve a cargarlos.
//!
//! Sin cargar (`None`) cada llamador conserva su presupuesto propio: es el caso
//! de las pruebas y de cualquier proceso que no abra la base de la app.

use std::sync::RwLock;
use std::time::Duration;

/// Cotas de la superficie de Ajustes (las mismas que aplica la UI).
pub const MAX_RETRIES_LIMIT: i64 = 10;
pub const MAX_RETRY_DELAY_SECS: i64 = 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NetworkSettings {
    /// Reintentos después del primer intento; 0 = no reintentar.
    pub max_retries: u32,
    /// Pausa fija antes de cada reintento.
    pub retry_delay: Duration,
}

static CURRENT: RwLock<Option<NetworkSettings>> = RwLock::new(None);

/// Ajustes cargados, si los hay.
pub fn current() -> Option<NetworkSettings> {
    CURRENT.read().map(|guard| *guard).unwrap_or(None)
}

fn set(value: Option<NetworkSettings>) {
    if let Ok(mut guard) = CURRENT.write() {
        *guard = value;
    }
}

/// Vuelve a leer la fila de ajustes. Un error de lectura conserva lo cargado.
pub async fn reload(db: &sqlx::SqlitePool) {
    let row: Result<Option<(i64, i64)>, sqlx::Error> = sqlx::query_as(
        "SELECT max_retries, retry_delay_seconds FROM advanced_settings WHERE id = 1",
    )
    .fetch_optional(db)
    .await;
    match row {
        Ok(row) => set(row.map(|(retries, delay)| NetworkSettings {
            max_retries: retries.clamp(0, MAX_RETRIES_LIMIT) as u32,
            retry_delay: Duration::from_secs(delay.clamp(0, MAX_RETRY_DELAY_SECS) as u64),
        })),
        Err(error) => tracing::warn!(%error, "Could not load the network retry settings"),
    }
}

/// Reintentos tras el primer intento; sin ajustes, `default_retries`.
pub fn retries(default_retries: u32) -> u32 {
    current().map_or(default_retries, |settings| settings.max_retries)
}

/// Intentos totales; sin ajustes, `default_attempts`.
pub fn max_attempts(default_attempts: u32) -> u32 {
    current().map_or(default_attempts, |settings| settings.max_retries + 1)
}

/// Pausa antes de reintentar; sin ajustes, `default_delay`.
pub fn delay(default_delay: Duration) -> Duration {
    current().map_or(default_delay, |settings| settings.retry_delay)
}

/// Pausa tras un 429: nunca menos de lo que pide el proveedor.
pub fn rate_limit_delay(server_delay: Duration) -> Duration {
    current().map_or(server_delay, |settings| {
        server_delay.max(settings.retry_delay)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn los_ajustes_guardados_mandan_sobre_el_presupuesto_de_cada_cliente() {
        let pool = crate::db::test_migrated_memory_pool().await;
        sqlx::query(
            "UPDATE advanced_settings SET max_retries = 99, retry_delay_seconds = 2 WHERE id = 1",
        )
        .execute(&pool)
        .await
        .unwrap();
        reload(&pool).await;

        // El valor fuera de rango se recorta a la cota de la superficie.
        assert_eq!(retries(3), 10);
        assert_eq!(max_attempts(3), 11);
        assert_eq!(delay(Duration::from_millis(500)), Duration::from_secs(2));
        assert_eq!(
            rate_limit_delay(Duration::from_secs(30)),
            Duration::from_secs(30)
        );
        assert_eq!(
            rate_limit_delay(Duration::from_millis(1)),
            Duration::from_secs(2)
        );

        set(None);
        assert_eq!(max_attempts(3), 3);
        assert_eq!(retries(3), 3);
        assert_eq!(delay(Duration::from_millis(7)), Duration::from_millis(7));
    }
}
