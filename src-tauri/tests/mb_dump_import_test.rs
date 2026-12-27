use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use syncify_tauri_lib::commands::validate_safe_mb_dump_path_with_bases;
#[cfg(unix)]
use syncify_tauri_lib::services::mb_dump_import::import_state;
use syncify_tauri_lib::services::mb_dump_import::start_import;
use tempfile::TempDir;

fn unbounded(
) -> tokio::sync::mpsc::UnboundedSender<syncify_tauri_lib::services::mb_dump_import::ImportProgress>
{
    tokio::sync::mpsc::unbounded_channel().0
}

async fn pool() -> (sqlx::SqlitePool, TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let opts = SqliteConnectOptions::new()
        .filename(dir.path().join("test.db"))
        .create_if_missing(true);
    let db = SqlitePoolOptions::new().connect_with(opts).await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    (db, dir)
}

fn large_rows(n: usize) -> (String, String) {
    let mut isrc = String::new();
    let mut recording = String::new();
    for i in 0..n {
        let id = i + 1;
        let gid = {
            let hex = format!("{:x}", md5::compute(id.to_string().as_bytes()));
            format!(
                "{}-{}-{}-{}-{}",
                &hex[0..8],
                &hex[8..12],
                &hex[12..16],
                &hex[16..20],
                &hex[20..32]
            )
        };
        isrc.push_str(&format!(
            "{}\t{id}\tGB{:010}\t0\t2011-05-16 16:08:20.288158+00\n",
            id + 1000000,
            id
        ));
        recording.push_str(&format!(
            "{id}\t{gid}\tTrack {id}\t{id}\t260000\t\t0\t2020-01-01 00:00:00.000000+00\t0\n"
        ));
    }
    (isrc, recording)
}

fn dump_named(
    dir: &TempDir,
    file_name: &str,
    isrc_rows: &str,
    recording_rows: &str,
) -> std::path::PathBuf {
    let path = dir.path().join(file_name);
    let base = dir.path().join("mbdump");
    if !base.exists() {
        std::fs::create_dir(&base).unwrap();
    }
    std::fs::write(base.join("isrc"), isrc_rows).unwrap();
    std::fs::write(base.join("recording"), recording_rows).unwrap();
    std::fs::write(base.join("artist"), "").unwrap();
    std::fs::write(base.join("artist_credit_name"), "").unwrap();
    let mut tar = std::process::Command::new("tar");
    #[cfg(not(windows))]
    tar.arg("--force-local");
    let status = tar
        .arg("-cjf")
        .arg(&path)
        .arg("-C")
        .arg(dir.path())
        .args([
            "mbdump/isrc",
            "mbdump/recording",
            "mbdump/artist",
            "mbdump/artist_credit_name",
        ])
        .status()
        .unwrap();
    assert!(status.success());
    path
}

fn dump(dir: &TempDir, isrc_rows: &str, recording_rows: &str) -> std::path::PathBuf {
    dump_named(dir, "mbdump.tar.bz2", isrc_rows, recording_rows)
}

fn valid_isrc_line() -> String {
    "75478\t10\tGBAAA9000038\t0\t2011-05-16 16:08:20.288158+00".to_string()
}

fn valid_recording_line(id: i64, ac: i64) -> String {
    let gid = {
        let hex = format!("{:x}", md5::compute(id.to_string().as_bytes()));
        format!(
            "{}-{}-{}-{}-{}",
            &hex[0..8],
            &hex[8..12],
            &hex[12..16],
            &hex[16..20],
            &hex[20..32]
        )
    };
    format!("{id}\t{gid}\tTravelling Man\t{ac}\t260000\t\t0\t2020-01-01 00:00:00.000000+00\t0")
}

#[tokio::test]
async fn large_stream_uses_bounded_chunks() {
    let dir = tempfile::tempdir().unwrap();
    let (isrc, rec) = large_rows(50_000);
    let path = dump(&dir, &isrc, &rec);
    drop(isrc);
    drop(rec);
    let (db, _dbdir) = pool().await;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let counts = start_import(&path, &db, tx).await.unwrap();
    assert_eq!(counts.recording, 50_000);
    assert_eq!(counts.isrc, 50_000);
    let mut progress = 0;
    while let Ok(event) = rx.try_recv() {
        if event.table == "isrc" {
            progress += 1;
        }
    }
    assert!(progress >= 5, "expected bounded chunk events");
}

