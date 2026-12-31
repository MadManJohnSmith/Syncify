"""
Metadata enrichment services for gathering additional metadata from external sources.
"""
import aiohttp
import asyncio
from datetime import UTC, datetime
from email.utils import parsedate_to_datetime
import re
import unicodedata
from typing import Any
from dataclasses import dataclass
import logging


# MusicBrainz public API rate limit: at most 1 request per 1.1 seconds.
MUSICBRAINZ_MIN_REQUEST_INTERVAL = 1.1
MUSICBRAINZ_MAX_RETRIES = 3
MUSICBRAINZ_BASE_BACKOFF = 1.0

# Last.fm API rate limit: at most 5 requests per second.
LASTFM_MIN_REQUEST_INTERVAL = 0.2

# Categorization keywords for Last.fm tags (hoisted to module level to avoid per-call rebuilds).
LASTFM_MOOD_KEYWORDS: tuple[str, ...] = (
    # Basic emotions
    'happy', 'sad', 'melancholic', 'cheerful', 'joyful', 'depressing', 'somber',
    'emotional', 'sentimental', 'nostalgic', 'bittersweet', 'hopeful', 'optimistic',
    'pessimistic', 'anxious', 'lonely', 'melancholy', 'euphoric', 'blissful',
    # Energy levels
    'energetic', 'upbeat', 'lively', 'dynamic', 'powerful', 'explosive', 'intense',
    'aggressive', 'angry', 'furious', 'rage', 'violent', 'brutal', 'fierce',
    'calm', 'peaceful', 'serene', 'tranquil', 'soothing', 'gentle', 'soft',
    'relaxing', 'mellow', 'laid-back', 'easygoing', 'smooth', 'chill',
    # Atmosphere
    'dark', 'gloomy', 'mysterious', 'haunting', 'eerie', 'ominous', 'sinister',
    'bright', 'uplifting', 'inspiring', 'motivating', 'empowering', 'triumphant',
    'dreamy', 'ethereal', 'atmospheric', 'ambient', 'hypnotic', 'trippy',
    'romantic', 'sensual', 'sexy', 'passionate', 'tender', 'loving', 'intimate',
    'epic', 'dramatic', 'cinematic', 'majestic', 'grandiose', 'theatrical',
    'fun', 'playful', 'silly', 'quirky', 'humorous', 'lighthearted', 'carefree',
    'introspective', 'contemplative', 'meditative', 'reflective', 'thoughtful',
    'rebellious', 'defiant', 'provocative', 'edgy', 'raw', 'gritty',
)

LASTFM_OCCASION_KEYWORDS: tuple[str, ...] = (
    # Activities
    'party', 'partying', 'clubbing', 'rave', 'festival', 'celebration', 'dancing',
    'workout', 'exercise', 'running', 'jogging', 'gym', 'cardio', 'training',
    'driving', 'road trip', 'cruising', 'commute', 'travel', 'journey',
    'study', 'studying', 'focus', 'concentration', 'work', 'working', 'productive',
    'sleep', 'sleeping', 'bedtime', 'insomnia', 'lullaby', 'rest',
    'chill', 'chilling', 'hanging out', 'relax', 'relaxing', 'lounge', 'unwind',
    'cooking', 'dinner', 'breakfast', 'brunch', 'dining',
    'shower', 'bath', 'getting ready', 'makeup',
    'gaming', 'video games', 'reading', 'writing',
    # Times of day
    'morning', 'wake up', 'sunrise', 'dawn', 'breakfast time',
    'afternoon', 'midday', 'lunch', 'daytime',
    'evening', 'sunset', 'dusk', 'dinner time',
    'night', 'nighttime', 'late night', 'midnight', 'nocturnal',
    # Seasons & weather
    'summer', 'beach', 'sunshine', 'tropical', 'hot',
    'winter', 'cold', 'snow', 'christmas', 'holiday',
    'spring', 'autumn', 'fall', 'rainy', 'rain',
    # Social contexts
    'romantic', 'date night', 'wedding', 'love', 'romance',
    'sad', 'breakup', 'heartbreak', 'crying', 'grief',
    'meditation', 'yoga', 'spa', 'massage', 'zen',
    'background', 'ambient', 'background music', 'instrumental',
    # Special occasions
    'halloween', 'spooky', 'scary', 'horror',
    'birthday', 'anniversary', 'graduation', 'farewell',
)


