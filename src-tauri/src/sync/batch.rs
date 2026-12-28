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
use sqlx::{Acquire, SqlitePool};

use crate::services::enrichment::{
    EnrichmentEngine, PreparedSyncTrack, SyncTrackInput, SyncTrackResult,
};
use crate::services::library_membership::{MembershipCollection, LIBRARY_ADDED_AT_SET_SQL};

/// Filas por transacción de un lote de pertenencias. Acota cuánto retiene el
/// lock de escritura un lote: con ~300 pistas por playlist, la mayoría cabe
/// en uno o dos.
pub const MEMBERSHIP_CHUNK_ROWS: usize = 500;

/// Máximo de pistas confirmadas por transacción `BEGIN IMMEDIATE` en
/// [`SyncTrackBatch`]. Mantiene las transacciones cortas para que las lecturas
/// de la UI y la cancelación respondan entre lotes.
pub const ENRICHMENT_CHUNK_SIZE: usize = 100;

/// Máximo de reintentos por lote cuando SQLite devuelve `SQLITE_BUSY_SNAPSHOT`
/// (backoff exponencial 200..=3200 ms, igual que `enrich_persist_with_locked_retry`).
const MAX_LOCKED_RETRIES: u32 = 5;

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

/// Resultado agregado de [`SyncTrackBatch::flush`] / [`SyncTrackBatch::flush_with_memo`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TrackBatchFlushReport {
    pub total: usize,
    pub persisted: usize,
    pub reused: usize,
    pub failed: usize,
    pub commits: usize,
}

impl TrackBatchFlushReport {
    pub fn add(&mut self, other: TrackBatchFlushReport) {
        self.total += other.total;
        self.persisted += other.persisted;
        self.reused += other.reused;
        self.failed += other.failed;
        self.commits += other.commits;
    }
}

/// Resultado de una pista tras pasar por [`SyncTrackBatch`], emparejado con
/// el contexto que adjuntó el llamador (posición en playlist, id remoto, etc.).
pub struct FlushedTrack<T> {
    pub context: T,
    pub result: Result<SyncTrackResult, String>,
}

enum PreparedChunkItem<T> {
    MemoHit {
        key: String,
        context: T,
    },
    ToPersist {
        key: String,
        prepared: Box<PreparedSyncTrack>,
        context: T,
    },
}

/// Búfer acotado de pistas de enriquecimiento.
///
/// Agrupa hasta [`ENRICHMENT_CHUNK_SIZE`] pistas por transacción `BEGIN IMMEDIATE`:
/// 1. Ejecuta [`EnrichmentEngine::prepare_sync_track`] fuera de toda transacción
///    SQLite (nunca retiene el cerrojo de escritura durante llamadas asíncronas).
/// 2. Envuelve cada pista en un `SAVEPOINT` SQLite para aislar errores
///    individuales (p. ej. artista no utilizable) sin revertir las demás pistas
///    válidas del lote.
/// 3. Reintenta el lote completo ante `SQLITE_BUSY_SNAPSHOT` con backoff
///    exponencial 200..=3200 ms.
/// 4. Cede el turno (`tokio::task::yield_now`) entre lotes para mantener
///    responsivas las lecturas de la UI y la cancelación.
pub struct SyncTrackBatch<T = ()> {
    chunk_size: usize,
    pending: Vec<(SyncTrackInput, T)>,
}

impl<T> Default for SyncTrackBatch<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> SyncTrackBatch<T> {
    pub fn new() -> Self {
        Self::with_chunk_size(ENRICHMENT_CHUNK_SIZE)
    }

    pub fn with_chunk_size(chunk_size: usize) -> Self {
        Self {
            chunk_size: chunk_size.max(1),
            pending: Vec::new(),
        }
    }

    pub fn chunk_size(&self) -> usize {
        self.chunk_size
    }

    pub fn push(&mut self, input: SyncTrackInput, context: T) {
        self.pending.push((input, context));
    }

    pub fn len(&self) -> usize {
        self.pending.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }

