"""
Qobuz service integration.
Based on QobuzDownloaderX-MOD architecture.
"""

import asyncio
import aiohttp
import hashlib
import os
from typing import List, Optional
import logging


from services.service_base import (
    MusicService, ServiceType, ServiceCredentials, TrackMetadata
)


class QobuzService(MusicService):
    """
    Qobuz music service implementation.
    
    Authentication: Username/password → User auth token
    API Base: https://www.qobuz.com/api.json/0.2

    Este módulo conserva auth y playlists para el puente Python. Los caminos de
    descarga (`track/getFileUrl` y el volcado a disco) se retiraron en D14
    (#126): la descarga de Qobuz es nativa en Rust
    (`src-tauri/src/download/qobuz.rs`). La resolución de credenciales y el
    bundle público se mantienen porque fijan el contrato de auth que comparten
    los tests de seguridad.
    """
    
    # API Configuration
    BASE_URL = "https://www.qobuz.com/api.json/0.2"
    
    # Public Qobuz application id. It is a client identifier, not a secret, and
    # its presence in the tree is an accepted, documented risk
    # (docs/Deuda_Tecnica_y_UX.md). Override it per deployment with the
    # operator credentials or the QOBUZ_APP_ID environment variable.
    APP_ID = "798273057"
    # PUBLIC secret of the Qobuz API bundle: the same app_id/secret pair
    # that open-source clients ship and that the API itself requires (without it
    # no signature is possible). It is NOT anyone's personal secret and must NOT be
    # emptied again under the assumption that it is (that already happened twice).
    # The user's PERSONAL credentials (token, login) go through the keychain/accounts;
    # operator credentials and the env take priority over this value.
    APP_SECRET = "abb21364945c0583309667d13ca3d93a"
    
    
    def __init__(
        self, 
        credentials: ServiceCredentials, 
        verbose: bool = False,
        enable_metadata_enrichment: bool = True,
        lastfm_api_key: Optional[str] = None
    ):
        super().__init__(credentials, verbose)
        self.session: Optional[aiohttp.ClientSession] = None
        self.user_auth_token: Optional[str] = None
        self.user_id: Optional[str] = None
        self.subscription_credential: dict = {}
        self.logger = logging.getLogger(__name__)

        # Instance-level app credentials: the values supplied by the operator
        # win over the class placeholders (SYNC-AUD-062).
        self.APP_ID = self._resolve_app_id(credentials)
        self.APP_SECRET = self._resolve_app_secret(credentials)

        # Metadata enrichment configuration
        self.enable_metadata_enrichment = enable_metadata_enrichment
        self.lastfm_api_key = lastfm_api_key

    @staticmethod
    def _first_credential_value(credentials: ServiceCredentials, *keys: str) -> Optional[str]:
        """Return the first non-empty string among the credential aliases."""
        extra = getattr(credentials, "extra", None) or {}
        for key in keys:
            for candidate in (getattr(credentials, key, None), extra.get(key)):
                if isinstance(candidate, str) and candidate.strip():
                    return candidate.strip()
        return None

    @classmethod
    def _resolve_app_id(cls, credentials: ServiceCredentials) -> str:
        """Resolve the Qobuz app id: operator credentials, then env, then default."""
        return (
            cls._first_credential_value(credentials, "app_id", "client_id")
            or (os.getenv("QOBUZ_APP_ID") or "").strip()
            or cls.APP_ID
        )

    @classmethod
    def _resolve_app_secret(cls, credentials: ServiceCredentials) -> str:
        """Resolve the Qobuz app secret: operator credentials, then env, then the public bundle."""
        return (
            cls._first_credential_value(credentials, "app_secret", "client_secret")
            or (os.getenv("QOBUZ_APP_SECRET") or "").strip()
            or cls.APP_SECRET
        ).strip()


    async def authenticate(self) -> bool:
        """
        Authenticate with Qobuz API.
        
        Qobuz requires MD5-hashed passwords for legacy compatibility.
        Returns user_auth_token used for all subsequent API calls.
        
        Returns:
            True if authentication successful, False otherwise
        """
        if not self.credentials.username or not self.credentials.password:
            self._log("Missing username or password", "error")
            return False
        
        if not self.session:
            # Set X-App-Id header in session like streamrip does
            headers = {"X-App-Id": self.APP_ID}
            self.session = aiohttp.ClientSession(headers=headers)
        
        try:
            # Qobuz requires MD5-hashed password (legacy requirement)
            password_md5 = hashlib.md5(self.credentials.password.encode()).hexdigest()
            
            # POST data for login
            data = {
                "email": self.credentials.username,
                "password": password_md5,
                "app_id": self.APP_ID
            }
            
            self._log(f"Authenticating as {self.credentials.username}...")
            
            async with self.session.post(
                f"{self.BASE_URL}/user/login", 
                data=data,
                timeout=aiohttp.ClientTimeout(total=30)
            ) as response:
                if response.status == 200:
                    result = await response.json()
                    
                    self.user_auth_token = result.get('user_auth_token')
                    user_data = result.get('user', {})
                    self.user_id = str(user_data.get('id', ''))
                    self.subscription_credential = user_data.get('credential') or {}
                    
                    if self.user_auth_token and self.user_id:
                        self._authenticated = True
                        self._log(f"✓ Authentication successful! User ID: {self.user_id}")
                        self._log(f"  Display name: {user_data.get('display_name', 'N/A')}")
                        self._log(f"  Subscription: {user_data.get('credential', {}).get('label', 'Unknown')}")
                        return True
                    else:
                        self._log("Authentication response missing required fields", "error")
                        return False
                else:
                    error_data = await response.json()
                    error_msg = error_data.get('message', 'Unknown error')
                    self._log(f"Authentication failed (HTTP {response.status}): {error_msg}", "error")
                    return False
        
        except asyncio.TimeoutError:
            self._log("Authentication timeout", "error")
            return False
        except Exception as e:
            self._log(f"Authentication error: {e}", "error")
            self.logger.exception("Authentication failed")
            return False
    
    async def is_authenticated(self) -> bool:
        """Check if currently authenticated."""
        return self._authenticated and self.user_auth_token is not None
    
    async def get_user_playlists(self) -> List[dict]:
        """
        Get all playlists for the authenticated user.
        
        Returns:
            List of playlist dicts with id, name, description, tracks_count, etc.
        """
        if not await self.is_authenticated():
            await self.authenticate()
        
        if not self.user_auth_token:
            self._log("Cannot get playlists without authentication", "error")
            return []
        
        try:
            params = {
                "user_auth_token": self.user_auth_token,
                "app_id": self.APP_ID,
                "limit": 500,
                "offset": 0,
                "order": "last_updated"
            }
            
            self._log("Fetching user playlists...")
            
            async with self.session.get(
                f"{self.BASE_URL}/playlist/getUserPlaylists",
                params=params,
                timeout=aiohttp.ClientTimeout(total=30)
            ) as response:
                if response.status == 200:
                    data = await response.json()
                    playlists = []
                    
                    for item in data.get('playlists', {}).get('items', []):
                        playlists.append({
                            'id': str(item.get('id')),
                            'name': item.get('name', 'Unknown'),
                            'description': item.get('description', ''),
                            'track_count': item.get('tracks_count', 0),
                            'owner': item.get('owner', {}).get('name', 'Unknown'),
                            'public': item.get('is_public', False),
                            'duration': item.get('duration', 0),
                            'image_url': item.get('images300', [None])[0] if item.get('images300') else None,
                        })
                    
                    self._log(f"✓ Found {len(playlists)} Qobuz playlists")
                    return playlists
                else:
                    error_text = await response.text()
                    self._log(f"Failed to get playlists (HTTP {response.status}): {error_text}", "error")
                    return []
        
        except Exception as e:
            self._log(f"Error getting playlists: {e}", "error")
            return []
    
    async def get_playlist_tracks(self, playlist_id: str) -> List[TrackMetadata]:
        """Get all tracks in a playlist."""
        if not await self.is_authenticated():
            await self.authenticate()
        
        try:
            all_tracks = []
            offset = 0
            limit = 100
            
            while True:
                params = {
                    "playlist_id": playlist_id,
                    "app_id": self.APP_ID,
                    "offset": offset,
                    "limit": limit,
                    "extra": "tracks"
                }
                
                async with self.session.get(
                    f"{self.BASE_URL}/playlist/get",
                    params=params,
                    timeout=aiohttp.ClientTimeout(total=30)
                ) as response:
                    if response.status != 200:
                        self._log(f"Failed to get playlist tracks (HTTP {response.status})", "error")
                        break
                    
                    data = await response.json()
                    track_items = data.get('tracks', {}).get('items', [])
                    
                    if not track_items:
                        break
                    
                    for track in track_items:
                        album = track.get('album', {})
                        album_artist = album.get('artist', {}).get('name') if album.get('artist') else None
                        
                        all_tracks.append(TrackMetadata(
                            service_id=str(track.get('id')),
                            service_type=ServiceType.QOBUZ,
                            title=track.get('title', 'Unknown'),
                            artists=[album_artist] if album_artist else ['Unknown Artist'],
                            album=album.get('title', ''),
                            album_artist=album_artist,
                            track_number=track.get('track_number'),
                            disc_number=track.get('media_number'),
                            duration_ms=track.get('duration', 0) * 1000,
                            isrc=track.get('isrc'),
                        ))
                    
                    # Check for more pages
                    total_tracks = data.get('tracks', {}).get('total', 0)
                    if offset + len(track_items) >= total_tracks:
                        break
                    offset += limit
            
            self._log(f"✓ Found {len(all_tracks)} tracks in Qobuz playlist {playlist_id}")
            return all_tracks
            
        except Exception as e:
            self._log(f"Error getting playlist tracks: {e}", "error")
            return []
    
    @property
    def service_name(self) -> str:
        """Human-readable service name."""
        return "Qobuz"
    
    @property
    def service_type(self) -> ServiceType:
        """Service type enum."""
        return ServiceType.QOBUZ
    
    @property
    def supports_lossless(self) -> bool:
        """Whether service supports lossless audio."""
        return True
    
    async def close(self):
        """Close HTTP session."""
        if self.session:
            await self.session.close()
            self.session = None
            self._log("Session closed")