class _AsyncRatePacer:
    """Async monotonic rate pacer enforcing a minimum interval between requests."""

    def __init__(self, min_interval: float):
        self.min_interval = max(0.0, float(min_interval))
        self._lock: asyncio.Lock | None = None
        self._next_allowed: float = 0.0

    async def wait(self) -> None:
        if self.min_interval <= 0.0:
            return
        if self._lock is None:
            self._lock = asyncio.Lock()
        async with self._lock:
            loop = asyncio.get_running_loop()
            now = loop.time()
            if now < self._next_allowed:
                await asyncio.sleep(self._next_allowed - now)
                now = loop.time()
            self._next_allowed = now + self.min_interval


def _parse_retry_after(header_value: str | None) -> float | None:
    """Parse an HTTP Retry-After header (seconds or RFC 7231 date) into seconds."""
    if header_value is None:
        return None
    raw = str(header_value).strip()
    if not raw:
        return None
    try:
        return max(0.0, float(raw))
    except ValueError:
        pass
    try:
        retry_dt = parsedate_to_datetime(raw)
        if retry_dt.tzinfo is None:
            retry_dt = retry_dt.replace(tzinfo=UTC)
        delta = (retry_dt - datetime.now(UTC)).total_seconds()
        return max(0.0, delta)
    except (TypeError, ValueError, OverflowError):
        return None


@dataclass
class EnrichedMetadata:
    """Additional metadata from external sources."""
    # MusicBrainz data
    language: str | None = None
    country: str | None = None
    recording_location: str | None = None
    musicbrainz_recording_id: str | None = None
    musicbrainz_release_id: str | None = None
    
    # Last.fm data
    mood_tags: list[str] | None = None
    occasion_tags: list[str] | None = None
    style_tags: list[str] | None = None
    lastfm_tags: list[str] | None = None
    
    # Spotify data
    bpm: float | None = None
    key: str | None = None
    musical_key: int | None = None
    mode: int | None = None  # 0 = minor, 1 = major
    time_signature: int | None = None
    energy: float | None = None
    danceability: float | None = None
    valence: float | None = None  # musical positiveness
    acousticness: float | None = None
    instrumentalness: float | None = None
    speechiness: float | None = None
    liveness: float | None = None
    loudness: float | None = None
    spotify_popularity: int | None = None