    pub fn is_full(&self) -> bool {
        self.pending.len() >= self.chunk_size
    }

    /// Vacía el búfer confirmando cada bloque de [`Self::chunk_size`] pistas en
    /// una transacción `BEGIN IMMEDIATE`.
    pub async fn flush(
        &mut self,
        engine: &EnrichmentEngine,
        db: &SqlitePool,
    ) -> (Vec<FlushedTrack<T>>, TrackBatchFlushReport) {
        Box::pin(self.flush_inner(engine, db, None)).await
    }

    /// Igual que [`Self::flush`], consultando y actualizando `memo` para no
    /// re-persistir pistas idénticas ya vistas en la corrida.
    pub async fn flush_with_memo(
        &mut self,
        engine: &EnrichmentEngine,
        db: &SqlitePool,
        memo: &mut RunTrackMemo,
    ) -> (Vec<FlushedTrack<T>>, TrackBatchFlushReport) {
        Box::pin(self.flush_inner(engine, db, Some(memo))).await
    }

    async fn flush_inner(
        &mut self,
        engine: &EnrichmentEngine,
        db: &SqlitePool,
        mut memo: Option<&mut RunTrackMemo>,
    ) -> (Vec<FlushedTrack<T>>, TrackBatchFlushReport) {
        let pending = std::mem::take(&mut self.pending);
        let mut out = Vec::with_capacity(pending.len());
        let mut report = TrackBatchFlushReport {
            total: pending.len(),
            ..TrackBatchFlushReport::default()
        };
        if pending.is_empty() {
            return (out, report);
        }

        let mut iter = pending.into_iter();
        let mut chunk_idx = 0usize;
        loop {
            let chunk: Vec<(SyncTrackInput, T)> = iter.by_ref().take(self.chunk_size).collect();
            if chunk.is_empty() {
                break;
            }
            if chunk_idx > 0 {
                tokio::task::yield_now().await;
            }
            chunk_idx += 1;

            // Stage 1: prepare metadata outside any SQLite transaction.
            let mut prepared_items: Vec<PreparedChunkItem<T>> = Vec::with_capacity(chunk.len());
            let mut has_db_work = false;
            for (input, context) in chunk {
                let key = if memo.is_some() {
                    format!("{input:?}")
                } else {
                    String::new()
                };
                if let Some(m) = memo.as_deref() {
                    if m.seen.contains_key(&key) {
                        prepared_items.push(PreparedChunkItem::MemoHit { key, context });
                        continue;
                    }
                }
                let prepared = Box::new(Box::pin(engine.prepare_sync_track(input)).await);
                has_db_work = true;
                prepared_items.push(PreparedChunkItem::ToPersist {
                    key,
                    prepared,
                    context,
                });
            }

            if !has_db_work {
                if let Some(m) = memo.as_deref_mut() {
                    for item in prepared_items {
                        if let PreparedChunkItem::MemoHit { key, context } = item {
                            let res = repeat_of(&m.seen[&key]);
                            m.reused += 1;
                            report.reused += 1;
                            out.push(FlushedTrack {
                                context,
                                result: Ok(res),
                            });
                        }
                    }
                }
                continue;
            }

            // Stage 2: persist chunk inside one BEGIN IMMEDIATE transaction with
            // per-track SAVEPOINT isolation and SQLITE_BUSY_SNAPSHOT retries.
            let mut attempt: u32 = 0;
            loop {
                let mut tx = match db.begin_with("BEGIN IMMEDIATE").await {
                    Ok(tx) => tx,
                    Err(e) => {
                        let msg = format!("DB transaction failed: {e}");
                        if crate::db::is_sqlite_locked_error(&msg) && attempt < MAX_LOCKED_RETRIES {
                            attempt += 1;
                            let backoff_ms = 200u64.saturating_mul(1u64 << (attempt - 1)).min(3200);
                            tracing::warn!(
                                attempt,
                                backoff_ms,
                                error = %msg,
                                "[SyncTrackBatch] SQLite locked on BEGIN IMMEDIATE; retrying chunk"
                            );
                            tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                            continue;
                        }
                        for item in prepared_items {
                            match item {
                                PreparedChunkItem::MemoHit { key, context } => {
                                    if let Some(m) = memo.as_deref_mut() {
                                        let res = repeat_of(&m.seen[&key]);
                                        m.reused += 1;
                                        report.reused += 1;
                                        out.push(FlushedTrack {
                                            context,
                                            result: Ok(res),
                                        });
                                    }
                                }
                                PreparedChunkItem::ToPersist { context, .. } => {
                                    report.failed += 1;
                                    out.push(FlushedTrack {
                                        context,
                                        result: Err(msg.clone()),
                                    });
                                }
                            }
                        }
                        break;
                    }
                };

                let use_memo = memo.is_some();
                let mut chunk_seen: HashMap<String, SyncTrackResult> = HashMap::new();
                let mut chunk_outcomes: Vec<(Result<SyncTrackResult, String>, bool)> =
                    Vec::with_capacity(prepared_items.len());
                let mut locked_error: Option<String> = None;

                for item in &prepared_items {
                    match item {
                        PreparedChunkItem::MemoHit { key, .. } => {
                            if let Some(m) = memo.as_deref() {
                                chunk_outcomes.push((Ok(repeat_of(&m.seen[key])), true));
                            }
                        }
                        PreparedChunkItem::ToPersist { key, prepared, .. } => {
                            if use_memo {
                                if let Some(first) = chunk_seen.get(key) {
                                    chunk_outcomes.push((Ok(repeat_of(first)), true));
                                    continue;
                                }
                            }

                            let mut sp = match tx.begin().await {
                                Ok(sp) => sp,
                                Err(e) => {
                                    let msg = format!("DB savepoint failed: {e}");
                                    if crate::db::is_sqlite_locked_error(&msg) {
                                        locked_error = Some(msg);
                                        break;
                                    }
                                    chunk_outcomes.push((Err(msg), false));
                                    continue;
                                }
                            };

                            match Box::pin(EnrichmentEngine::persist_prepared_sync_track_in_tx(
                                &mut sp,
                                (**prepared).clone(),
                            ))
                            .await
                            {
                                Ok(res) => match sp.commit().await {
                                    Ok(()) => {
                                        if use_memo {
                                            chunk_seen.insert(key.clone(), res.clone());
                                        }
                                        chunk_outcomes.push((Ok(res), false));
                                    }
                                    Err(e) => {
                                        let msg = format!("DB savepoint release failed: {e}");
                                        if crate::db::is_sqlite_locked_error(&msg) {
                                            locked_error = Some(msg);
                                            break;
                                        }
                                        chunk_outcomes.push((Err(msg), false));
                                    }
                                },
                                Err(err) => {
                                    let _ = sp.rollback().await;
                                    if crate::db::is_sqlite_locked_error(&err) {
                                        locked_error = Some(err);
                                        break;
                                    }
                                    chunk_outcomes.push((Err(err), false));
                                }
                            }
                        }
                    }
                }

                if let Some(err) = locked_error {
                    drop(tx);
                    if attempt < MAX_LOCKED_RETRIES {
                        attempt += 1;
                        let backoff_ms = 200u64.saturating_mul(1u64 << (attempt - 1)).min(3200);
                        tracing::warn!(
                            attempt,
                            backoff_ms,
                            error = %err,
                            "[SyncTrackBatch] SQLite locked during chunk persist; retrying whole chunk"
                        );
                        tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                        continue;
                    }
                    for item in prepared_items {
                        match item {
                            PreparedChunkItem::MemoHit { key, context } => {
                                if let Some(m) = memo.as_deref_mut() {
                                    let res = repeat_of(&m.seen[&key]);
                                    m.reused += 1;
                                    report.reused += 1;
                                    out.push(FlushedTrack {
                                        context,
                                        result: Ok(res),
                                    });
                                }
                            }
                            PreparedChunkItem::ToPersist { context, .. } => {
                                report.failed += 1;
                                out.push(FlushedTrack {
                                    context,
                                    result: Err(err.clone()),
                                });
                            }
                        }
                    }
                    break;
                }

                match tx.commit().await {
                    Ok(()) => {
                        report.commits += 1;
                        if let Some(m) = memo.as_deref_mut() {
                            m.seen.extend(chunk_seen);
                        }
                        for (item, (res, was_reused)) in
                            prepared_items.into_iter().zip(chunk_outcomes.into_iter())
                        {
                            let context = match item {
                                PreparedChunkItem::MemoHit { context, .. }
                                | PreparedChunkItem::ToPersist { context, .. } => context,
                            };
                            match &res {
                                Ok(_) if was_reused => {
                                    report.reused += 1;
                                    if let Some(m) = memo.as_deref_mut() {
                                        m.reused += 1;
                                    }
                                }
                                Ok(_) => {
                                    report.persisted += 1;
                                    if let Some(m) = memo.as_deref_mut() {
                                        m.persisted += 1;
                                    }
                                }
                                Err(_) => {
                                    report.failed += 1;
                                }
                            }
                            out.push(FlushedTrack {
                                context,
                                result: res,
                            });
                        }
                        break;
                    }
                    Err(e) => {
                        let msg = format!("Failed to commit DB transaction: {e}");
                        if crate::db::is_sqlite_locked_error(&msg) && attempt < MAX_LOCKED_RETRIES {
                            attempt += 1;
                            let backoff_ms = 200u64.saturating_mul(1u64 << (attempt - 1)).min(3200);
                            tracing::warn!(
                                attempt,
                                backoff_ms,
                                error = %msg,
                                "[SyncTrackBatch] SQLite locked on chunk commit; retrying whole chunk"
                            );
                            tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                            continue;
                        }
                        for item in prepared_items {
                            match item {
                                PreparedChunkItem::MemoHit { key, context } => {
                                    if let Some(m) = memo.as_deref_mut() {
                                        let res = repeat_of(&m.seen[&key]);
                                        m.reused += 1;
                                        report.reused += 1;
                                        out.push(FlushedTrack {
                                            context,
                                            result: Ok(res),
                                        });
                                    }
                                }
                                PreparedChunkItem::ToPersist { context, .. } => {
                                    report.failed += 1;
                                    out.push(FlushedTrack {
                                        context,
                                        result: Err(msg.clone()),
                                    });
                                }
                            }
                        }
                        break;
                    }
                }
            }
        }

        (out, report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::enrichment::OriginTrackMetadata;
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

    async fn test_db() -> (SqlitePool, i64, i64) {
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("in-memory sqlite");
        sqlx::migrate!("./migrations")
            .run(&pool)
            .await
            .expect("migrations");
        let service_id: i64 = sqlx::query_scalar("SELECT id FROM services WHERE name = 'qobuz'")
            .fetch_one(&pool)
            .await
            .expect("qobuz service");
        let account_id: i64 = sqlx::query_scalar(
            "INSERT INTO accounts (service_id, display_name, is_active) VALUES (?, 'BatchTest', 1) RETURNING id",
        )
        .bind(service_id)
        .fetch_one(&pool)
        .await
        .expect("account");
        (pool, service_id, account_id)
    }

    fn sync_track_input(
        service_id: i64,
        account_id: i64,
        id: &str,
        title: &str,
        artist: &str,
        album: &str,
    ) -> SyncTrackInput {
        SyncTrackInput {
            origin_meta: OriginTrackMetadata {
                title: Some(title.to_string()),
                artist: Some(artist.to_string()),
                album: Some(album.to_string()),
                isrc: Some(format!("USBTCH{id:0>6}")),
                source_name: "qobuz".to_string(),
                ..Default::default()
            },
            service_track_id: id.to_string(),
            service_name: "qobuz".to_string(),
            service_id,
            account_id,
            is_favorite: false,
            query_musicbrainz: false,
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

    #[tokio::test]
    async fn sync_track_batch_isolates_per_track_errors_with_savepoints() {
        let (pool, service_id, account_id) = test_db().await;
        let engine = EnrichmentEngine::new();
        let mut batch = SyncTrackBatch::new();

        batch.push(
            sync_track_input(
                service_id,
                account_id,
                "1",
                "Valid One",
                "Good Artist",
                "Good Album",
            ),
            "first",
        );
        // Unusable artist triggers needs_review error inside persist_prepared_sync_track_in_tx.
        batch.push(
            sync_track_input(
                service_id,
                account_id,
                "2",
                "Bad Track",
                "Unknown Artist",
                "Bad Album",
            ),
            "invalid",
        );
        batch.push(
            sync_track_input(
                service_id,
                account_id,
                "3",
                "Valid Two",
                "Good Artist",
                "Good Album",
            ),
            "third",
        );

        let (flushed, report) = batch.flush(&engine, &pool).await;
        assert_eq!(report.total, 3);
        assert_eq!(report.persisted, 2);
        assert_eq!(report.failed, 1);
        assert_eq!(
            report.commits, 1,
            "all 3 tracks run in a single chunk commit"
        );

        assert_eq!(flushed[0].context, "first");
        assert!(flushed[0].result.is_ok());
        assert_eq!(flushed[1].context, "invalid");
        assert!(flushed[1].result.is_err());
        assert_eq!(flushed[2].context, "third");
        assert!(flushed[2].result.is_ok());

        let persisted_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(
            persisted_count, 2,
            "only the two valid tracks are committed; the invalid track savepoint rolled back"
        );
    }

    #[tokio::test]
    async fn sync_track_batch_chunks_commits_and_reuses_memoized_tracks() {
        let (pool, service_id, account_id) = test_db().await;
        let engine = EnrichmentEngine::new();
        let mut memo = RunTrackMemo::new();
        let mut batch = SyncTrackBatch::with_chunk_size(4);

        // 6 distinct tracks + 2 repeats within the same flush -> 2 chunks (4 + 4).
        for idx in 1..=6 {
            batch.push(
                sync_track_input(
                    service_id,
                    account_id,
                    &idx.to_string(),
                    &format!("Track {idx}"),
                    "Batch Artist",
                    "Batch Album",
                ),
                idx,
            );
        }
        // Repeat tracks 1 and 2 (already seen in chunk 1).
        batch.push(
            sync_track_input(
                service_id,
                account_id,
                "1",
                "Track 1",
                "Batch Artist",
                "Batch Album",
            ),
            101,
        );
        batch.push(
            sync_track_input(
                service_id,
                account_id,
                "2",
                "Track 2",
                "Batch Artist",
                "Batch Album",
            ),
            102,
        );

        let (flushed, report) = batch.flush_with_memo(&engine, &pool, &mut memo).await;
        assert_eq!(flushed.len(), 8);
        assert_eq!(report.total, 8);
        assert_eq!(report.persisted, 6);
        assert_eq!(report.reused, 2);
        assert_eq!(report.failed, 0);
        assert_eq!(report.commits, 2);
        assert_eq!((memo.persisted(), memo.reused()), (6, 2));

        // Repeated entries report is_already_present and point to the original track_id.
        let orig_1 = flushed[0].result.as_ref().unwrap().track_id;
        let dup_1 = flushed[6].result.as_ref().unwrap();
        assert_eq!(dup_1.track_id, orig_1);
        assert!(dup_1.is_already_present && !dup_1.is_new_import);

        // Flushing an all-memoized batch opens zero SQLite transactions.
        batch.push(
            sync_track_input(
                service_id,
                account_id,
                "1",
                "Track 1",
                "Batch Artist",
                "Batch Album",
            ),
            201,
        );
        let (flushed2, report2) = batch.flush_with_memo(&engine, &pool, &mut memo).await;
        assert_eq!(flushed2.len(), 1);
        assert_eq!(report2.commits, 0);
        assert_eq!(report2.reused, 1);
    }
}
