-- Migration 0162: racha de fragmentos de 30 s por cuenta (#585).
--
-- Qobuz contesta con una URL válida aunque la cuenta ya no tenga derecho a
-- escuchar: lo que llega es un fragmento de 30 s. `preview_streak` cuenta las
-- pistas distintas y seguidas en las que pasó, y vuelve a 0 con la primera
-- entrega completa. Solo sirve para avisar en la ficha: no decide el enrutado.
--
-- `preview_last_track` es la última pista contada (id del servicio), para que
-- reintentar la misma no sume: puede ser esa pista y no la cuenta.
ALTER TABLE accounts ADD COLUMN preview_streak INTEGER NOT NULL DEFAULT 0;
ALTER TABLE accounts ADD COLUMN preview_last_track INTEGER;
