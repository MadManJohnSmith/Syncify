//! Escala del sync (issue #82; ADR-0006 decisiones 11-14 y 32): las dos
//! piezas que sacan del camino caliente la consulta por pista.
//!
//! - [`RunTrackMemo`]: «cada pista se enriquece una vez» (decisión 32). Una
//!   biblioteca real tiene ~30.000 pistas distintas y ~192.000 pertenencias:
//!   sin memo, cada aparición de una pista en otra playlist repetía la
//!   transacción completa del motor de enriquecimiento. El memo recuerda el
//!   resultado por entrada idéntica dentro de una corrida y devuelve lo que
//!   la repetición habría devuelto, sin tocar la BD.
//! - [`PlaylistMembershipBatch`]: las pertenencias de una playlist
//!   (`playlist_tracks` + `library_memberships` + el materializado
//!   `tracks.library_added_at`) se escriben por lote con `json_each`, en
//!   transacciones de [`MEMBERSHIP_CHUNK_ROWS`] filas como máximo, en vez de
//!   tres sentencias por pista.
//!
//! No bloquear la interfaz: cada lote es una transacción corta y el writer
//! cede el turno entre lotes, así que la lectura de la UI y la cancelación
//! (que se atiende en el límite de página) no esperan a una playlist entera.

use std::collections::HashMap;
use std::future::Future;

use serde::Serialize;
use sqlx::SqlitePool;

use crate::services::enrichment::{EnrichmentEngine, SyncTrackInput, SyncTrackResult};
use crate::services::library_membership::{MembershipCollection, LIBRARY_ADDED_AT_SET_SQL};

/// Filas por transacción de un lote de pertenencias. Acota cuánto retiene el
/// lock de escritura un lote: con ~300 pistas por playlist, la mayoría cabe
/// en uno o dos.
pub const MEMBERSHIP_CHUNK_ROWS: usize = 500;

/// Sentencias que [`PlaylistMembershipBatch::flush`] ejecuta por lote.
pub const STATEMENTS_PER_CHUNK: usize = 3;

/// Memo de la corrida: un resultado del motor por entrada distinta.
///
/// La clave es la entrada entera (`Debug` de [`SyncTrackInput`]): solo se
/// reutiliza un resultado cuando la repetición pediría exactamente lo mismo.
/// Un error no se recuerda: la siguiente aparición vuelve a intentarlo, como
/// antes.
#[derive(Default)]
pub struct RunTrackMemo {
    seen: HashMap<String, SyncTrackResult>,
    persisted: u64,
    reused: u64,
}

impl RunTrackMemo {
    pub fn new() -> Self {
        Self::default()
    }

    /// Persiste `input` con el motor real la primera vez que aparece en la
    /// corrida; las siguientes devuelven el resultado de una repetición.
    pub async fn persist(
        &mut self,
        engine: &EnrichmentEngine,
        db: &SqlitePool,
        input: SyncTrackInput,
    ) -> Result<SyncTrackResult, String> {
        // En el montón: el futuro del motor es grande y el brazo que llama ya
        // vive en un estado enorme; anidarlo por valor desborda la pila en
        // los binarios sin optimizar.
        self.persist_with(input, |input| {
            Box::pin(crate::commands::service::enrich_persist_with_locked_retry(
                engine, db, input,
            ))
        })
        .await
    }

    /// Igual que [`Self::persist`] con la persistencia inyectada: la prueba
    /// de carga cuenta las llamadas sin pagar el motor completo.
    pub async fn persist_with<F, Fut>(
        &mut self,
        input: SyncTrackInput,
        persist: F,
    ) -> Result<SyncTrackResult, String>
    where
        F: FnOnce(SyncTrackInput) -> Fut,
        Fut: Future<Output = Result<SyncTrackResult, String>>,
    {
        let key = format!("{input:?}");
        if let Some(first) = self.seen.get(&key) {
            self.reused += 1;
            return Ok(repeat_of(first));
        }
        let result = persist(input).await?;
        self.persisted += 1;
        self.seen.insert(key, result.clone());
        Ok(result)
    }

