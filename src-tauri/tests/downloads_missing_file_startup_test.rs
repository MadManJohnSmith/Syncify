//! #647 / #674: las filas de `downloads` cuyo fichero desapareció fuera de la
//! app se reconcilian al arrancar, sin borrar nada.
//!
//! La recuperación de arranque marca `missing_since` solo cuando la ausencia
//! es demostrable: la raíz de descargas está montada y tiene contenido (#897) o,
//! fuera de ella, la carpeta que contenía el fichero existe y no está vacía.
//! Un disco desmontado (raíz inexistente o punto de montaje vacío) no es un
//! borrado: esas filas no se tocan. Ninguna fila se borra y ningún fichero de
//! música se toca. Si el fichero vuelve, la marca se quita; una entrega nueva
//! (re-descarga) también la quita.

use std::path::Path;

use sqlx::sqlite::SqlitePoolOptions;
use sqlx::SqlitePool;
use syncify_tauri_lib::commands::library_query::{
    query_library, query_library_counts, DownloadStatusFilter, LibraryQuery,
};
use syncify_tauri_lib::commands::missing_downloads::{
    perform_forget_missing_downloads, perform_get_missing_downloads,
};
use syncify_tauri_lib::services::operation_recovery::reconcile_downloads_on_startup;
use tempfile::TempDir;

async fn fresh_pool() -> SqlitePool {
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&pool).await.unwrap();
    pool
}

fn write(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, b"fixture audio").unwrap();
}

struct Fixture {
    _temp: TempDir,
    pool: SqlitePool,
    present: std::path::PathBuf,
    deleted: std::path::PathBuf,
    unmounted: std::path::PathBuf,
    empty_mount: std::path::PathBuf,
}

/// Pistas 1..=4, todas vivas (favoritas de la cuenta 1), cada una con su fila
/// de `downloads`:
///   1 — fichero presente en `library/Album A/`
///   2 — fichero borrado de `library/Album A/` (la carpeta sigue con el 1)
///   3 — fichero en `offline-disk/…`, una carpeta que no existe (disco fuera)
///   4 — fichero en la raíz de `empty-mount/`, que existe pero está vacía
async fn seed() -> Fixture {
    let temp = TempDir::new().unwrap();
    let pool = fresh_pool().await;
    let library = temp.path().join("library");
    let present = library.join("Album A").join("01 Present.flac");
    let deleted = library.join("Album A").join("02 Deleted.flac");
    let unmounted = temp
        .path()
        .join("offline-disk")
        .join("Album B")
        .join("01 Away.flac");
    let empty_mount = temp.path().join("empty-mount").join("01 Root.flac");
    write(&present);
    std::fs::create_dir_all(empty_mount.parent().unwrap()).unwrap();

    // La purga de staging del arranque resuelve la raíz desde la BD: se aísla
    // en el temp para no tocar el directorio real del usuario.
    sqlx::query("UPDATE folder_settings SET base_folder = ? WHERE id = 1")
        .bind(library.to_string_lossy().to_string())
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO accounts (id, service_id, display_name, email) VALUES (1, 1, 'A1', 'a1@x')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO tracks (id, title, created_at) VALUES \
         (1, 'Present', '2026-01-01'), (2, 'Deleted', '2026-01-01'), \
         (3, 'Away', '2026-01-01'), (4, 'Root', '2026-01-01')",
    )
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO library_entries (account_id, track_id, added_at) \
         SELECT 1, id, '2026-01-01' FROM tracks",
    )
    .execute(&pool)
    .await
    .unwrap();
    for (track_id, path) in [
        (1, &present),
        (2, &deleted),
        (3, &unmounted),
        (4, &empty_mount),
    ] {
        sqlx::query(
            "INSERT INTO downloads (track_id, file_path, file_format) VALUES (?, ?, 'FLAC')",
        )
        .bind(track_id)
        .bind(path.to_string_lossy().to_string())
        .execute(&pool)
        .await
        .unwrap();
    }
    Fixture {
        _temp: temp,
        pool,
        present,
        deleted,
        unmounted,
        empty_mount,
    }
}