class MusicBrainzEnricher:
    """Enrich metadata using MusicBrainz API."""
    
    BASE_URL = "https://musicbrainz.org/ws/2"
    
    def __init__(
        self,
        app_name: str = "Syncify",
        app_version: str = "1.0",
        contact: str = "",
        *,
        min_request_interval: float = MUSICBRAINZ_MIN_REQUEST_INTERVAL,
        max_retries: int = MUSICBRAINZ_MAX_RETRIES,
        base_backoff: float = MUSICBRAINZ_BASE_BACKOFF,
    ):
        self.logger = logging.getLogger(__name__)
        self.headers = {
            "User-Agent": f"{app_name}/{app_version} ( {contact} )"
        }
        self.session: aiohttp.ClientSession | None = None
        self.max_retries = max(0, int(max_retries))
        self.base_backoff = max(0.0, float(base_backoff))
        self._rate_pacer = _AsyncRatePacer(min_request_interval)
    
    async def __aenter__(self):
        self.session = aiohttp.ClientSession(headers=self.headers)
        return self
    
    async def __aexit__(self, exc_type, exc_val, exc_tb):
        if self.session:
            await self.session.close()
    
    async def query_by_isrc(self, isrc: str) -> dict[str, Any] | None:
        """Query MusicBrainz by ISRC code with rate pacing and bounded HTTP 503 retry."""
        if not self.session:
            self.session = aiohttp.ClientSession(headers=self.headers)
        
        try:
            params = {
                "query": f"isrc:{isrc}",
                "fmt": "json"
            }
            
            for attempt in range(self.max_retries + 1):
                await self._rate_pacer.wait()
                async with self.session.get(
                    f"{self.BASE_URL}/recording",
                    params=params,
                    timeout=aiohttp.ClientTimeout(total=10)
                ) as response:
                    if response.status == 200:
                        data = await response.json()
                        recordings = data.get('recordings', [])
                        if not recordings:
                            return None
                        recording = recordings[0]  # Take first match
                        
                        # Get additional release information
                        recording_id = recording.get('id')
                        releases = recording.get('releases', [])
                        
                        result = {
                            'recording_id': recording_id,
                            'title': recording.get('title'),
                            'length': recording.get('length'),
                            'releases': []
                        }
                        
                        # Extract data from releases
                        for release in releases:
                            release_info = {
                                'id': release.get('id'),
                                'title': release.get('title'),
                                'country': release.get('country'),
                                'date': release.get('date'),
                                'status': release.get('status')
                            }
                            
                            # Get text representation (language)
                            text_rep = release.get('text-representation', {})
                            if text_rep:
                                release_info['language'] = text_rep.get('language')
                                release_info['script'] = text_rep.get('script')
                            
                            result['releases'].append(release_info)
                        
                        return result
                    
                    elif response.status == 503:
                        if attempt >= self.max_retries:
                            self.logger.warning(
                                "MusicBrainz rate limit persisted after %d retries for ISRC %s",
                                self.max_retries,
                                isrc,
                            )
                            return None
                        headers = getattr(response, "headers", None) or {}
                        retry_after_raw = headers.get("Retry-After")
                        if retry_after_raw is None:
                            retry_after_raw = headers.get("retry-after")
                        retry_after = _parse_retry_after(retry_after_raw)
                        backoff = self.base_backoff * (2 ** attempt)
                        delay = retry_after if retry_after is not None else backoff
                        self.logger.warning(
                            "MusicBrainz rate limit hit (HTTP 503), retrying in %.2fs (attempt %d/%d)...",
                            delay,
                            attempt + 1,
                            self.max_retries,
                        )
                        await asyncio.sleep(delay)
                        continue
                    else:
                        self.logger.warning(f"MusicBrainz query failed: HTTP {response.status}")
                        return None
            return None
                    
        except TimeoutError:
            self.logger.warning("MusicBrainz query timeout")
            return None
        except Exception as e:
            self.logger.error(f"MusicBrainz query error: {e}")
            return None
    
    async def get_recording_details(self, recording_id: str) -> dict[str, Any] | None:
        """Get detailed recording information including relationships."""
        if not self.session:
            self.session = aiohttp.ClientSession(headers=self.headers)
        
        try:
            params = {
                "inc": "artist-credits+releases+recordings+tags",
                "fmt": "json"
            }
            
            await self._rate_pacer.wait()
            async with self.session.get(
                f"{self.BASE_URL}/recording/{recording_id}",
                params=params,
                timeout=aiohttp.ClientTimeout(total=10)
            ) as response:
                if response.status == 200:
                    return await response.json()
                elif response.status == 503:
                    await asyncio.sleep(1)
                    return None
                else:
                    return None
                    
        except Exception as e:
            self.logger.error(f"MusicBrainz recording details error: {e}")
            return None


