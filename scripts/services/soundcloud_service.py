"""
SoundCloud API integration for Syncify.

This module provides complete SoundCloud API functionality including:
- Token-based authentication (client_id + app_version)
- Automatic token extraction from web app
- Track and playlist search
- Metadata retrieval

Conserva auth y playlists para el puente Python: los caminos de descarga
(HLS por segmentos, fichero original y el volcado a disco) se retiraron en D14
(#126). La descarga de SoundCloud es nativa en Rust.

Note: SoundCloud does not provide ISRC in API responses, so cross-service
matching will rely on artist + title matching instead.
"""

import logging
import random
import re
from dataclasses import dataclass
from typing import Optional

import aiohttp

try:
    from .service_base import (
        MusicService,
        ServiceCredentials,
        ServiceType,
        TrackMetadata,
        DownloadQuality,
    )
except ImportError:
    from services.service_base import (
        MusicService,
        ServiceCredentials,
        ServiceType,
        TrackMetadata,
        DownloadQuality,
    )

logger = logging.getLogger(__name__)


@dataclass
class SoundCloudConfig:
    """Configuration for SoundCloud API access."""
    
    client_id: Optional[str] = None
    app_version: Optional[str] = None


class SoundCloudService(MusicService):
    """
    SoundCloud music service implementation.
    
    Provides access to SoundCloud's free streaming platform for catalog and
    metadata. Unlike subscription services, SoundCloud focuses on user-uploaded
    content and independent artists.
    
    Features:
    - Free streaming catalog (no subscription required)
    - MP3 128kbps standard quality
    - No ISRC support (uses artist + title matching)
    
    Authentication:
    Uses client_id and app_version tokens extracted from SoundCloud web app.
    Tokens are automatically refreshed when they expire.
    """
    
    # API endpoints
    BASE_URL = "https://api-v2.soundcloud.com"
    STOCK_URL = "https://soundcloud.com/"
    
    def __init__(self, credentials: Optional[ServiceCredentials] = None, verbose: bool = False):
        """
        Initialize SoundCloud service.
        
        Args:
            credentials: Service credentials (optional - tokens auto-extracted)
            verbose: Enable verbose logging
        """
        if credentials is None:
            credentials = ServiceCredentials(service_type=ServiceType.SOUNDCLOUD)
        elif not hasattr(credentials, "service_type") or credentials.service_type is None:
            credentials.service_type = ServiceType.SOUNDCLOUD

        super().__init__(credentials, verbose=verbose)
        
        # Extract config from credentials if provided
        if credentials and credentials.extra:
            self.client_id = credentials.extra.get("client_id")
            self.app_version = credentials.extra.get("app_version")
        elif credentials and credentials.token:
            self.client_id = credentials.token
            self.app_version = None
        else:
            self.client_id = None
            self.app_version = None
        
        # Generate random user ID for API requests
        self.user_id = "-".join(
            str(random.randint(111111, 999999)) for _ in range(4)
        )
        
        self.session: Optional[aiohttp.ClientSession] = None

    # ==========================================
    # ABSTRACT PROPERTY IMPLEMENTATIONS
    # ==========================================

    @property
    def service_name(self) -> str:
        """Human-readable service name."""
        return "SoundCloud"

    @property
    def service_type(self) -> ServiceType:
        """Service type enum."""
        return ServiceType.SOUNDCLOUD

    @property
    def supports_lossless(self) -> bool:
        """Whether service supports lossless audio."""
        return False

    async def is_authenticated(self) -> bool:
        """Check if currently authenticated."""
        return bool(self._authenticated or (self.client_id and self.app_version))
    
    async def authenticate(self) -> bool:
        """
        Authenticate with SoundCloud API.
        
        Validates existing tokens or extracts new ones from the web app.
        No user credentials required - tokens are public.
        
        Returns:
            bool: True if authentication successful
            
        Raises:
            Exception: If token extraction fails
        """
        logger.info("Authenticating with SoundCloud API...")
        
        # Create session if not exists
        if not self.session:
            self.session = aiohttp.ClientSession(headers={
                "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36"
            })
        
        # Try existing tokens first
        if self.client_id and self.app_version:
            logger.debug(f"Validating existing tokens: client_id={self.client_id[:8]}...")
            if await self._validate_tokens():
                logger.info("Existing tokens are valid")
                return True
            logger.info("Existing tokens expired, extracting new ones...")
        
        # Extract new tokens from web app
        logger.info("Extracting tokens from SoundCloud web app...")
        self.client_id, self.app_version = await self._refresh_tokens()
        
        logger.info(f"Successfully extracted tokens: client_id={self.client_id[:8]}..., app_version={self.app_version}")
        return True
    
    async def get_user_playlists(self, user_id: Optional[str] = None) -> list[dict]:
        """
        Get playlists for a user (defaults to likes if no user_id provided).
        
        Args:
            user_id: SoundCloud user ID (optional, uses API v2 me/playlists or likes)
        
        Returns:
            List of playlist dicts
        """
        logger.info("Fetching SoundCloud playlists...")
        
        if not self.client_id:
            logger.error("Not authenticated")
            return []
        
        try:
            params = {
                "client_id": self.client_id,
                "app_version": self.app_version,
                "app_locale": "en",
                "limit": 50,
                "offset": 0,
            }
            
            # Get user's liked playlists
            url = f"{self.BASE_URL}/me/library/playlists_without_albums"
            
            async with self.session.get(url, params=params) as resp:
                if resp.status == 401:
                    # Not logged in, can't get user playlists
                    logger.info("Not logged in, cannot fetch user playlists")
                    return []
                
                resp.raise_for_status()
                data = await resp.json()
            
            playlists = []
            for item in data.get("collection", []):
                playlist = item.get("playlist", item)  # Handle both wrapped and unwrapped
                playlists.append({
                    "id": str(playlist.get("id")),
                    "name": playlist.get("title", "Unknown"),
                    "description": playlist.get("description", ""),
                    "track_count": playlist.get("track_count", 0),
                    "owner": playlist.get("user", {}).get("username", "Unknown"),
                    "public": playlist.get("public", True),
                    "duration": playlist.get("duration", 0) // 1000,  # ms to s
                })
            
            logger.info(f"Found {len(playlists)} SoundCloud playlists")
            return playlists
            
        except Exception as e:
            logger.error(f"Failed to get playlists: {e}")
            return []
    
    async def get_playlist_tracks(self, playlist_id: str) -> list[TrackMetadata]:
        """
        Get all tracks in a playlist.
        
        Args:
            playlist_id: SoundCloud playlist ID
        
        Returns:
            List of TrackMetadata objects
        """
        logger.info(f"Fetching tracks for playlist: {playlist_id}")
        
        if not self.client_id:
            logger.error("Not authenticated")
            return []
        
        try:
            params = {
                "client_id": self.client_id,
                "app_version": self.app_version,
                "app_locale": "en",
            }
            
            url = f"{self.BASE_URL}/playlists/{playlist_id}"
            
            async with self.session.get(url, params=params) as resp:
                resp.raise_for_status()
                data = await resp.json()
            
            tracks = []
            for track in data.get("tracks", []):
                # Skip unavailable tracks
                if not track.get("streamable"):
                    continue
                
                # Determine quality
                quality = DownloadQuality.LOSSY_LOW  # MP3 128k default
                if track.get("downloadable") and track.get("has_downloads_left"):
                    quality = DownloadQuality.LOSSLESS_CD
                
                user = track.get("user") or {}
                artist_name = user.get("username", "Unknown")
                genre = track.get("genre")
                tracks.append(TrackMetadata(
                    service_id=str(track.get("id")),
                    service_type=ServiceType.SOUNDCLOUD,
                    title=track.get("title", "Unknown"),
                    artists=[artist_name],
                    album=track.get("title", ""),
                    album_artist=artist_name,
                    duration_ms=track.get("duration", 0),
                    track_number=None,
                    disc_number=None,
                    year=None,
                    genres=[genre] if genre else [],
                    isrc=None,
                    quality=quality,
                    artwork_url=track.get("artwork_url"),
                ))
            
            logger.info(f"Found {len(tracks)} tracks in playlist {playlist_id}")
            return tracks
            
        except Exception as e:
            logger.error(f"Failed to get playlist tracks: {e}")
            return []
    
    async def close(self):
        """Close the HTTP session."""
        if self.session:
            await self.session.close()
            self.session = None
    
    # Private helper methods
    
    async def _validate_tokens(self) -> bool:
        """
        Validate current tokens by making a test request.
        
        Returns:
            bool: True if tokens are valid
        """
        try:
            params = {
                "client_id": self.client_id,
                "app_version": self.app_version,
                "app_locale": "en",
            }
            url = f"{self.BASE_URL}/announcements"
            async with self.session.get(url, params=params) as resp:
                return resp.status == 200
        except Exception as e:
            logger.debug(f"Token validation failed: {e}")
            return False
    
    async def _refresh_tokens(self) -> tuple[str, str]:
        """
        Extract fresh client_id and app_version from SoundCloud web app.
        
        Returns:
            tuple[str, str]: (client_id, app_version)
            
        Raises:
            Exception: If token extraction fails
        """
        # 1. Fetch main SoundCloud page
        async with self.session.get(self.STOCK_URL) as resp:
            resp.raise_for_status()
            page_html = await resp.text(encoding="utf-8")
        
        # 2. Find the main JavaScript bundle URL (last script with crossorigin)
        script_matches = list(re.finditer(
            r'<script\s+crossorigin\s+src="([^"]+)"',
            page_html
        ))
        
        if not script_matches:
            raise Exception("Could not find script URLs in SoundCloud page")
        
        client_id_url = script_matches[-1].group(1)  # Use last match
        logger.debug(f"Found script URL: {client_id_url}")
        
        # 3. Extract app_version from page
        app_version_match = re.search(
            r'<script>window\.__sc_version="(\d+)"</script>',
            page_html
        )
        
        if not app_version_match:
            raise Exception("Could not find app version in SoundCloud page")
        
        app_version = app_version_match.group(1)
        logger.debug(f"Found app_version: {app_version}")
        
        # 4. Fetch JavaScript bundle and extract client_id
        async with self.session.get(client_id_url) as resp:
            resp.raise_for_status()
            js_content = await resp.text(encoding="utf-8")
        
        client_id_match = re.search(r'client_id:\s*"(\w+)"', js_content)
        
        if not client_id_match:
            raise Exception("Could not find client_id in JavaScript bundle")
        
        client_id = client_id_match.group(1)
        logger.debug(f"Found client_id: {client_id}")
        
        return client_id, app_version
