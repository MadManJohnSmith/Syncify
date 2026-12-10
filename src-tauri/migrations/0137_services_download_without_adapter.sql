-- Migration 0137: Deezer y SoundCloud no son descargables sin adaptador (#665).
--
-- ADR-0009 exige que `services.supports_download` refleje el adaptador real.
-- La semilla de 0002 los dejó en 1 y el registro de proveedores solo tiene
-- Qobuz, Tidal y Amazon: el preflight los ofrecía y la descarga fallaba.
-- Vuelven a 1 en la migración que acompañe a su adaptador (#123/#124).
UPDATE services SET supports_download = 0 WHERE name IN ('deezer', 'soundcloud');
