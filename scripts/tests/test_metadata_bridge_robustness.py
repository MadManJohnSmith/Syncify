#!/usr/bin/env python3
"""
Test Suite: Metadata Bridge & AcoustID Matcher Robustness (TASK-47)

Verifies:
1. Safe attribute extraction in metadata_bridge without AttributeError on missing attributes.
2. Proper fallbacks for artist_mbids -> musicbrainz_artist_id, genre_tags -> genres, lastfm_tags -> tags.
3. Clean JSON serialization without AttributeError or serialization crashes.
4. AcoustIDMatcher operates without core_logic dependency and gracefully handles missing API keys.
5. End-to-end enrich_track pipeline behavior with mocked enrichment service.
6. The album context reaches the enrichment service (PY-5) and selects the
   matching MusicBrainz release instead of an arbitrary edition.
"""

import asyncio
import io
import json
import os
import sys
import unittest
from contextlib import contextmanager
from pathlib import Path
from unittest.mock import MagicMock, patch, AsyncMock

# Add repo root and scripts to sys.path, and discover venv site-packages
REPO_ROOT = Path(__file__).resolve().parent.parent.parent
SCRIPTS_DIR = REPO_ROOT / "scripts"
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

for sp in REPO_ROOT.glob(".venv/lib/python*/site-packages"):
    if sp.is_dir() and str(sp) not in sys.path:
        sys.path.insert(0, str(sp))

# Same convention as tests/test_tidal_deezer_album_contract.py: the enrichment
# service only needs aiohttp for its network calls, so an offline run of this
# module must not depend on aiohttp being installed.
try:
    import aiohttp  # noqa: F401
except ModuleNotFoundError:
    sys.modules["aiohttp"] = MagicMock()

from metadata_bridge import (
    enrich_batch_stream,
    enrich_track,
    extract_enriched_metadata,
    main as metadata_bridge_main,
)
from services.metadata_enrichment import (
    EnrichedMetadata,
    enrich_metadata,
    select_release_for_album,
)
from services.acoustid_matcher import (
    AcoustIDMatcher,
    AcoustIDNotConfiguredError,
)


class TestMetadataBridgeRobustness(unittest.TestCase):
    """Validation for metadata_bridge attribute extraction and serialization."""

    def test_extract_enriched_metadata_with_fallbacks(self):
        """Real and duck-typed objects resolve canonical keys and the same fallbacks."""
        real = EnrichedMetadata(
            language="eng",
            country="US",
            recording_location="Studio A",
            musicbrainz_recording_id="rec-uuid-1",
            musicbrainz_release_id="rel-uuid-2",
            mood_tags=["upbeat"],
            occasion_tags=["party"],
            style_tags=["synthpop"],
            lastfm_tags=["electronic", "pop"],
            bpm=128.0,
            key="C#",
            energy=0.85,
            danceability=0.72,
            valence=0.65,
            acousticness=0.10,
            instrumentalness=0.05,
            speechiness=0.04,
            liveness=0.12,
            loudness=-5.2,
            spotify_popularity=85,
        )

        class MockEnriched:
            artist_mbids = ["artist-mbid-999"]
            genre_tags = ["alternative", "indie"]
            lastfm_tags = ["rock", "90s"]
            recording_id = "rec-fallback-456"

        cases = [
            (
                "dataclass real",
                real,
                {
                    "language": "eng",
                    "country": "US",
                    "musicbrainz_recording_id": "rec-uuid-1",
                    "musicbrainz_release_id": "rel-uuid-2",
                    "bpm": 128.0,
                    # genres falls back to style_tags when genres is None
                    "genres": ["synthpop"],
                    # tags falls back to lastfm_tags when tags is None
                    "tags": ["electronic", "pop"],
                },
                ("musicbrainz_artist_id",),
            ),
            (
                "duck-typed",
                MockEnriched(),
                {
                    "musicbrainz_artist_id": "artist-mbid-999",
                    "artist_mbids": ["artist-mbid-999"],
                    "genres": ["alternative", "indie"],
                    "genre_tags": ["alternative", "indie"],
                    "tags": ["rock", "90s"],
                    "musicbrainz_recording_id": "rec-fallback-456",
                },
                (),
            ),
        ]

        for label, obj, expected, absent in cases:
            with self.subTest(kind=label):
                extracted = extract_enriched_metadata(obj)
                self.assertIsInstance(extracted, dict)
                for key, value in expected.items():
                    self.assertEqual(extracted.get(key), value, key)
                for key in absent:
                    self.assertNotIn(key, extracted)

