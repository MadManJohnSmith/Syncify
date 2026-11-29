//! Preview y preflight de migración (M03a, #423).
//!
//! El preview responde qué llevaría un job antes de escribirlo: cuenta las
//! cuatro colecciones de origen (pistas, álbumes, artistas y playlists), las
//! proyecta por destino según la matriz de capacidades y entrega páginas de
//! ítems con cursor estable. No crea jobs ni ítems: las consultas leen el
//! espejo local y nada más.
//!
//! El preflight reúne las tres condiciones que el job necesita antes de
//! existir —esquema de migración, cuentas con credenciales almacenadas y
//! capacidades del destino— y devuelve un motivo legible por cada fallo.
//! `start_migration` lo ejecuta antes del primer INSERT; el comando
//! `preflight_migration` permite a la vista mostrar el bloqueo antes de
//! intentar arrancar.
//!
//! El cursor no es un OFFSET: cada página pide `id > último_id` en la
//! colección actual, así que insertar filas entre páginas no repite ni salta
//! las ya leídas, y una biblioteca de 30k se recorre sin materializarla.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use sqlx::{QueryBuilder, Sqlite, SqlitePool};

use crate::commands::migration::{
    album_mirror_column, artist_mirror_column, detect_schema_version,
    migration_supports_collection, MigrationCollection, MIGRATION_ALL_COLLECTIONS,
    MIGRATION_CAPABILITIES,
};
use crate::models::MigrationOptions;

/// Filas que devuelve una página si el llamador no pide otra cosa.
pub const DEFAULT_PREVIEW_PAGE_SIZE: u32 = 100;
/// Techo de una página: acota la memoria de una respuesta IPC.
pub const MAX_PREVIEW_PAGE_SIZE: u32 = 500;
/// La versión mínima que declara `migration_items.kind` y
/// `migration_jobs.collections` (0113).
pub const MIN_MIGRATION_SCHEMA_VERSION: i64 = 113;

/// Tablas sin las cuales el preflight no puede prometer nada: son el estado
/// durable del job, no el espejo de origen (un espejo roto es un fallo de
/// lectura del job, no un esquema de migración incompleto).
const REQUIRED_MIGRATION_TABLES: &[&str] =
    &["services", "accounts", "migration_jobs", "migration_items"];

/// Columnas que la vista y el motor nuevos necesitan. El nombre de la tabla
/// sale de esta constante, nunca del llamador.
const REQUIRED_MIGRATION_COLUMNS: &[(&str, &str)] = &[
    ("migration_items", "kind"),
    ("migration_jobs", "collections"),
];

/// Un destino con la cuenta elegida para él. `account_id = None` deja que el
/// preflight resuelva la cuenta activa por defecto (o, en el comando, que
/// exija una conectada).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MigrationPreviewDestination {
    pub service: String,
    pub account_id: Option<i64>,
}

/// Qué comprueba un fallo de preflight. El texto es el mismo en la respuesta
/// y en el motivo que `start_migration` devuelve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationPreflightCheck {
    Schema,
    Credentials,
    Capability,
}

/// Un motivo de bloqueo, legible por una persona.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationPreflightIssue {
    pub check: MigrationPreflightCheck,
    pub message: String,
}

impl MigrationPreflightIssue {
    fn schema(message: impl Into<String>) -> Self {
        Self {
            check: MigrationPreflightCheck::Schema,
            message: message.into(),
        }
    }

    fn credentials(message: impl Into<String>) -> Self {
        Self {
            check: MigrationPreflightCheck::Credentials,
            message: message.into(),
        }
    }

    fn capability(message: impl Into<String>) -> Self {
        Self {
            check: MigrationPreflightCheck::Capability,
            message: message.into(),
        }
    }
}

/// Preflight de un destino: la cuenta resuelta y lo que le impide recibir el
/// job, vacío cuando el destino está listo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationDestinationPreflight {
    pub destination_service: String,
    pub destination_account_id: Option<i64>,
    pub ready: bool,
    pub issues: Vec<MigrationPreflightIssue>,
}

/// Resultado completo del preflight: esquema una vez, cuenta de origen y un
/// bloque por destino. `ready` es la conjunción de todo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationPreflightReport {
    pub schema_version: i64,
    pub ready: bool,
    pub schema_issues: Vec<MigrationPreflightIssue>,
    pub source_issues: Vec<MigrationPreflightIssue>,
    pub destinations: Vec<MigrationDestinationPreflight>,
}

impl MigrationPreflightReport {
    /// Motivo legible y único para el error de `start_migration` y para la
    /// vista: los mensajes ya vienen redactados para mostrarse tal cual.
    pub fn reason(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        parts.extend(
            self.schema_issues
                .iter()
                .map(|issue| format!("schema: {}", issue.message)),
        );
        parts.extend(
            self.source_issues
                .iter()
                .map(|issue| format!("credentials: {}", issue.message)),
        );
        for destination in &self.destinations {
            parts.extend(destination.issues.iter().map(|issue| match issue.check {
                MigrationPreflightCheck::Schema => {
                    format!("{}: {}", destination.destination_service, issue.message)
                }
                MigrationPreflightCheck::Credentials => format!(
                    "{} credentials: {}",
                    destination.destination_service, issue.message
                ),
                MigrationPreflightCheck::Capability => format!(
                    "{} capability: {}",
                    destination.destination_service, issue.message
                ),
            }));
        }
        if parts.is_empty() {
            "preflight passed".to_string()
        } else {
            parts.join("; ")
        }
    }
}

