"""
AcoustID Matcher - Audio fingerprinting for track identification.

Uses Chromaprint fingerprints to identify tracks without metadata.
"""

import os
import subprocess
import shutil
import sys
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor, as_completed
from dataclasses import dataclass
from pathlib import Path

try:
    import acoustid  # noqa: F401 -- sondea que pyacoustid esta instalado (ACOUSTID_AVAILABLE)
    ACOUSTID_AVAILABLE = True
except ImportError:
    ACOUSTID_AVAILABLE = False


class AcoustIDNotConfiguredError(RuntimeError):
    """Raised when a lookup is attempted without `ACOUSTID_API_KEY`.

    Without this distinction the bridge translated "missing credential" into an
    empty list and displayed it as `No matches found`, which pushed the user
    to retry a command that could never work.
    """


# Mensaje único para la credencial ausente: corto y con el sitio donde se
# configura, como el de Last.fm. La UI lo pinta tal cual (issue #566).
ACOUSTID_API_KEY_MISSING_MESSAGE = (
    "AcoustID API key no configurada — define ACOUSTID_API_KEY en las variables "
    "de entorno del sistema (o en .env en desarrollo)"
)


@dataclass
class AcoustIDResult:
    """Result from AcoustID lookup."""
    acoustid: str
    score: float
    recording_id: str | None = None
    title: str | None = None
    artist: str | None = None
    # MusicBrainz Artist ID (MBID) of the matched artist. The AcoustID web service
    # returns artist objects whose `id` IS the MusicBrainz artist MBID; it is what
    # Syncify writes into MUSICBRAINZ_ARTISTID for discography navigation / radio.
    artist_mbid: str | None = None
    album: str | None = None
    duration: int | None = None