#[tokio::test]
async fn import_ingests_mapping_and_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let isrc = format!(
        "{}\n{}",
        valid_isrc_line(),
        valid_isrc_line().replace("75478\t10", "75479\t11")
    );
    let rec = format!(
        "{}\n{}",
        valid_recording_line(10, 3),
        valid_recording_line(11, 4)
    );
    let path = dump(&dir, &isrc, &rec);

    let (db, _dbdir) = pool().await;
    let counts1 = start_import(&path, &db, unbounded())
        .await
        .expect("import failed");

    assert_eq!(counts1.isrc, 2);
    assert_eq!(counts1.recording, 2);
    assert_eq!(counts1.artist, 0);
    let join: (String, i64, Option<i64>) = sqlx::query_as(
        "SELECT r.name, r.length, i.isrc_id FROM mb_dump_recording r LEFT JOIN mb_dump_recording_isrc i ON i.recording_id = r.recording_id WHERE r.recording_id = 10")
        .fetch_one(&db).await.unwrap();
    assert_eq!(join.0, "Travelling Man");
    assert_eq!(join.1, 260000);
    assert_eq!(join.2, Some(75478));
    let linked: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM mb_dump_recording_isrc WHERE recording_id = 11 AND isrc = 'GBAAA9000038' AND recording_mbid IS NOT NULL")
        .fetch_one(&db).await.unwrap();
    assert_eq!(linked, 1);

    let counts2 = start_import(&path, &db, unbounded())
        .await
        .expect("re-import failed");
    assert_eq!(counts2.isrc, 2);
    assert_eq!(counts2.recording, 2);
    assert_eq!((counts1.isrc, counts1.recording), (2, 2));
}

#[tokio::test]
async fn import_keeps_committed_chunks_when_late_rows_are_malformed() {
    let dir = tempfile::tempdir().unwrap();
    let (mut isrc, rec) = large_rows(10_001);
    isrc.replace_range(isrc.rfind('\n').unwrap() + 1.., "broken\t5\n");
    let path = dump(&dir, &isrc, &rec);

    let (db, _dbdir) = pool().await;
    let err = start_import(&path, &db, unbounded())
        .await
        .expect_err("expected failure");
    assert!(err.contains("isrc"), "unexpected error: {err}");
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mb_dump_recording_isrc")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(rows, 10_000, "the 10k committed chunk must survive");
    let recording: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mb_dump_recording")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(
        recording, 10_001,
        "previously completed table remains committed"
    );
    let state = sqlx::query_as::<_, (String, Option<String>)>(
        "SELECT status, error FROM mb_dump_state WHERE id = 1",
    )
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(state.0, "failed");
    assert!(state.1.unwrap().contains("isrc"));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM mb_dump_state")
            .fetch_one(&db)
            .await
            .unwrap(),
        1
    );
}

