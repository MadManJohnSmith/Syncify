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

/// Filas por transacción para lotes de filas `favorites` sin upsert canónico
/// inline (p. ej. pistas favoritas, cuya canonicalización corre en
/// [`SyncTrackBatch`]). Alineado con [`MEMBERSHIP_CHUNK_ROWS`].
pub const FAVORITES_ROW_CHUNK_SIZE: usize = MEMBERSHIP_CHUNK_ROWS;

/// Filas por transacción para lotes de favoritos que incluyen upsert canónico
/// de álbum o artista dentro de la misma transacción `BEGIN IMMEDIATE`.
/// Alineado con [`ENRICHMENT_CHUNK_SIZE`].
pub const FAVORITES_CANONICAL_CHUNK_SIZE: usize = ENRICHMENT_CHUNK_SIZE;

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

/// Política de resolución de conflicto para `favorites.favorited_at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FavoritedAtConflictPolicy {
    /// `favorited_at = COALESCE(excluded.favorited_at, favorites.favorited_at)`
    /// (Tidal, Qobuz, Deezer, álbumes de Apple Music).
    Coalesce,
    /// `favorited_at = excluded.favorited_at`
    /// (pistas y álbumes de Spotify, pistas de SoundCloud, pistas de Apple Music).
    Overwrite,
}

/// Upsert canónico opcional que se ejecuta dentro de la misma transacción
/// `BEGIN IMMEDIATE` que el `INSERT INTO favorites` por lote.
#[derive(Debug, Clone)]
pub enum FavoriteCanonicalOp {
    None,
    Album {
        service_album_id: String,
        title: String,
        artist_name: String,
        upc: Option<String>,
        image_url: Option<String>,
    },
    Artist {
        service_artist_id: String,
        name: String,
    },
}

/// Ítem pendiente de persistencia en [`FavoritesBatch`].
#[derive(Debug, Clone)]
pub struct FavoriteBatchItem {
    pub item_type: &'static str,
    pub service_item_id: String,
    pub title: String,
    pub artist_name: Option<String>,
    pub album_name: Option<String>,
    pub isrc: Option<String>,
    pub upc: Option<String>,
    pub image_url: Option<String>,
    pub favorited_at: Option<String>,
    pub canonical: FavoriteCanonicalOp,
}

#[derive(Serialize)]
struct FavoriteRowJson<'a> {
    it: &'a str,
    sid: &'a str,
    t: &'a str,
    an: Option<&'a str>,
    al: Option<&'a str>,
    is: Option<&'a str>,
    u: Option<&'a str>,
    img: Option<&'a str>,
    fa: Option<&'a str>,
}

/// Favorito que no se pudo guardar ni reintentándolo solo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, serde::Deserialize)]
pub struct FavoriteSaveFailure {
    pub item_type: String,
    pub service_item_id: String,
    pub title: String,
    pub error: String,
}

impl FavoriteSaveFailure {
    fn new(item: &FavoriteBatchItem, error: &sqlx::Error) -> Self {
        Self {
            item_type: item.item_type.to_string(),
            service_item_id: item.service_item_id.clone(),
            title: item.title.clone(),
            error: error.to_string(),
        }
    }
}

/// Resultado agregado de [`FavoritesBatch::flush`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FavoritesBatchFlushReport {
    pub rows: usize,
    pub imported: i64,
    pub commits: usize,
    pub favorites_statements: usize,
    pub canonical_succeeded: usize,
    pub canonical_failed: usize,
    /// Filas sin guardar; el resto del lote sí lo está.
    pub failed: Vec<FavoriteSaveFailure>,
}

impl FavoritesBatchFlushReport {
    pub fn add(&mut self, other: FavoritesBatchFlushReport) {
        self.rows += other.rows;
        self.imported += other.imported;
        self.commits += other.commits;
        self.favorites_statements += other.favorites_statements;
        self.canonical_succeeded += other.canonical_succeeded;
        self.canonical_failed += other.canonical_failed;
        self.failed.extend(other.failed);
    }
}

