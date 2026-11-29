-- Migration 0127: suscripción y vigencia por cuenta (90a, issue #443; ADR-0007 decisión 8).
--
-- Tres columnas nuevas en `accounts`, escritas solo por
-- `services::account_subscription`:
--
--   subscription_status      'unknown' | 'active' | 'expired'
--   subscription_valid_until instante (UTC) hasta el que la suscripción es
--                            vigente; NULL = el proveedor no dio fecha
--   subscription_checked_at  última vez que se leyó el estado del proveedor
--
-- Default seguro: toda cuenta existente queda 'unknown' y sin fecha, y una
-- cuenta así SIGUE enrutando descargas. «No sabemos» no es evidencia de
-- caducidad (la misma regla que 0095 fijó para `streaming_entitled = -1`):
-- el upgrade no puede dejar a nadie sin descargas. El refresco al sincronizar
-- y al reautenticar (#444) es quien escribe estado y fecha.
--
-- Una cuenta deja de enrutar descargas cuando no está vigente: estado
-- 'expired', o una `subscription_valid_until` ya pasada sea cual sea el
-- estado. El predicado vive en un solo sitio
-- (`account_subscription::ROUTES_DOWNLOADS_SQL`) y lo usan el orden de
-- fallback, el resolver de descargas y la descarga de catálogo.
--
-- El CHECK de la fecha impide guardar un texto que SQLite no sepa leer como
-- instante: `julianday()` de un texto ilegible es NULL y la cuenta se
-- trataría como «sin fecha», es decir, vigente.

ALTER TABLE accounts ADD COLUMN subscription_status TEXT NOT NULL DEFAULT 'unknown'
    CHECK (subscription_status IN ('unknown', 'active', 'expired'));

ALTER TABLE accounts ADD COLUMN subscription_valid_until TEXT
    CHECK (subscription_valid_until IS NULL OR julianday(subscription_valid_until) IS NOT NULL);

ALTER TABLE accounts ADD COLUMN subscription_checked_at TEXT;
