//! dead_commands_hygiene_test.rs
//!
//! Regression test for [TASK-119] (unregister dead commands) and the post-audit
//! triage items [BE-3]/[IN-5] (purge dead command source and prune registered
//! commands without any caller).
//!
//! Freezes the NEW state:
//! 1. Zero dead commands: no `#[tauri::command]` may carry `#[allow(dead_code)]`
//!    (the 11 commands of BE-3 — get_album_detail, get_artist_detail,
//!    get_album_tracks, get_artist_albums, get_artist_tracks, list_playlists,
//!    toggle_track_favorite, organize_files, preview_organization, convert_audio,
//!    get_audio_info — were removed from the source, not just unregistered).
//! 2. The commands removed by the IN-5 triage (aliases, duplicates and inert
//!    wrappers) are gone from both the source and `generate_handler!`:
//!    download_track, batch_download_tracks, fetch_lyrics, get_artist_appearances,
//!    merge_level2_3_duplicates, get_effective_download_paths, get_sidecar_settings,
//!    update_sidecar_settings, reset_download_history, enrich_before_download,
//!    update_tray_icon_command, retry_all_failed.
//! 3. Every command registered in `generate_handler!` is reachable from the
//!    frontend: the UI production sources invoke it by name (the IN-5 end state —
//!    zero registered commands without a caller).
//! 4. No duplicate queue or handler registrations exist in `generate_handler!`
//!    and every registered command resolves to a declared function.
//! 5. Canonical commands remain registered and intact:
//!    - `get_album`, `get_artist`, `toggle_favorite`, `retry_failed`, `clear_completed`.
//! 6. The `sync_playlist` phantom command (invoked by the removed
//!    `syncPlaylist` UI wrapper) does not exist anywhere in the backend.
//! 7. Notification pipeline types and deduplication logic are active and functional.
//! 8. Every `State<T>` a command asks for is registered with `.manage()` in
//!    `main.rs` (#754: `analyze_library_bpm` asked for `State<DbPool>`, which
//!    compiles and only fails when the button is pressed).

use std::collections::HashSet;
use std::fs;
use std::path::Path;

/// Matches `pub fn name(`, `pub async fn name(` and generic variants `pub async fn name<R: Runtime>(`.
fn declares_function(backend: &str, fn_name: &str) -> bool {
    backend.lines().any(|l| {
        let t = l.trim();
        if !(t.starts_with("pub async fn ") || t.starts_with("pub fn ")) {
            return false;
        }
        let rest = &t[t.find("fn ").unwrap() + 3..];
        rest.starts_with(&format!("{}(", fn_name)) || rest.starts_with(&format!("{}<", fn_name))
    })
}

/// Reads a single file relative to the crate root.
fn read_crate_source(rel: &str) -> String {
    let manifest_dir = env!("CARGO_MANIFEST_DIR");
    let path = Path::new(manifest_dir).join(rel);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("failed to read {}: {}", path.display(), e))
}

/// Concatenates every `.rs` file under a directory tree (relative to the crate root).
fn read_crate_source_tree(rel: &str) -> String {
    let mut buffer = String::new();
    collect_source_tree(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join(rel),
        &mut buffer,
    );
    buffer
}

fn collect_source_tree(root: &Path, buffer: &mut String) {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_source_tree(&path, buffer);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            if let Ok(source) = fs::read_to_string(&path) {
                buffer.push_str(&source);
                buffer.push('\n');
            }
        }
    }
}

