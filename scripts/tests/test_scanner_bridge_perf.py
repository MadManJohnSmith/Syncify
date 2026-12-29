#!/usr/bin/env python3
"""Unit, edge-case, and I/O-spy regression tests for scripts/scanner_bridge.py."""

import builtins
import io
import json
import os
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

SCRIPTS_DIR = Path(__file__).resolve().parent.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

import scanner_bridge  # noqa: E402


def _make_minimal_mp3(path: Path) -> None:
    """Write a minimal valid MPEG-1 Layer III frame and attach ID3v2 tags."""
    # Sync word + MPEG1 Layer3 128kbps 44.1kHz stereo frame (417 bytes)
    frame_header = b"\xff\xfb\x90\x00"
    frame = frame_header + b"\x00" * (417 - len(frame_header))
    path.write_bytes(frame * 3)

    from mutagen.id3 import (
        APIC,
        ID3,
        TALB,
        TCON,
        TDRC,
        TIT2,
        TPE1,
        TPE2,
        TPOS,
        TRCK,
        TSRC,
    )

    tags = ID3()
    tags.add(TIT2(encoding=3, text=["Test Song"]))
    tags.add(TPE1(encoding=3, text=["Test Artist"]))
    tags.add(TALB(encoding=3, text=["Test Album"]))
    tags.add(TPE2(encoding=3, text=["Album Artist"]))
    tags.add(TCON(encoding=3, text=["(17)"]))
    tags.add(TRCK(encoding=3, text=["3/12"]))
    tags.add(TPOS(encoding=3, text=["2/2"]))
    tags.add(TDRC(encoding=3, text=["2024-06-15"]))
    tags.add(TSRC(encoding=3, text=["USRC12400001"]))
    tags.add(APIC(encoding=3, mime="image/jpeg", type=3, desc="Cover", data=b"\xff\xd8\xff\xd9"))
    tags.save(str(path))


def _make_minimal_flac(path: Path) -> None:
    """Write a minimal valid FLAC file and attach Vorbis comments + picture."""
    # fLaC magic + last-metadata-block STREAMINFO (34 bytes)
    # 44100 Hz, 2 channels, 16 bps, 44100 total samples
    streaminfo = bytearray(34)
    streaminfo[0:2] = (4096).to_bytes(2, "big")  # min block size
    streaminfo[2:4] = (4096).to_bytes(2, "big")  # max block size
    # 20-bit sample rate (44100), 3-bit channels-1 (1), 5-bit bps-1 (15), 36-bit samples
    packed = (44100 << 44) | (1 << 41) | (15 << 36) | 44100
    streaminfo[10:18] = packed.to_bytes(8, "big")
    block_header = bytes([0x80, 0x00, 0x00, 34])  # is_last=1, type=0 (STREAMINFO), len=34
    path.write_bytes(b"fLaC" + block_header + bytes(streaminfo))

    from mutagen.flac import FLAC, Picture

    flac = FLAC(str(path))
    flac["title"] = ["FLAC Title"]
    flac["artist"] = ["FLAC Artist"]
    flac["album"] = ["FLAC Album"]
    flac["albumartist"] = ["FLAC Album Artist"]
    flac["genre"] = ["Jazz"]
    flac["isrc"] = ["GBAYE2400002"]
    flac["syncify_audio_source"] = ["qobuz"]
    flac["tracknumber"] = ["4/10"]
    flac["discnumber"] = ["1/2"]
    flac["date"] = ["2023-11-01"]
    pic = Picture()
    pic.type = 3
    pic.mime = "image/png"
    pic.data = b"\x89PNG\r\n\x1a\n"
    flac.add_picture(pic)
    flac.save()


class FakeTextFrame:
    def __init__(self, text, genres=None):
        self.text = text
        if genres is not None:
            self.genres = genres


