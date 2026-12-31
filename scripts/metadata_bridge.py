#!/usr/bin/env python3
"""
Metadata Bridge - CLI interface to enrich track metadata.

Usage:
    python metadata_bridge.py enrich <track> <artist> [--isrc <isrc>] [--album <album>]
    python metadata_bridge.py enrich-batch  # NDJSON tracks on stdin -> NDJSON results on stdout
    python metadata_bridge.py match <track> <artist> [--isrc <isrc>]
    python metadata_bridge.py features <isrc>  # Get Spotify audio features

Returns JSON:
    {"success": true/false, "data": {...}, "error": "..."}
"""

import sys
import os
import argparse
import json
import re
from contextlib import AsyncExitStack
from pathlib import Path
from typing import Any, TextIO
import asyncio

# Add local services to path (S43: relocated from adjacent_tools/Syncify-test)
SCRIPTS_DIR = Path(__file__).resolve().parent
REPO_ROOT = SCRIPTS_DIR.parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

from services.bridge_protocol import (  # noqa: E402
    BridgeFailure,
    inject_venv_site_packages,
    load_dev_env,
    run,
    write_ndjson_line,
)

inject_venv_site_packages(REPO_ROOT)
load_dev_env(REPO_ROOT)


def extract_enriched_metadata(result: Any) -> dict[str, Any]:
    """
    Safely extract metadata dictionary from EnrichedMetadata, arbitrary objects, or dicts.
    Handles attribute name variations and fallbacks (e.g. artist_mbids -> musicbrainz_artist_id,
    genre_tags/style_tags -> genres, lastfm_tags -> tags) without raising AttributeError.
    """
    if result is None:
        return {}

    def _get(attr: str, default: Any = None) -> Any:
        if isinstance(result, dict):
            return result.get(attr, default)
        return getattr(result, attr, default)

    # 1. Resolve musicbrainz_artist_id with fallbacks
    artist_id = _get("musicbrainz_artist_id")
    if not artist_id:
        artist_mbids = _get("artist_mbids")
        if isinstance(artist_mbids, (list, tuple)) and artist_mbids:
            artist_id = artist_mbids[0]
        elif isinstance(artist_mbids, str) and artist_mbids:
            artist_id = artist_mbids
    if not artist_id:
        artist_id = _get("artist_id")

    # 2. Resolve genres with fallbacks
    genres = _get("genres")
    if genres is None:
        genres = _get("genre_tags")
    if genres is None:
        genres = _get("style_tags")

    # 3. Resolve tags with fallbacks
    tags = _get("tags")
    if tags is None:
        tags = _get("lastfm_tags")

    # 4. Resolve IDs
    rec_id = _get("musicbrainz_recording_id") or _get("recording_id")
    rel_id = _get("musicbrainz_release_id") or _get("release_id")

    data = {
        "language": _get("language"),
        "country": _get("country"),
        "recording_location": _get("recording_location"),
        "musicbrainz_recording_id": rec_id,
        "musicbrainz_artist_id": artist_id,
        "artist_mbids": _get("artist_mbids"),
        "musicbrainz_release_id": rel_id,
        "genres": genres,
        "genre_tags": _get("genre_tags"),
        "tags": tags,
        "lastfm_tags": _get("lastfm_tags"),
        "mood_tags": _get("mood_tags"),
        "occasion_tags": _get("occasion_tags"),
        "style_tags": _get("style_tags"),
        "bpm": _get("bpm"),
        "key": _get("key"),
        "musical_key": _get("musical_key"),
        "mode": _get("mode"),
        "time_signature": _get("time_signature"),
        "energy": _get("energy"),
        "danceability": _get("danceability"),
        "valence": _get("valence"),
        "acousticness": _get("acousticness"),
        "instrumentalness": _get("instrumentalness"),
        "speechiness": _get("speechiness"),
        "liveness": _get("liveness"),
        "loudness": _get("loudness"),
        "spotify_popularity": _get("spotify_popularity"),
    }

    # Filter out None values
    return {k: v for k, v in data.items() if v is not None}


def enrich_track(track: str, artist: str, isrc: str | None = None, album: str | None = None):
    """Enrich track metadata using MusicBrainz and Last.fm."""
    from services.metadata_enrichment import enrich_metadata

    lastfm_key = os.getenv("LASTFM_API_KEY")

    async def _enrich():
        return await enrich_metadata(
            isrc=isrc,
            artist=artist,
            title=track,
            lastfm_api_key=lastfm_key,
            album=album
        )
    
    try:
        result = asyncio.run(_enrich())
        data = extract_enriched_metadata(result)
        return data
    except Exception as e:
        raise BridgeFailure(str(e)) from e


BATCH_MAX_CONCURRENCY = 8


def _normalize_isrc(isrc: str) -> str:
    """Normalize an ISRC for in-batch deduplication (uppercase, stripped of hyphens/spaces)."""
    return re.sub(r"[\s-]+", "", isrc).upper()