/// Scans every `.rs` file under a directory for `#[tauri::command]` functions
/// annotated with `#[allow(dead_code)]`.
fn find_dead_tauri_commands(root: &Path, found: &mut Vec<String>) {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            find_dead_tauri_commands(&path, found);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            let source = match fs::read_to_string(&path) {
                Ok(s) => s,
                Err(_) => continue,
            };
            let mut remaining = source.as_str();
            while let Some(idx) = remaining.find("#[tauri::command]") {
                let after = &remaining[idx + "#[tauri::command]".len()..];
                let trimmed = after.trim_start();
                if trimmed.starts_with("#[allow(dead_code") {
                    let fn_name = trimmed
                        .split("fn ")
                        .nth(1)
                        .and_then(|rest| {
                            rest.chars()
                                .take_while(|c| c.is_alphanumeric() || *c == '_')
                                .collect::<String>()
                                .split_whitespace()
                                .next()
                                .map(|s| s.to_string())
                        })
                        .unwrap_or_else(|| "<unknown>".to_string());
                    found.push(format!("{}: {}", path.display(), fn_name));
                }
                remaining = after;
            }
        }
    }
}

#[test]
fn test_no_tauri_command_is_marked_dead_code() {
    let commands_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/commands");
    let mut dead = Vec::new();
    find_dead_tauri_commands(&commands_dir, &mut dead);
    // tray.rs and any other src/*.rs module are covered too.
    find_dead_tauri_commands(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut dead,
    );

    assert!(
        dead.is_empty(),
        "zero dead commands expected, found #[tauri::command] + #[allow(dead_code)] at: {:?}",
        dead
    );
}

fn extract_handler_block() -> String {
    let main_rs = read_crate_source("src/main.rs");
    let handler_start = main_rs
        .find("tauri::generate_handler![")
        .expect("tauri::generate_handler! must exist in main.rs");
    let handler_end = main_rs[handler_start..]
        .find("])")
        .expect("Closing delimiter for generate_handler! must exist");
    main_rs[handler_start..handler_start + handler_end].to_string()
}

/// Every command registered in `generate_handler!`, whatever module path
/// prefixes it (`commands::`, `tray::`, `logs_history::`, …).
///
/// IN-5 originally understood only `commands::` and `tray::`, so entries such as
/// `logs_history::read_log_history` were invisible in BOTH directions of this
/// gate: they could not be flagged as orphans, and the UI side could not see
/// that they exist.
fn extract_registered_commands() -> Vec<String> {
    extract_handler_block()
        .lines()
        .filter_map(|line| {
            let entry = line
                .split("//")
                .next()
                .unwrap_or("")
                .trim()
                .trim_end_matches(',')
                .trim();
            if entry.is_empty() {
                return None;
            }
            // `commands::name` / `tray::name` / `mod::sub::name` -> `name`
            let name = entry.rsplit("::").next().unwrap_or(entry);
            is_command_literal(name).then(|| name.to_string())
        })
        .collect()
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn is_command_literal(literal: &str) -> bool {
    let mut chars = literal.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_lowercase())
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Collects the command names the frontend passes as first string argument to
/// `invoke(...)` / `invokeCommand(...)`, mirroring the `invokeCommand` helper in
/// `ui/src/api/tauri.ts`. Generic arguments (`invokeCommand<Record<string,
/// string>>(...)`) are skipped with a nesting-aware scan.
///
/// `coalescedProbe(...)` is also recognized: `ui/src/api/tools.ts` wraps two
/// bridge probes in it to share one in-flight promise, and the command is
/// still passed as a literal first argument. Ignoring that wrapper produced a
/// false positive ("check_ffmpeg_available is an orphan") and would have
/// pressured this test into being relaxed exactly when it is doing its job.
/// `is_command_literal` still filters any string that is not a command name.
fn collect_invoke_command_names(source: &str, out: &mut HashSet<String>) {
    for callee in ["invoke", "coalescedProbe"] {
        collect_call_literals(source, callee, out);
    }
}

/// Command names passed as the first string-literal argument of `callee(...)`.
fn collect_call_literals(source: &str, callee: &str, out: &mut HashSet<String>) {
    let bytes = source.as_bytes();
    let mut cursor = 0usize;

    while cursor < bytes.len() {
        let Some(rel) = source[cursor..].find(callee) else {
            break;
        };
        let start = cursor + rel;
        let mut i = start + callee.len();
        cursor = i;
        if start > 0 && is_ident_byte(bytes[start - 1]) {
            continue; // part of a longer identifier (e.g. `myInvoke`)
        }
        while i < bytes.len() && is_ident_byte(bytes[i]) {
            i += 1; // `invokeCommand` -> `invoke`
        }
        let mut j = i;
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if j >= bytes.len() || (bytes[j] != b'(' && bytes[j] != b'<') {
            continue;
        }
        let mut pos = j;
        if bytes[pos] == b'<' {
            let mut depth = 0usize;
            while pos < bytes.len() {
                match bytes[pos] {
                    b'<' => depth += 1,
                    b'>' => {
                        depth -= 1;
                        if depth == 0 {
                            pos += 1;
                            break;
                        }
                    }
                    _ => {}
                }
                pos += 1;
            }
            while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if pos >= bytes.len() || bytes[pos] != b'(' {
                continue;
            }
        }
        pos += 1; // step past the opening paren of the call

        let mut depth = 0i32;
        let mut is_first_argument = true;
        while pos < bytes.len() {
            match bytes[pos] {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    if depth == 0 {
                        break; // end of the invoke() call
                    }
                    depth -= 1;
                }
                b'\'' | b'"' if depth == 0 && is_first_argument => {
                    let quote = bytes[pos];
                    let literal_start = pos + 1;
                    let mut end = literal_start;
                    while end < bytes.len() && bytes[end] != quote {
                        end += 1;
                    }
                    if end >= bytes.len() {
                        break;
                    }
                    let literal = &source[literal_start..end];
                    if is_command_literal(literal) {
                        out.insert(literal.to_string());
                    }
                    is_first_argument = false;
                    pos = end + 1;
                    continue;
                }
                _ => {}
            }
            pos += 1;
        }
    }
}

