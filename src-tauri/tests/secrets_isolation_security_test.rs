//! Política de credenciales (revisada 2026-10-04; sustituye a TASK-94 / SEC-010)
//!
//! CREDENCIALES PERSONALES: tokens, contraseñas, ARL y apps OAuth propias.
//! ÚNICA EXCEPCIÓN DECLARADA POR EL PROYECTO: Spotify — sus políticas
//! exigen una app registrada por el operador, así que sus credenciales son
//! personales y NUNCA se incrustan en el repo (viven en el keychain, en la
//! configuración de cuentas o en `.env` gitignored).

use std::fs;
use std::path::{Path, PathBuf};

fn get_repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("Repo root must be parent of src-tauri")
        .to_path_buf()
}

// Credenciales personales que NUNCA deben aparecer en ficheros del repo.
const FORBIDDEN_SPOTIFY_SECRET: &str = "ef45c66f47c94e829bcb85c3ce77da87";
const FORBIDDEN_SPOTIFY_CLIENT_ID: &str = "2e875ba784df4889806776da4a6f5bfd";

#[test]
fn test_personal_spotify_secrets_absent_from_source() {
    // Spotify es la ÚNICA excepción de credenciales personales (política
    // declarada del proyecto): sus credenciales viven en keychain/.env/cuentas.
    let repo_root = get_repo_root();
    let candidates = [
        repo_root.join("src-tauri").join("src"),
        repo_root.join("scripts").join("services"),
        repo_root.join("crates"),
    ];

    let mut scanned_files = 0;
    let mut violations = Vec::new();
    for base in &candidates {
        let mut stack = vec![base.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
                if !matches!(ext, "rs" | "py" | "toml") {
                    continue;
                }
                if let Ok(content) = fs::read_to_string(&path) {
                    scanned_files += 1;
                    for forbidden in [FORBIDDEN_SPOTIFY_SECRET, FORBIDDEN_SPOTIFY_CLIENT_ID] {
                        if content.contains(forbidden) {
                            violations.push(format!(
                                "{}: contains a PERSONAL Spotify credential",
                                path.display()
                            ));
                        }
                    }
                }
            }
        }
    }

    assert!(
        scanned_files > 0,
        "Expected to scan source trees under src-tauri/src, scripts/services and crates"
    );
    assert!(
        violations.is_empty(),
        "Personal Spotify credentials leaked into source (scanned {scanned_files} files):\n{}",
        violations.join("\n")
    );
}
