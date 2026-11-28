//! Conciliación del modo espejo al final del barrido (72b, issue #413;
//! ADR-0006 decisiones 2, 12, 13 y 18).
//!
//! El almacén de #406 sabe comparar un conjunto de pistas con la pertenencia
//! local; este módulo aporta las dos piezas que faltan en el sync:
//!
//! - [`MirrorSweep`] envuelve el adaptador y acumula los ids de pista que el
//!   proveedor devuelve mientras el importador consume las páginas. No pide
//!   llamadas extra: el barrido ya ocurre (decisión 12).
//! - [`reconcile_favorites`] traduce esos ids de servicio a los ids locales
//!   que escribió el importador y delega la marca/restauración en el almacén.
//!
//! Solo concilia el modo `mirror_quarantine`, solo con un barrido COMPLETO y
//! sin huecos: un barrido parcial no demuestra que lo ausente sea una baja, y
//! el almacén marca todo lo que no esté en el conjunto. Si el adaptador no
//! sabe identificar un ítem, el conjunto queda incompleto y la conciliación
//! se omite; nunca se marca de más por un ítem que no supimos leer.

use std::collections::BTreeSet;
use std::sync::Mutex;

use sqlx::SqlitePool;

use crate::services::sync_quarantine::{self, CollectionScope, ReconcileOutcome};

use super::source::{FavoritesPage, LibrarySource, SourceError};

/// Adaptador envuelto que acumula los ids de pista del proveedor vistos en el
/// barrido. `ids()` devuelve `None` si algún ítem no se pudo identificar: con
/// un conjunto incompleto es imposible distinguir una baja de un ítem ilegible.
pub struct MirrorSweep<'a, S: LibrarySource> {
    inner: &'a S,
    seen: Mutex<SeenIds>,
}

struct SeenIds {
    complete: bool,
    ids: BTreeSet<String>,
}

impl<'a, S: LibrarySource> MirrorSweep<'a, S> {
    pub fn new(inner: &'a S) -> Self {
        Self {
            inner,
            seen: Mutex::new(SeenIds {
                complete: true,
                ids: BTreeSet::new(),
            }),
        }
    }

    /// Conjunto de ids del proveedor del barrido, o `None` si quedó incompleto.
    pub fn ids(self) -> Option<BTreeSet<String>> {
        let seen = self
            .seen
            .into_inner()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        seen.complete.then_some(seen.ids)
    }
}

impl<S: LibrarySource> LibrarySource for MirrorSweep<'_, S> {
    fn service_name(&self) -> &str {
        self.inner.service_name()
    }

    fn favorites_page_size(&self) -> i64 {
        self.inner.favorites_page_size()
    }

    async fn fetch_favorites_page(&self, offset: i64) -> Result<FavoritesPage, SourceError> {
        let page = self.inner.fetch_favorites_page(offset).await?;
        {
            let mut seen = self
                .seen
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for item in &page.items {
                match self.inner.favorite_provider_track_id(item) {
                    Some(id) => {
                        seen.ids.insert(id);
                    }
                    None => seen.complete = false,
                }
            }
        }
        Ok(page)
    }
}

/// Concilia los favoritos de la cuenta contra los ids del proveedor del
/// barrido: traduce cada id de servicio a la pista local que el importador
/// escribió y delega en el almacén de cuarentena (marca lo ausente, restaura
/// lo que reapareció). Atómica respecto a la traducción y la conciliación: una
/// sola conexión para que ninguna escritura intermedia vea un conjunto mixto.
pub async fn reconcile_favorites(
    db: &SqlitePool,
    account_id: i64,
    service_id: i64,
    present_service_track_ids: &BTreeSet<String>,
) -> Result<ReconcileOutcome, String> {
    let present_json = serde_json::to_string(present_service_track_ids)
        .map_err(|e| format!("MirrorReconcile: cannot encode provider ids: {}", e))?;

    let mut conn = db
        .acquire()
        .await
        .map_err(|e| format!("MirrorReconcile: cannot acquire connection: {}", e))?;

    let local_ids: Vec<i64> = sqlx::query_scalar(
        "SELECT DISTINCT ts.track_id FROM track_sources ts \
         WHERE ts.service_id = ?1 \
           AND ts.service_track_id IN (SELECT value FROM json_each(?2))",
    )
    .bind(service_id)
    .bind(&present_json)
    .fetch_all(&mut *conn)
    .await
    .map_err(|e| format!("MirrorReconcile: cannot map provider ids: {}", e))?;

    let present_track_ids: BTreeSet<i64> = local_ids.into_iter().collect();
    sync_quarantine::reconcile_collection(
        &mut conn,
        account_id,
        CollectionScope::Favorites,
        &present_track_ids,
    )
    .await
    .map_err(|e| format!("MirrorReconcile: quarantine write failed: {}", e))
}