const FAVORITES_BATCH_UPSERT_COALESCE_SQL: &str = "INSERT INTO favorites (
    account_id, service_id, item_type, service_item_id,
    title, artist_name, album_name, isrc, upc, image_url, favorited_at
)
SELECT
    ?1, ?2,
    json_extract(j.value, '$.it'),
    json_extract(j.value, '$.sid'),
    json_extract(j.value, '$.t'),
    json_extract(j.value, '$.an'),
    json_extract(j.value, '$.al'),
    json_extract(j.value, '$.is'),
    json_extract(j.value, '$.u'),
    json_extract(j.value, '$.img'),
    json_extract(j.value, '$.fa')
FROM json_each(?3) j
WHERE true
ORDER BY CAST(j.key AS INTEGER)
ON CONFLICT(account_id, item_type, service_item_id) DO UPDATE SET
    title = excluded.title,
    artist_name = excluded.artist_name,
    album_name = CASE
        WHEN excluded.item_type = 'track' THEN excluded.album_name
        ELSE favorites.album_name
    END,
    isrc = COALESCE(excluded.isrc, favorites.isrc),
    upc = COALESCE(excluded.upc, favorites.upc),
    image_url = COALESCE(excluded.image_url, favorites.image_url),
    favorited_at = COALESCE(excluded.favorited_at, favorites.favorited_at)";

const FAVORITES_BATCH_UPSERT_OVERWRITE_SQL: &str = "INSERT INTO favorites (
    account_id, service_id, item_type, service_item_id,
    title, artist_name, album_name, isrc, upc, image_url, favorited_at
)
SELECT
    ?1, ?2,
    json_extract(j.value, '$.it'),
    json_extract(j.value, '$.sid'),
    json_extract(j.value, '$.t'),
    json_extract(j.value, '$.an'),
    json_extract(j.value, '$.al'),
    json_extract(j.value, '$.is'),
    json_extract(j.value, '$.u'),
    json_extract(j.value, '$.img'),
    json_extract(j.value, '$.fa')
FROM json_each(?3) j
WHERE true
ORDER BY CAST(j.key AS INTEGER)
ON CONFLICT(account_id, item_type, service_item_id) DO UPDATE SET
    title = excluded.title,
    artist_name = excluded.artist_name,
    album_name = CASE
        WHEN excluded.item_type = 'track' THEN excluded.album_name
        ELSE favorites.album_name
    END,
    isrc = COALESCE(excluded.isrc, favorites.isrc),
    upc = COALESCE(excluded.upc, favorites.upc),
    image_url = COALESCE(excluded.image_url, favorites.image_url),
    favorited_at = excluded.favorited_at";

/// Búfer acotado de favoritos (pistas, álbumes y artistas) compartido por
/// todos los proveedores de `perform_sync_favorites`.
///
/// Agrupa hasta `chunk_size` ítems por transacción `BEGIN IMMEDIATE`:
/// 1. Ejecuta un único `INSERT INTO favorites ... SELECT ... FROM json_each(...)`
///    por lote en lugar de una sentencia por ítem.
/// 2. Ejecuta los upserts canónicos de álbumes y artistas del lote dentro de
///    la misma transacción pasando el nombre de servicio ya resuelto (cero
///    consultas por ítem a `services`), aislando errores no transitorios por
///    ítem con `SAVEPOINT`.
/// 3. Reintenta el lote completo ante conflictos de cerrojo SQLite con backoff
///    exponencial 200..=3200 ms.
/// 4. Libera el cerrojo de escritura y cede el turno (`tokio::task::yield_now`)
///    entre lotes para mantener responsiva la UI.
pub struct FavoritesBatch {
    account_id: i64,
    service_id: i64,
    service_name: String,
    favorited_at_policy: FavoritedAtConflictPolicy,
    chunk_size: usize,
    pending: Vec<FavoriteBatchItem>,
}

impl FavoritesBatch {
    pub fn for_tracks(
        account_id: i64,
        service_id: i64,
        service_name: impl Into<String>,
        favorited_at_policy: FavoritedAtConflictPolicy,
    ) -> Self {
        Self::with_chunk_size(
            account_id,
            service_id,
            service_name,
            favorited_at_policy,
            FAVORITES_ROW_CHUNK_SIZE,
        )
    }

    pub fn for_canonical(
        account_id: i64,
        service_id: i64,
        service_name: impl Into<String>,
        favorited_at_policy: FavoritedAtConflictPolicy,
    ) -> Self {
        Self::with_chunk_size(
            account_id,
            service_id,
            service_name,
            favorited_at_policy,
            FAVORITES_CANONICAL_CHUNK_SIZE,
        )
    }

