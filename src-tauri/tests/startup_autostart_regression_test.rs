//! Regression suite for the startup preferences that Settings > General exposes.
//!
//! `start_on_boot` used to be persisted and then never applied to the operating
//! system, so the toggle was a lie; these tests pin the artifact generators and
//! the executable resolution that make it real.

use std::path::PathBuf;
use syncify_tauri_lib::tray::{
    linux_autostart_desktop_entry, pick_autostart_exe, windows_autostart_command,
};

#[test]
fn linux_autostart_entry_keeps_spaces_in_the_path() {
    let entry =
        linux_autostart_desktop_entry(std::path::Path::new("/home/user/My Apps/Syncify/syncify"));

    assert!(
        entry.contains("Exec=\"/home/user/My Apps/Syncify/syncify\""),
        "a path with spaces must be quoted in the Exec line: {}",
        entry
    );
}

#[test]
fn linux_autostart_entry_escapes_exec_reserved_characters() {
    // `%` starts a field code in a desktop Exec line and must be doubled;
    // quotes, backslashes, dollars and backticks are escaped inside the quoted
    // argument (freedesktop Desktop Entry spec, "The Exec key").
    let entry = linux_autostart_desktop_entry(std::path::Path::new(
        "/home/user/100% Music/\"mix\"/$app`x`\\bin/syncify",
    ));

    assert!(
        entry.contains("Exec=\"/home/user/100%% Music/\\\"mix\\\"/\\$app\\`x\\`\\\\bin/syncify\""),
        "Exec escaping broken: {}",
        entry
    );
}

#[test]
fn windows_autostart_command_quotes_the_install_path() {
    let command = windows_autostart_command(std::path::Path::new(
        r"C:\Program Files\Syncify\syncify.exe",
    ));

    assert_eq!(
        command, r#""C:\Program Files\Syncify\syncify.exe""#,
        "a Run value with spaces must stay quoted or the entry silently fails"
    );
}

#[test]
fn appimage_path_wins_over_the_ephemeral_mount_point() {
    let mounted = Some(PathBuf::from(
        "/tmp/.mount_Syncifysomething/usr/bin/syncify",
    ));
    let appimage = PathBuf::from("/home/user/apps/Syncify.AppImage");

    let chosen = pick_autostart_exe(Some(appimage.clone()), mounted).expect("a path must resolve");

    assert_eq!(
        chosen, appimage,
        "current_exe() inside an AppImage points at a mount that no longer exists at login"
    );
}