/// Qué hacer cuando no hay ninguna cuenta de destino conectada. El comando de
/// preflight exige una; el arranque conserva la ruta histórica sin cuenta
/// (modo simulado de caracterización) y solo bloquea las cuentas configuradas
/// que perdieron sus credenciales.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissingDestinationAccount {
    Block,
    AllowLegacy,
}

/// Conteo de una colección en el origen.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationCollectionCount {
    pub collection: MigrationCollection,
    pub total: i64,
}

/// Celda colección × destino del preview.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationDestinationCollectionCount {
    pub collection: MigrationCollection,
    pub total: i64,
    pub supported: bool,
    pub requested: bool,
    pub reason: Option<String>,
}

/// Proyección de las colecciones de origen sobre un destino. `total` suma solo
/// lo que ese destino declarado puede recibir y el job pidió.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationDestinationCount {
    pub destination_service: String,
    pub destination_account_id: Option<i64>,
    pub total: i64,
    pub collections: Vec<MigrationDestinationCollectionCount>,
}

/// Cabecera del preview: recuentos de origen y por destino.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationPreviewSummary {
    pub source_service: String,
    pub source_account_id: Option<i64>,
    pub collections: Vec<MigrationCollectionCount>,
    pub destinations: Vec<MigrationDestinationCount>,
}

/// Un ítem de la página. Lleva la colección a la que pertenece porque una
/// misma página puede cruzar el borde entre dos colecciones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationPreviewItem {
    pub collection: MigrationCollection,
    pub external_id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub playlist_id: Option<String>,
    pub playlist_name: Option<String>,
}

/// Una página del preview. `counts` y `destinations` solo vienen en la primera
/// (cursor `None`): las páginas siguientes no repiten cuatro agregados.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationPreviewPage {
    pub items: Vec<MigrationPreviewItem>,
    pub next_cursor: Option<String>,
    pub cancelled: bool,
    pub counts: Vec<MigrationCollectionCount>,
    pub destinations: Vec<MigrationDestinationCount>,
}

/// Todo lo que el preview necesita saber de la petición. Las colecciones ya
/// vienen parseadas; el comando y `start_migration` comparten el parser.
#[derive(Debug, Clone)]
pub struct MigrationPreviewRequest {
    pub source_service: String,
    pub source_account_id: Option<i64>,
    pub playlist_ids: Option<Vec<String>>,
    pub collections: Vec<MigrationCollection>,
    pub destinations: Vec<MigrationPreviewDestination>,
}

/// Cursor opaco para el llamador: JSON estable de colección + último rowid.
#[derive(Debug, Serialize, Deserialize)]
struct PreviewCursor {
    collection: MigrationCollection,
    after_id: i64,
}

/// Convierte los nombres de la matriz en colecciones sin duplicados. `None`
/// conserva la semántica histórica (job de pistas) y una lista vacía se deja
/// vacía para que el preflight la rechace como pedía `start_migration`.
pub fn parse_preview_collections(
    names: Option<&[String]>,
) -> Result<Vec<MigrationCollection>, String> {
    let Some(names) = names else {
        return Ok(Vec::new());
    };
    let mut collections = Vec::with_capacity(names.len());
    for name in names {
        let collection = crate::commands::migration::parse_migration_collection(name)
            .ok_or_else(|| format!("Unknown migration collection '{name}'"))?;
        if !collections.contains(&collection) {
            collections.push(collection);
        }
    }
    Ok(collections)
}

/// Recorta el límite pedido a un rango que una respuesta IPC puede sostener.
pub fn normalized_page_size(limit: Option<u32>) -> u32 {
    limit
        .unwrap_or(DEFAULT_PREVIEW_PAGE_SIZE)
        .clamp(1, MAX_PREVIEW_PAGE_SIZE)
}

fn effective_collections(requested: &[MigrationCollection]) -> Vec<MigrationCollection> {
    if requested.is_empty() {
        vec![MigrationCollection::Tracks]
    } else {
        requested.to_vec()
    }
}

fn is_requested(requested: &[MigrationCollection], collection: MigrationCollection) -> bool {
    if requested.is_empty() {
        collection == MigrationCollection::Tracks
    } else {
        requested.contains(&collection)
    }
}

fn account_filter() -> &'static str {
    " AND EXISTS (SELECT 1 FROM library_entries le \
     WHERE le.track_id = li.id AND le.is_liked = 1 AND le.account_id = "
}

