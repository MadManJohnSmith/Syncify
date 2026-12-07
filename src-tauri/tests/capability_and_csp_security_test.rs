use serde_json::Value;
use std::fs;
use std::path::PathBuf;

fn get_src_tauri_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn test_default_capability_shell_allow_open_scope_restricted() {
    let capability_path = get_src_tauri_dir().join("capabilities/default.json");
    let content = fs::read_to_string(&capability_path)
        .unwrap_or_else(|e| panic!("Failed to read {}: {}", capability_path.display(), e));
    let json: Value = serde_json::from_str(&content).expect("Valid JSON expected in default.json");

    let permissions = json
        .get("permissions")
        .and_then(Value::as_array)
        .expect("permissions array expected in capability file");

    // 1. Ensure bare string "shell:allow-open" is NEVER present without scope
    for perm in permissions {
        if let Some(perm_str) = perm.as_str() {
            assert_ne!(
                perm_str, "shell:allow-open",
                "Bare un-scoped 'shell:allow-open' permission is forbidden (violates SEC-007)"
            );
        }
    }

    // 2. Locate scoped shell:allow-open entry
    let scoped_entry = permissions
        .iter()
        .find(|entry| {
            entry.is_object()
                && entry.get("identifier").and_then(Value::as_str) == Some("shell:allow-open")
        })
        .expect("Expected scoped 'shell:allow-open' object in permissions");

    let allow_rules = scoped_entry
        .get("allow")
        .and_then(Value::as_array)
        .expect("Expected 'allow' array in scoped shell:allow-open permission");

    assert!(
        !allow_rules.is_empty(),
        "Scoped shell:allow-open must have at least one allow rule"
    );

    // 3. Verify href pattern restricts to http/https schemes only
    let mut found_http_https_scope = false;
    for rule in allow_rules {
        let href_pattern = rule
            .get("href")
            .and_then(Value::as_str)
            .expect("Rule must define 'href' pattern string");

        assert!(
            href_pattern.starts_with("^https?://"),
            "href scope must strictly require http or https scheme, found: {}",
            href_pattern
        );

        let regex = regex::Regex::new(href_pattern)
            .unwrap_or_else(|e| panic!("Invalid regex pattern '{}': {}", href_pattern, e));

        // Must match legitimate web URLs
        assert!(regex.is_match("https://open.spotify.com/track/123"));
        assert!(regex.is_match("https://www.qobuz.com"));
        assert!(regex.is_match("http://example.com/test"));

        // Must reject dangerous schemes
        assert!(!regex.is_match("file:///etc/passwd"));
        assert!(!regex.is_match("cmd://calc.exe"));
        assert!(!regex.is_match("powershell://invoke"));
        assert!(!regex.is_match("ms-msdt://id"));
        assert!(!regex.is_match("javascript:alert(1)"));

        found_http_https_scope = true;
    }

    assert!(
        found_http_https_scope,
        "shell:allow-open must have verified http/https scope rule"
    );
}