class LastFmEnricher:
    """Enrich metadata using Last.fm API."""
    
    BASE_URL = "https://ws.audioscrobbler.com/2.0/"
    
    def __init__(
        self,
        api_key: str,
        *,
        min_request_interval: float = LASTFM_MIN_REQUEST_INTERVAL,
    ):
        self.api_key = api_key
        self.logger = logging.getLogger(__name__)
        self.session: aiohttp.ClientSession | None = None
        self._rate_pacer = _AsyncRatePacer(min_request_interval)
    
    async def __aenter__(self):
        self.session = aiohttp.ClientSession()
        return self
    
    async def __aexit__(self, exc_type, exc_val, exc_tb):
        if self.session:
            await self.session.close()
    
    async def get_track_tags(self, artist: str, track: str) -> dict[str, Any] | None:
        """Get track tags from Last.fm."""
        if not self.session:
            self.session = aiohttp.ClientSession()
        
        try:
            params = {
                "method": "track.getTopTags",
                "artist": artist,
                "track": track,
                "api_key": self.api_key,
                "format": "json"
            }
            
            self.logger.debug(f"Querying Last.fm for: {artist} - {track}")
            
            await self._rate_pacer.wait()
            async with self.session.get(
                self.BASE_URL,
                params=params,
                timeout=aiohttp.ClientTimeout(total=10)
            ) as response:
                if response.status == 200:
                    data = await response.json()
                    self.logger.debug(f"Last.fm response: {data}")
                    tags = data.get('toptags', {}).get('tag', [])
                    
                    mood_tags = []
                    occasion_tags = []
                    style_tags = []
                    all_tags = []
                    
                    for tag_obj in tags:
                        if isinstance(tag_obj, dict):
                            tag_name = tag_obj.get('name', '').lower()
                            all_tags.append(tag_name)
                            
                            if any(keyword in tag_name for keyword in LASTFM_MOOD_KEYWORDS):
                                mood_tags.append(tag_name)
                            elif any(keyword in tag_name for keyword in LASTFM_OCCASION_KEYWORDS):
                                occasion_tags.append(tag_name)
                            else:
                                style_tags.append(tag_name)
                    
                    return {
                        'mood': mood_tags,
                        'occasion': occasion_tags,
                        'style': style_tags,
                        'all': all_tags
                    }
                else:
                    self.logger.warning(f"Last.fm query failed: HTTP {response.status}")
                    return None
                    
        except TimeoutError:
            self.logger.warning("Last.fm query timeout")
            return None
        except Exception as e:
            self.logger.error(f"Last.fm query error: {e}")
            return None