async fn count_tracks(
    db: &SqlitePool,
    source_service: &str,
    source_account_id: Option<i64>,
    playlist_ids: Option<&[String]>,
) -> Result<i64, String> {
    if let Some(ids) = playlist_ids {
        if ids.is_empty() {
            return Ok(0);
        }
        let mut query = QueryBuilder::<Sqlite>::new(
            r#"SELECT COUNT(*) FROM (
                   SELECT DISTINCT ts.service_track_id, li.title, li.artist, li.album,
                          COALESCE(p.external_id, CAST(p.id AS TEXT)) AS playlist_id,
                          p.name AS playlist_name
                   FROM library_items li
                   JOIN track_sources ts ON ts.track_id = li.id
                   JOIN services s ON s.id = ts.service_id
                   JOIN playlist_tracks pt ON pt.track_id = li.id
                   JOIN playlists p ON p.id = pt.playlist_id
                   WHERE s.name = "#,
        );
        query.push_bind(source_service);
        query
            .push(" AND p.source_service = ")
            .push_bind(source_service);
        if let Some(account_id) = source_account_id {
            query.push(" AND p.account_id = ").push_bind(account_id);
        }
        query.push(" AND p.external_id IN (");
        {
            let mut separated = query.separated(", ");
            for id in ids {
                separated.push_bind(id);
            }
        }
        query.push("))");
        return query
            .build_query_scalar::<i64>()
            .fetch_one(db)
            .await
            .map_err(|e| format!("Failed to count migration tracks: {e}"));
    }

    let mut query = QueryBuilder::<Sqlite>::new(
        r#"SELECT COUNT(*)
           FROM library_items li
           JOIN track_sources ts ON ts.track_id = li.id
           JOIN services s ON s.id = ts.service_id
           WHERE s.name = "#,
    );
    query.push_bind(source_service);
    if let Some(account_id) = source_account_id {
        query.push(account_filter()).push_bind(account_id).push(")");
    }
    query
        .build_query_scalar::<i64>()
        .fetch_one(db)
        .await
        .map_err(|e| format!("Failed to count migration tracks: {e}"))
}

/// Número de pistas que el preview cuenta para el origen. La revisión de
/// dudosos (M04) usa el mismo recuento para saber cuánto le queda por escanear.
pub async fn count_migration_source_tracks(
    db: &SqlitePool,
    source_service: &str,
    source_account_id: Option<i64>,
    playlist_ids: Option<&[String]>,
) -> Result<i64, String> {
    count_tracks(db, source_service, source_account_id, playlist_ids).await
}

async fn count_albums(
    db: &SqlitePool,
    source_service: &str,
    source_account_id: Option<i64>,
) -> Result<i64, String> {
    let mut query = QueryBuilder::<Sqlite>::new("");
    if let Some(account_id) = source_account_id {
        query.push(
            r#"SELECT COUNT(*) FROM favorites f
               JOIN services s ON s.id = f.service_id
               WHERE s.name = "#,
        );
        query.push_bind(source_service);
        query
            .push(" AND f.account_id = ")
            .push_bind(account_id)
            .push(" AND f.item_type = 'album'");
    } else {
        let Some(column) = album_mirror_column(source_service) else {
            return Ok(0);
        };
        query.push(format!(
            "SELECT COUNT(*) FROM albums al WHERE al.{column} IS NOT NULL AND al.is_favorite = 1"
        ));
    }
    query
        .build_query_scalar::<i64>()
        .fetch_one(db)
        .await
        .map_err(|e| format!("Failed to count migration albums: {e}"))
}

async fn count_artists(
    db: &SqlitePool,
    source_service: &str,
    source_account_id: Option<i64>,
) -> Result<i64, String> {
    let mut query = QueryBuilder::<Sqlite>::new("");
    if let Some(account_id) = source_account_id {
        query.push(
            r#"SELECT COUNT(*) FROM favorites f
               JOIN services s ON s.id = f.service_id
               WHERE s.name = "#,
        );
        query.push_bind(source_service);
        query
            .push(" AND f.account_id = ")
            .push_bind(account_id)
            .push(" AND f.item_type = 'artist'");
    } else {
        let Some(column) = artist_mirror_column(source_service) else {
            return Ok(0);
        };
        query.push(format!(
            "SELECT COUNT(*) FROM artists a WHERE a.{column} IS NOT NULL AND a.is_favorite = 1"
        ));
    }
    query
        .build_query_scalar::<i64>()
        .fetch_one(db)
        .await
        .map_err(|e| format!("Failed to count migration artists: {e}"))
}

async fn count_playlists(
    db: &SqlitePool,
    source_service: &str,
    source_account_id: Option<i64>,
    playlist_ids: Option<&[String]>,
) -> Result<i64, String> {
    if matches!(playlist_ids, Some(ids) if ids.is_empty()) {
        return Ok(0);
    }
    let mut query = QueryBuilder::<Sqlite>::new(
        "SELECT COUNT(DISTINCT p.id) FROM playlists p WHERE p.source_service = ",
    );
    query.push_bind(source_service);
    if let Some(account_id) = source_account_id {
        query.push(" AND p.account_id = ").push_bind(account_id);
    }
    if let Some(ids) = playlist_ids {
        query.push(" AND p.external_id IN (");
        {
            let mut separated = query.separated(", ");
            for id in ids {
                separated.push_bind(id);
            }
        }
        query.push(")");
    }
    query
        .build_query_scalar::<i64>()
        .fetch_one(db)
        .await
        .map_err(|e| format!("Failed to count migration playlists: {e}"))
}

/// Cuenta las cuatro colecciones del origen con agregados SQL. No escribe y no
/// materializa filas: el resultado son cuatro enteros.
pub async fn count_migration_source_collections(
    db: &SqlitePool,
    source_service: &str,
    source_account_id: Option<i64>,
    playlist_ids: Option<&[String]>,
) -> Result<Vec<MigrationCollectionCount>, String> {
    let mut counts = Vec::with_capacity(MIGRATION_ALL_COLLECTIONS.len());
    for collection in MIGRATION_ALL_COLLECTIONS {
        let total = match collection {
            MigrationCollection::Tracks => {
                count_tracks(db, source_service, source_account_id, playlist_ids).await?
            }
            MigrationCollection::Albums => {
                count_albums(db, source_service, source_account_id).await?
            }
            MigrationCollection::Artists => {
                count_artists(db, source_service, source_account_id).await?
            }
            MigrationCollection::Playlists => {
                count_playlists(db, source_service, source_account_id, playlist_ids).await?
            }
        };
        counts.push(MigrationCollectionCount {
            collection: *collection,
            total,
        });
    }
    Ok(counts)
}