async fn missing_ids(pool: &SqlitePool) -> Vec<i64> {
    sqlx::query_scalar(
        "SELECT track_id FROM downloads WHERE missing_since IS NOT NULL ORDER BY track_id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn downloaded_ids(pool: &SqlitePool) -> Vec<i64> {
    let query = LibraryQuery {
        download_statuses: vec![DownloadStatusFilter::Downloaded],
        limit: Some(50),
        ..LibraryQuery::default()
    };
    let mut ids: Vec<i64> = query_library(pool, query)
        .await
        .unwrap()
        .tracks
        .iter()
        .map(|t| t.id)
        .collect();
    ids.sort_unstable();
    ids
}

#[tokio::test]
async fn el_arranque_marca_ausente_solo_lo_demostrable_y_no_borra_nada() {
    let f = seed().await;

    reconcile_downloads_on_startup(&f.pool).await;

    assert_eq!(
        missing_ids(&f.pool).await,
        vec![2],
        "solo el fichero borrado de una carpeta montada queda marcado"
    );
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM downloads")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(rows, 4, "ninguna fila de downloads se borra");
    assert!(f.present.is_file(), "ningún fichero de música se toca");
    assert!(!f.unmounted.exists() && !f.empty_mount.exists());
    assert!(!f.deleted.exists());

    // La biblioteca deja de contar la pista 2 como descargada: filtro,
    // contador y fila. Las de disco desmontado siguen como estaban.
    assert_eq!(downloaded_ids(&f.pool).await, vec![1, 3, 4]);
    let counts = query_library_counts(&f.pool, LibraryQuery::default())
        .await
        .unwrap();
    assert_eq!(counts.downloaded, 3);
}

#[tokio::test]
async fn la_marca_se_quita_si_el_fichero_vuelve_o_llega_una_entrega_nueva() {
    let f = seed().await;
    reconcile_downloads_on_startup(&f.pool).await;
    assert_eq!(missing_ids(&f.pool).await, vec![2]);

    // El fichero vuelve (restaurado desde una copia): el siguiente arranque
    // retira la marca.
    write(&f.deleted);
    reconcile_downloads_on_startup(&f.pool).await;
    assert!(missing_ids(&f.pool).await.is_empty());

    // Vuelve a desaparecer y una re-descarga escribe una ruta nueva: la marca
    // se quita con la entrega, sin esperar al siguiente arranque.
    std::fs::remove_file(&f.deleted).unwrap();
    reconcile_downloads_on_startup(&f.pool).await;
    assert_eq!(missing_ids(&f.pool).await, vec![2]);
    let redownloaded = f.present.with_file_name("02 Deleted (redownload).flac");
    write(&redownloaded);
    sqlx::query("UPDATE downloads SET file_path = ? WHERE track_id = 2")
        .bind(redownloaded.to_string_lossy().to_string())
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(missing_ids(&f.pool).await.is_empty());
    assert_eq!(downloaded_ids(&f.pool).await, vec![1, 2, 3, 4]);
}

async fn point_download(f: &Fixture, track_id: i64, path: &Path) {
    sqlx::query("UPDATE downloads SET file_path = ? WHERE track_id = ?")
        .bind(path.to_string_lossy().to_string())
        .bind(track_id)
        .execute(&f.pool)
        .await
        .unwrap();
}

/// #897: con la raíz montada, borrar la carpeta del álbum o del artista es un
/// borrado, no un disco desmontado.
#[tokio::test]
async fn borrar_la_carpeta_entera_del_album_marca_sus_descargas() {
    let f = seed().await;
    let library = f._temp.path().join("library");
    let album = library.join("Artist").join("Album").join("01 Gone.flac");
    write(&album);
    point_download(&f, 3, &album).await;
    let artist = library.join("Other").join("Album").join("01 Gone.flac");
    write(&artist);
    point_download(&f, 4, &artist).await;
    reconcile_downloads_on_startup(&f.pool).await;
    assert_eq!(missing_ids(&f.pool).await, vec![2]);

    std::fs::remove_dir_all(library.join("Artist").join("Album")).unwrap();
    std::fs::remove_dir_all(library.join("Other")).unwrap();
    reconcile_downloads_on_startup(&f.pool).await;

    assert_eq!(missing_ids(&f.pool).await, vec![2, 3, 4]);
    assert_eq!(downloaded_ids(&f.pool).await, vec![1]);

    write(&album);
    reconcile_downloads_on_startup(&f.pool).await;
    assert_eq!(missing_ids(&f.pool).await, vec![2, 4], "la carpeta volvió");
}

/// Un disco desmontado deja el punto de montaje vacío o solo con el `.staging`
/// que crea la app: nada de lo que había dentro se da por borrado.
#[tokio::test]
async fn una_raiz_desmontada_no_marca_nada() {
    let f = seed().await;
    let library = f._temp.path().join("library");
    std::fs::remove_dir_all(&library).unwrap();
    reconcile_downloads_on_startup(&f.pool).await;
    assert!(missing_ids(&f.pool).await.is_empty(), "sin la raíz");

    std::fs::create_dir_all(library.join(".staging")).unwrap();
    reconcile_downloads_on_startup(&f.pool).await;
    assert!(
        missing_ids(&f.pool).await.is_empty(),
        "la raíz solo tiene carpetas de la app"
    );
}

/// #674: quitar las que faltan no toca las de un disco desmontado, ni las pistas.
#[tokio::test]
async fn olvidar_las_ausentes_solo_quita_las_demostradas() {
    let f = seed().await;

    let missing = perform_get_missing_downloads(&f.pool, true).await.unwrap();
    assert_eq!(missing.track_ids, [2]);
    assert_eq!(missing.listed[0].title, "Deleted");
    assert!(missing.latest.is_some());

    // Solo las que el usuario confirmó.
    assert_eq!(
        perform_forget_missing_downloads(&f.pool, &[])
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        perform_forget_missing_downloads(&f.pool, &[1, 2, 3, 4])
            .await
            .unwrap(),
        1
    );

    let left: Vec<i64> = sqlx::query_scalar("SELECT track_id FROM downloads ORDER BY track_id")
        .fetch_all(&f.pool)
        .await
        .unwrap();
    assert_eq!(left, [1, 3, 4]);
    let tracks: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM tracks")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(tracks, 4);
}

/// Lo que volvió al disco entre el aviso y la decisión se queda.
#[tokio::test]
async fn un_fichero_que_vuelve_no_se_olvida() {
    let f = seed().await;
    reconcile_downloads_on_startup(&f.pool).await;
    write(&f.deleted);

    assert_eq!(
        perform_forget_missing_downloads(&f.pool, &[2])
            .await
            .unwrap(),
        0
    );
    assert_eq!(missing_ids(&f.pool).await, Vec::<i64>::new());
}

/// Una marca antigua no demuestra nada si el disco no está montado ahora.
#[tokio::test]
async fn una_marca_antigua_no_basta_para_olvidar() {
    let f = seed().await;
    reconcile_downloads_on_startup(&f.pool).await;
    assert_eq!(missing_ids(&f.pool).await, vec![2]);
    std::fs::remove_dir_all(f._temp.path().join("library")).unwrap();

    assert_eq!(
        perform_forget_missing_downloads(&f.pool, &[2])
            .await
            .unwrap(),
        0
    );
    assert_eq!(missing_ids(&f.pool).await, vec![2]);
}

/// Las que ya están en la cola no piden decisión; si la descarga falla, vuelven.
#[tokio::test]
async fn volver_a_descargar_las_calla_mientras_siguen_en_la_cola() {
    let f = seed().await;
    reconcile_downloads_on_startup(&f.pool).await;
    sqlx::query("INSERT INTO download_queue (track_id, status) VALUES (2, 'queued')")
        .execute(&f.pool)
        .await
        .unwrap();
    let missing = perform_get_missing_downloads(&f.pool, false).await.unwrap();
    assert!(missing.track_ids.is_empty() && missing.listed.is_empty());
    assert_eq!(missing.latest, None);

    sqlx::query("UPDATE download_queue SET status = 'failed' WHERE track_id = 2")
        .execute(&f.pool)
        .await
        .unwrap();
    let missing = perform_get_missing_downloads(&f.pool, false).await.unwrap();
    assert_eq!(missing.track_ids, [2]);
}