class SpotifyEnricher:
    """Enrich metadata using Spotify Web API."""
    
    BASE_URL = "https://api.spotify.com/v1"
    AUTH_URL = "https://accounts.spotify.com/api/token"
    
    def __init__(self, client_id: str, client_secret: str):
        self.client_id = client_id
        self.client_secret = client_secret
        self.logger = logging.getLogger(__name__)
        self.session: aiohttp.ClientSession | None = None
        self.access_token: str | None = None
    
    async def __aenter__(self):
        self.session = aiohttp.ClientSession()
        await self.authenticate()
        return self
    
    async def __aexit__(self, exc_type, exc_val, exc_tb):
        if self.session:
            await self.session.close()
    
    async def authenticate(self):
        """Get access token using client credentials flow."""
        if not self.session:
            self.session = aiohttp.ClientSession()
        
        try:
            import base64
            
            auth_str = f"{self.client_id}:{self.client_secret}"
            auth_bytes = auth_str.encode('ascii')
            auth_b64 = base64.b64encode(auth_bytes).decode('ascii')
            
            headers = {
                "Authorization": f"Basic {auth_b64}",
                "Content-Type": "application/x-www-form-urlencoded"
            }
            
            data = {"grant_type": "client_credentials"}
            
            async with self.session.post(
                self.AUTH_URL,
                headers=headers,
                data=data,
                timeout=aiohttp.ClientTimeout(total=10)
            ) as response:
                if response.status == 200:
                    result = await response.json()
                    self.access_token = result.get('access_token')
                    return True
                else:
                    self.logger.error(f"Spotify auth failed: HTTP {response.status}")
                    return False
                    
        except Exception as e:
            self.logger.error(f"Spotify authentication error: {e}")
            return False
    
    async def search_by_isrc(self, isrc: str) -> str | None:
        """Search for track by ISRC and return Spotify track ID."""
        if not self.access_token:
            await self.authenticate()
        
        if not self.access_token:
            self.logger.error("No Spotify access token available")
            return None
        
        try:
            headers = {"Authorization": f"Bearer {self.access_token}"}
            params = {
                "q": f"isrc:{isrc}",
                "type": "track",
                "limit": 1
            }
            
            self.logger.debug(f"Searching Spotify for ISRC: {isrc}")
            
            async with self.session.get(
                f"{self.BASE_URL}/search",
                headers=headers,
                params=params,
                timeout=aiohttp.ClientTimeout(total=10)
            ) as response:
                if response.status == 200:
                    data = await response.json()
                    self.logger.debug(f"Spotify search response: {data}")
                    tracks = data.get('tracks', {}).get('items', [])
                    if tracks:
                        self.logger.info(f"Found Spotify track: {tracks[0]['id']}")
                        return tracks[0]['id']
                    else:
                        self.logger.warning(f"No Spotify track found for ISRC: {isrc}")
                    return None
                elif response.status == 401:
                    # Token expired, re-authenticate
                    self.logger.info("Spotify token expired, re-authenticating")
                    await self.authenticate()
                    return await self.search_by_isrc(isrc)
                else:
                    self.logger.warning(f"Spotify search failed: HTTP {response.status}")
                    return None
                    
        except Exception as e:
            self.logger.error(f"Spotify search error: {e}")
            return None
    
    async def get_audio_features(self, track_id: str) -> dict[str, Any] | None:
        """Get audio features for a track."""
        if not self.access_token:
            await self.authenticate()
        
        if not self.access_token:
            return None
        
        try:
            headers = {"Authorization": f"Bearer {self.access_token}"}
            
            self.logger.debug(f"Getting audio features for track: {track_id}")
            
            async with self.session.get(
                f"{self.BASE_URL}/audio-features/{track_id}",
                headers=headers,
                timeout=aiohttp.ClientTimeout(total=10)
            ) as response:
                if response.status == 200:
                    data = await response.json()
                    self.logger.debug(f"Audio features response: {data}")
                    return data
                elif response.status == 401:
                    self.logger.info("Audio features: Token expired, re-authenticating")
                    await self.authenticate()
                    return await self.get_audio_features(track_id)
                else:
                    self.logger.warning(f"Audio features failed: HTTP {response.status}")
                    return None
                    
        except Exception as e:
            self.logger.error(f"Spotify audio features error: {e}")
            return None
    
    async def get_track_info(self, track_id: str) -> dict[str, Any] | None:
        """Get track information including popularity."""
        if not self.access_token:
            await self.authenticate()
        
        if not self.access_token:
            return None
        
        try:
            headers = {"Authorization": f"Bearer {self.access_token}"}
            
            self.logger.debug(f"Getting track info for: {track_id}")
            
            async with self.session.get(
                f"{self.BASE_URL}/tracks/{track_id}",
                headers=headers,
                timeout=aiohttp.ClientTimeout(total=10)
            ) as response:
                if response.status == 200:
                    data = await response.json()
                    self.logger.debug(f"Track info response: {data.get('name')} - popularity: {data.get('popularity')}")
                    return data
                elif response.status == 401:
                    self.logger.info("Track info: Token expired, re-authenticating")
                    await self.authenticate()
                    return await self.get_track_info(track_id)
                else:
                    self.logger.warning(f"Track info failed: HTTP {response.status}")
                    return None
                    
        except Exception as e:
            self.logger.error(f"Spotify track info error: {e}")
            return None


def normalize_album_title(value: str | None) -> str:
    """Normalize an album title for comparison (case/diacritics-free, collapsed whitespace)."""
    if not value:
        return ""
    decomposed = unicodedata.normalize("NFKD", str(value))
    stripped = "".join(ch for ch in decomposed if not unicodedata.combining(ch))
    return re.sub(r"\s+", " ", stripped.strip().casefold())