async fn count_all_collections(
    db: &SqlitePool,
    request: &MigrationPreviewRequest,
) -> Result<Vec<MigrationCollectionCount>, String> {
    count_migration_source_collections(
        db,
        &request.source_service,
        request.source_account_id,
        request.playlist_ids.as_deref(),
    )
    .await
}

/// Proyecta los conteos sobre cada destino: una celda por colección con su
/// capacidad declarada y lo que el job pidió. Un destino no declarado deja
/// todas las celdas en `supported: false` y total 0.
pub async fn preview_migration_summary(
    db: &SqlitePool,
    request: &MigrationPreviewRequest,
) -> Result<MigrationPreviewSummary, String> {
    let counts = count_all_collections(db, request).await?;
    let destinations = request
        .destinations
        .iter()
        .map(|destination| {
            let mut total = 0i64;
            let collections = counts
                .iter()
                .map(|count| {
                    let supported =
                        migration_supports_collection(&destination.service, count.collection);
                    let requested = is_requested(&request.collections, count.collection);
                    let cell_total = if supported { count.total } else { 0 };
                    if requested {
                        total += cell_total;
                    }
                    MigrationDestinationCollectionCount {
                        collection: count.collection,
                        total: cell_total,
                        supported,
                        requested,
                        reason: (!supported).then(|| {
                            format!(
                                "Destination '{}' does not support the '{}' collection",
                                destination.service,
                                crate::commands::migration::migration_collection_wire_name(
                                    count.collection
                                )
                            )
                        }),
                    }
                })
                .collect();
            MigrationDestinationCount {
                destination_service: destination.service.clone(),
                destination_account_id: destination.account_id,
                total,
                collections,
            }
        })
        .collect();
    Ok(MigrationPreviewSummary {
        source_service: request.source_service.clone(),
        source_account_id: request.source_account_id,
        collections: counts,
        destinations,
    })
}

async fn schema_issues(db: &SqlitePool) -> Result<(i64, Vec<MigrationPreflightIssue>), String> {
    let mut issues = Vec::new();
    let version = match detect_schema_version(db).await {
        Ok(version) => version,
        Err(error) => {
            issues.push(MigrationPreflightIssue::schema(format!(
                "cannot read the database schema version: {error}"
            )));
            0
        }
    };
    if version < MIN_MIGRATION_SCHEMA_VERSION {
        issues.push(MigrationPreflightIssue::schema(format!(
            "database schema v{version} is older than v{MIN_MIGRATION_SCHEMA_VERSION}; migration item kinds and job collections are missing"
        )));
    }

    let existing_tables: Vec<(String,)> =
        sqlx::query_as("SELECT name FROM sqlite_master WHERE type = 'table'")
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to inspect the migration schema: {e}"))?;
    let existing: std::collections::HashSet<&str> = existing_tables
        .iter()
        .map(|(name,)| name.as_str())
        .collect();
    for table in REQUIRED_MIGRATION_TABLES {
        if !existing.contains(table) {
            issues.push(MigrationPreflightIssue::schema(format!(
                "required table '{table}' is missing from the database"
            )));
        }
    }
    for (table, column) in REQUIRED_MIGRATION_COLUMNS {
        if !existing.contains(table) {
            continue;
        }
        let present: i64 = sqlx::query_scalar(&format!(
            "SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = ?"
        ))
        .bind(column)
        .fetch_one(db)
        .await
        .map_err(|e| format!("Failed to inspect {table}.{column}: {e}"))?;
        if present == 0 {
            issues.push(MigrationPreflightIssue::schema(format!(
                "required column {table}.{column} is missing from the database"
            )));
        }
    }
    Ok((version, issues))
}

#[derive(Debug)]
struct AccountHealth {
    id: i64,
    credentials_present: bool,
}

fn has_stored_credentials(credentials_json: Option<&str>, credentials: Option<&str>) -> bool {
    let stored = credentials
        .filter(|value| !value.trim().is_empty())
        .or_else(|| credentials_json.filter(|value| !value.trim().is_empty()));
    stored.is_some_and(|value| {
        let trimmed = value.trim();
        trimmed != "null" && trimmed != "\"\""
    })
}

async fn account_health(
    db: &SqlitePool,
    service: &str,
    account_id: i64,
) -> Result<Option<AccountHealth>, String> {
    let row: Option<(i64, Option<String>, Option<String>)> = sqlx::query_as(
        r#"SELECT a.id, a.credentials_json, a.credentials
           FROM accounts a
           JOIN services s ON s.id = a.service_id
           WHERE a.id = ? AND s.name = ?"#,
    )
    .bind(account_id)
    .bind(service)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to inspect {service} account {account_id}: {e}"))?;
    Ok(
        row.map(|(id, credentials_json, credentials)| AccountHealth {
            id,
            credentials_present: has_stored_credentials(
                credentials_json.as_deref(),
                credentials.as_deref(),
            ),
        }),
    )
}

