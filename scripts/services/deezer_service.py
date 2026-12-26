"""
Deezer service integration - Phase 1 implementation.
Based on streamrip and orpheusdl-deezer architecture.

Deezer uses ARL cookie authentication. Conserva auth y playlists para el puente
Python: los caminos de descarga (resolución de URL, descifrado Blowfish y
volcado a disco) se retiraron en D14 (#126). La descarga de Deezer es nativa en
Rust.
"""

import aiohttp
from typing import List, Optional, Dict, Any
import logging
from random import randint

try:
    from services.service_base import (
        MusicService, ServiceType, ServiceCredentials, TrackMetadata,
        DownloadQuality
    )
except ImportError:
    from .service_base import (
        MusicService, ServiceType, ServiceCredentials, TrackMetadata,
        DownloadQuality
    )


class DeezerService(MusicService):
    """
    Deezer music service implementation.
    
    Authentication: ARL cookie (from browser session)
    API Base: https://www.deezer.com/ajax/gw-light.php
    
    Quality Levels:
    - MP3_128: 128kbps MP3 (free tier)
    - MP3_320: 320kbps MP3 (premium)
    - FLAC: 16bit/44.1kHz FLAC (HiFi subscription)
    
    Key Features:
    - ARL cookie authentication (long-lived session token)
    - ISRC support for cross-service matching
    - Gateway API (gw-light.php) for all operations
    """
    
    # API Configuration
    GW_LIGHT_URL = "https://www.deezer.com/ajax/gw-light.php"
    # API Credentials Configuration
    CLIENT_ID = "447462"
    CLIENT_SECRET = ""
    
    def __init__(self, credentials: Optional[ServiceCredentials] = None, verbose: bool = False):
        if credentials is None:
            credentials = ServiceCredentials(service_type=ServiceType.DEEZER)
        elif not hasattr(credentials, "service_type") or credentials.service_type is None:
            credentials.service_type = ServiceType.DEEZER
        super().__init__(credentials, verbose)
        self.session: Optional[aiohttp.ClientSession] = None
        self.arl: Optional[str] = None
        self.api_token: Optional[str] = None
        self.license_token: Optional[str] = None
        self.country: Optional[str] = None
        self.user_id: Optional[str] = None
        self.available_formats: List[str] = ['MP3_128']
        self.logger = logging.getLogger(__name__)
    
    # ==========================================
    # ABSTRACT PROPERTY IMPLEMENTATIONS
    # ==========================================
    
    @property
    def service_name(self) -> str:
        """Human-readable service name."""
        return "Deezer"
    
    @property
    def service_type(self) -> ServiceType:
        """Service type enum."""
        return ServiceType.DEEZER
    
    @property
    def supports_lossless(self) -> bool:
        """Whether service supports lossless audio."""
        return True
    
    async def _api_call(self, method: str, payload: Optional[Dict] = None) -> Dict[str, Any]:
        """
        Make a call to the Deezer Gateway API.
        
        Args:
            method: API method (e.g., 'deezer.getUserData', 'search.music')
            payload: Request payload dict
        
        Returns:
            Response results dict
        
        Raises:
            Exception: If API returns error
        """
        if payload is None:
            payload = {}
        
        # Empty api_token for initial calls (getUserData, user.getArl)
        api_token = self.api_token if method not in ('deezer.getUserData', 'user.getArl') else ''
        
        params = {
            'method': method,
            'input': 3,
            'api_version': '1.0',
            'api_token': api_token,
            'cid': randint(0, 1_000_000_000),
        }
        
        headers = {
            'accept': '*/*',
            'user-agent': 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36',
            'content-type': 'text/plain;charset=UTF-8',
            'origin': 'https://www.deezer.com',
            'referer': 'https://www.deezer.com/',
        }
        
        async with self.session.post(self.GW_LIGHT_URL, params=params, json=payload, headers=headers) as response:
            response.raise_for_status()
            data = await response.json()
        
        # Check for errors
        if data.get('error'):
            error_type = list(data['error'].keys())[0]
            error_msg = list(data['error'].values())[0]
            raise Exception(f"Deezer API Error: {error_type} - {error_msg}")
        
        # Update session info for getUserData calls
        if method == 'deezer.getUserData':
            results = data['results']
            self.api_token = results['checkForm']
            self.country = results['COUNTRY']
            self.license_token = results['USER']['OPTIONS']['license_token']
            self.user_id = results['USER']['USER_ID']
            
            # Detect available formats based on subscription
            self.available_formats = ['MP3_128']
            if results['USER']['OPTIONS'].get('web_hq'):
                self.available_formats.append('MP3_320')
            if results['USER']['OPTIONS'].get('web_lossless'):
                self.available_formats.append('FLAC')
        
        return data['results']
    
    async def authenticate(self) -> bool:
        """
        Authenticate with Deezer using ARL cookie.
        
        ARL cookie should be extracted from browser after logging in to deezer.com:
        1. Log in to https://www.deezer.com
        2. Open Developer Tools (F12) > Application > Cookies
        3. Copy the 'arl' cookie value
        4. Set it in credentials.token
        
        Returns:
            True if authentication successful, False otherwise
        """
        # Check for ARL in credentials.token or credentials.extra['arl']
        if self.credentials.token:
            self.arl = self.credentials.token
        elif self.credentials.extra and 'arl' in self.credentials.extra:
            self.arl = self.credentials.extra['arl']
        else:
            self._log("Missing ARL cookie. See documentation for extraction instructions.", "error")
            return False
        
        if not self.session:
            self.session = aiohttp.ClientSession()
        
        try:
            # Set ARL cookie properly using URL object
            from yarl import URL
            self.session.cookie_jar.update_cookies(
                {'arl': self.arl},
                response_url=URL('https://www.deezer.com')
            )
            
            # Call getUserData to validate ARL and get session info
            user_data = await self._api_call('deezer.getUserData')
            
            # Check if ARL is valid (USER_ID should be present)
            if not user_data['USER']['USER_ID']:
                self._log("Invalid ARL cookie", "error")
                return False
            
            self._log(f"Authenticated as user ID: {self.user_id}", "info")
            self._log(f"Country: {self.country}", "info")
            self._log(f"Available formats: {', '.join(self.available_formats)}", "info")
            
            return True
            
        except Exception as e:
            self._log(f"Authentication failed: {e}", "error")
            return False
    
    def is_authenticated(self) -> bool:
        """Check if currently authenticated."""
        return self.arl is not None and self.api_token is not None and self.user_id is not None
    
    async def get_user_playlists(self) -> List[Dict[str, Any]]:
        """
        Get all playlists for the authenticated user.
        
        Returns:
            List of playlist dicts with id, name, description, track_count, etc.
        """
        if not self.is_authenticated():
            self._log("Not authenticated", "error")
            return []
        
        try:
            # Get user playlists via gateway API
            payload = {'user_id': self.user_id, 'tab': 'playlists', 'nb': 100}
            data = await self._api_call('deezer.pageProfile', payload)
            
            playlists = []
            playlist_tab = data.get('TAB', {}).get('playlists', {})
            
            for item in playlist_tab.get('data', []):
                playlists.append({
                    'id': item.get('PLAYLIST_ID'),
                    'name': item.get('TITLE', 'Unknown Playlist'),
                    'description': item.get('DESCRIPTION', ''),
                    'track_count': int(item.get('NB_SONG', 0)),
                    'owner': item.get('PARENT_USERNAME', ''),
                    'public': item.get('STATUS') == '1',
                    'image_url': f"https://cdn-images.dzcdn.net/images/playlist/{item.get('PLAYLIST_PICTURE')}/500x500.jpg" if item.get('PLAYLIST_PICTURE') else None,
                })
            
            self._log(f"Found {len(playlists)} playlists", "info")
            return playlists
            
        except Exception as e:
            self._log(f"Failed to get user playlists: {e}", "error")
            return []
    
    async def get_playlist_tracks(self, playlist_id: str) -> List[TrackMetadata]:
        """
        Get all tracks in a playlist.
        
        Args:
            playlist_id: Deezer playlist ID
        
        Returns:
            List of TrackMetadata objects
        """
        if not self.is_authenticated():
            self._log("Not authenticated", "error")
            return []
        
        try:
            payload = {'playlist_id': playlist_id, 'lang': 'en', 'nb': 2000}
            data = await self._api_call('deezer.pagePlaylist', payload)
            
            tracks = []
            songs_data = data.get('SONGS', {}).get('data', [])
            
            for track in songs_data:
                # Build full title with version
                title = track.get('SNG_TITLE', 'Unknown')
                if track.get('VERSION'):
                    title = f"{title} {track['VERSION']}"
                
                # Extract artists
                artists = [a.get('ART_NAME', 'Unknown') for a in track.get('ARTISTS', [])]
                if not artists:
                    artists = [track.get('ART_NAME', 'Unknown Artist')]
                
                # Detect quality
                quality = None
                if track.get('FILESIZE_FLAC', '0') != '0':
                    quality = DownloadQuality.LOSSLESS_CD
                elif track.get('FILESIZE_MP3_320', '0') != '0':
                    quality = DownloadQuality.LOSSY_STANDARD
                else:
                    quality = DownloadQuality.LOSSY_LOW
                
                tracks.append(TrackMetadata(
                    service_id=str(track.get('SNG_ID')),
                    service_type=ServiceType.DEEZER,
                    title=title,
                    artists=artists,
                    album=track.get('ALB_TITLE', ''),
                    album_artist=track.get('ART_NAME'),
                    track_number=int(track.get('TRACK_NUMBER', 0)) if track.get('TRACK_NUMBER') else None,
                    duration_ms=int(track.get('DURATION', 0)) * 1000,
                    isrc=track.get('ISRC'),
                    quality=quality,
                ))
            
            self._log(f"Found {len(tracks)} tracks in playlist {playlist_id}", "info")
            return tracks
            
        except Exception as e:
            self._log(f"Failed to get playlist tracks: {e}", "error")
            return []
    
    async def close(self):
        """Close the aiohttp session."""
        if self.session:
            await self.session.close()
            self.session = None
