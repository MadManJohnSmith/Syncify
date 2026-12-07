//! Regression suite for the startup preferences that Settings > General exposes.
//!
//! `start_on_boot` used to be persisted and then never applied to the operating
//! system, so the toggle was a lie; these tests pin the artifact generators and
//! the executable resolution that make it real.

use std::path::PathBuf;
use syncify_tauri_lib::tray::{
    linux_autostart_desktop_entry, pick_autostart_exe, windows_autostart_command,
};

#[derive(Clone, Copy)]
enum Os {
    Linux,
    Windows,
}

struct AutostartCase {
    path: &'static str,
    os: Os,
    /// Subcadena de la línea Exec en Linux, o el comando Run exacto en Windows.
    expected: &'static str,
}

#[test]
fn autostart_entries_quote_and_escape_the_path() {
    let cases = [
        AutostartCase {
            path: "/home/user/My Apps/Syncify/syncify",
            os: Os::Linux,
            expected: "Exec=\"/home/user/My Apps/Syncify/syncify\"",
        },
        // `%` starts a field code in a desktop Exec line and must be doubled;
        // quotes, backslashes, dollars and backticks are escaped inside the quoted
        // argument (freedesktop Desktop Entry spec, "The Exec key").
        AutostartCase {
            path: "/home/user/100% Music/\"mix\"/$app`x`\\bin/syncify",
            os: Os::Linux,
            expected: "Exec=\"/home/user/100%% Music/\\\"mix\\\"/\\$app\\`x\\`\\\\bin/syncify\"",
        },
        AutostartCase {
            path: r"C:\Program Files\Syncify\syncify.exe",
            os: Os::Windows,
            expected: r#""C:\Program Files\Syncify\syncify.exe""#,
        },
    ];

    for case in cases {
        let path = std::path::Path::new(case.path);
        match case.os {
            Os::Linux => {
                let entry = linux_autostart_desktop_entry(path);
                assert!(
                    entry.contains(case.expected),
                    "Exec line for {:?} broken: {}",
                    case.path,
                    entry
                );
            }
            Os::Windows => {
                let command = windows_autostart_command(path);
                assert_eq!(
                    command, case.expected,
                    "a Run value with spaces must stay quoted or the entry silently fails"
                );
            }
        }
    }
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