/// Command names invoked by the frontend production sources (`__tests__` excluded:
/// a mock is not a caller).
fn ui_invoked_commands() -> HashSet<String> {
    let ui_src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("repo root")
        .join("ui")
        .join("src");

    let mut names = HashSet::new();
    if !ui_src.exists() {
        return names;
    }
    for entry in walkdir::WalkDir::new(&ui_src)
        .into_iter()
        .filter_entry(|e| e.path().file_name().is_none_or(|n| n != "__tests__"))
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.path().is_file()
                && e.path().extension().is_some_and(|ext| {
                    matches!(ext.to_str(), Some("ts" | "tsx" | "js" | "jsx" | "vue"))
                })
        })
    {
        if let Ok(source) = fs::read_to_string(entry.path()) {
            collect_invoke_command_names(&source, &mut names);
        }
    }
    names
}

/// IN-5 end state: a command registered in `generate_handler!` that nothing in
/// the frontend invokes is dead IPC surface — it can only ever fail at runtime.
#[test]
fn test_every_registered_command_is_invoked_by_the_frontend() {
    let invoked = ui_invoked_commands();
    assert!(
        !invoked.is_empty(),
        "no frontend invocation could be parsed from ui/src; the scan is broken, not the app"
    );
    // Sanity anchors: if these are missing the parser stopped understanding the
    // frontend call style and the orphan assertion below would pass vacuously.
    for anchor in [
        "get_album",       // plain `invokeCommand('x')`
        "get_kv_settings", // `invokeCommand<Record<string, string>>('x')`
        "read_track_tags", // multi-line payload
    ] {
        assert!(
            invoked.contains(anchor),
            "ui_invoked_commands() must resolve {}, otherwise the scan is broken",
            anchor
        );
    }

    let orphans: Vec<String> = extract_registered_commands()
        .into_iter()
        .filter(|cmd| !invoked.contains(cmd))
        .collect();

    assert!(
        orphans.is_empty(),
        "every command in generate_handler! must be invoked from ui/src (IN-5); orphans: {:?}",
        orphans
    );
}

