-- D12 (#124): SoundCloud ya tiene adaptador nativo de descarga, así que
-- `supports_download` vuelve a 1 (ADR-0009). Deshace para él lo de 0138.
UPDATE services SET supports_download = 1 WHERE name = 'soundcloud';