    /// Llamadas reales al motor en la corrida.
    pub fn persisted(&self) -> u64 {
        self.persisted
    }

    /// Apariciones resueltas sin tocar la BD.
    pub fn reused(&self) -> u64 {
        self.reused
    }
}

/// Lo que devuelve el motor al repetir una entrada que ya persistió: la pista,
/// su fuente y su entrada de biblioteca existen, así que nada es nuevo.
fn repeat_of(first: &SyncTrackResult) -> SyncTrackResult {
    SyncTrackResult {
        is_new_global_track: false,
        is_new_source_for_service: false,
        is_new_library_entry_for_account: false,
        is_already_present: true,
        is_new_import: false,
        ..first.clone()
    }
}

#[derive(Serialize)]
struct MembershipRow {
    t: i64,
    p: i64,
    a: Option<String>,
    i: Option<String>,
}

/// Qué hizo un [`PlaylistMembershipBatch::flush`]: filas pedidas, lotes y
/// sentencias ejecutadas. La prueba de carga fija que las sentencias crecen
/// con los lotes, no con las pistas.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FlushReport {
    pub rows: usize,
    pub chunks: usize,
    pub statements: usize,
}

impl FlushReport {
    pub fn add(&mut self, other: FlushReport) {
        self.rows += other.rows;
        self.chunks += other.chunks;
        self.statements += other.statements;
    }
}

/// Pertenencias de UNA playlist de UNA cuenta acumuladas durante su
/// expansión y escritas por lote al terminarla.
///
/// Mismo efecto que la escritura por pista que sustituye: `INSERT OR IGNORE`
/// en `playlist_tracks` (la posición choca igual que antes), pertenencia de
/// playlist idempotente por el índice único de 0112 y el materializado de
/// biblioteca recalculado para cada pista tocada, en el orden de llegada.
pub struct PlaylistMembershipBatch {
    account_id: i64,
    playlist_id: i64,
    rows: Vec<MembershipRow>,
}

impl PlaylistMembershipBatch {
    pub fn new(account_id: i64, playlist_id: i64) -> Self {
        Self {
            account_id,
            playlist_id,
            rows: Vec::new(),
        }
    }