def select_release_for_album(
    releases: list[dict[str, Any]],
    album: str | None = None,
) -> dict[str, Any] | None:
    """
    Pick the MusicBrainz release that corresponds to `album`.

    A recording usually maps to several releases (different editions, remasters,
    regional pressings). Taking `releases[0]` blindly picks an arbitrary edition,
    so the album title is used to disambiguate. Falls back to the first release
    when there is no album context or no title matches.
    """
    if not releases:
        return None

    target = normalize_album_title(album)
    if not target:
        return releases[0]

    for release in releases:
        if normalize_album_title(release.get('title')) == target:
            return release

    # Relaxed pass: tolerate "Album (Deluxe Edition)" / "Album - Remastered" variants.
    for release in releases:
        title = normalize_album_title(release.get('title'))
        if title and (title in target or target in title):
            return release

    return releases[0]


async def enrich_metadata(
    isrc: str | None,
    artist: str,
    title: str,
    lastfm_api_key: str | None = None,
    album: str | None = None,
    *,
    mb_enricher: MusicBrainzEnricher | None = None,
    lastfm_enricher: LastFmEnricher | None = None,
) -> EnrichedMetadata:
    """
    Enrich metadata using MusicBrainz and Last.fm.

    Args:
        isrc: ISRC code for the track
        artist: Artist name
        title: Track title
        lastfm_api_key: Last.fm API key (optional)
        album: Album name (optional); selects the MusicBrainz release whose title
            matches it instead of blindly taking the first one returned by the
            ISRC search.
        mb_enricher: Optional already-entered MusicBrainzEnricher to reuse across
            a batch without recreating its aiohttp.ClientSession.
        lastfm_enricher: Optional already-entered LastFmEnricher to reuse across
            a batch without recreating its aiohttp.ClientSession.

    Returns:
        EnrichedMetadata object with additional metadata
    """
    enriched = EnrichedMetadata()

    async def _fetch_musicbrainz() -> dict[str, Any] | None:
        if not isrc:
            return None
        if mb_enricher is not None:
            return await mb_enricher.query_by_isrc(isrc)
        async with MusicBrainzEnricher() as mb:
            return await mb.query_by_isrc(isrc)

    async def _fetch_lastfm() -> dict[str, Any] | None:
        if lastfm_enricher is None and not lastfm_api_key:
            return None
        if lastfm_enricher is not None:
            return await lastfm_enricher.get_track_tags(artist, title)
        assert lastfm_api_key is not None
        async with LastFmEnricher(lastfm_api_key) as lastfm:
            return await lastfm.get_track_tags(artist, title)

    mb_result, lastfm_result = await asyncio.gather(
        _fetch_musicbrainz(),
        _fetch_lastfm(),
        return_exceptions=True,
    )

    if isinstance(mb_result, BaseException):
        if isinstance(mb_result, Exception):
            logging.error(f"MusicBrainz enrichment failed: {mb_result}")
        else:
            raise mb_result
    elif mb_result:
        enriched.musicbrainz_recording_id = mb_result.get('recording_id')

        # Language and country come from the release that matches the
        # album the user actually has (not an arbitrary edition).
        release = select_release_for_album(mb_result.get('releases', []), album)
        if release:
            enriched.country = release.get('country')
            enriched.language = release.get('language')
            enriched.musicbrainz_release_id = release.get('id')

    if isinstance(lastfm_result, BaseException):
        if isinstance(lastfm_result, Exception):
            logging.error(f"Last.fm enrichment failed: {lastfm_result}")
        else:
            raise lastfm_result
    elif lastfm_result:
        enriched.mood_tags = lastfm_result.get('mood', [])
        enriched.occasion_tags = lastfm_result.get('occasion', [])
        enriched.style_tags = lastfm_result.get('style', [])
        enriched.lastfm_tags = lastfm_result.get('all', [])

    return enriched