/// [Fase 1b] La direccion que faltaba: IN-5 vigila comandos registrados que
/// nadie invoca (sobran), pero nadie vigilaba comandos que la UI invoca y no
/// existen (faltan). Ese hueco dejo vivir a `set_max_concurrency`, invocado por
/// una vista dentro de un try/catch que solo hacia `console.warn`, con un spec
/// que mockeaba el comando inventado y por eso seguia verde.
#[test]
fn test_every_ui_invoked_command_exists_in_the_backend() {
    let invoked = ui_invoked_commands();
    assert!(
        !invoked.is_empty(),
        "no frontend invocation could be parsed from ui/src; the scan is broken, not the app"
    );
    let registered: HashSet<String> = extract_registered_commands().into_iter().collect();

    let mut phantom: Vec<String> = invoked
        .iter()
        .filter(|cmd| !registered.contains(*cmd))
        .cloned()
        .collect();
    phantom.sort();

    assert!(
        phantom.is_empty(),
        "every command invoked from ui/src must exist in generate_handler!; phantom commands: {:?}",
        phantom
    );
}

#[test]
fn test_generate_handler_has_no_duplicate_registrations() {
    let handler_block = extract_handler_block();

    let mut seen = HashSet::new();
    let mut duplicates = Vec::new();

    for line in handler_block.lines() {
        let trimmed = line.trim().trim_end_matches(',');
        if (trimmed.starts_with("commands::") || trimmed.starts_with("tray::"))
            && !seen.insert(trimmed.to_string())
        {
            duplicates.push(trimmed.to_string());
        }
    }

    assert!(
        duplicates.is_empty(),
        "generate_handler! contains duplicate command registrations: {:?}",
        duplicates
    );
}

#[test]
fn test_every_registered_command_is_declared_in_backend_source() {
    // Freeze: no registered command may point to a function that no longer
    // exists (the BE-3/TASK-119 half-registration failure mode).
    let handler_block = extract_handler_block();
    let backend = format!(
        "{}{}",
        read_crate_source_tree("src/commands"),
        read_crate_source("src/tray.rs")
    );

    let mut missing = Vec::new();
    for line in handler_block.lines() {
        let trimmed = line.trim().trim_end_matches(',');
        if !(trimmed.starts_with("commands::") || trimmed.starts_with("tray::")) {
            continue;
        }
        let fn_name = trimmed.rsplit("::").next().unwrap_or_default();
        if fn_name.is_empty() {
            continue;
        }
        if !declares_function(&backend, fn_name) {
            missing.push(trimmed.to_string());
        }
    }

    assert!(
        missing.is_empty(),
        "generate_handler! registers commands that are not declared in the backend: {:?}",
        missing
    );
}

#[tokio::test]
async fn test_notification_deduplication_and_payload_contract() {
    use syncify_tauri_lib::services::notification::{
        clear_notification_cache, create_service_notification, should_emit_notification,
    };

    clear_notification_cache();

    let notif1 = create_service_notification(
        "tidal",
        None,
        "download",
        "completed",
        "info",
        "Download finished: Track A",
    );
    assert_eq!(notif1.service, "tidal");
    assert_eq!(notif1.severity, "info");
    assert_eq!(notif1.operation, "download");
    assert_eq!(notif1.kind, "completed");
    assert_eq!(notif1.message, "Download finished: Track A");
    assert!(!notif1.occurred_at.is_empty());

    // First emission should be allowed
    assert!(should_emit_notification(&notif1));

    // Duplicate within window should be suppressed
    assert!(!should_emit_notification(&notif1));

    // Different message should be allowed
    let notif2 = create_service_notification(
        "tidal",
        None,
        "download",
        "completed",
        "info",
        "Download finished: Track B",
    );
    assert!(should_emit_notification(&notif2));

    // Different kind should be allowed
    let notif3 = create_service_notification(
        "tidal",
        None,
        "download",
        "network",
        "error",
        "Download finished: Track A",
    );
    assert!(should_emit_notification(&notif3));

    // After clearing cache, same notification can be emitted again
    clear_notification_cache();
    assert!(should_emit_notification(&notif1));
}