    pub fn with_chunk_size(
        account_id: i64,
        service_id: i64,
        service_name: impl Into<String>,
        favorited_at_policy: FavoritedAtConflictPolicy,
        chunk_size: usize,
    ) -> Self {
        Self {
            account_id,
            service_id,
            service_name: service_name.into(),
            favorited_at_policy,
            chunk_size: chunk_size.max(1),
            pending: Vec::new(),
        }
    }

    pub fn chunk_size(&self) -> usize {
        self.chunk_size
    }

    pub fn push(&mut self, item: FavoriteBatchItem) {
        self.pending.push(item);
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

    /// Escribe lo pendiente. Un lote que falla se reintenta fila a fila: solo se
    /// quedan fuera, y constan en `failed`, las que tampoco entran solas.
    pub async fn flush(&mut self, db: &SqlitePool) -> FavoritesBatchFlushReport {
        let pending = std::mem::take(&mut self.pending);
        let mut report = FavoritesBatchFlushReport {
            rows: pending.len(),
            ..FavoritesBatchFlushReport::default()
        };
        for (chunk_idx, chunk) in pending.chunks(self.chunk_size).enumerate() {
            if chunk_idx > 0 {
                tokio::task::yield_now().await;
            }
            let Err(error) = self.write_chunk(db, chunk, &mut report).await else {
                continue;
            };
            tracing::warn!(
                rows = chunk.len(),
                %error,
                "[FavoritesBatch] Chunk write failed; retrying row by row"
            );
            let mut rows = chunk.iter();
            for item in rows.by_ref() {
                let Err(error) = self
                    .write_chunk(db, std::slice::from_ref(item), &mut report)
                    .await
                else {
                    continue;
                };
                report.failed.push(FavoriteSaveFailure::new(item, &error));
                // Con la base de datos aún bloqueada tras todos los reintentos,
                // repetir la espera por cada fila restante no la libera.
                if crate::db::is_sqlite_locked_error(&error.to_string()) {
                    report
                        .failed
                        .extend(rows.map(|item| FavoriteSaveFailure::new(item, &error)));
                    break;
                }
            }
        }

        report
    }

    /// Un lote en una transacción: o entra entero o no deja nada.
    async fn write_chunk(
        &self,
        db: &SqlitePool,
        chunk: &[FavoriteBatchItem],
        report: &mut FavoritesBatchFlushReport,
    ) -> Result<(), sqlx::Error> {
        let upsert_sql = match self.favorited_at_policy {
            FavoritedAtConflictPolicy::Coalesce => FAVORITES_BATCH_UPSERT_COALESCE_SQL,
            FavoritedAtConflictPolicy::Overwrite => FAVORITES_BATCH_UPSERT_OVERWRITE_SQL,
        };

        let json_rows: Vec<FavoriteRowJson<'_>> = chunk
            .iter()
            .map(|item| FavoriteRowJson {
                it: item.item_type,
                sid: &item.service_item_id,
                t: &item.title,
                an: item.artist_name.as_deref(),
                al: item.album_name.as_deref(),
                is: item.isrc.as_deref(),
                u: item.upc.as_deref(),
                img: item.image_url.as_deref(),
                fa: item.favorited_at.as_deref(),
            })
            .collect();
        let payload =
            serde_json::to_string(&json_rows).map_err(|e| sqlx::Error::Encode(Box::new(e)))?;

        let mut attempt: u32 = 0;
        loop {
            let mut tx = match db.begin_with("BEGIN IMMEDIATE").await {
                Ok(tx) => tx,
                Err(e) => {
                    let msg = e.to_string();
                    if crate::db::is_sqlite_locked_error(&msg) && attempt < MAX_LOCKED_RETRIES {
                        attempt += 1;
                        let backoff_ms = 200u64.saturating_mul(1u64 << (attempt - 1)).min(3200);
                        tracing::warn!(
                            attempt,
                            backoff_ms,
                            error = %msg,
                            "[FavoritesBatch] SQLite locked on BEGIN IMMEDIATE; retrying chunk"
                        );
                        tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                        continue;
                    }
                    return Err(e);
                }
            };

            let fav_res = sqlx::query(upsert_sql)
                .bind(self.account_id)
                .bind(self.service_id)
                .bind(&payload)
                .execute(&mut *tx)
                .await;

            let chunk_imported = match fav_res {
                Ok(done) => done.rows_affected() as i64,
                Err(e) => {
                    let msg = e.to_string();
                    drop(tx);
                    if crate::db::is_sqlite_locked_error(&msg) && attempt < MAX_LOCKED_RETRIES {
                        attempt += 1;
                        let backoff_ms = 200u64.saturating_mul(1u64 << (attempt - 1)).min(3200);
                        tracing::warn!(
                            attempt,
                            backoff_ms,
                            error = %msg,
                            "[FavoritesBatch] SQLite locked during favorites upsert; retrying chunk"
                        );
                        tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                        continue;
                    }
                    return Err(e);
                }
            };

            let mut artist_cache: HashMap<String, i64> = HashMap::new();
            let mut chunk_canonical_ok = 0usize;
            let mut chunk_canonical_err = 0usize;
            let mut locked_err: Option<sqlx::Error> = None;

            for item in chunk {
                match &item.canonical {
                    FavoriteCanonicalOp::None => {}
                    FavoriteCanonicalOp::Album {
                        service_album_id,
                        title,
                        artist_name,
                        upc,
                        image_url,
                    } => {
                        let mut sp = match tx.begin().await {
                            Ok(sp) => sp,
                            Err(e) => {
                                if crate::db::is_sqlite_locked_error(&e.to_string()) {
                                    locked_err = Some(e);
                                    break;
                                }
                                tracing::warn!(
                                    context = "upsert_canonical_favorite_album",
                                    error = %e,
                                    "SQLite savepoint failed (non-fatal)"
                                );
                                chunk_canonical_err += 1;
                                continue;
                            }
                        };

                        let cache_key =
                            crate::commands::favorites::canonical_artist_lookup_name(artist_name)
                                .to_lowercase();
                        let cached_artist_id = artist_cache.get(&cache_key).copied();

                        let res =
                            crate::commands::favorites::upsert_canonical_favorite_album_in_tx(
                                &mut sp,
                                crate::commands::favorites::CanonicalFavoriteAlbumInput {
                                    service_name: Some(self.service_name.as_str()),
                                    service_album_id,
                                    title,
                                    artist_name,
                                    upc: upc.as_deref(),
                                    image_url: image_url.as_deref(),
                                },
                                cached_artist_id,
                            )
                            .await;

                        match res {
                            Ok((_, artist_id)) => match sp.commit().await {
                                Ok(()) => {
                                    artist_cache.insert(cache_key, artist_id);
                                    chunk_canonical_ok += 1;
                                }
                                Err(e) => {
                                    if crate::db::is_sqlite_locked_error(&e.to_string()) {
                                        locked_err = Some(e);
                                        break;
                                    }
                                    tracing::warn!(
                                        context = "upsert_canonical_favorite_album",
                                        error = %e,
                                        "SQLite savepoint release failed (non-fatal)"
                                    );
                                    chunk_canonical_err += 1;
                                }
                            },
                            Err(e) => {
                                if let Err(rb_err) = sp.rollback().await {
                                    tracing::warn!(
                                        context = "upsert_canonical_favorite_album",
                                        error = %rb_err,
                                        "SQLite savepoint rollback failed"
                                    );
                                }
                                if crate::db::is_sqlite_locked_error(&e.to_string()) {
                                    locked_err = Some(e);
                                    break;
                                }
                                tracing::warn!(
                                    context = "upsert_canonical_favorite_album",
                                    error = %e,
                                    "SQLite write failed (non-fatal)"
                                );
                                chunk_canonical_err += 1;
                            }
                        }
                    }
                    FavoriteCanonicalOp::Artist {
                        service_artist_id,
                        name,
                    } => {
                        let mut sp = match tx.begin().await {
                            Ok(sp) => sp,
                            Err(e) => {
                                if crate::db::is_sqlite_locked_error(&e.to_string()) {
                                    locked_err = Some(e);
                                    break;
                                }
                                tracing::warn!(
                                    context = "upsert_canonical_favorite_artist",
                                    error = %e,
                                    "SQLite savepoint failed (non-fatal)"
                                );
                                chunk_canonical_err += 1;
                                continue;
                            }
                        };

                        let res =
                            crate::commands::favorites::upsert_canonical_favorite_artist_in_tx(
                                &mut sp,
                                Some(self.service_name.as_str()),
                                service_artist_id,
                                name,
                            )
                            .await;

                        match res {
                            Ok(_) => match sp.commit().await {
                                Ok(()) => {
                                    chunk_canonical_ok += 1;
                                }
                                Err(e) => {
                                    if crate::db::is_sqlite_locked_error(&e.to_string()) {
                                        locked_err = Some(e);
                                        break;
                                    }
                                    tracing::warn!(
                                        context = "upsert_canonical_favorite_artist",
                                        error = %e,
                                        "SQLite savepoint release failed (non-fatal)"
                                    );
                                    chunk_canonical_err += 1;
                                }
                            },
                            Err(e) => {
                                if let Err(rb_err) = sp.rollback().await {
                                    tracing::warn!(
                                        context = "upsert_canonical_favorite_artist",
                                        error = %rb_err,
                                        "SQLite savepoint rollback failed"
                                    );
                                }
                                if crate::db::is_sqlite_locked_error(&e.to_string()) {
                                    locked_err = Some(e);
                                    break;
                                }
                                tracing::warn!(
                                    context = "upsert_canonical_favorite_artist",
                                    error = %e,
                                    "SQLite write failed (non-fatal)"
                                );
                                chunk_canonical_err += 1;
                            }
                        }
                    }
                }
            }

            if let Some(e) = locked_err {
                drop(tx);
                if attempt < MAX_LOCKED_RETRIES {
                    attempt += 1;
                    let backoff_ms = 200u64.saturating_mul(1u64 << (attempt - 1)).min(3200);
                    tracing::warn!(
                        attempt,
                        backoff_ms,
                        error = %e,
                        "[FavoritesBatch] SQLite locked during canonical upsert; retrying chunk"
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                    continue;
                }
                return Err(e);
            }

            match tx.commit().await {
                Ok(()) => {
                    report.imported += chunk_imported;
                    report.commits += 1;
                    report.favorites_statements += 1;
                    report.canonical_succeeded += chunk_canonical_ok;
                    report.canonical_failed += chunk_canonical_err;
                    break;
                }
                Err(e) => {
                    let msg = e.to_string();
                    if crate::db::is_sqlite_locked_error(&msg) && attempt < MAX_LOCKED_RETRIES {
                        attempt += 1;
                        let backoff_ms = 200u64.saturating_mul(1u64 << (attempt - 1)).min(3200);
                        tracing::warn!(
                            attempt,
                            backoff_ms,
                            error = %msg,
                            "[FavoritesBatch] SQLite locked on chunk commit; retrying chunk"
                        );
                        tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                        continue;
                    }
                    return Err(e);
                }
            }
        }
        Ok(())
    }
}

/// Runs a single `BEGIN IMMEDIATE` transaction body with exponential backoff
/// retries (200 ms ..= 3200 ms, up to [`MAX_LOCKED_RETRIES`] attempts) on
/// transient `SQLITE_BUSY` / `SQLITE_BUSY_SNAPSHOT` errors.
pub async fn run_immediate_tx_with_retry<C, O, F>(
    db: &SqlitePool,
    context: &'static str,
    ctx: &C,
    mut op: F,
) -> Result<O, String>
where
    C: Sync + ?Sized,
    F: for<'a> FnMut(
        &'a mut sqlx::SqliteConnection,
        &'a C,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<O, String>> + Send + 'a>>,
{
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
                        context,
                        error = %msg,
                        "[ChunkTx] SQLite locked on BEGIN IMMEDIATE; retrying"
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                    continue;
                }
                return Err(msg);
            }
        };

        let value = match op(&mut tx, ctx).await {
            Ok(v) => v,
            Err(err) => {
                drop(tx);
                if crate::db::is_sqlite_locked_error(&err) && attempt < MAX_LOCKED_RETRIES {
                    attempt += 1;
                    let backoff_ms = 200u64.saturating_mul(1u64 << (attempt - 1)).min(3200);
                    tracing::warn!(
                        attempt,
                        backoff_ms,
                        context,
                        error = %err,
                        "[ChunkTx] SQLite locked inside transaction; retrying"
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                    continue;
                }
                return Err(err);
            }
        };

        match tx.commit().await {
            Ok(()) => return Ok(value),
            Err(e) => {
                let msg = format!("DB commit failed: {e}");
                if crate::db::is_sqlite_locked_error(&msg) && attempt < MAX_LOCKED_RETRIES {
                    attempt += 1;
                    let backoff_ms = 200u64.saturating_mul(1u64 << (attempt - 1)).min(3200);
                    tracing::warn!(
                        attempt,
                        backoff_ms,
                        context,
                        error = %msg,
                        "[ChunkTx] SQLite locked on commit; retrying"
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                    continue;
                }
                return Err(msg);
            }
        }
    }
}