class TestAlbumContextEnrichment(unittest.TestCase):
    """PY-5: the album argument is forwarded and used to pick the MusicBrainz release."""

    def test_enrich_track_forwards_album_to_enrichment_service(self):
        """The --album value must reach enrich_metadata (it used to be dropped)."""
        meta = EnrichedMetadata(language="eng", country="GB")

        with patch("services.metadata_enrichment.enrich_metadata", new=AsyncMock(return_value=meta)) as mock_enrich:
            enrich_track("Song", "Artist", isrc="GBAYE0000123", album="Parachutes")

        self.assertEqual(mock_enrich.await_args.kwargs["album"], "Parachutes")
        self.assertEqual(mock_enrich.await_args.kwargs["isrc"], "GBAYE0000123")

    def test_enrich_metadata_selects_release_matching_the_album(self):
        """Without album context an arbitrary edition was taken; now the album decides."""
        releases = [
            {"id": "release-other", "title": "Live at Wembley", "country": "GB", "language": "eng"},
            {"id": "release-album", "title": "Parachutes", "country": "GB", "language": "eng"},
        ]

        mb_data = {"recording_id": "rec-1", "releases": releases}

        class FakeEnricher:
            def __init__(self, *args, **kwargs):
                pass

            async def __aenter__(self):
                return self

            async def __aexit__(self, *args):
                return False

            async def query_by_isrc(self, isrc):
                return mb_data

        with patch("services.metadata_enrichment.MusicBrainzEnricher", FakeEnricher):
            enriched = asyncio.run(enrich_metadata("GBAYE0000123", "Coldplay", "Yellow", album="Parachutes"))

        self.assertEqual(enriched.musicbrainz_release_id, "release-album")

    def test_select_release_for_album_variants(self):
        """Case, accents, whitespace and edition suffixes resolve to the same release."""
        releases = [
            {"id": "rel-1", "title": "Abbey Road (Remastered)"},
            {"id": "rel-2", "title": "Rumours"},
        ]
        accented = [{"id": "rel-3", "title": "Björk"}]

        cases = [
            ("minúsculas", releases, "rumours", "rel-2"),
            ("mayúsculas y espacios", releases, "  RUMOURS ", "rel-2"),
            ("sufijo de edición en el release", releases, "Abbey Road", "rel-1"),
            ("título exacto", releases, "Abbey Road (Remastered)", "rel-1"),
            ("acentos", accented, "bjork", "rel-3"),
            ("desconocido", releases, "Nonexistent", "rel-1"),
            ("vacío", [], "Rumours", None),
        ]
        for label, candidate_releases, album, expected in cases:
            with self.subTest(case=label):
                selected = select_release_for_album(candidate_releases, album)
                if expected is None:
                    self.assertIsNone(selected)
                else:
                    self.assertEqual(selected["id"], expected)

@contextmanager
def _acoustid_installed():
    """Fuerza ACOUSTID_AVAILABLE=True.

    Sin pyacoustid el matcher corta antes de mirar la API key y devuelve [],
    así que el contrato que se prueba (credencial ausente -> error explícito)
    sólo se observa fijando la bandera.
    """
    with patch("services.acoustid_matcher.ACOUSTID_AVAILABLE", True):
        yield