    /// Añade una ocurrencia: pista local, posición del proveedor, ítem del
    /// proveedor para la pertenencia y `added_at` crudo si lo publica.
    pub fn push(
        &mut self,
        track_id: i64,
        position: i64,
        provider_item: Option<String>,
        added_at: Option<String>,
    ) {
        self.rows.push(MembershipRow {
            t: track_id,
            p: position,
            a: added_at,
            i: provider_item,
        });
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Escribe lo acumulado y vacía el lote. Cada bloque de
    /// [`MEMBERSHIP_CHUNK_ROWS`] filas es una transacción propia; entre
    /// bloques se cede el turno para que la UI y otros escritores entren.
    /// Si un bloque falla, los anteriores quedan escritos y el error sube.
    pub async fn flush(&mut self, db: &SqlitePool) -> Result<FlushReport, sqlx::Error> {
        let rows = std::mem::take(&mut self.rows);
        let mut report = FlushReport {
            rows: rows.len(),
            ..FlushReport::default()
        };
        for (index, chunk) in rows.chunks(MEMBERSHIP_CHUNK_ROWS).enumerate() {
            if index > 0 {
                tokio::task::yield_now().await;
            }
            self.write_chunk(db, chunk).await?;
            report.chunks += 1;
            report.statements += STATEMENTS_PER_CHUNK;
        }
        Ok(report)
    }

    async fn write_chunk(
        &self,
        db: &SqlitePool,
        chunk: &[MembershipRow],
    ) -> Result<(), sqlx::Error> {
        let rows = serde_json::to_string(chunk).map_err(|e| sqlx::Error::Encode(Box::new(e)))?;
        let mut tx = db.begin().await?;

        sqlx::query(
            "INSERT OR IGNORE INTO playlist_tracks (playlist_id, track_id, position, added_at) \
             SELECT ?1, json_extract(j.value, '$.t'), json_extract(j.value, '$.p'), \
                    json_extract(j.value, '$.a') \
             FROM json_each(?2) j ORDER BY CAST(j.key AS INTEGER)",
        )
        .bind(self.playlist_id)
        .bind(&rows)
        .execute(&mut *tx)
        .await?;

        sqlx::query(
            "INSERT OR IGNORE INTO library_memberships \
             (account_id, track_id, collection_type, collection_id, provider_item, added_at) \
             SELECT ?1, json_extract(j.value, '$.t'), ?2, ?3, \
                    json_extract(j.value, '$.i'), json_extract(j.value, '$.a') \
             FROM json_each(?4) j ORDER BY CAST(j.key AS INTEGER)",
        )
        .bind(self.account_id)
        .bind(MembershipCollection::Playlist.as_str())
        .bind(self.playlist_id)
        .bind(&rows)
        .execute(&mut *tx)
        .await?;

        sqlx::query(&format!(
            "UPDATE tracks SET {LIBRARY_ADDED_AT_SET_SQL} \
             WHERE tracks.id IN (SELECT json_extract(j.value, '$.t') FROM json_each(?1) j)"
        ))
        .bind(&rows)
        .execute(&mut *tx)
        .await?;

        tx.commit().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use syncify_metadata_domain::EnrichmentCompleteness;

    fn result(track_id: i64) -> SyncTrackResult {
        SyncTrackResult {
            track_id,
            artist_id: 1,
            album_id: Some(2),
            is_new_global_track: true,
            is_new_source_for_service: true,
            is_new_library_entry_for_account: true,
            is_already_present: false,
            is_new_import: true,
            completeness: EnrichmentCompleteness::Partial,
            availability_status: "available".to_string(),
        }
    }

    fn input(service_track_id: &str) -> SyncTrackInput {
        SyncTrackInput {
            service_track_id: service_track_id.to_string(),
            service_name: "qobuz".to_string(),
            service_id: 1,
            account_id: 1,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn the_memo_persists_each_distinct_input_once_and_reports_repeats_as_present() {
        let mut memo = RunTrackMemo::new();
        let mut calls = 0;
        for id in ["a", "b", "a", "a", "b"] {
            let res = memo
                .persist_with(input(id), |_| {
                    calls += 1;
                    async move { Ok(result(calls)) }
                })
                .await
                .expect("persist");
            assert!(res.track_id >= 1);
        }
        assert_eq!(calls, 2, "dos entradas distintas, dos llamadas al motor");
        assert_eq!((memo.persisted(), memo.reused()), (2, 3));

        let repeat = memo
            .persist_with(input("a"), |_| async { unreachable!("memoized") })
            .await
            .unwrap();
        assert_eq!(repeat.track_id, 1, "la repetición apunta a la misma pista");
        assert!(repeat.is_already_present && !repeat.is_new_import);
        assert!(!repeat.is_new_global_track && !repeat.is_new_source_for_service);
        assert!(!repeat.is_new_library_entry_for_account);
    }

    #[tokio::test]
    async fn a_different_input_for_the_same_track_is_not_reused() {
        let mut memo = RunTrackMemo::new();
        let mut favorite = input("a");
        favorite.is_favorite = true;
        let mut calls = 0;
        for item in [input("a"), favorite] {
            memo.persist_with(item, |_| {
                calls += 1;
                async move { Ok(result(7)) }
            })
            .await
            .unwrap();
        }
        assert_eq!(calls, 2, "favorito y playlist piden escrituras distintas");
    }

    #[tokio::test]
    async fn an_error_is_not_memoized() {
        let mut memo = RunTrackMemo::new();
        let failed = memo
            .persist_with(input("a"), |_| async { Err("locked".to_string()) })
            .await;
        assert!(failed.is_err());
        let retried = memo
            .persist_with(input("a"), |_| async { Ok(result(3)) })
            .await
            .unwrap();
        assert!(
            retried.is_new_import,
            "el reintento vuelve a llamar al motor"
        );
        assert_eq!((memo.persisted(), memo.reused()), (1, 0));
    }
}
