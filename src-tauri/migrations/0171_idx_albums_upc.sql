-- Migration 0171: Index albums(upc) so sync-time barcode matching uses an index
-- lookup instead of scanning idx_albums_title_search or albums.
CREATE INDEX IF NOT EXISTS idx_albums_upc ON albums(upc);