async fn default_destination_account(
    db: &SqlitePool,
    service: &str,
) -> Result<Option<AccountHealth>, String> {
    let row: Option<(i64, Option<String>, Option<String>)> = sqlx::query_as(
        r#"SELECT a.id, a.credentials_json, a.credentials
           FROM accounts a
           JOIN services s ON s.id = a.service_id
           WHERE s.name = ? AND a.is_active = 1
           ORDER BY a.id DESC LIMIT 1"#,
    )
    .bind(service)
    .fetch_optional(db)
    .await
    .map_err(|e| format!("Failed to resolve the active {service} account: {e}"))?;
    Ok(
        row.map(|(id, credentials_json, credentials)| AccountHealth {
            id,
            credentials_present: has_stored_credentials(
                credentials_json.as_deref(),
                credentials.as_deref(),
            ),
        }),
    )
}

async fn source_credential_issues(
    db: &SqlitePool,
    source_service: &str,
    source_account_id: Option<i64>,
) -> Result<Vec<MigrationPreflightIssue>, String> {
    let Some(account_id) = source_account_id else {
        // Sin cuenta explícita la lectura es el espejo de todo el servicio: no
        // hay credenciales de origen que validar.
        return Ok(Vec::new());
    };
    let Some(account) = account_health(db, source_service, account_id).await? else {
        return Ok(vec![MigrationPreflightIssue::credentials(format!(
            "source {source_service} account {account_id} does not exist or does not belong to that service"
        ))]);
    };
    if !account.credentials_present {
        return Ok(vec![MigrationPreflightIssue::credentials(format!(
            "source {source_service} account {} has no stored credentials; reconnect it before starting the migration",
            account.id
        ))]);
    }
    Ok(Vec::new())
}

async fn destination_credential_issues(
    db: &SqlitePool,
    destination: &MigrationPreviewDestination,
    policy: MissingDestinationAccount,
) -> Result<Vec<MigrationPreflightIssue>, String> {
    let service = destination.service.to_lowercase();
    if let Some(account_id) = destination.account_id {
        let Some(account) = account_health(db, &service, account_id).await? else {
            return Ok(vec![MigrationPreflightIssue::credentials(format!(
                "destination {service} account {account_id} does not exist or does not belong to that service"
            ))]);
        };
        if !account.credentials_present {
            return Ok(vec![MigrationPreflightIssue::credentials(format!(
                "destination {service} account {} has no stored credentials; reconnect it before starting the migration",
                account.id
            ))]);
        }
        return Ok(Vec::new());
    }

    let Some(account) = default_destination_account(db, &service).await? else {
        return Ok(match policy {
            MissingDestinationAccount::Block => vec![MigrationPreflightIssue::credentials(
                format!(
                    "no connected {service} account is available for the destination; connect one before starting the migration"
                ),
            )],
            MissingDestinationAccount::AllowLegacy => Vec::new(),
        });
    };
    if !account.credentials_present {
        return Ok(vec![MigrationPreflightIssue::credentials(format!(
            "destination {service} account {} has no stored credentials; reconnect it before starting the migration",
            account.id
        ))]);
    }
    Ok(Vec::new())
}

fn capability_issues(
    destination: &MigrationPreviewDestination,
    collections: &[MigrationCollection],
    options: &MigrationOptions,
) -> Vec<MigrationPreflightIssue> {
    let service = destination.service.to_lowercase();
    if !MIGRATION_CAPABILITIES
        .iter()
        .any(|(declared, _)| *declared == service)
    {
        return vec![MigrationPreflightIssue::capability(format!(
            "destination '{service}' is not a supported migration destination"
        ))];
    }

    let effective = effective_collections(collections);
    let mut issues = Vec::new();
    for collection in &effective {
        if !migration_supports_collection(&service, *collection) {
            issues.push(MigrationPreflightIssue::capability(format!(
                "destination '{service}' does not support the '{}' collection; the migration was not started",
                crate::commands::migration::migration_collection_wire_name(*collection)
            )));
        }
    }
    if collections.contains(&MigrationCollection::Playlists)
        && !collections.contains(&MigrationCollection::Tracks)
    {
        issues.push(MigrationPreflightIssue::capability(
            "the 'playlists' collection cannot run on its own: it is mirrored from the job's transferred track items, so the migration must also request 'tracks'; the migration was not started"
                .to_string(),
        ));
    }
    if options.create_playlists
        && !migration_supports_collection(&service, MigrationCollection::Playlists)
    {
        issues.push(MigrationPreflightIssue::capability(format!(
            "destination '{service}' does not support playlist transfer; the migration was not started"
        )));
    }
    issues
}

/// Ejecuta el preflight completo. No escribe: solo lee el esquema, las cuentas
/// y la matriz de capacidades.
pub async fn preflight_migration(
    db: &SqlitePool,
    request: &MigrationPreviewRequest,
    options: &MigrationOptions,
    missing_destination: MissingDestinationAccount,
) -> Result<MigrationPreflightReport, String> {
    if request.destinations.is_empty() {
        return Err("The migration preflight needs at least one destination".to_string());
    }
    let (schema_version, schema_issues) = schema_issues(db).await?;
    let schema_ready = schema_issues.is_empty();

    // Sin esquema no se consultan cuentas: el fallo de esquema ya bloquea y
    // esas tablas pueden no existir.
    let source_issues = if schema_ready {
        source_credential_issues(db, &request.source_service, request.source_account_id).await?
    } else {
        Vec::new()
    };

    let mut destinations = Vec::with_capacity(request.destinations.len());
    for destination in &request.destinations {
        let mut issues = capability_issues(destination, &request.collections, options);
        if schema_ready {
            issues
                .extend(destination_credential_issues(db, destination, missing_destination).await?);
        }
        let ready = issues.is_empty();
        destinations.push(MigrationDestinationPreflight {
            destination_service: destination.service.clone(),
            destination_account_id: destination.account_id,
            ready,
            issues,
        });
    }

    let ready = schema_ready
        && source_issues.is_empty()
        && destinations.iter().all(|destination| destination.ready);
    Ok(MigrationPreflightReport {
        schema_version,
        ready,
        schema_issues,
        source_issues,
        destinations,
    })
}