class ScannerBridgeDiscoveryTest(unittest.TestCase):
    def test_recursive_and_non_recursive_discovery(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            sub = root / "artist" / "album"
            sub.mkdir(parents=True)

            top_mp3 = root / "top.mp3"
            top_upper = root / "TOP.FLAC"
            ignored = root / "notes.txt"
            nested_m4a = sub / "nested.m4a"
            nested_opus = sub / "nested.opus"

            for p in (top_mp3, top_upper, ignored, nested_m4a, nested_opus):
                p.write_bytes(b"x" * 2048)

            seen_recursive: list[tuple[Path, int | None]] = []

            def fake_extract(file_path: Path, file_size: int | None = None):
                seen_recursive.append((file_path, file_size))
                return scanner_bridge.TrackInfo(
                    file_path=str(file_path.absolute()),
                    file_name=file_path.name,
                    file_size=file_size or 0,
                    format=file_path.suffix[1:].lower(),
                )

            with patch.object(scanner_bridge, "extract_metadata", side_effect=fake_extract):
                res_rec = scanner_bridge.scan_directory(str(root), recursive=True)

            self.assertEqual(res_rec["total_files"], 4)
            self.assertEqual(
                {p.name for p, _ in seen_recursive},
                {"top.mp3", "TOP.FLAC", "nested.m4a", "nested.opus"},
            )
            self.assertTrue(all(size == 2048 for _, size in seen_recursive))

            seen_flat: list[tuple[Path, int | None]] = []

            def fake_extract_flat(file_path: Path, file_size: int | None = None):
                seen_flat.append((file_path, file_size))
                return None

            with patch.object(scanner_bridge, "extract_metadata", side_effect=fake_extract_flat):
                res_flat = scanner_bridge.scan_directory(str(root), recursive=False)

            self.assertEqual(res_flat["total_files"], 2)
            self.assertEqual({p.name for p, _ in seen_flat}, {"top.mp3", "TOP.FLAC"})

    def test_min_size_bytes_filtering_and_limit_slicing(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "small_1.mp3").write_bytes(b"a" * 100)
            (root / "small_2.flac").write_bytes(b"a" * 511)
            (root / "big_1.mp3").write_bytes(b"a" * 512)
            (root / "big_2.m4a").write_bytes(b"a" * 2048)
            (root / "big_3.wav").write_bytes(b"a" * 4096)

            extracted: list[Path] = []

            def fake_extract(file_path: Path, file_size: int | None = None):
                extracted.append(file_path)
                return scanner_bridge.TrackInfo(
                    file_path=str(file_path.absolute()),
                    file_name=file_path.name,
                    file_size=file_size or 0,
                    format=file_path.suffix[1:].lower(),
                )

            with patch.object(scanner_bridge, "extract_metadata", side_effect=fake_extract):
                res = scanner_bridge.scan_directory(
                    str(root), recursive=True, limit=2, min_size_bytes=512
                )

            self.assertEqual(res["skipped_small_files"], 2)
            self.assertEqual(res["total_files"], 2)
            self.assertEqual(len(res["tracks"]), 2)
            self.assertEqual(len(extracted), 2)
            self.assertTrue(all(p.name.startswith("big_") for p in extracted))

    def test_unreadable_stat_keeps_file_and_unreadable_subdir_does_not_abort(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            good_dir = root / "good"
            bad_dir = root / "unreadable"
            good_dir.mkdir()
            bad_dir.mkdir()
            ok_file = good_dir / "ok.mp3"
            unreadable_stat_file = good_dir / "unreadable_stat.mp3"
            ok_file.write_bytes(b"x" * 2048)
            unreadable_stat_file.write_bytes(b"x" * 100)

            real_scandir = os.scandir

            class WrappedEntry:
                def __init__(self, inner):
                    self._inner = inner
                    self.name = inner.name
                    self.path = inner.path

                def is_dir(self, *args, **kwargs):
                    return self._inner.is_dir(*args, **kwargs)

                def is_file(self, *args, **kwargs):
                    return self._inner.is_file(*args, **kwargs)

                def stat(self, *args, **kwargs):
                    if self.name == "unreadable_stat.mp3":
                        raise OSError("permission denied")
                    return self._inner.stat(*args, **kwargs)

            class WrappedScandir:
                def __init__(self, path):
                    self._ctx = real_scandir(path)

                def __enter__(self):
                    return (WrappedEntry(e) for e in self._ctx.__enter__())

                def __exit__(self, exc_type, exc, tb):
                    return self._ctx.__exit__(exc_type, exc, tb)

            def flaky_scandir(path):
                if Path(path).resolve() == bad_dir.resolve():
                    raise PermissionError("cannot read dir")
                return WrappedScandir(path)

            captured: dict[str, int | None] = {}

            def fake_extract(file_path: Path, file_size: int | None = None):
                captured[file_path.name] = file_size
                return None

            with (
                patch.object(os, "scandir", side_effect=flaky_scandir),
                patch.object(scanner_bridge, "extract_metadata", side_effect=fake_extract),
            ):
                res = scanner_bridge.scan_directory(
                    str(root), recursive=True, min_size_bytes=1024
                )

            self.assertEqual(res["total_files"], 2)
            self.assertEqual(res["skipped_small_files"], 0)
            self.assertEqual(captured["ok.mp3"], 2048)
            self.assertIsNone(captured["unreadable_stat.mp3"])


class ScannerBridgePerfSpyTest(unittest.TestCase):
    def test_scandir_visits_each_directory_once_and_stat_runs_once_per_matched_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            sub_a = root / "a"
            sub_b = root / "a" / "b"
            sub_b.mkdir(parents=True)

            files = [
                root / "t1.mp3",
                sub_a / "t2.flac",
                sub_b / "t3.m4a",
                sub_b / "ignore.jpg",
            ]
            for f in files:
                f.write_bytes(b"z" * 4096)

            real_scandir = os.scandir
            visited_dirs: list[Path] = []
            entry_stat_counts: dict[str, int] = {}

            class CountingEntry:
                def __init__(self, inner):
                    self._inner = inner
                    self.name = inner.name
                    self.path = inner.path

                def is_dir(self, *args, **kwargs):
                    return self._inner.is_dir(*args, **kwargs)

                def is_file(self, *args, **kwargs):
                    return self._inner.is_file(*args, **kwargs)

                def stat(self, *args, **kwargs):
                    entry_stat_counts[self.name] = entry_stat_counts.get(self.name, 0) + 1
                    return self._inner.stat(*args, **kwargs)

            class CountingScandir:
                def __init__(self, path):
                    visited_dirs.append(Path(path).resolve())
                    self._ctx = real_scandir(path)

                def __enter__(self):
                    return (CountingEntry(e) for e in self._ctx.__enter__())

                def __exit__(self, exc_type, exc, tb):
                    return self._ctx.__exit__(exc_type, exc, tb)

            path_stat_calls: list[str] = []
            real_path_stat = Path.stat

            def spy_path_stat(self_path, *args, **kwargs):
                if self_path.suffix.lower() in scanner_bridge.AUDIO_EXTENSIONS:
                    path_stat_calls.append(self_path.name)
                return real_path_stat(self_path, *args, **kwargs)

            stub_audio = SimpleNamespace(info=SimpleNamespace(length=10.0), tags=None)

            with (
                patch.object(os, "scandir", side_effect=CountingScandir),
                patch.object(Path, "stat", autospec=True, side_effect=spy_path_stat),
                patch.object(scanner_bridge, "MutagenFile", return_value=stub_audio),
            ):
                res = scanner_bridge.scan_directory(
                    str(root), recursive=True, min_size_bytes=1024
                )

            self.assertEqual(res["total_files"], 3)
            self.assertEqual(len(visited_dirs), 3)
            self.assertEqual(
                set(visited_dirs),
                {root.resolve(), sub_a.resolve(), sub_b.resolve()},
            )
            self.assertEqual(entry_stat_counts, {"t1.mp3": 1, "t2.flac": 1, "t3.m4a": 1})
            self.assertEqual(path_stat_calls, [])

    def test_mutagen_handle_reused_without_calling_subclass_constructors(self):
        import mutagen.easyid3
        import mutagen.flac
        import mutagen.id3
        import mutagen.mp4

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            mp3_path = root / "song.mp3"
            flac_path = root / "song.flac"
            m4a_path = root / "song.m4a"
            for p in (mp3_path, flac_path, m4a_path):
                p.write_bytes(b"0" * 1024)

            mp3_audio = SimpleNamespace(
                info=SimpleNamespace(
                    length=180.5, bitrate=320000, sample_rate=44100, channels=2
                ),
                tags={
                    "TIT2": FakeTextFrame(["MP3 Title"]),
                    "TPE1": FakeTextFrame(["MP3 Artist"]),
                    "TALB": FakeTextFrame(["MP3 Album"]),
                    "TPE2": FakeTextFrame(["MP3 Album Artist"]),
                    "TCON": FakeTextFrame(["(17)"], genres=["Rock"]),
                    "TRCK": FakeTextFrame(["5/11"]),
                    "TPOS": FakeTextFrame(["2/3"]),
                    "TYER": FakeTextFrame(["2019"]),
                    "TSRC": FakeTextFrame(["US1231900001"]),
                    "APIC:Cover": object(),
                },
            )
            flac_audio = SimpleNamespace(
                info=SimpleNamespace(
                    length=240.0,
                    bitrate=900000,
                    sample_rate=96000,
                    channels=2,
                    bits_per_sample=24,
                ),
                tags={
                    "title": ["FLAC Title"],
                    "artist": ["FLAC Artist"],
                    "album": ["FLAC Album"],
                    "albumartist": ["FLAC Album Artist"],
                    "genre": ["Electronic"],
                    "isrc": ["GB1232000002"],
                    "source": ["tidal"],
                    "tracknumber": ["7/14"],
                    "discnumber": ["1/1"],
                    "date": ["2020-08-10"],
                },
                pictures=[object()],
            )
            m4a_audio = SimpleNamespace(
                info=SimpleNamespace(
                    length=200.0, bitrate=256000, sample_rate=48000, channels=2
                ),
                tags={
                    "\xa9nam": ["M4A Title"],
                    "\xa9ART": ["M4A Artist"],
                    "\xa9alb": ["M4A Album"],
                    "aART": ["M4A Album Artist"],
                    "\xa9gen": ["Pop"],
                    "----:com.apple.iTunes:ISRC": [b"FR1232100003"],
                    "----:com.apple.iTunes:SOURCE": [b"apple"],
                    "trkn": [(9, 12)],
                    "disk": [(2, 2)],
                    "\xa9day": ["2021-03-14"],
                    "covr": [b"jpegbytes"],
                },
            )

            audio_by_path = {
                str(mp3_path): mp3_audio,
                str(flac_path): flac_audio,
                str(m4a_path): m4a_audio,
            }
            mutagen_calls: list[str] = []

            def fake_mutagen(path_str: str):
                mutagen_calls.append(path_str)
                return audio_by_path[path_str]

            with (
                patch.object(scanner_bridge, "MutagenFile", side_effect=fake_mutagen),
                patch.object(
                    mutagen.easyid3,
                    "EasyID3",
                    side_effect=AssertionError("EasyID3 should not be called"),
                ),
                patch.object(
                    mutagen.id3,
                    "ID3",
                    side_effect=AssertionError("ID3 should not be called"),
                ),
                patch.object(
                    mutagen.flac,
                    "FLAC",
                    side_effect=AssertionError("FLAC should not be called"),
                ),
                patch.object(
                    mutagen.mp4,
                    "MP4",
                    side_effect=AssertionError("MP4 should not be called"),
                ),
            ):
                mp3_info = scanner_bridge.extract_metadata(mp3_path, file_size=1024)
                flac_info = scanner_bridge.extract_metadata(flac_path, file_size=1024)
                m4a_info = scanner_bridge.extract_metadata(m4a_path, file_size=1024)

            self.assertEqual(mutagen_calls, [str(mp3_path), str(flac_path), str(m4a_path)])

            self.assertIsNotNone(mp3_info)
            self.assertEqual(mp3_info.title, "MP3 Title")
            self.assertEqual(mp3_info.artist, "MP3 Artist")
            self.assertEqual(mp3_info.album, "MP3 Album")
            self.assertEqual(mp3_info.album_artist, "MP3 Album Artist")
            self.assertEqual(mp3_info.genre, "Rock")
            self.assertEqual(mp3_info.track_number, 5)
            self.assertEqual(mp3_info.disc_number, 2)
            self.assertEqual(mp3_info.year, 2019)
            self.assertEqual(mp3_info.isrc, "US1231900001")
            self.assertTrue(mp3_info.has_cover_art)

            self.assertIsNotNone(flac_info)
            self.assertEqual(flac_info.title, "FLAC Title")
            self.assertEqual(flac_info.artist, "FLAC Artist")
            self.assertEqual(flac_info.album, "FLAC Album")
            self.assertEqual(flac_info.album_artist, "FLAC Album Artist")
            self.assertEqual(flac_info.genre, "Electronic")
            self.assertEqual(flac_info.isrc, "GB1232000002")
            self.assertEqual(flac_info.audio_source, "tidal")
            self.assertEqual(flac_info.track_number, 7)
            self.assertEqual(flac_info.disc_number, 1)
            self.assertEqual(flac_info.year, 2020)
            self.assertEqual(flac_info.bit_depth, 24)
            self.assertTrue(flac_info.has_cover_art)

            self.assertIsNotNone(m4a_info)
            self.assertEqual(m4a_info.title, "M4A Title")
            self.assertEqual(m4a_info.artist, "M4A Artist")
            self.assertEqual(m4a_info.album, "M4A Album")
            self.assertEqual(m4a_info.album_artist, "M4A Album Artist")
            self.assertEqual(m4a_info.genre, "Pop")
            self.assertEqual(m4a_info.isrc, "FR1232100003")
            self.assertEqual(m4a_info.audio_source, "apple")
            self.assertEqual(m4a_info.track_number, 9)
            self.assertEqual(m4a_info.disc_number, 2)
            self.assertEqual(m4a_info.year, 2021)
            self.assertTrue(m4a_info.has_cover_art)

    def test_real_mp3_and_flac_files_opened_once_each(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            mp3_path = root / "real.mp3"
            flac_path = root / "real.flac"
            _make_minimal_mp3(mp3_path)
            _make_minimal_flac(flac_path)

            real_open = builtins.open
            open_counts: dict[str, int] = {}

            def counting_open(file, *args, **kwargs):
                key = str(Path(file).resolve()) if isinstance(file, (str, os.PathLike)) else str(file)
                open_counts[key] = open_counts.get(key, 0) + 1
                return real_open(file, *args, **kwargs)

            with patch.object(builtins, "open", side_effect=counting_open):
                res = scanner_bridge.scan_directory(str(root), recursive=False)

            self.assertEqual(res["total_files"], 2)
            self.assertEqual(len(res["tracks"]), 2)
            self.assertEqual(open_counts.get(str(mp3_path.resolve()), 0), 1)
            self.assertEqual(open_counts.get(str(flac_path.resolve()), 0), 1)

            by_name = {t["file_name"]: t for t in res["tracks"]}
            mp3_t = by_name["real.mp3"]
            self.assertEqual(mp3_t["title"], "Test Song")
            self.assertEqual(mp3_t["artist"], "Test Artist")
            self.assertEqual(mp3_t["album"], "Test Album")
            self.assertEqual(mp3_t["album_artist"], "Album Artist")
            self.assertEqual(mp3_t["genre"], "Rock")
            self.assertEqual(mp3_t["track_number"], 3)
            self.assertEqual(mp3_t["disc_number"], 2)
            self.assertEqual(mp3_t["year"], 2024)
            self.assertEqual(mp3_t["isrc"], "USRC12400001")
            self.assertTrue(mp3_t["has_cover_art"])

            flac_t = by_name["real.flac"]
            self.assertEqual(flac_t["title"], "FLAC Title")
            self.assertEqual(flac_t["artist"], "FLAC Artist")
            self.assertEqual(flac_t["album"], "FLAC Album")
            self.assertEqual(flac_t["album_artist"], "FLAC Album Artist")
            self.assertEqual(flac_t["genre"], "Jazz")
            self.assertEqual(flac_t["isrc"], "GBAYE2400002")
            self.assertEqual(flac_t["audio_source"], "qobuz")
            self.assertEqual(flac_t["track_number"], 4)
            self.assertEqual(flac_t["disc_number"], 1)
            self.assertEqual(flac_t["year"], 2023)
            self.assertEqual(flac_t["bit_depth"], 16)
            self.assertTrue(flac_t["has_cover_art"])

    def test_raw_aac_and_missing_tags_and_ffprobe_fallback_edge_cases(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            aac_path = root / "raw.aac"
            aac_path.write_bytes(b"\xff\xf1" + b"\x00" * 512)

            # Raw ADTS .aac where MutagenFile returns an object with tags=None
            raw_aac_audio = SimpleNamespace(
                info=SimpleNamespace(length=12.5, bitrate=128000, sample_rate=44100, channels=2),
                tags=None,
            )
            with patch.object(scanner_bridge, "MutagenFile", return_value=raw_aac_audio):
                info = scanner_bridge.extract_metadata(aac_path, file_size=514)

            self.assertIsNotNone(info)
            self.assertEqual(info.file_size, 514)
            self.assertIsNone(info.title)
            self.assertFalse(info.has_cover_art)

            # MutagenFile returns None -> falls back to extract_metadata_ffprobe with file_size
            fallback_info = scanner_bridge.TrackInfo(
                file_path=str(aac_path.absolute()),
                file_name=aac_path.name,
                file_size=514,
                format="aac",
                title="FFprobe Title",
            )
            with (
                patch.object(scanner_bridge, "MutagenFile", return_value=None),
                patch.object(
                    scanner_bridge, "extract_metadata_ffprobe", return_value=fallback_info
                ) as mock_ffprobe,
            ):
                info_fb = scanner_bridge.extract_metadata(aac_path, file_size=514)

            self.assertEqual(info_fb, fallback_info)
            mock_ffprobe.assert_called_once_with(aac_path, file_size=514)


class ScannerBridgeParallelSummaryStreamTest(unittest.TestCase):
    def test_parallel_workers_extracts_concurrently_with_exact_metadata_parity(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for i in range(6):
                _make_minimal_mp3(root / f"song_{i}.mp3")
            for i in range(4):
                _make_minimal_flac(root / f"lossless_{i}.flac")

            serial = scanner_bridge.scan_directory(str(root), workers=1)
            parallel = scanner_bridge.scan_directory(str(root), workers=4)

            self.assertEqual(serial["total_files"], 10)
            self.assertEqual(parallel["total_files"], 10)
            self.assertEqual(
                {t["file_name"]: t for t in serial["tracks"]},
                {t["file_name"]: t for t in parallel["tracks"]},
            )

            # Verify multiple worker threads actually run concurrently.
            thread_ids: set[int] = set()
            lock = threading.Lock()
            real_extract = scanner_bridge.extract_metadata

            def slow_extract(file_path: Path, file_size: int | None = None):
                with lock:
                    thread_ids.add(threading.get_ident())
                time.sleep(0.02)
                return real_extract(file_path, file_size=file_size)

            with patch.object(scanner_bridge, "extract_metadata", side_effect=slow_extract):
                res = scanner_bridge.scan_directory(str(root), workers=4)

            self.assertEqual(res["total_files"], 10)
            self.assertGreaterEqual(len(thread_ids), 2)

            # Verify worker bounds clamping.
            self.assertEqual(scanner_bridge._resolve_workers(0), 1)
            self.assertEqual(scanner_bridge._resolve_workers(-5), 1)
            self.assertEqual(
                scanner_bridge._resolve_workers(9999), scanner_bridge.MAX_SCAN_WORKERS
            )
            self.assertEqual(
                scanner_bridge._resolve_workers(None), scanner_bridge.DEFAULT_SCAN_WORKERS
            )

    def test_parallel_workers_records_per_file_errors_without_aborting(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for i in range(4):
                (root / f"t_{i}.mp3").write_bytes(b"0" * 1024)

            def flaky_extract(file_path: Path, file_size: int | None = None):
                if file_path.name == "t_2.mp3":
                    raise RuntimeError("corrupt frame")
                return scanner_bridge.TrackInfo(
                    file_path=str(file_path.absolute()),
                    file_name=file_path.name,
                    file_size=file_size or 0,
                    format="mp3",
                )

            with patch.object(scanner_bridge, "extract_metadata", side_effect=flaky_extract):
                res = scanner_bridge.scan_directory(str(root), workers=3)

            self.assertEqual(res["total_files"], 4)
            self.assertEqual(len(res["tracks"]), 3)
            self.assertEqual(len(res["errors"]), 1)
            self.assertIn("corrupt frame", res["errors"][0]["error"])

    def test_summary_only_skips_metadata_extraction_and_keeps_payload_compact(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "small.mp3").write_bytes(b"a" * 100)
            for i in range(5):
                (root / f"big_{i}.mp3").write_bytes(b"b" * 2048)

            buf = io.StringIO()
            with (
                patch.object(
                    scanner_bridge,
                    "extract_metadata",
                    side_effect=AssertionError("extract_metadata must not run in summary-only mode"),
                ),
                patch.object(sys, "stdout", buf),
            ):
                rc = scanner_bridge.main(
                    ["scan", "--summary-only", "--min-size-bytes", "512", "--", str(root)]
                )

            self.assertEqual(rc, 0)
            raw_out = buf.getvalue()
            self.assertLess(len(raw_out.encode("utf-8")), 1024)
            env = json.loads(raw_out)
            self.assertTrue(env["success"])
            self.assertEqual(env["data"]["total_files"], 5)
            self.assertEqual(env["data"]["skipped_small_files"], 1)
            self.assertEqual(env["data"]["tracks"], [])
            self.assertIsNone(env["data"]["errors"])

    def test_incremental_changed_paths_cli_and_stdin_avoid_directory_walk(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            sub = root / "nested"
            sub.mkdir()
            a = root / "a.mp3"
            b = sub / "b.flac"
            small = root / "tiny.mp3"
            ignored = root / "readme.txt"
            _make_minimal_mp3(a)
            _make_minimal_flac(b)
            small.write_bytes(b"x" * 10)
            ignored.write_text("hello")
            missing = root / "deleted.mp3"

            # --changed-paths should not call os.scandir at all.
            with patch.object(
                os, "scandir", side_effect=AssertionError("os.scandir must not run for incremental paths")
            ):
                res = scanner_bridge.scan_directory(
                    str(root),
                    recursive=True,
                    min_size_bytes=100,
                    changed_paths=[str(a), str(a), str(b), str(small), str(ignored), str(missing)],
                )

            self.assertEqual(res["total_files"], 2)
            self.assertEqual(res["skipped_small_files"], 1)
            self.assertEqual({t["file_name"] for t in res["tracks"]}, {"a.mp3", "b.flac"})

            # Non-recursive incremental mode excludes nested paths.
            with patch.object(
                os, "scandir", side_effect=AssertionError("os.scandir must not run for incremental paths")
            ):
                res_flat = scanner_bridge.scan_directory(
                    str(root),
                    recursive=False,
                    changed_paths=[str(a), str(b)],
                )
            self.assertEqual(res_flat["total_files"], 1)
            self.assertEqual(res_flat["tracks"][0]["file_name"], "a.mp3")

            # --paths-stdin with empty stdin returns 0 without walking.
            out_buf = io.StringIO()
            with (
                patch.object(os, "scandir", side_effect=AssertionError("must not walk")),
                patch.object(sys, "stdin", io.StringIO("")),
                patch.object(sys, "stdout", out_buf),
            ):
                rc = scanner_bridge.main(
                    ["scan", "--summary-only", "--paths-stdin", "--", str(root)]
                )
            self.assertEqual(rc, 0)
            env = json.loads(out_buf.getvalue())
            self.assertTrue(env["success"])
            self.assertEqual(env["data"]["total_files"], 0)

            # --paths-stdin with one changed path returns count 1.
            out_buf2 = io.StringIO()
            with (
                patch.object(os, "scandir", side_effect=AssertionError("must not walk")),
                patch.object(sys, "stdin", io.StringIO(f"{a}\n")),
                patch.object(sys, "stdout", out_buf2),
            ):
                rc2 = scanner_bridge.main(
                    ["scan", "--summary-only", "--paths-stdin", "--", str(root)]
                )
            self.assertEqual(rc2, 0)
            env2 = json.loads(out_buf2.getvalue())
            self.assertTrue(env2["success"])
            self.assertEqual(env2["data"]["total_files"], 1)
            self.assertEqual(env2["data"]["tracks"], [])

    def test_stream_mode_emits_ndjson_progress_track_summary_and_error_frames(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            _make_minimal_mp3(root / "one.mp3")
            _make_minimal_flac(root / "two.flac")

            # Full metadata streaming mode.
            out_full = io.StringIO()
            with patch.object(sys, "stdout", out_full):
                rc = scanner_bridge.main(["scan", "--stream", "--workers", "2", "--", str(root)])
            self.assertEqual(rc, 0)
            frames = [json.loads(line) for line in out_full.getvalue().splitlines() if line.strip()]
            types = [f["type"] for f in frames]
            self.assertIn("progress", types)
            self.assertEqual(types.count("track"), 2)
            self.assertEqual(frames[-1]["type"], "summary")
            self.assertTrue(frames[-1]["success"])
            self.assertEqual(frames[-1]["data"]["total_files"], 2)
            self.assertEqual(frames[-1]["data"]["tracks"], [])
            streamed_names = {f["track"]["file_name"] for f in frames if f["type"] == "track"}
            self.assertEqual(streamed_names, {"one.mp3", "two.flac"})

            # Summary-only streaming mode emits zero track frames and compact stdout.
            out_summary = io.StringIO()
            with patch.object(sys, "stdout", out_summary):
                rc_sum = scanner_bridge.main(
                    ["scan", "--stream", "--summary-only", "--", str(root)]
                )
            self.assertEqual(rc_sum, 0)
            raw_sum = out_summary.getvalue()
            self.assertLess(len(raw_sum.encode("utf-8")), 1024)
            sum_frames = [json.loads(line) for line in raw_sum.splitlines() if line.strip()]
            self.assertFalse(any(f["type"] == "track" for f in sum_frames))
            self.assertEqual(sum_frames[-1]["type"], "summary")
            self.assertEqual(sum_frames[-1]["data"]["total_files"], 2)

            # Non-existent directory in --stream mode emits an error frame and exit code 1.
            out_err = io.StringIO()
            with patch.object(sys, "stdout", out_err):
                rc_err = scanner_bridge.main(
                    ["scan", "--stream", "--", str(root / "does_not_exist")]
                )
            self.assertEqual(rc_err, 1)
            err_frame = json.loads(out_err.getvalue().strip())
            self.assertEqual(err_frame["type"], "error")
            self.assertFalse(err_frame["success"])
            self.assertIn("Directory not found", err_frame["error"])


if __name__ == "__main__":
    unittest.main(verbosity=2)