class TestAcoustIDMatcherRobustness(unittest.TestCase):
    """Validation for AcoustIDMatcher decoupling and missing key handling."""

    def test_identify_without_api_key_raises_not_configured(self):
        """Sin API key el matcher dice que falta la credencial, no que no hay coincidencias.

        Antes devolvía una lista vacía y el puente la pintaba como
        `No matches found`, que empuja a reintentar un comando que no puede
        funcionar nunca (auditoría 67).
        """
        with patch.dict(os.environ, {}, clear=True), _acoustid_installed():
            matcher = AcoustIDMatcher(api_key=None, verbose=True)
            with self.assertRaises(AcoustIDNotConfiguredError) as ctx:
                matcher.identify(Path("/nonexistent/audio.mp3"))
            self.assertIn("ACOUSTID_API_KEY", str(ctx.exception))
            self.assertIn("API key no configurada", str(ctx.exception))


class TestMetadataBridgeBatchMode(unittest.TestCase):
    """Validation for enrich-batch NDJSON streaming, session reuse, and error isolation."""

    def test_enrich_batch_processes_multiple_tracks_and_reuses_sessions(self):
        """enrich-batch processes multiple tracks while opening each enricher session once."""
        mb_stats = {"inits": 0, "enters": 0, "exits": 0, "isrcs": []}
        lfm_stats = {"inits": 0, "enters": 0, "exits": 0, "calls": []}

        class CountingMBEnricher:
            def __init__(self, *args, **kwargs):
                mb_stats["inits"] += 1

            async def __aenter__(self):
                mb_stats["enters"] += 1
                return self

            async def __aexit__(self, *args):
                mb_stats["exits"] += 1
                return False

            async def query_by_isrc(self, isrc):
                mb_stats["isrcs"].append(isrc)
                return {
                    "recording_id": f"rec-{isrc}",
                    "releases": [
                        {
                            "id": f"rel-{isrc}",
                            "title": "Album Match",
                            "country": "US",
                            "language": "eng",
                        }
                    ],
                }

        class CountingLastFmEnricher:
            def __init__(self, api_key):
                lfm_stats["inits"] += 1
                self.api_key = api_key

            async def __aenter__(self):
                lfm_stats["enters"] += 1
                return self

            async def __aexit__(self, *args):
                lfm_stats["exits"] += 1
                return False

            async def get_track_tags(self, artist, title):
                lfm_stats["calls"].append((artist, title))
                return {
                    "mood": ["energetic"],
                    "occasion": [],
                    "style": ["electronic"],
                    "all": ["electronic", "energetic"],
                }

        tracks = [
            {"index": 0, "title": "Track One", "artist": "Artist A", "isrc": "USRC10000001", "album": "Album Match"},
            {"index": 2, "title": "Track Two", "artist": "Artist B", "isrc": None, "album": None},
            {"index": 5, "title": "Track Three", "artist": "Artist C", "isrc": "USRC10000003"},
        ]
        stdin = io.StringIO("\n".join(json.dumps(t) for t in tracks) + "\n")
        stdout = io.StringIO()

        with (
            patch("services.metadata_enrichment.MusicBrainzEnricher", CountingMBEnricher),
            patch("services.metadata_enrichment.LastFmEnricher", CountingLastFmEnricher),
        ):
            asyncio.run(enrich_batch_stream(stdin, stdout, lastfm_api_key="test-key"))

        lines = [json.loads(line) for line in stdout.getvalue().splitlines() if line.strip()]
        self.assertEqual(len(lines), 3)
        self.assertEqual([line["index"] for line in lines], [0, 2, 5])
        self.assertTrue(all(line["success"] for line in lines))
        self.assertEqual(lines[0]["data"]["musicbrainz_recording_id"], "rec-USRC10000001")
        self.assertEqual(lines[0]["data"]["musicbrainz_release_id"], "rel-USRC10000001")
        self.assertEqual(lines[0]["data"]["tags"], ["electronic", "energetic"])
        self.assertNotIn("musicbrainz_recording_id", lines[1]["data"])
        self.assertEqual(lines[1]["data"]["tags"], ["electronic", "energetic"])
        self.assertEqual(lines[2]["data"]["musicbrainz_recording_id"], "rec-USRC10000003")

        # Each enricher context must be created, entered, and exited exactly once for the whole batch.
        self.assertEqual((mb_stats["inits"], mb_stats["enters"], mb_stats["exits"]), (1, 1, 1))
        self.assertEqual(mb_stats["isrcs"], ["USRC10000001", "USRC10000003"])
        self.assertEqual((lfm_stats["inits"], lfm_stats["enters"], lfm_stats["exits"]), (1, 1, 1))
        self.assertEqual(
            lfm_stats["calls"],
            [("Artist A", "Track One"), ("Artist B", "Track Two"), ("Artist C", "Track Three")],
        )

    def test_enrich_batch_isolates_single_track_errors(self):
        """A per-track exception or malformed JSON line does not abort subsequent tracks."""
        class NoopEnricher:
            def __init__(self, *args, **kwargs):
                pass

            async def __aenter__(self):
                return self

            async def __aexit__(self, *args):
                return False

        async def flaky_enrich(*, title, **kwargs):
            if title == "Broken Track":
                raise RuntimeError("transient provider crash")
            return EnrichedMetadata(language="eng", country="GB")

        payload_lines = [
            json.dumps({"index": 0, "title": "Good First", "artist": "Artist 1"}),
            "{not valid json",
            json.dumps({"index": 1, "title": "Broken Track", "artist": "Artist 2"}),
            json.dumps({"index": 2, "title": "Good Last", "artist": "Artist 3"}),
        ]
        stdin = io.StringIO("\n".join(payload_lines) + "\n")
        stdout = io.StringIO()

        with (
            patch("services.metadata_enrichment.MusicBrainzEnricher", NoopEnricher),
            patch("services.metadata_enrichment.enrich_metadata", side_effect=flaky_enrich),
        ):
            asyncio.run(enrich_batch_stream(stdin, stdout, lastfm_api_key=""))

        lines = [json.loads(line) for line in stdout.getvalue().splitlines() if line.strip()]
        self.assertEqual(len(lines), 4)
        self.assertTrue(lines[0]["success"])
        self.assertEqual(lines[0]["index"], 0)
        self.assertFalse(lines[1]["success"])
        self.assertIn("Invalid JSON", lines[1]["error"])
        self.assertFalse(lines[2]["success"])
        self.assertEqual(lines[2]["index"], 1)
        self.assertIn("transient provider crash", lines[2]["error"])
        self.assertTrue(lines[3]["success"])
        self.assertEqual(lines[3]["index"], 2)
        self.assertEqual(lines[3]["data"]["country"], "GB")

    def test_main_dispatches_enrich_batch_without_extra_envelope(self):
        """CLI `enrich-batch` writes only one NDJSON line per track and exits 0."""
        class NoopEnricher:
            def __init__(self, *args, **kwargs):
                pass

            async def __aenter__(self):
                return self

            async def __aexit__(self, *args):
                return False

        stdin = io.StringIO(
            json.dumps({"index": 0, "title": "Alpha", "artist": "Beta"}) + "\n"
        )
        stdout = io.StringIO()

        with (
            patch.dict(os.environ, {"LASTFM_API_KEY": ""}, clear=False),
            patch("services.metadata_enrichment.MusicBrainzEnricher", NoopEnricher),
            patch("services.metadata_enrichment.enrich_metadata", new=AsyncMock(return_value=EnrichedMetadata(country="ES"))),
            patch.object(sys, "stdin", stdin),
            patch.object(sys, "stdout", stdout),
        ):
            exit_code = metadata_bridge_main(["enrich-batch"])

        self.assertEqual(exit_code, 0)
        lines = [json.loads(line) for line in stdout.getvalue().splitlines() if line.strip()]
        self.assertEqual(lines, [{"index": 0, "success": True, "data": {"country": "ES"}}])

if __name__ == "__main__":
    unittest.main()
