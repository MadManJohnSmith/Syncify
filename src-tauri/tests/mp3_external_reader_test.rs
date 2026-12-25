//! #451: un MP3 entregado se lee entero desde fuera de Syncify. `ffprobe` hace
//! de reproductor externo; los lectores propios no valen como prueba de eso.

use std::path::Path;
use std::process::Command;

use syncify_tauri_lib::download::id3_writer::{apply_and_verify_mp3_tags, Mp3Cover, Mp3Tags};
use syncify_tauri_lib::download::progress::DownloadRequest;

/// Requisito declarado de la suite (`scripts/install_native_deps.sh`, CI).
fn run(tool: &str, args: &[&str]) -> Vec<u8> {
    let output = Command::new(tool)
        .args(args)
        .output()
        .unwrap_or_else(|error| panic!("{tool}: {error}"));
    let complaints = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && complaints.is_empty(),
        "{tool}: {complaints}"
    );
    output.stdout
}

fn probe(path: &Path) -> serde_json::Value {
    let shown = [
        "-v",
        "error",
        "-show_format",
        "-show_streams",
        "-of",
        "json",
    ];
    let mut args = shown.to_vec();
    let path = path.to_string_lossy();
    args.push(&path);
    serde_json::from_slice(&run("ffprobe", &args)).expect("ffprobe json")
}

#[test]
fn un_reproductor_externo_lee_etiquetas_portada_y_audio_del_mp3() {
    let folder = tempfile::TempDir::new().unwrap();
    let mp3 = folder.path().join("track.mp3");
    let path = mp3.to_string_lossy().into_owned();
    run(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=duration=2",
            "-map_metadata",
            "-1",
            &path,
        ],
    );
    let request = DownloadRequest {
        track_name: "Canción ñandú".to_string(),
        artist_name: "Björk 椎名林檎".to_string(),
        album_name: "Álbum".to_string(),
        album_artist: Some("Various Artists".to_string()),
        release_date: Some("2023-05-01".to_string()),
        track_number: 4,
        total_tracks: 10,
        disc_number: 1,
        isrc: Some("USRC17607839".to_string()),
        ..Default::default()
    };
    let jpeg = folder.path().join("cover.jpg");
    run(
        "ffmpeg",
        &[
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=32x32",
            "-frames:v",
            "1",
            &jpeg.to_string_lossy(),
        ],
    );
    let cover = Mp3Cover::from_bytes(std::fs::read(&jpeg).unwrap()).unwrap();
    apply_and_verify_mp3_tags(
        &mp3,
        &Mp3Tags::from_download_request(&request).with_cover(cover),
    )
    .expect("tag the MP3");

    // Audio y portada se decodifican enteros, sin una sola queja.
    run(
        "ffmpeg",
        &["-v", "error", "-i", &path, "-map", "0", "-f", "null", "-"],
    );
    let seen = probe(&mp3);
    let tags = &seen["format"]["tags"];
    for (key, value) in [
        ("title", "Canción ñandú"),
        ("artist", "Björk 椎名林檎"),
        ("album", "Álbum"),
        ("album_artist", "Various Artists"),
        ("date", "2023"),
        ("track", "4/10"),
        ("TSRC", "USRC17607839"),
    ] {
        assert_eq!(tags[key], value, "{key} en {tags}");
    }
    let streams = seen["streams"].as_array().expect("streams");
    assert_eq!(streams[0]["codec_name"], "mp3");
    let cover = &streams[1];
    assert_eq!(cover["codec_name"], "mjpeg");
    assert_eq!(cover["disposition"]["attached_pic"], 1);
    assert_eq!(
        (&cover["width"], &cover["height"]),
        (&32.into(), &32.into())
    );
    let seconds: f64 = seen["format"]["duration"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((seconds - 2.0).abs() < 0.2, "{seconds}");
}