/// Executes `items` in chunks of at most `chunk_size` inside `BEGIN IMMEDIATE`
/// transactions with per-item `SAVEPOINT` isolation.
///
/// Transient `SQLITE_BUSY` / `SQLITE_BUSY_SNAPSHOT` errors on chunk begin,
/// savepoint, item body, or commit trigger exponential backoff
/// (200 ms ..= 3200 ms, up to [`MAX_LOCKED_RETRIES`] attempts) and retry the
/// whole chunk cleanly. Non-transient item errors roll back only that item's
/// savepoint while the remaining items in the chunk commit normally. Calls
/// `tokio::task::yield_now().await` between chunks.
pub async fn run_chunked_immediate_tx<C, T, O, F>(
    db: &SqlitePool,
    context: &'static str,
    chunk_size: usize,
    ctx: &C,
    items: &[T],
    mut op: F,
) -> Result<Vec<Result<O, String>>, String>
where
    C: Sync + ?Sized,
    F: for<'a> FnMut(
        &'a mut sqlx::SqliteConnection,
        &'a C,
        usize,
        &'a T,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<O, String>> + Send + 'a>>,
{
    let step = chunk_size.max(1);
    let mut all_outcomes = Vec::with_capacity(items.len());

    for (chunk_idx, chunk) in items.chunks(step).enumerate() {
        let base_index = chunk_idx * step;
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
                            context,
                            error = %msg,
                            "[ChunkTx] SQLite locked on BEGIN IMMEDIATE; retrying chunk"
                        );
                        tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                        continue;
                    }
                    return Err(msg);
                }
            };

            let mut chunk_outcomes: Vec<Result<O, String>> = Vec::with_capacity(chunk.len());
            let mut locked_error: Option<String> = None;

            for (offset, item) in chunk.iter().enumerate() {
                let mut sp = match tx.begin().await {
                    Ok(sp) => sp,
                    Err(e) => {
                        let msg = format!("DB savepoint failed: {e}");
                        if crate::db::is_sqlite_locked_error(&msg) {
                            locked_error = Some(msg);
                            break;
                        }
                        chunk_outcomes.push(Err(msg));
                        continue;
                    }
                };

                match op(&mut sp, ctx, base_index + offset, item).await {
                    Ok(val) => match sp.commit().await {
                        Ok(()) => chunk_outcomes.push(Ok(val)),
                        Err(e) => {
                            let msg = format!("DB savepoint release failed: {e}");
                            if crate::db::is_sqlite_locked_error(&msg) {
                                locked_error = Some(msg);
                                break;
                            }
                            chunk_outcomes.push(Err(msg));
                        }
                    },
                    Err(err) => {
                        let _ = sp.rollback().await;
                        if crate::db::is_sqlite_locked_error(&err) {
                            locked_error = Some(err);
                            break;
                        }
                        chunk_outcomes.push(Err(err));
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
                        context,
                        error = %err,
                        "[ChunkTx] SQLite locked during chunk; retrying whole chunk"
                    );
                    tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                    continue;
                }
                return Err(err);
            }

            match tx.commit().await {
                Ok(()) => {
                    all_outcomes.extend(chunk_outcomes);
                    break;
                }
                Err(e) => {
                    let msg = format!("DB commit failed: {e}");
                    if crate::db::is_sqlite_locked_error(&msg) && attempt < MAX_LOCKED_RETRIES {
                        attempt += 1;
                        let backoff_ms = 200u64.saturating_mul(1u64 << (attempt - 1)).min(3200);
                        tracing::warn!(
                            attempt,
                            backoff_ms,
                            context,
                            error = %msg,
                            "[ChunkTx] SQLite locked on chunk commit; retrying whole chunk"
                        );
                        tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
                        continue;
                    }
                    return Err(msg);
                }
            }
        }

        tokio::task::yield_now().await;
    }

    Ok(all_outcomes)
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
