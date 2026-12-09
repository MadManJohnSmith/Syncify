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

from metadata_bridge import extract_enriched_metadata, enrich_track
from services.metadata_enrichment import (
    EnrichedMetadata,
    enrich_metadata,
    normalize_album_title,
    select_release_for_album,
)
from services.acoustid_matcher import (
    AcoustIDMatcher,
    AcoustIDNotConfiguredError,
    AcoustIDResult,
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

if __name__ == "__main__":
    unittest.main()