#[cfg(unix)]
#[tokio::test]
async fn import_handles_colon_filename_locally_without_rsh() {
    const CHILD_ENV: &str = "SYNCIFY_MB_DUMP_COLON_CHILD";
    const COLON_ARCHIVE: &str = "127.0.0.1:mbdump.tar.bz2";

    if std::env::var_os(CHILD_ENV).is_some() {
        let (db, _dbdir) = pool().await;
        let counts = start_import(COLON_ARCHIVE, &db, unbounded())
            .await
            .expect("relative colon-prefixed archive should import locally without invoking rsh");
        assert_eq!(counts.isrc, 1);
        assert_eq!(counts.recording, 1);
        let state = import_state(&db).await.unwrap().expect("expected state");
        assert_eq!(state.status, "completed");
        assert!(
            std::path::Path::new(&state.dump_path).is_absolute(),
            "recorded dump_path should be canonicalized: {}",
            state.dump_path
        );
        return;
    }

    let dir = tempfile::tempdir().unwrap();
    let _archive = dump_named(
        &dir,
        COLON_ARCHIVE,
        &valid_isrc_line(),
        &valid_recording_line(10, 3),
    );
    let exe = std::env::current_exe().expect("current test binary path");
    let output = std::process::Command::new(exe)
        .current_dir(dir.path())
        .env(CHILD_ENV, "1")
        .args([
            "--exact",
            "mb_dump_import_test::import_handles_colon_filename_locally_without_rsh",
            "--nocapture",
        ])
        .output()
        .expect("spawn isolated colon-filename import test");
    assert!(
        output.status.success(),
        "isolated colon-filename test failed:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[tokio::test]
async fn import_handles_leading_hyphen_and_spaces_filename() {
    let dir = tempfile::tempdir().unwrap();
    let path = dump_named(
        &dir,
        "-mb dump archive.tar.bz2",
        &valid_isrc_line(),
        &valid_recording_line(10, 3),
    );
    let (db, _dbdir) = pool().await;
    let counts = start_import(&path, &db, unbounded())
        .await
        .expect("archive with leading hyphen and spaces should import cleanly");
    assert_eq!(counts.isrc, 1);
    assert_eq!(counts.recording, 1);
}

#[cfg(unix)]
#[tokio::test]
async fn start_import_rejects_symlink_dump_path() {
    let dir = tempfile::tempdir().unwrap();
    let target = dump(&dir, &valid_isrc_line(), &valid_recording_line(10, 3));
    let link = dir.path().join("linked-mbdump.tar.bz2");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let (db, _dbdir) = pool().await;
    let err = start_import(&link, &db, unbounded())
        .await
        .expect_err("symlink dump path must be rejected");
    assert!(
        err.contains("symbolic link"),
        "expected symlink rejection error, got: {err}"
    );
}

#[test]
fn validate_safe_mb_dump_path_enforces_confinement_and_archive_policy() {
    let allowed_dir = tempfile::tempdir().unwrap();
    let outside_dir = tempfile::tempdir().unwrap();
    let allowed_bases = vec![allowed_dir.path().to_path_buf()];

    let valid_tar_bz2 = allowed_dir.path().join("-mb dump.tar.bz2");
    std::fs::write(&valid_tar_bz2, b"placeholder").unwrap();
    let resolved = validate_safe_mb_dump_path_with_bases(&valid_tar_bz2, &allowed_bases)
        .expect("valid .tar.bz2 inside allowed base should pass");
    assert_eq!(resolved, std::fs::canonicalize(&valid_tar_bz2).unwrap());

    let valid_tbz2 = allowed_dir.path().join("catalog.tbz2");
    std::fs::write(&valid_tbz2, b"placeholder").unwrap();
    assert!(validate_safe_mb_dump_path_with_bases(&valid_tbz2, &allowed_bases).is_ok());

    #[cfg(unix)]
    {
        let colon_archive = allowed_dir.path().join("127.0.0.1:mbdump.tar.bz2");
        std::fs::write(&colon_archive, b"placeholder").unwrap();
        assert!(validate_safe_mb_dump_path_with_bases(&colon_archive, &allowed_bases).is_ok());

        let symlink_path = allowed_dir.path().join("symlink.tar.bz2");
        std::os::unix::fs::symlink(&valid_tar_bz2, &symlink_path).unwrap();
        let err = validate_safe_mb_dump_path_with_bases(&symlink_path, &allowed_bases)
            .expect_err("symlink must be rejected");
        assert!(err.contains("non-symlink"), "unexpected error: {err}");
    }

    let relative_err = validate_safe_mb_dump_path_with_bases(
        std::path::Path::new("127.0.0.1:mbdump.tar.bz2"),
        &allowed_bases,
    )
    .expect_err("relative path must be rejected");
    assert!(
        relative_err.contains("absolute"),
        "unexpected error: {relative_err}"
    );

    let traversal_path = allowed_dir.path().join("..").join("escape.tar.bz2");
    let traversal_err = validate_safe_mb_dump_path_with_bases(&traversal_path, &allowed_bases)
        .expect_err("traversal path must be rejected");
    assert!(
        traversal_err.contains("traversal"),
        "unexpected error: {traversal_err}"
    );

    let wrong_ext = allowed_dir.path().join("not-an-archive.json");
    std::fs::write(&wrong_ext, b"{}").unwrap();
    let ext_err = validate_safe_mb_dump_path_with_bases(&wrong_ext, &allowed_bases)
        .expect_err("non-archive extension must be rejected");
    assert!(ext_err.contains(".tar.bz2"), "unexpected error: {ext_err}");

    let hidden = allowed_dir.path().join(".hidden.tar.bz2");
    std::fs::write(&hidden, b"placeholder").unwrap();
    let hidden_err = validate_safe_mb_dump_path_with_bases(&hidden, &allowed_bases)
        .expect_err("hidden archive must be rejected");
    assert!(
        hidden_err.contains("hidden"),
        "unexpected error: {hidden_err}"
    );

    let outside_file = outside_dir.path().join("outside.tar.bz2");
    std::fs::write(&outside_file, b"placeholder").unwrap();
    let outside_err = validate_safe_mb_dump_path_with_bases(&outside_file, &allowed_bases)
        .expect_err("file outside allowed bases must be rejected");
    assert!(
        outside_err.contains("outside allowed user directories"),
        "unexpected error: {outside_err}"
    );

    #[cfg(unix)]
    {
        let protected_err = validate_safe_mb_dump_path_with_bases(
            std::path::Path::new("/etc/mbdump.tar.bz2"),
            &allowed_bases,
        )
        .expect_err("protected system path must be rejected");
        assert!(
            protected_err.contains("protected system folder"),
            "unexpected error: {protected_err}"
        );
    }
    #[cfg(windows)]
    {
        let protected_err = validate_safe_mb_dump_path_with_bases(
            std::path::Path::new(r"C:\Windows\mbdump.tar.bz2"),
            &allowed_bases,
        )
        .expect_err("protected system path must be rejected");
        assert!(
            protected_err.contains("protected system folder"),
            "unexpected error: {protected_err}"
        );
    }

    for unc in [
        r"\\attacker\share\mbdump.tar.bz2",
        "//attacker/share/mbdump.tar.bz2",
    ] {
        let unc_err =
            validate_safe_mb_dump_path_with_bases(std::path::Path::new(unc), &allowed_bases)
                .expect_err("network/UNC path must be rejected before filesystem metadata");
        assert!(
            unc_err.contains("network or device path"),
            "unexpected error for {unc}: {unc_err}"
        );
    }
}
