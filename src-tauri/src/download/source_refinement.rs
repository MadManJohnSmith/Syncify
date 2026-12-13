//! #829 / #830: dos correcciones de la fuente que el resolver eligió, antes de
//! tocar la red (WF-RES-01).
//!
//! El resolver solo lee `track_sources`. Dos cosas que ese plan no ve:
//!
//! - **#829**: una pista cuya única fuente está en un proveedor de menor
//!   prioridad (solo Tidal con Qobuz primero) se bajaba de ahí aunque el
//!   proveedor preferido la tuviera. Antes de quedarse con ella se pregunta a
//!   los proveedores de mayor prioridad, por ISRC y luego por metadatos
//!   estrictos (`commands::queue::resolve_catalog_source`).
//! - **#830**: una pista cuyo álbum de la biblioteca es una compilación debe
//!   bajarse del lanzamiento original del artista (álbum > EP > sencillo) y
//!   archivarse ahí; «Various Artists» queda para cuando no hay original
//!   (`commands::queue::resolve_original_release_source`).
//!
//! Quien fija la fuente de forma explícita (destino del job, o un proveedor
//! con el fallback prohibido) no pasa por aquí: el llamador no lo invoca.

use crate::download::identity::IdentityCandidate;
use crate::download::{
    resolve_download_plan, resolve_locked_track_source_id, DownloadIntent, DownloadPlan,
    ResolutionExclusions,
};
use crate::DbPool;

/// La pista de la biblioteca tal como se pregunta a los catálogos.
#[derive(Debug, Clone)]
pub struct RefineTrack {
    pub title: String,
    pub artist: String,
    pub album: Option<String>,
    pub isrc: Option<String>,
    pub duration_ms: i64,
    pub track_number: Option<i32>,
}

/// Plan recalculado con la fuente corregida, y la identidad que debe viajar en
/// la petición.
pub struct RefinedPlan {
    pub plan: DownloadPlan,
    pub service_name: String,
    pub service_track_id: String,
    /// #860: la fuente es el lanzamiento original del artista (#830) y no la
    /// fila de la compilación: la verificación de la entrega comprueba álbum,
    /// pista e ISRC contra ese ítem, no contra la fila del catálogo.
    pub original_release: bool,
}

/// ¿Es compilación el álbum que la biblioteca da a la pista? Marcado como tal, o
/// con «Various Artists» (o una variante) por artista de álbum.
pub(crate) async fn library_album_is_compilation(db: &DbPool, track_id: i64) -> bool {
    let flagged: Result<Option<i64>, _> = sqlx::query_scalar(
        "SELECT a.is_compilation FROM tracks t JOIN albums a ON a.id = t.album_id WHERE t.id = ?",
    )
    .bind(track_id)
    .fetch_optional(db)
    .await;
    match flagged {
        Ok(Some(flag)) if flag != 0 => return true,
        Ok(_) => {}
        Err(e) => {
            tracing::warn!(track_id, error = %e, "[WF-RES-01] Could not read the album flag");
            return false;
        }
    }
    let names: Result<Vec<String>, _> = sqlx::query_scalar(
        "SELECT ar.name FROM tracks t \
         JOIN album_artists aa ON aa.album_id = t.album_id \
         JOIN artists ar ON ar.id = aa.artist_id WHERE t.id = ?",
    )
    .bind(track_id)
    .fetch_all(db)
    .await;
    match names {
        Ok(names) => names
            .iter()
            .any(|name| syncify_core_domain::metadata::is_various_artists_variant(name)),
        Err(e) => {
            tracing::warn!(track_id, error = %e, "[WF-RES-01] Could not read the album artists");
            false
        }
    }
}

/// Item del plan en `service`, si el plan lo tiene entre sus candidatos.
fn item_in_plan<'a>(plan: &'a DownloadPlan, service: &str) -> Option<&'a str> {
    plan.candidates
        .iter()
        .find(|candidate| candidate.service_name.eq_ignore_ascii_case(service))
        .map(|candidate| candidate.service_track_id.as_str())
}