async fn fetch_tracks_page(
    db: &SqlitePool,
    source_service: &str,
    source_account_id: Option<i64>,
    playlist_ids: Option<&[String]>,
    after_id: i64,
    limit: i64,
) -> Result<Vec<(i64, MigrationPreviewItem)>, String> {
    if let Some(ids) = playlist_ids {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut query = QueryBuilder::<Sqlite>::new(
            r#"SELECT cursor_id, external_id, title, artist, album, playlist_id, playlist_name FROM (
                   SELECT MIN(pt.id) AS cursor_id,
                          ts.service_track_id AS external_id,
                          li.title AS title,
                          li.artist AS artist,
                          li.album AS album,
                          COALESCE(p.external_id, CAST(p.id AS TEXT)) AS playlist_id,
                          p.name AS playlist_name
                   FROM library_items li
                   JOIN track_sources ts ON ts.track_id = li.id
                   JOIN services s ON s.id = ts.service_id
                   JOIN playlist_tracks pt ON pt.track_id = li.id
                   JOIN playlists p ON p.id = pt.playlist_id
                   WHERE s.name = "#,
        );
        query.push_bind(source_service);
        query
            .push(" AND p.source_service = ")
            .push_bind(source_service);
        if let Some(account_id) = source_account_id {
            query.push(" AND p.account_id = ").push_bind(account_id);
        }
        query.push(" AND p.external_id IN (");
        {
            let mut separated = query.separated(", ");
            for id in ids {
                separated.push_bind(id);
            }
        }
        query.push(
            r#") GROUP BY ts.service_track_id, li.title, li.artist, li.album,
                           COALESCE(p.external_id, CAST(p.id AS TEXT)), p.name
               ) WHERE cursor_id > "#,
        );
        query
            .push_bind(after_id)
            .push(" ORDER BY cursor_id LIMIT ")
            .push_bind(limit);
        let rows: Vec<(
            i64,
            String,
            String,
            String,
            Option<String>,
            Option<String>,
            Option<String>,
        )> = query
            .build_query_as()
            .fetch_all(db)
            .await
            .map_err(|e| format!("Failed to page migration tracks: {e}"))?;
        return Ok(rows
            .into_iter()
            .map(
                |(cursor_id, external_id, title, artist, _album, playlist_id, playlist_name)| {
                    (
                        cursor_id,
                        MigrationPreviewItem {
                            collection: MigrationCollection::Tracks,
                            external_id,
                            title,
                            subtitle: Some(artist).filter(|value| !value.is_empty()),
                            playlist_id,
                            playlist_name,
                        },
                    )
                },
            )
            .collect());
    }

    let mut query = QueryBuilder::<Sqlite>::new(
        r#"SELECT ts.id, ts.service_track_id, li.title, li.artist, li.album
           FROM library_items li
           JOIN track_sources ts ON ts.track_id = li.id
           JOIN services s ON s.id = ts.service_id
           WHERE s.name = "#,
    );
    query.push_bind(source_service);
    if let Some(account_id) = source_account_id {
        query.push(account_filter()).push_bind(account_id).push(")");
    }
    query
        .push(" AND ts.id > ")
        .push_bind(after_id)
        .push(" ORDER BY ts.id LIMIT ")
        .push_bind(limit);
    let rows: Vec<(i64, String, String, String, Option<String>)> = query
        .build_query_as()
        .fetch_all(db)
        .await
        .map_err(|e| format!("Failed to page migration tracks: {e}"))?;
    Ok(rows
        .into_iter()
        .map(|(cursor_id, external_id, title, artist, _album)| {
            (
                cursor_id,
                MigrationPreviewItem {
                    collection: MigrationCollection::Tracks,
                    external_id,
                    title,
                    subtitle: Some(artist).filter(|value| !value.is_empty()),
                    playlist_id: None,
                    playlist_name: None,
                },
            )
        })
        .collect())
}

async fn fetch_albums_page(
    db: &SqlitePool,
    source_service: &str,
    source_account_id: Option<i64>,
    after_id: i64,
    limit: i64,
) -> Result<Vec<(i64, MigrationPreviewItem)>, String> {
    let mut query = QueryBuilder::<Sqlite>::new("");
    if let Some(account_id) = source_account_id {
        query.push(
            r#"SELECT f.id, f.service_item_id, f.title,
                      COALESCE(NULLIF(f.artist_name, ''), 'Unknown Artist')
               FROM favorites f
               JOIN services s ON s.id = f.service_id
               WHERE s.name = "#,
        );
        query.push_bind(source_service);
        query
            .push(" AND f.account_id = ")
            .push_bind(account_id)
            .push(" AND f.item_type = 'album'");
    } else {
        let Some(column) = album_mirror_column(source_service) else {
            return Ok(Vec::new());
        };
        query.push(format!(
            r#"SELECT al.id, al.{column}, al.title,
                      COALESCE((SELECT a.name FROM album_artists aa JOIN artists a ON a.id = aa.artist_id WHERE aa.album_id = al.id AND aa.is_primary = 1 LIMIT 1), 'Unknown Artist')
               FROM albums al
               WHERE al.{column} IS NOT NULL AND al.is_favorite = 1"#
        ));
    }
    query
        .push(" AND ")
        .push(if source_account_id.is_some() {
            "f.id"
        } else {
            "al.id"
        })
        .push(" > ")
        .push_bind(after_id)
        .push(" ORDER BY ")
        .push(if source_account_id.is_some() {
            "f.id"
        } else {
            "al.id"
        })
        .push(" LIMIT ")
        .push_bind(limit);
    let rows: Vec<(i64, String, String, String)> = query
        .build_query_as()
        .fetch_all(db)
        .await
        .map_err(|e| format!("Failed to page migration albums: {e}"))?;
    Ok(rows
        .into_iter()
        .map(|(cursor_id, external_id, title, artist)| {
            (
                cursor_id,
                MigrationPreviewItem {
                    collection: MigrationCollection::Albums,
                    external_id,
                    title,
                    subtitle: Some(artist).filter(|value| !value.is_empty()),
                    playlist_id: None,
                    playlist_name: None,
                },
            )
        })
        .collect())
}

