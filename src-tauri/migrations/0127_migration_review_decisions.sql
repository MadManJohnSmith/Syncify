-- Migration 0127 (M04, issue #169): decisiones de revisión de dudosos.
--
-- Antes de empezar, la vista de migración muestra los ítems cuyo match quedó
-- por debajo del umbral (o no existe) y permite resolverlos de dos formas:
-- aceptar un destino concreto o omitir el ítem. La decisión es durable para
-- que el job que arranque después la aplique sin re-buscar, y para que el
-- usuario pueda cambiarla mientras siga en revisión.
--
-- El sujeto es el ítem de origen en su ruta exacta: servicio y cuenta de
-- origen, servicio y cuenta de destino, colección e id externo. Las cuentas
-- nulas son un ámbito real (origen service-wide, destino por defecto), no un
-- comodín: `IS` mantiene esa distinción y el índice único la respeta con
-- `COALESCE(..., -1)`.
--
-- `action = 'match'` exige `destination_id`; `action = 'skip'` exige que no
-- lo haya. Un `clear` del comando borra la fila: no hay estado "vacío" que
-- pueda confundirse con una decisión.
CREATE TABLE migration_review_decisions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    source_service TEXT NOT NULL,
    source_account_id INTEGER,
    destination_service TEXT NOT NULL,
    destination_account_id INTEGER,
    collection TEXT NOT NULL DEFAULT 'tracks',
    source_external_id TEXT NOT NULL,
    action TEXT NOT NULL CHECK (action IN ('match', 'skip')),
    destination_id TEXT,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CHECK (
        (action = 'match' AND destination_id IS NOT NULL AND TRIM(destination_id) <> '')
        OR (action = 'skip' AND destination_id IS NULL)
    )
);

CREATE UNIQUE INDEX migration_review_decisions_identity
    ON migration_review_decisions (
        source_service,
        COALESCE(source_account_id, -1),
        destination_service,
        COALESCE(destination_account_id, -1),
        collection,
        source_external_id
    );