/// Corrige la fuente de `plan` (#829, #830). `None` = el plan se queda como está:
/// nada que corregir, ninguna coincidencia verificada, o la fuente nueva no se
/// puede enrutar con las cuentas conectadas.
///
/// Con coincidencia, la fuente se guarda o se toma prestada (como en S197), se
/// fija en la intención y el plan se recalcula UNA vez. Las alternativas del plan
/// original siguen en el nuevo mientras existan en `track_sources`.
pub async fn refine_plan_source(
    db: &DbPool,
    track: &RefineTrack,
    intent: &DownloadIntent,
    plan: &DownloadPlan,
) -> Option<RefinedPlan> {
    let primary = plan.primary()?;
    let isrc = track
        .isrc
        .as_deref()
        .map(str::trim)
        .filter(|isrc| !isrc.is_empty());
    let text_searchable =
        !track.title.trim().is_empty() && !track.artist.trim().is_empty() && track.duration_ms > 0;
    if isrc.is_none() && !text_searchable {
        return None;
    }

    let services = crate::commands::queue::catalog_services_by_priority(db).await;
    // Solo se puede decidir qué es «de mayor prioridad» entre los catálogos que
    // se saben buscar.
    let primary_position = services
        .iter()
        .position(|(name, _)| name.eq_ignore_ascii_case(&primary.service_name))?;
    let track_id = intent.canonical_track_id;
    let expected =
        IdentityCandidate::new(track.title.clone(), track.artist.clone(), track.duration_ms)
            .with_release(track.album.clone(), track.track_number);
    let mut found: Option<(String, String, bool)> = None;

    // #830: el lanzamiento original va antes que la prioridad de proveedor.
    if library_album_is_compilation(db, track_id).await {
        for (name, _) in services.iter().take(primary_position + 1) {
            if let Some(hit) = crate::commands::queue::resolve_original_release_source(
                db,
                track_id,
                isrc,
                &expected,
                name,
                item_in_plan(plan, name),
            )
            .await
            {
                found = Some((hit.service_name, hit.service_track_id, true));
                break;
            }
        }
    }

    // #829: un proveedor de mayor prioridad que el plan no conoce.
    if found.is_none() {
        for (name, _) in services.iter().take(primary_position) {
            if item_in_plan(plan, name).is_some() {
                continue;
            }
            if let Some(hit) = crate::commands::queue::resolve_catalog_source(
                db,
                track_id,
                isrc,
                &expected,
                Some(name.as_str()),
            )
            .await
            {
                found = Some((hit.service_name, hit.service_track_id, false));
                break;
            }
        }
    }

    let (service_name, service_track_id, original_release) = found?;
    let mut intent = intent.clone();
    intent.locked_track_source_id =
        resolve_locked_track_source_id(db, track_id, Some(&service_name), Some(&service_track_id))
            .await;
    intent.locked_track_source_id?;
    match resolve_download_plan(db, &intent, &ResolutionExclusions::default()).await {
        Ok(refined) => {
            let lands_on_hit = refined.primary().is_some_and(|candidate| {
                candidate.service_name.eq_ignore_ascii_case(&service_name)
                    && candidate.service_track_id == service_track_id
            });
            if !lands_on_hit {
                tracing::info!(
                    track_id,
                    service = %service_name,
                    "[WF-RES-01] Better source found but no connected account routes it; plan kept"
                );
                return None;
            }
            tracing::info!(
                track_id,
                service = %service_name,
                service_track_id = %service_track_id,
                "[WF-RES-01] Source refined (provider priority / original release)"
            );
            Some(RefinedPlan {
                plan: refined,
                service_name,
                service_track_id,
                original_release,
            })
        }
        Err(e) => {
            tracing::warn!(
                track_id,
                service = %service_name,
                plan_error = ?e,
                "[WF-RES-01] Better source found but the plan cannot use it; plan kept"
            );
            None
        }
    }
}

/// #872: tras una entrega verificada del lanzamiento original (#830), la pista
/// de la biblioteca deja de colgar de la compilación y pasa al álbum original
/// del artista, para que la app no la muestre bajo «Various Artists».
///
/// Solo actúa si el álbum actual de la pista es una compilación y la pista
/// tiene un artista primario que no sea «Various Artists». El álbum original
/// se reutiliza si el artista ya lo tiene en la biblioteca (misma cadena de
/// título, sin mayúsculas) y, si no, se crea. `Ok(false)`: no había nada que
/// cambiar. La compilación no se borra.
pub async fn reassociate_to_original_album(
    db: &DbPool,
    track_id: i64,
    original_album_title: &str,
    track_number: Option<i32>,
    disc_number: Option<i32>,
) -> Result<bool, sqlx::Error> {
    let title = original_album_title.trim();
    if title.is_empty()
        || syncify_core_domain::metadata::is_various_artists_variant(title)
        || !library_album_is_compilation(db, track_id).await
    {
        return Ok(false);
    }
    let artists: Vec<(i64, String)> = sqlx::query_as(
        "SELECT ar.id, ar.name FROM track_artists ta \
         JOIN artists ar ON ar.id = ta.artist_id \
         WHERE ta.track_id = ? AND ta.role = 'primary' ORDER BY ar.id",
    )
    .bind(track_id)
    .fetch_all(db)
    .await?;
    let Some((artist_id, _)) = artists
        .into_iter()
        .find(|(_, name)| !syncify_core_domain::metadata::is_various_artists_variant(name))
    else {
        return Ok(false);
    };

    let mut tx = db.begin().await?;
    let existing: Option<i64> = sqlx::query_scalar(
        "SELECT a.id FROM albums a JOIN album_artists aa ON aa.album_id = a.id \
         WHERE aa.artist_id = ? AND a.is_compilation = 0 \
           AND LOWER(TRIM(a.title)) = LOWER(TRIM(?)) ORDER BY a.id LIMIT 1",
    )
    .bind(artist_id)
    .bind(title)
    .fetch_optional(&mut *tx)
    .await?;
    let album_id = match existing {
        Some(id) => id,
        None => {
            let id: i64 = sqlx::query_scalar("INSERT INTO albums (title) VALUES (?) RETURNING id")
                .bind(title)
                .fetch_one(&mut *tx)
                .await?;
            sqlx::query(
                "INSERT INTO album_artists (album_id, artist_id, is_primary) VALUES (?, ?, 1)",
            )
            .bind(id)
            .bind(artist_id)
            .execute(&mut *tx)
            .await?;
            id
        }
    };
    // #881: la posición de la compilación no describe la edición original.
    // Solo se pisa cuando la entrega verificada la conoce (> 0).
    let track_number = track_number.filter(|number| *number > 0);
    let disc_number = disc_number.filter(|number| *number > 0);
    sqlx::query(
        "UPDATE tracks SET album_id = ?, \
         track_number = COALESCE(?, track_number), \
         disc_number = COALESCE(?, disc_number) WHERE id = ?",
    )
    .bind(album_id)
    .bind(track_number)
    .bind(disc_number)
    .bind(track_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    tracing::info!(
        track_id,
        album_id,
        "[WF-RES-01] Track re-associated from the compilation to the original album"
    );
    Ok(true)
}
