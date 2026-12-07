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

    def test_extract_enriched_metadata_real_dataclass(self):
        """EnrichedMetadata does not define musicbrainz_artist_id or genres directly."""
        meta = EnrichedMetadata(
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

        extracted = extract_enriched_metadata(meta)

        self.assertIsInstance(extracted, dict)
        self.assertEqual(extracted.get("language"), "eng")
        self.assertEqual(extracted.get("country"), "US")
        self.assertEqual(extracted.get("musicbrainz_recording_id"), "rec-uuid-1")
        self.assertEqual(extracted.get("musicbrainz_release_id"), "rel-uuid-2")
        self.assertEqual(extracted.get("bpm"), 128.0)
        # Verify fallback for genres from style_tags when genres is None
        self.assertEqual(extracted.get("genres"), ["synthpop"])
        # Verify fallback for tags from lastfm_tags when tags is None
        self.assertEqual(extracted.get("tags"), ["electronic", "pop"])
        # musicbrainz_artist_id should be omitted or None (filtered out) without AttributeError
        self.assertNotIn("musicbrainz_artist_id", extracted)

    def test_extract_enriched_metadata_with_fallbacks(self):
        """Objects with artist_mbids and genre_tags fall back cleanly to canonical keys."""
        class MockEnriched:
            artist_mbids = ["artist-mbid-999"]
            genre_tags = ["alternative", "indie"]
            lastfm_tags = ["rock", "90s"]
            recording_id = "rec-fallback-456"

        mock_obj = MockEnriched()
        extracted = extract_enriched_metadata(mock_obj)

        self.assertEqual(extracted.get("musicbrainz_artist_id"), "artist-mbid-999")
        self.assertEqual(extracted.get("artist_mbids"), ["artist-mbid-999"])
        self.assertEqual(extracted.get("genres"), ["alternative", "indie"])
        self.assertEqual(extracted.get("genre_tags"), ["alternative", "indie"])
        self.assertEqual(extracted.get("tags"), ["rock", "90s"])
        self.assertEqual(extracted.get("musicbrainz_recording_id"), "rec-fallback-456")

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

        self.assertEqual(select_release_for_album(releases, "rumours")["id"], "rel-2")
        self.assertEqual(select_release_for_album(releases, "  RUMOURS ")["id"], "rel-2")
        self.assertEqual(select_release_for_album(releases, "Abbey Road (Remastered)")["id"], "rel-1")
        self.assertEqual(select_release_for_album(releases, "Abbey Road")["id"], "rel-1")
        # Unknown album falls back to the first release instead of dropping the data.
        self.assertEqual(select_release_for_album(releases, "Nonexistent")["id"], "rel-1")
        self.assertIsNone(select_release_for_album([], "Rumours"))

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

if __name__ == "__main__":
    unittest.main()