/// Last path segment of a Rust type path (`crate::a::B` -> `B`).
fn last_segment(path: &str) -> &str {
    path.rsplit("::").next().unwrap_or(path).trim()
}

/// Type names asked for through `State<'_, T>` anywhere in the backend.
fn requested_state_types(source: &str) -> HashSet<String> {
    source
        .lines()
        .filter(|line| !line.trim_start().starts_with("//"))
        .flat_map(|line| line.split("State<'_,").skip(1))
        .filter_map(|rest| rest.split('>').next())
        .map(|ty| last_segment(ty).to_string())
        .collect()
}

/// First `CamelCase` segment of an expression such as `a::b::Type::default()`.
fn constructed_type(expression: &str) -> Option<String> {
    expression
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == ':'))
        .next()?
        .split("::")
        .find(|segment| segment.starts_with(|c: char| c.is_ascii_uppercase()))
        .map(str::to_string)
}

/// Type names registered in `main.rs`, following `let x = Type(..); manage(x)`.
fn managed_state_types(main: &str) -> HashSet<String> {
    main.split(".manage(")
        .skip(1)
        .filter_map(|rest| {
            let argument = rest.trim_start();
            constructed_type(argument).or_else(|| {
                let variable: String = argument
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .collect();
                let binding = main.split(&format!("let {variable} = ")).nth(1)?;
                constructed_type(binding)
            })
        })
        .collect()
}

#[test]
fn test_every_state_a_command_asks_for_is_managed() {
    let requested = requested_state_types(&read_crate_source_tree("src"));
    let managed = managed_state_types(&read_crate_source("src/main.rs"));
    assert!(
        requested.contains("AppState") && managed.contains("AppState"),
        "the scanner must see AppState on both sides: {requested:?} / {managed:?}"
    );

    let mut missing: Vec<&String> = requested.difference(&managed).collect();
    missing.sort();
    assert!(
        missing.is_empty(),
        "State<T> requested but never registered with .manage() in main.rs: {missing:?}"
    );
}

const FORBIDDEN_UNUSED_ALLOW_LINTS: &[&str] = &[
    "dead_code",
    "unused_imports",
    "unused_mut",
    "unused_assignments",
];

/// Narrow opt-outs for `#![allow(dead_code)]` in shared integration-test helper
/// modules (each test binary compiles the helper module independently and uses a
/// different subset of functions, so `#[expect(dead_code)]` cannot hold across all
/// targets) or `#[cfg(...)]`-dependent items where `#[expect(...)]` cannot hold
/// across all feature/target combinations.
const ALLOWED_INNER_TEST_HELPER_FILES: &[&str] = &[
    "src-tauri/tests/common/mod.rs",
    "src-tauri/tests/synthetic_media/mod.rs",
];