async fn fetch_artists_page(
    db: &SqlitePool,
    source_service: &str,
    source_account_id: Option<i64>,
    after_id: i64,
    limit: i64,
) -> Result<Vec<(i64, MigrationPreviewItem)>, String> {
    let mut query = QueryBuilder::<Sqlite>::new("");
    if let Some(account_id) = source_account_id {
        query.push(
            r#"SELECT f.id, f.service_item_id,
                      COALESCE(NULLIF(f.title, ''), 'Unknown Artist')
               FROM favorites f
               JOIN services s ON s.id = f.service_id
               WHERE s.name = "#,
        );
        query.push_bind(source_service);
        query
            .push(" AND f.account_id = ")
            .push_bind(account_id)
            .push(" AND f.item_type = 'artist'");
    } else {
        let Some(column) = artist_mirror_column(source_service) else {
            return Ok(Vec::new());
        };
        query.push(format!(
            "SELECT a.id, a.{column}, a.name FROM artists a \
             WHERE a.{column} IS NOT NULL AND a.is_favorite = 1"
        ));
    }
    query
        .push(" AND ")
        .push(if source_account_id.is_some() {
            "f.id"
        } else {
            "a.id"
        })
        .push(" > ")
        .push_bind(after_id)
        .push(" ORDER BY ")
        .push(if source_account_id.is_some() {
            "f.id"
        } else {
            "a.id"
        })
        .push(" LIMIT ")
        .push_bind(limit);
    let rows: Vec<(i64, String, String)> = query
        .build_query_as()
        .fetch_all(db)
        .await
        .map_err(|e| format!("Failed to page migration artists: {e}"))?;
    Ok(rows
        .into_iter()
        .map(|(cursor_id, external_id, name)| {
            (
                cursor_id,
                MigrationPreviewItem {
                    collection: MigrationCollection::Artists,
                    external_id,
                    title: name,
                    subtitle: None,
                    playlist_id: None,
                    playlist_name: None,
                },
            )
        })
        .collect())
}

async fn fetch_playlists_page(
    db: &SqlitePool,
    source_service: &str,
    source_account_id: Option<i64>,
    playlist_ids: Option<&[String]>,
    after_id: i64,
    limit: i64,
) -> Result<Vec<(i64, MigrationPreviewItem)>, String> {
    if matches!(playlist_ids, Some(ids) if ids.is_empty()) {
        return Ok(Vec::new());
    }
    let mut query = QueryBuilder::<Sqlite>::new(
        r#"SELECT p.id, COALESCE(p.external_id, CAST(p.id AS TEXT)), p.name
           FROM playlists p
           WHERE p.source_service = "#,
    );
    query.push_bind(source_service);
    if let Some(account_id) = source_account_id {
        query.push(" AND p.account_id = ").push_bind(account_id);
    }
    if let Some(ids) = playlist_ids {
        query.push(" AND p.external_id IN (");
        {
            let mut separated = query.separated(", ");
            for id in ids {
                separated.push_bind(id);
            }
        }
        query.push(")");
    }
    query
        .push(" AND p.id > ")
        .push_bind(after_id)
        .push(" ORDER BY p.id LIMIT ")
        .push_bind(limit);
    let rows: Vec<(i64, String, String)> = query
        .build_query_as()
        .fetch_all(db)
        .await
        .map_err(|e| format!("Failed to page migration playlists: {e}"))?;
    Ok(rows
        .into_iter()
        .map(|(cursor_id, external_id, name)| {
            (
                cursor_id,
                MigrationPreviewItem {
                    collection: MigrationCollection::Playlists,
                    external_id,
                    title: name,
                    subtitle: Some(source_service.to_string()),
                    playlist_id: None,
                    playlist_name: None,
                },
            )
        })
        .collect())
}

async fn fetch_collection_page(
    db: &SqlitePool,
    request: &MigrationPreviewRequest,
    collection: MigrationCollection,
    after_id: i64,
    limit: i64,
) -> Result<Vec<(i64, MigrationPreviewItem)>, String> {
    match collection {
        MigrationCollection::Tracks => {
            fetch_tracks_page(
                db,
                &request.source_service,
                request.source_account_id,
                request.playlist_ids.as_deref(),
                after_id,
                limit,
            )
            .await
        }
        MigrationCollection::Albums => {
            fetch_albums_page(
                db,
                &request.source_service,
                request.source_account_id,
                after_id,
                limit,
            )
            .await
        }
        MigrationCollection::Artists => {
            fetch_artists_page(
                db,
                &request.source_service,
                request.source_account_id,
                after_id,
                limit,
            )
            .await
        }
        MigrationCollection::Playlists => {
            fetch_playlists_page(
                db,
                &request.source_service,
                request.source_account_id,
                request.playlist_ids.as_deref(),
                after_id,
                limit,
            )
            .await
        }
    }
}