class AcoustIDMatcher:
    """Identify tracks using audio fingerprinting."""
    
    DEFAULT_API_URL = "https://api.acoustid.org/v2/lookup"
    DUPLICATES_MIN_WORKERS = 2
    DUPLICATES_MAX_WORKERS = 4

    def __init__(
        self,
        api_key: str | None = None,
        fpcalc_path: str | None = None,
        verbose: bool = False,
        api_url: str | None = None,
    ):
        """Initialize the matcher.
        
        Args:
            api_key: AcoustID API key. If None, reads from ACOUSTID_API_KEY env var.
            fpcalc_path: Path to fpcalc binary. If None, searches PATH.
            verbose: Print progress information.
            api_url: Optional override for the AcoustID lookup endpoint URL.
        """
        raw_key = api_key if api_key is not None else self._get_api_key()
        self.api_key = raw_key.strip() if isinstance(raw_key, str) and raw_key.strip() else None
        self.fpcalc_path = fpcalc_path or self._find_fpcalc()
        self.verbose = verbose
        self.api_url = (
            api_url
            or (os.getenv("ACOUSTID_API_URL") or "").strip()
            or self.DEFAULT_API_URL
        )
        self._session = None
        
        if not ACOUSTID_AVAILABLE:
            self._log("Warning: acoustid not installed. Run: pip install pyacoustid")

    def _get_session(self):
        """Return a lazily initialized shared requests.Session for connection pooling."""
        if self._session is None:
            import requests

            self._session = requests.Session()
        return self._session

    def close(self) -> None:
        """Close the shared HTTP session if open."""
        if self._session is not None:
            self._session.close()
            self._session = None

    def __enter__(self) -> "AcoustIDMatcher":
        return self

    def __exit__(self, *exc_info) -> bool:
        self.close()
        return False
    
    def _log(self, message: str):
        if self.verbose:
            # stderr, not stdout: the bridge serializes a single JSON object
            # from stdout, and any warning printed before it made it fail to
            # deserialize (`scripts/commands/tools.rs` deserializes the whole
            # output).
            print(f"[AcoustID] {message}", file=sys.stderr, flush=True)
    
    def _get_api_key(self) -> str | None:
        """Get API key from environment variable ACOUSTID_API_KEY or None."""
        key = os.getenv("ACOUSTID_API_KEY")
        if key and key.strip():
            return key.strip()
        return None
    
    def _find_fpcalc(self) -> str:
        """Find fpcalc binary."""
        # Explicit override (the app injects FPCALC_PATH for bundled tools;
        # pyacoustid also honors FPCALC at call time)
        env_fpcalc = os.getenv("FPCALC_PATH")
        if env_fpcalc and Path(env_fpcalc).exists():
            return env_fpcalc

        # Check bundled locations
        bundled_paths = [
            Path(__file__).parent.parent / "bin" / "fpcalc.exe",  # Windows
            Path(__file__).parent.parent / "bin" / "fpcalc",      # Linux/Mac
        ]

        for path in bundled_paths:
            if path.exists():
                return str(path)

        # Check system PATH
        fpcalc = shutil.which("fpcalc")
        if fpcalc:
            return fpcalc

        return "fpcalc"
    
    def is_available(self) -> bool:
        """Check if fpcalc is available."""
        try:
            result = subprocess.run(
                [self.fpcalc_path, "-v"],
                capture_output=True,
                timeout=5
            )
            return result.returncode == 0
        except:
            return False
    
    def get_fingerprint(self, audio_path: Path) -> tuple[int, str] | None:
        """Generate fingerprint for an audio file.
        
        Returns:
            (duration, fingerprint) or None on error
        """
        resolved = Path(audio_path).resolve()
        if not resolved.exists():
            self._log(f"File not found: {audio_path}")
            return None
        
        try:
            result = subprocess.run(
                [self.fpcalc_path, "--", str(resolved)],
                capture_output=True,
                text=True,
                timeout=60
            )
            
            if result.returncode != 0:
                self._log(f"fpcalc error: {result.stderr}")
                return None
            
            # Parse output
            duration = None
            fingerprint = None
            for line in result.stdout.strip().split("\n"):
                if line.startswith("DURATION="):
                    duration = int(line.split("=")[1])
                elif line.startswith("FINGERPRINT="):
                    fingerprint = line.split("=")[1]
            
            if duration and fingerprint:
                self._log(f"Generated fingerprint ({duration}s)")
                return (duration, fingerprint)
            
            return None
            
        except subprocess.TimeoutExpired:
            self._log("Fingerprint generation timed out")
            return None
        except Exception as e:
            self._log(f"Error: {e}")
            return None
    
    def identify(self, audio_path: Path) -> list[AcoustIDResult]:
        """Identify a track using its audio fingerprint.

        Fingerprints the file with fpcalc and delegates to
        :meth:`identify_with_fingerprint`, the only lookup path that resolves
        AcoustID ids and MusicBrainz artist MBIDs (the pyacoustid `match()`
        helper yields no AcoustID id and no artist MBID).

        Returns list of possible matches sorted by score.
        """
        if not ACOUSTID_AVAILABLE:
            self._log("acoustid library not available")
            return []

        if not self.api_key:
            raise AcoustIDNotConfiguredError(ACOUSTID_API_KEY_MISSING_MESSAGE)

        self._log(f"Identifying: {audio_path.name}")

        fingerprint = self.get_fingerprint(audio_path)
        if fingerprint is None:
            self._log("Fingerprint generation failed")
            return []

        duration, fingerprint_data = fingerprint
        matches = self.identify_with_fingerprint(duration, fingerprint_data)

        self._log(f"Found {len(matches)} matches")
        return matches
    
    def identify_with_fingerprint(
        self,
        duration: int,
        fingerprint: str
    ) -> list[AcoustIDResult]:
        """Identify using pre-computed fingerprint."""
        if not ACOUSTID_AVAILABLE:
            return []
        
        if not self.api_key:
            raise AcoustIDNotConfiguredError(ACOUSTID_API_KEY_MISSING_MESSAGE)

        try:
            import urllib.parse

            # Chromaprint fingerprints are base64 (they contain '+', '/' and '='),
            # so they must be percent-encoded: raw '+' in a query string reaches the
            # API as a space and the lookup resolves to nothing.
            query = urllib.parse.urlencode({
                "client": self.api_key,
                "duration": duration,
                "fingerprint": fingerprint,
                "meta": "recordings",
            })
            url = f"{self.api_url}?{query}"

            session = self._get_session()
            response = session.get(url, timeout=30)
            response.raise_for_status()
            data = response.json()
            
            if data.get("status") != "ok":
                self._log(f"API error: {data.get('error', {}).get('message')}")
                return []
            
            matches = []
            for result in data.get("results", []):
                acoustid_id = result.get("id", "")
                score = result.get("score", 0)

                for recording in result.get("recordings", []):
                    artists = recording.get("artists", [])
                    artist = artists[0].get("name", "") if artists else ""
                    # Artist MBID: AcoustID artist objects are keyed by MusicBrainz id.
                    artist_mbid = artists[0].get("id") if artists else None

                    matches.append(AcoustIDResult(
                        acoustid=acoustid_id,
                        score=score,
                        recording_id=recording.get("id"),
                        title=recording.get("title"),
                        artist=artist,
                        artist_mbid=artist_mbid,
                        duration=recording.get("duration")
                    ))
            
            return sorted(matches, key=lambda x: x.score, reverse=True)
            
        except Exception as e:
            # requests puts the URL, API key included, in its error text.
            status = getattr(getattr(e, "response", None), "status_code", None)
            self._log(f"Lookup failed: {type(e).__name__}" + (f" (HTTP {status})" if status else ""))
            return []
    
    def _fingerprint_for_duplicates(self, path: Path) -> str | None:
        """Compute the 100-char Chromaprint prefix for duplicate grouping."""
        try:
            result = self.get_fingerprint(path)
        except Exception as exc:
            self._log(f"Skipping unreadable file {path}: {exc}")
            return None
        if not result:
            return None
        _duration, fp = result
        return fp[:100] if len(fp) > 100 else fp

    def find_duplicates(
        self,
        audio_paths: list[Path],
        *,
        max_workers: int | None = None,
        progress_callback: Callable[[int, int, Path], None] | None = None,
    ) -> dict[str, list[Path]]:
        """Find duplicate audio files based on fingerprints.

        Runs fpcalc fingerprinting concurrently across a bounded thread pool
        while preserving exact serial grouping and file order semantics.

        Returns dict mapping fingerprint prefix to list of files with that fingerprint.
        """
        total = len(audio_paths)
        if total == 0:
            return {}

        if max_workers is None:
            default_workers = os.cpu_count() or self.DUPLICATES_MIN_WORKERS
            worker_count = max(
                self.DUPLICATES_MIN_WORKERS,
                min(self.DUPLICATES_MAX_WORKERS, default_workers),
            )
        else:
            worker_count = max(1, min(self.DUPLICATES_MAX_WORKERS, int(max_workers)))
        worker_count = min(worker_count, total)

        fp_keys: list[str | None] = [None] * total

        if worker_count == 1:
            for idx, path in enumerate(audio_paths):
                fp_keys[idx] = self._fingerprint_for_duplicates(path)
                if progress_callback is not None:
                    progress_callback(idx + 1, total, path)
        else:
            completed = 0
            with ThreadPoolExecutor(max_workers=worker_count) as executor:
                future_to_item = {
                    executor.submit(self._fingerprint_for_duplicates, path): (idx, path)
                    for idx, path in enumerate(audio_paths)
                }
                for future in as_completed(future_to_item):
                    idx, path = future_to_item[future]
                    try:
                        fp_keys[idx] = future.result()
                    except Exception as exc:
                        self._log(f"Skipping unreadable file {path}: {exc}")
                        fp_keys[idx] = None
                    completed += 1
                    if progress_callback is not None:
                        progress_callback(completed, total, path)

        fingerprints: dict[str, list[Path]] = {}
        for path, fp_key in zip(audio_paths, fp_keys):
            if fp_key:
                if fp_key not in fingerprints:
                    fingerprints[fp_key] = []
                fingerprints[fp_key].append(path)

        # Return only duplicates
        return {fp: paths for fp, paths in fingerprints.items() if len(paths) > 1}


# Convenience function
def get_acoustid_matcher(verbose: bool = False) -> AcoustIDMatcher:
    """Get an AcoustIDMatcher instance."""
    return AcoustIDMatcher(verbose=verbose)


if __name__ == "__main__":
    import sys
    
    matcher = AcoustIDMatcher(verbose=True)
    print(f"fpcalc available: {matcher.is_available()}")
    
    if len(sys.argv) > 1:
        path = Path(sys.argv[1])
        results = matcher.identify(path)
        for r in results[:3]:
            print(f"Match ({r.score:.0%}): {r.title} by {r.artist}")