/// Masks Rust comments (`//`, nested `/* */`), string literals (`"..."`, `r#"..."#`,
/// `br#"..."#`), and char literals with spaces while preserving newlines so line
/// numbers stay exact.
fn mask_rust_comments_and_strings(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = bytes.to_vec();
    let n = bytes.len();
    let mut i = 0;

    let blank = |buf: &mut [u8], start: usize, end: usize| {
        for b in &mut buf[start..end] {
            if *b != b'\n' {
                *b = b' ';
            }
        }
    };

    while i < n {
        if i + 1 < n && bytes[i] == b'/' && bytes[i + 1] == b'/' {
            let start = i;
            i += 2;
            while i < n && bytes[i] != b'\n' {
                i += 1;
            }
            blank(&mut out, start, i);
            continue;
        }
        if i + 1 < n && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            let start = i;
            let mut depth = 1usize;
            i += 2;
            while i < n && depth > 0 {
                if i + 1 < n && bytes[i] == b'/' && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if i + 1 < n && bytes[i] == b'*' && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            blank(&mut out, start, i);
            continue;
        }
        // Raw string literals: r"...", r#"..."#, br#"..."#, rb#"..."#
        let prev_is_ident = i > 0 && is_ident_byte(bytes[i - 1]);
        if !prev_is_ident && (bytes[i] == b'r' || bytes[i] == b'b') {
            let mut j = i;
            if bytes[j] == b'b' && j + 1 < n && bytes[j + 1] == b'r' {
                j += 2;
            } else if bytes[j] == b'r' && j + 1 < n && bytes[j + 1] == b'b' {
                j += 2;
            } else if bytes[j] == b'r' {
                j += 1;
            } else {
                j = n;
            }
            if j < n {
                let hash_start = j;
                while j < n && bytes[j] == b'#' {
                    j += 1;
                }
                let hashes = j - hash_start;
                if j < n && bytes[j] == b'"' {
                    let start = i;
                    j += 1;
                    while j < n {
                        if bytes[j] == b'"' {
                            let mut matched = 0;
                            while matched < hashes
                                && j + 1 + matched < n
                                && bytes[j + 1 + matched] == b'#'
                            {
                                matched += 1;
                            }
                            if matched == hashes {
                                j = j + 1 + hashes;
                                break;
                            }
                        }
                        j += 1;
                    }
                    blank(&mut out, start, j.min(n));
                    i = j;
                    continue;
                }
            }
        }
        if bytes[i] == b'"' {
            let start = i;
            i += 1;
            while i < n && bytes[i] != b'"' {
                if bytes[i] == b'\\' {
                    i += 2;
                } else {
                    i += 1;
                }
            }
            if i < n {
                i += 1;
            }
            blank(&mut out, start, i.min(n));
            continue;
        }
        if bytes[i] == b'\'' {
            // Skip char literals like `'"'` or `'#'` without confusing lifetimes (`'a`).
            if i + 2 < n && bytes[i + 1] != b'\\' && bytes[i + 2] == b'\'' {
                blank(&mut out, i, i + 3);
                i += 3;
                continue;
            }
            if i + 3 < n && bytes[i + 1] == b'\\' {
                let start = i;
                let mut j = i + 2;
                while j < n && bytes[j] != b'\'' && bytes[j] != b'\n' {
                    j += 1;
                }
                if j < n && bytes[j] == b'\'' {
                    blank(&mut out, start, j + 1);
                    i = j + 1;
                    continue;
                }
            }
        }
        i += 1;
    }

    String::from_utf8(out).expect("masked Rust source remains valid UTF-8")
}

/// Scans Rust source for `#[allow(...)]` or `#![allow(...)]` attributes that
/// suppress any lint in `FORBIDDEN_UNUSED_ALLOW_LINTS`.
/// Returns `(line_number, is_inner_attr, lint_name)`.
fn find_forbidden_unused_allows(source: &str) -> Vec<(usize, bool, String)> {
    let masked = mask_rust_comments_and_strings(source);
    let bytes = masked.as_bytes();
    let n = bytes.len();
    let mut violations = Vec::new();
    let mut i = 0;

    while i < n {
        if bytes[i] != b'#' {
            i += 1;
            continue;
        }
        let attr_start = i;
        let mut j = i + 1;
        while j < n && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        let is_inner = j < n && bytes[j] == b'!';
        if is_inner {
            j += 1;
            while j < n && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
        }
        if j >= n || bytes[j] != b'[' {
            i += 1;
            continue;
        }
        let content_start = j + 1;
        let mut depth = 1usize;
        j = content_start;
        while j < n && depth > 0 {
            match bytes[j] {
                b'[' => depth += 1,
                b']' => depth -= 1,
                _ => {}
            }
            j += 1;
        }
        if depth != 0 {
            break;
        }
        let content = masked[content_start..j - 1].trim();
        if let Some(rest) = content.strip_prefix("allow") {
            let rest = rest.trim_start();
            if let Some(inner) = rest.strip_prefix('(').and_then(|s| s.strip_suffix(')')) {
                let line_number = masked[..attr_start].bytes().filter(|&b| b == b'\n').count() + 1;
                for item in inner.split(',') {
                    let lint = item.trim();
                    if FORBIDDEN_UNUSED_ALLOW_LINTS.contains(&lint) {
                        violations.push((line_number, is_inner, lint.to_string()));
                    }
                }
            }
        }
        i = j;
    }

    violations
}

