"""
Metadata enrichment services for gathering additional metadata from external sources.
"""
import aiohttp
import asyncio
import re
import unicodedata
from typing import Any
from dataclasses import dataclass
import logging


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
    
    def __init__(self, app_name: str = "Syncify", app_version: str = "1.0", contact: str = ""):
        self.logger = logging.getLogger(__name__)
        self.headers = {
            "User-Agent": f"{app_name}/{app_version} ( {contact} )"
        }
        self.session: aiohttp.ClientSession | None = None
    
    async def __aenter__(self):
        self.session = aiohttp.ClientSession(headers=self.headers)
        return self
    
    async def __aexit__(self, exc_type, exc_val, exc_tb):
        if self.session:
            await self.session.close()
    
    async def query_by_isrc(self, isrc: str) -> dict[str, Any] | None:
        """Query MusicBrainz by ISRC code."""
        if not self.session:
            self.session = aiohttp.ClientSession(headers=self.headers)
        
        try:
            params = {
                "query": f"isrc:{isrc}",
                "fmt": "json"
            }
            
            async with self.session.get(
                f"{self.BASE_URL}/recording",
                params=params,
                timeout=aiohttp.ClientTimeout(total=10)
            ) as response:
                if response.status == 200:
                    data = await response.json()
                    recordings = data.get('recordings', [])
                    if recordings:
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
                    self.logger.warning("MusicBrainz rate limit hit, waiting...")
                    await asyncio.sleep(1)
                    return None
                else:
                    self.logger.warning(f"MusicBrainz query failed: HTTP {response.status}")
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
    
    def __init__(self, api_key: str):
        self.api_key = api_key
        self.logger = logging.getLogger(__name__)
        self.session: aiohttp.ClientSession | None = None
    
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
            
            async with self.session.get(
                self.BASE_URL,
                params=params,
                timeout=aiohttp.ClientTimeout(total=10)
            ) as response:
                if response.status == 200:
                    data = await response.json()
                    self.logger.debug(f"Last.fm response: {data}")
                    tags = data.get('toptags', {}).get('tag', [])
                    
                    # Categorize tags - Expanded mood and occasion keywords
                    mood_keywords = [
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
                        'rebellious', 'defiant', 'provocative', 'edgy', 'raw', 'gritty'
                    ]
                    
                    occasion_keywords = [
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
                        'birthday', 'anniversary', 'graduation', 'farewell'
                    ]
                    
                    mood_tags = []
                    occasion_tags = []
                    style_tags = []
                    all_tags = []
                    
                    for tag_obj in tags:
                        if isinstance(tag_obj, dict):
                            tag_name = tag_obj.get('name', '').lower()
                            all_tags.append(tag_name)
                            
                            if any(keyword in tag_name for keyword in mood_keywords):
                                mood_tags.append(tag_name)
                            elif any(keyword in tag_name for keyword in occasion_keywords):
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

    # Query MusicBrainz by ISRC
    if isrc:
        try:
            if mb_enricher is not None:
                mb_data = await mb_enricher.query_by_isrc(isrc)
            else:
                async with MusicBrainzEnricher() as mb:
                    mb_data = await mb.query_by_isrc(isrc)
            if mb_data:
                enriched.musicbrainz_recording_id = mb_data.get('recording_id')

                # Language and country come from the release that matches the
                # album the user actually has (not an arbitrary edition).
                release = select_release_for_album(mb_data.get('releases', []), album)
                if release:
                    enriched.country = release.get('country')
                    enriched.language = release.get('language')
                    enriched.musicbrainz_release_id = release.get('id')
        except Exception as e:
            logging.error(f"MusicBrainz enrichment failed: {e}")

    # Query Last.fm for tags
    if lastfm_enricher is not None or lastfm_api_key:
        try:
            if lastfm_enricher is not None:
                tags_data = await lastfm_enricher.get_track_tags(artist, title)
            else:
                assert lastfm_api_key is not None
                async with LastFmEnricher(lastfm_api_key) as lastfm:
                    tags_data = await lastfm.get_track_tags(artist, title)
            if tags_data:
                enriched.mood_tags = tags_data.get('mood', [])
                enriched.occasion_tags = tags_data.get('occasion', [])
                enriched.style_tags = tags_data.get('style', [])
                enriched.lastfm_tags = tags_data.get('all', [])
        except Exception as e:
            logging.error(f"Last.fm enrichment failed: {e}")

    return enriched