fn encode_cursor(collection: MigrationCollection, after_id: i64) -> Result<String, String> {
    serde_json::to_string(&PreviewCursor {
        collection,
        after_id,
    })
    .map_err(|e| format!("Failed to encode the migration preview cursor: {e}"))
}

fn decode_cursor(cursor: &str) -> Result<PreviewCursor, String> {
    serde_json::from_str(cursor)
        .map_err(|_| "Invalid migration preview cursor; restart the preview".to_string())
}

/// Entrega una página de ítems con un cursor estable y cancelable. Recorre las
/// colecciones pedidas en el orden de la matriz y solo pide a SQLite `limit +`
/// filas por salto: nunca carga el universo completo.
pub async fn preview_migration_page(
    db: &SqlitePool,
    request: &MigrationPreviewRequest,
    cursor: Option<&str>,
    limit: Option<u32>,
    cancel: &AtomicBool,
) -> Result<MigrationPreviewPage, String> {
    if cancel.load(Ordering::Relaxed) {
        return Ok(MigrationPreviewPage {
            items: Vec::new(),
            next_cursor: None,
            cancelled: true,
            counts: Vec::new(),
            destinations: Vec::new(),
        });
    }

    let collections = effective_collections(&request.collections);
    let mut start_index = 0usize;
    let mut after_id = 0i64;
    if let Some(cursor) = cursor {
        let decoded = decode_cursor(cursor)?;
        let Some(index) = collections
            .iter()
            .position(|collection| *collection == decoded.collection)
        else {
            return Err(
                "Invalid migration preview cursor: its collection is not part of this preview"
                    .to_string(),
            );
        };
        start_index = index;
        after_id = decoded.after_id;
    }

    let page_size = normalized_page_size(limit) as i64;
    let first_page = cursor.is_none();
    let mut items: Vec<MigrationPreviewItem> = Vec::with_capacity(page_size as usize);
    let mut next_cursor = None;
    let mut current_index = start_index;

    while current_index < collections.len() {
        if cancel.load(Ordering::Relaxed) {
            return Ok(MigrationPreviewPage {
                items: Vec::new(),
                next_cursor: None,
                cancelled: true,
                counts: Vec::new(),
                destinations: Vec::new(),
            });
        }
        let collection = collections[current_index];
        let remaining = page_size - items.len() as i64;
        if remaining <= 0 {
            // La página se llenó justo al terminar la colección anterior; si
            // quedan colecciones, el cursor apunta a su primera fila.
            if current_index < collections.len() {
                next_cursor = Some(encode_cursor(collections[current_index], 0)?);
            }
            break;
        }
        // Una fila de más distingue "la colección sigue" de "se agotó" sin
        // materializar el resto ni pagar una página vacía extra.
        let rows = fetch_collection_page(db, request, collection, after_id, remaining + 1).await?;
        let has_more = rows.len() as i64 > remaining;
        let rows: Vec<(i64, MigrationPreviewItem)> =
            rows.into_iter().take(remaining as usize).collect();
        if let Some(last_id) = rows.last().map(|(last_id, _)| *last_id) {
            after_id = last_id;
            items.extend(rows.into_iter().map(|(_, item)| item));
        }
        if has_more {
            next_cursor = Some(encode_cursor(collection, after_id)?);
            break;
        }
        // La colección se agotó; el recorrido sigue en la siguiente.
        current_index += 1;
        after_id = 0;
        if items.len() as i64 == page_size && current_index < collections.len() {
            next_cursor = Some(encode_cursor(collections[current_index], 0)?);
            break;
        }
    }

    if current_index >= collections.len() {
        next_cursor = None;
    }

    let (counts, destinations) = if first_page {
        let summary = preview_migration_summary(db, request).await?;
        (summary.collections, summary.destinations)
    } else {
        (Vec::new(), Vec::new())
    };

    Ok(MigrationPreviewPage {
        items,
        next_cursor,
        cancelled: false,
        counts,
        destinations,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_size_is_bounded() {
        assert_eq!(normalized_page_size(None), DEFAULT_PREVIEW_PAGE_SIZE);
        assert_eq!(normalized_page_size(Some(0)), 1);
        assert_eq!(
            normalized_page_size(Some(usize::MAX as u32)),
            MAX_PREVIEW_PAGE_SIZE
        );
    }

    #[test]
    fn cursor_round_trips() {
        let encoded = encode_cursor(MigrationCollection::Artists, 42).expect("encode");
        let decoded = decode_cursor(&encoded).expect("decode");
        assert_eq!(decoded.collection, MigrationCollection::Artists);
        assert_eq!(decoded.after_id, 42);
        assert!(decode_cursor("not-json").is_err());
    }

    #[test]
    fn stored_credentials_presence_is_honest() {
        assert!(has_stored_credentials(Some("{}"), None));
        assert!(has_stored_credentials(None, Some("encrypted")));
        assert!(!has_stored_credentials(None, None));
        assert!(!has_stored_credentials(Some(""), Some("  ")));
        assert!(!has_stored_credentials(Some("null"), None));
    }
}