#[test]
fn test_no_forbidden_unused_allow_attributes_in_workspace() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir.parent().expect("repo root");

    let mut scan_roots = vec![manifest_dir.join("src"), manifest_dir.join("tests")];
    let crates_dir = repo_root.join("crates");
    if let Ok(entries) = fs::read_dir(&crates_dir) {
        for entry in entries.flatten() {
            let src_dir = entry.path().join("src");
            if src_dir.is_dir() {
                scan_roots.push(src_dir);
            }
        }
    }

    let mut violations = Vec::new();
    for root in scan_roots {
        for entry in walkdir::WalkDir::new(&root)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.path().is_file()
                    && e.path().extension().and_then(|ext| ext.to_str()) == Some("rs")
            })
        {
            let path = entry.path();
            let rel = path
                .strip_prefix(repo_root)
                .unwrap_or(path)
                .to_string_lossy()
                .replace('\\', "/");
            let source = fs::read_to_string(path)
                .unwrap_or_else(|e| panic!("failed to read {}: {}", path.display(), e));
            for (line, is_inner, lint) in find_forbidden_unused_allows(&source) {
                if is_inner
                    && lint == "dead_code"
                    && ALLOWED_INNER_TEST_HELPER_FILES.contains(&rel.as_str())
                {
                    continue;
                }
                let attr_kind = if is_inner { "#![allow(" } else { "#[allow(" };
                violations.push(format!("{rel}:{line}: {attr_kind}{lint})"));
            }
        }
    }
    violations.sort();

    assert!(
        violations.is_empty(),
        "Forbidden #[allow(dead_code|unused_imports|unused_mut|unused_assignments)] attributes found.\n\
         Remove the dead code/unused import, or convert intentional suppressions to \
         #[expect(<lint>, reason = \"...\")] so `unfulfilled_lint_expectations` flags stale attributes in CI.\n\
         Violations:\n  {}",
        violations.join("\n  ")
    );
}

#[test]
fn test_forbidden_unused_allow_scanner_detects_fixtures_and_allows_expect() {
    let bad_fixture = r#"
#[allow(dead_code)]
fn unused_helper() {}

#[allow(unused_imports)]
use super::*;

#[allow(clippy::too_many_arguments, unused_mut)]
fn multi_attr() {}

#[allow(unused_assignments)]
fn assign() {}
"#;
    let found = find_forbidden_unused_allows(bad_fixture);
    let lints: Vec<&str> = found.iter().map(|(_, _, l)| l.as_str()).collect();
    assert_eq!(
        lints,
        vec![
            "dead_code",
            "unused_imports",
            "unused_mut",
            "unused_assignments"
        ]
    );

    let good_fixture = r##"
// #[allow(dead_code)] in a line comment must be ignored
/* #[allow(unused_imports)] in a block comment must be ignored */
const DOC: &str = "#[allow(unused_mut)]";
const RAW: &str = r#"#[allow(unused_assignments)]"#;

#[expect(dead_code, reason = "serde wire field")]
struct Wire {
    id: i64,
}

#[allow(clippy::too_many_arguments)]
fn unrelated_clippy_allow() {}
"##;
    assert!(
        find_forbidden_unused_allows(good_fixture).is_empty(),
        "valid #[expect(...)] attributes, comments, and strings must not be flagged"
    );
}
