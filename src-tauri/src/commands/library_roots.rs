//! S-33: las carpetas de la biblioteca local sobreviven a salir de la vista.
//!
//! Se guardan en la KV de ajustes (sin migración). Quitar una carpeta la deja
//! marcada como `removed` para que la carpeta de descargas, que la vista
//! propone sola, no vuelva a aparecer. El recuento es el de ficheros
//! registrados en `downloads` bajo cada carpeta.

use crate::commands::AppState;
use serde::{Deserialize, Serialize};
use tauri::State;

const LIBRARY_ROOTS_KEY: &str = "library_roots";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredRoot {
    path: String,
    #[serde(default)]
    last_scan: Option<String>,
    #[serde(default)]
    removed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LibraryRoot {
    pub path: String,
    /// RFC 3339; `None` si la carpeta nunca se escaneó desde la app.
    pub last_scan: Option<String>,
    pub tracks: i64,
}

fn normalized(path: &str) -> String {
    let trimmed = path.trim();
    let stripped = trimmed.trim_end_matches(['/', '\\']);
    if stripped.is_empty() {
        trimmed.to_string()
    } else {
        stripped.to_string()
    }
}

async fn load(db: &sqlx::SqlitePool) -> Result<Vec<StoredRoot>, String> {
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(LIBRARY_ROOTS_KEY)
        .fetch_optional(db)
        .await
        .map_err(|e| format!("Failed to read library folders: {}", e))?;
    match raw {
        Some(raw) => serde_json::from_str(&raw)
            .map_err(|e| format!("Stored library folders are not readable: {}", e)),
        None => Ok(Vec::new()),
    }
}

/// Lee, cambia y guarda la lista en una transacción: dos escaneos que terminan
/// a la vez no se pisan.
async fn update(
    db: &sqlx::SqlitePool,
    change: impl FnOnce(&mut Vec<StoredRoot>),
) -> Result<(), String> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|e| e.to_string())?;
    let raw: Option<String> = sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(LIBRARY_ROOTS_KEY)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|e| format!("Failed to read library folders: {}", e))?;
    let mut roots: Vec<StoredRoot> = match raw {
        Some(raw) => serde_json::from_str(&raw)
            .map_err(|e| format!("Stored library folders are not readable: {}", e))?,
        None => Vec::new(),
    };
    change(&mut roots);
    let json = serde_json::to_string(&roots).map_err(|e| e.to_string())?;
    sqlx::query(
        "INSERT INTO settings (key, value) VALUES (?, ?)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
    )
    .bind(LIBRARY_ROOTS_KEY)
    .bind(json)
    .execute(&mut *tx)
    .await
    .map_err(|e| format!("Failed to save library folders: {}", e))?;
    tx.commit().await.map_err(|e| e.to_string())
}

async fn count_tracks(db: &sqlx::SqlitePool, root: &str) -> Result<i64, String> {
    let base = root.trim_end_matches(['/', '\\']);
    sqlx::query_scalar(
        "SELECT COUNT(DISTINCT track_id) FROM downloads
         WHERE substr(file_path, 1, length(?1) + 1) IN (?1 || '/', ?1 || '\\')",
    )
    .bind(base)
    .fetch_one(db)
    .await
    .map_err(|e| format!("Failed to count files in the folder: {}", e))
}

/// Carpetas guardadas más la de descargas (`default_path`) si el usuario no la
/// quitó.
pub async fn perform_list_library_roots(
    db: &sqlx::SqlitePool,
    default_path: Option<&str>,
) -> Result<Vec<LibraryRoot>, String> {
    let mut stored = load(db).await?;
    if let Some(path) = default_path.map(normalized).filter(|p| !p.is_empty()) {
        if !stored.iter().any(|root| root.path == path) {
            stored.insert(
                0,
                StoredRoot {
                    path,
                    last_scan: None,
                    removed: false,
                },
            );
        }
    }
    let mut roots = Vec::new();
    for root in stored.into_iter().filter(|root| !root.removed) {
        let tracks = count_tracks(db, &root.path).await?;
        roots.push(LibraryRoot {
            path: root.path,
            last_scan: root.last_scan,
            tracks,
        });
    }
    Ok(roots)
}

/// Registra (o recupera) una carpeta recién escaneada.
pub async fn perform_add_library_root(db: &sqlx::SqlitePool, path: &str) -> Result<(), String> {
    let path = normalized(path);
    if path.is_empty() {
        return Err("Folder path is empty".to_string());
    }
    let now = chrono::Utc::now().to_rfc3339();
    update(db, |roots| {
        match roots.iter_mut().find(|root| root.path == path) {
            Some(root) => {
                root.last_scan = Some(now);
                root.removed = false;
            }
            None => roots.push(StoredRoot {
                path,
                last_scan: Some(now),
                removed: false,
            }),
        }
    })
    .await
}

/// Quita la carpeta de la lista. No borra ficheros ni pistas.
pub async fn perform_remove_library_root(db: &sqlx::SqlitePool, path: &str) -> Result<(), String> {
    let path = normalized(path);
    update(db, |roots| {
        match roots.iter_mut().find(|root| root.path == path) {
            Some(root) => root.removed = true,
            None => roots.push(StoredRoot {
                path,
                last_scan: None,
                removed: true,
            }),
        }
    })
    .await
}

#[tauri::command]
pub async fn list_library_roots(
    state: State<'_, AppState>,
    default_path: Option<String>,
) -> Result<Vec<LibraryRoot>, String> {
    perform_list_library_roots(&state.db, default_path.as_deref()).await
}

#[tauri::command]
pub async fn add_library_root(state: State<'_, AppState>, path: String) -> Result<(), String> {
    perform_add_library_root(&state.db, &path).await
}

#[tauri::command]
pub async fn remove_library_root(state: State<'_, AppState>, path: String) -> Result<(), String> {
    perform_remove_library_root(&state.db, &path).await
}