def _normalize_lastfm_key(artist: str, title: str) -> tuple[str, str]:
    """Normalize an (artist, title) pair for in-batch Last.fm deduplication."""
    return (" ".join(artist.split()).casefold(), " ".join(title.split()).casefold())


class _CoalescingMusicBrainzEnricher:
    """In-batch coalescing wrapper around MusicBrainzEnricher keyed by normalized ISRC."""

    def __init__(self, inner: Any):
        self._inner = inner
        self._inflight: dict[str, asyncio.Task[dict[str, Any] | None]] = {}

    async def query_by_isrc(self, isrc: str) -> dict[str, Any] | None:
        key = _normalize_isrc(isrc)
        task = self._inflight.get(key)
        if task is None:
            task = asyncio.create_task(self._inner.query_by_isrc(key))
            self._inflight[key] = task
        return await asyncio.shield(task)


class _CoalescingLastFmEnricher:
    """In-batch coalescing wrapper around LastFmEnricher keyed by normalized (artist, title)."""

    def __init__(self, inner: Any):
        self._inner = inner
        self._inflight: dict[tuple[str, str], asyncio.Task[dict[str, Any] | None]] = {}

    async def get_track_tags(self, artist: str, track: str) -> dict[str, Any] | None:
        key = _normalize_lastfm_key(artist, track)
        task = self._inflight.get(key)
        if task is None:
            task = asyncio.create_task(self._inner.get_track_tags(artist, track))
            self._inflight[key] = task
        return await asyncio.shield(task)


async def enrich_batch_stream(
    input_stream: TextIO,
    output_stream: TextIO,
    *,
    lastfm_api_key: str | None = None,
    max_concurrency: int = BATCH_MAX_CONCURRENCY,
) -> None:
    """Read NDJSON track objects from input_stream and emit flushed NDJSON results.

    Opens MusicBrainzEnricher and (when configured) LastFmEnricher once for the
    entire stream so aiohttp.ClientSession connections are reused across tracks,
    reads input lines without blocking the asyncio loop, executes tracks under a
    bounded concurrency limit with in-batch lookup coalescing, and serializes
    NDJSON writes to output_stream.
    """
    from services.metadata_enrichment import (
        LastFmEnricher,
        MusicBrainzEnricher,
        enrich_metadata,
    )

    lastfm_key = lastfm_api_key if lastfm_api_key is not None else os.getenv("LASTFM_API_KEY")
    bounded_concurrency = max(1, int(max_concurrency))

    async with AsyncExitStack() as stack:
        raw_mb_enricher = await stack.enter_async_context(MusicBrainzEnricher())
        raw_lastfm_enricher = (
            await stack.enter_async_context(LastFmEnricher(lastfm_key))
            if lastfm_key
            else None
        )
        mb_enricher = _CoalescingMusicBrainzEnricher(raw_mb_enricher)
        lastfm_enricher = (
            _CoalescingLastFmEnricher(raw_lastfm_enricher)
            if raw_lastfm_enricher is not None
            else None
        )

        queue: asyncio.Queue[tuple[str, Any] | None] = asyncio.Queue()
        write_lock = asyncio.Lock()

        async def _emit(payload: dict[str, Any]) -> None:
            async with write_lock:
                write_ndjson_line(output_stream, payload)

        async def _worker() -> None:
            while True:
                entry = await queue.get()
                if entry is None:
                    return
                kind, payload = entry
                if kind == "error":
                    await _emit(payload)
                    continue

                index, title, artist, isrc, album = payload
                try:
                    result = await enrich_metadata(
                        isrc=isrc,
                        artist=artist,
                        title=title,
                        lastfm_api_key=lastfm_key,
                        album=album,
                        mb_enricher=mb_enricher,
                        lastfm_enricher=lastfm_enricher,
                    )
                    data = extract_enriched_metadata(result)
                    await _emit({"index": index, "success": True, "data": data})
                except Exception as exc:
                    await _emit({"index": index, "success": False, "error": str(exc)})

        workers = [asyncio.create_task(_worker()) for _ in range(bounded_concurrency)]

        try:
            while True:
                raw_line = await asyncio.to_thread(input_stream.readline)
                if not raw_line:
                    break
                line = raw_line.strip()
                if not line:
                    continue

                try:
                    item = json.loads(line)
                    if not isinstance(item, dict):
                        raise ValueError("Batch item must be a JSON object")
                except Exception as exc:
                    queue.put_nowait(
                        (
                            "error",
                            {"index": None, "success": False, "error": f"Invalid JSON input: {exc}"},
                        )
                    )
                    continue

                index = item.get("index")
                title = str(item.get("title") or "")
                artist = str(item.get("artist") or "")
                isrc_raw = item.get("isrc")
                isrc = str(isrc_raw).strip() if isrc_raw is not None else None
                if not isrc:
                    isrc = None
                album_raw = item.get("album")
                album = str(album_raw).strip() if album_raw is not None else None
                if not album:
                    album = None

                queue.put_nowait(("track", (index, title, artist, isrc, album)))
        finally:
            for _ in workers:
                queue.put_nowait(None)
            await asyncio.gather(*workers)


