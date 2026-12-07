//! Tests for Dependency Whitelist Validation (TASK-116 / SEC-020)
//!
//! Validates that only authorized tools ("ffmpeg", "fpcalc") can be installed
//! or ensured via Tauri commands, rejecting invalid tools, injection attempts,
//! and CLI flags immediately without invoking external scripts.

use syncify_tauri_lib::commands::{
    ensure_dependency, install_dependency, validate_tool, ALLOWED_TOOLS,
};

#[test]
fn test_validate_tool_rejects_unauthorized_tools() {
    let unauthorized_tools = [
        "--help",
        "-v",
        "--version",
        "sh",
        "bash",
        "cmd.exe",
        "powershell",
        "malicious_tool",
        "python",
        "curl",
        "wget",
        "",
        "   ",
        "ffmpeg; rm -rf /",
        "ffmpeg --help",
        "fpcalc && whoami",
    ];

    for &tool in &unauthorized_tools {
        let result = validate_tool(tool);
        assert!(
            result.is_err(),
            "Expected tool '{}' to be rejected, but got Ok",
            tool
        );

        let err_msg = result.unwrap_err();
        let expected_msg = format!(
            "Herramienta no autorizada: '{}'. Herramientas permitidas: {:?}",
            tool, ALLOWED_TOOLS
        );
        assert_eq!(
            err_msg, expected_msg,
            "Error message mismatch for '{}'",
            tool
        );
    }
}

#[tokio::test]
async fn test_install_dependency_rejects_unauthorized_tools_immediately() {
    let unauthorized_tools = [
        "--help",
        "-v",
        "sh",
        "malicious_tool",
        "python3",
        "ffmpeg && calc",
    ];

    for &tool in &unauthorized_tools {
        let result = install_dependency(tool.to_string()).await;
        assert!(
            result.is_err(),
            "Expected install_dependency to reject '{}', but got Ok",
            tool
        );

        let err_msg = result.unwrap_err();
        let expected_msg = format!(
            "Herramienta no autorizada: '{}'. Herramientas permitidas: {:?}",
            tool, ALLOWED_TOOLS
        );
        assert_eq!(
            err_msg, expected_msg,
            "Error message mismatch in install_dependency for '{}'",
            tool
        );
    }
}

#[tokio::test]
async fn test_ensure_dependency_rejects_unauthorized_tools_immediately() {
    let unauthorized_tools = [
        "--help",
        "-v",
        "sh",
        "malicious_tool",
        "python3",
        "fpcalc | cat /etc/passwd",
    ];

    for &tool in &unauthorized_tools {
        let result = ensure_dependency(tool.to_string()).await;
        assert!(
            result.is_err(),
            "Expected ensure_dependency to reject '{}', but got Ok",
            tool
        );

        let err_msg = result.unwrap_err();
        let expected_msg = format!(
            "Herramienta no autorizada: '{}'. Herramientas permitidas: {:?}",
            tool, ALLOWED_TOOLS
        );
        assert_eq!(
            err_msg, expected_msg,
            "Error message mismatch in ensure_dependency for '{}'",
            tool
        );
    }
}