def run_enrich_batch(
    input_stream: TextIO | None = None,
    output_stream: TextIO | None = None,
) -> int:
    """Run the streaming enrich-batch subcommand inside a single asyncio loop."""
    for stream in (sys.stdin, sys.stdout, sys.stderr):
        try:
            stream.reconfigure(encoding="utf-8", errors="replace")  # type: ignore[union-attr]
        except (AttributeError, ValueError):
            pass

    asyncio.run(
        enrich_batch_stream(
            input_stream if input_stream is not None else sys.stdin,
            output_stream if output_stream is not None else sys.stdout,
        )
    )
    return 0


def match_track(track: str, artist: str, isrc: str | None = None):
    """Match track to MusicBrainz database."""
    from services.musicbrainz_matcher import MusicBrainzMatcher
    
    matcher = MusicBrainzMatcher(verbose=True)
    
    try:
        result = matcher.enrich_track(
            title=track,
            artist=artist,
            isrc=isrc
        )
        
        if result:
            data = {
                "id": getattr(result, "id", None),
                "title": getattr(result, "title", None),
                "artist": getattr(result, "artist", None),
                "artist_id": getattr(result, "artist_id", None),
                "album": getattr(result, "album", None),
                "album_id": getattr(result, "album_id", None),
                "release_date": getattr(result, "release_date", None),
                "genres": getattr(result, "genres", None),
                "isrc": getattr(result, "isrc", None),
                "duration_ms": getattr(result, "duration_ms", None),
                "score": getattr(result, "score", None),
            }
            data = {k: v for k, v in data.items() if v is not None}
            return data
        else:
            raise BridgeFailure("No match found")
            
    except Exception as e:
        raise BridgeFailure(str(e)) from e


def get_spotify_features(isrc: str):
    """Get Spotify audio features for a track by ISRC."""
    from services.metadata_enrichment import SpotifyEnricher
    
    client_id = os.getenv("SPOTIFY_CLIENT_ID")
    client_secret = os.getenv("SPOTIFY_CLIENT_SECRET")
    
    if not client_id or not client_secret:
        raise BridgeFailure("SPOTIFY_CLIENT_ID and SPOTIFY_CLIENT_SECRET required")
    
    async def _get_features():
        async with SpotifyEnricher(client_id, client_secret) as enricher:
            # First search for track by ISRC
            track_id = await enricher.search_by_isrc(isrc)
            if not track_id:
                return None
            
            # Get audio features
            features = await enricher.get_audio_features(track_id)
            track_info = await enricher.get_track_info(track_id)
            
            return {
                "track_id": track_id,
                "features": features,
                "track_info": track_info,
            }
    
    try:
        result = asyncio.run(_get_features())
        
        if result:
            return result
        else:
            raise BridgeFailure("Track not found on Spotify")
            
    except Exception as e:
        raise BridgeFailure(str(e)) from e


def _build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description="Enrich track metadata")
    subparsers = parser.add_subparsers(dest="command", required=True)

    # Enrich command
    enrich_parser = subparsers.add_parser("enrich", help="Enrich metadata via MusicBrainz/Last.fm")
    enrich_parser.add_argument("track", help="Track title")
    enrich_parser.add_argument("artist", help="Artist name")
    enrich_parser.add_argument("--isrc", help="ISRC code")
    enrich_parser.add_argument("--album", help="Album name")

    # Batch enrich command (NDJSON over stdin/stdout)
    subparsers.add_parser(
        "enrich-batch",
        help="Batch enrich tracks from NDJSON stdin and stream NDJSON results to stdout",
    )

    # Match command
    match_parser = subparsers.add_parser("match", help="Match to MusicBrainz")
    match_parser.add_argument("track", help="Track title")
    match_parser.add_argument("artist", help="Artist name")
    match_parser.add_argument("--isrc", help="ISRC code")

    # Features command
    features_parser = subparsers.add_parser("features", help="Get Spotify audio features")
    features_parser.add_argument("isrc", help="ISRC code")

    return parser


def main(argv: list[str] | None = None):
    parser = _build_parser()
    raw = list(sys.argv[1:] if argv is None else argv)
    args = parser.parse_args(raw)
    if args.command == "enrich-batch":
        return run_enrich_batch()
    return run(_handle, parse=lambda _raw: args, argv=raw)


def _handle(args):
    if args.command == "enrich":
        return enrich_track(args.track, args.artist, args.isrc, args.album)
    if args.command == "match":
        return match_track(args.track, args.artist, args.isrc)
    if args.command == "features":
        return get_spotify_features(args.isrc)
    raise BridgeFailure(f"Unknown command: {args.command}")


if __name__ == "__main__":
    sys.exit(main())
