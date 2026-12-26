"""
Abstract base class for music service integrations.
All service implementations (Qobuz, Tidal, Deezer, etc.) must inherit from this.
"""

from abc import ABC, abstractmethod
from dataclasses import dataclass
from typing import List, Optional, Dict, Any
from enum import Enum


class ServiceType(Enum):
    """Supported music services."""
    SPOTIFY = "spotify"
    QOBUZ = "qobuz"
    TIDAL = "tidal"
    DEEZER = "deezer"
    SOUNDCLOUD = "soundcloud"


class DownloadQuality(Enum):
    """Quality levels across services (normalized)."""
    LOSSY_LOW = "lossy_low"              # ~128kbps
    LOSSY_STANDARD = "lossy_standard"    # ~320kbps
    LOSSLESS_CD = "lossless_cd"          # 16bit/44.1kHz (FLAC)
    LOSSLESS_HIRES_96 = "lossless_hires_96"  # 24bit/96kHz (FLAC) - Qobuz format_id=7
    LOSSLESS_HIRES = "lossless_hires"    # 24bit/192kHz (FLAC) - Qobuz format_id=27

    # Compatibility aliases
    LOSSLESS = "lossless_cd"
    HI_RES = "lossless_hires"
    HI_RES_24_96 = "lossless_hires_96"
    HIGH = "lossy_standard"
    STANDARD = "lossy_standard"


@dataclass
class ServiceCredentials:
    """Authentication credentials for a music service."""
    service_type: Optional[ServiceType] = None
    username: Optional[str] = None
    password: Optional[str] = None
    token: Optional[str] = None
    refresh_token: Optional[str] = None
    client_id: Optional[str] = None
    client_secret: Optional[str] = None
    extra: Optional[Dict[str, Any]] = None
    # Compatibility keyword arguments
    access_token: Optional[str] = None
    arl: Optional[str] = None
    app_id: Optional[str] = None
    app_secret: Optional[str] = None

    def __post_init__(self):
        if self.access_token and not self.token:
            self.token = self.access_token
        if self.arl:
            if not self.token:
                self.token = self.arl
            if self.extra is None:
                self.extra = {}
            self.extra.setdefault("arl", self.arl)
        if self.app_id:
            if not self.client_id:
                self.client_id = self.app_id
            if self.extra is None:
                self.extra = {}
            self.extra.setdefault("app_id", self.app_id)
        if self.app_secret:
            if not self.client_secret:
                self.client_secret = self.app_secret
            if self.extra is None:
                self.extra = {}
            self.extra.setdefault("app_secret", self.app_secret)


@dataclass
class TrackMetadata:
    """Unified track metadata across services."""
    # Core identifiers
    service_id: str                  # Service-specific track ID
    service_type: ServiceType
    
    # Basic info
    title: str
    artists: List[str]
    album: str
    album_artist: Optional[str] = None
    
    # Track details
    track_number: Optional[int] = None
    disc_number: Optional[int] = None
    duration_ms: Optional[int] = None
    
    # Release info
    release_date: Optional[str] = None
    year: Optional[int] = None
    label: Optional[str] = None
    
    # Classification
    genres: Optional[List[str]] = None
    release_type: Optional[str] = None  # "album", "single", "compilation", "live", etc.
    
    # Quality
    quality: Optional[DownloadQuality] = None
    sample_rate: Optional[int] = None
    bit_depth: Optional[int] = None
    
    # Media
    artwork_url: Optional[str] = None
    lyrics: Optional[str] = None
    
    # Identifiers
    isrc: Optional[str] = None
    upc: Optional[str] = None
    
    # Custom tags
    custom_tags: Optional[Dict[str, str]] = None
    
    def __post_init__(self):
        """Initialize empty lists if None."""
        if self.genres is None:
            self.genres = []
        if self.custom_tags is None:
            self.custom_tags = {}

    @property
    def id(self) -> str:
        return self.service_id

    @property
    def artist(self) -> str:
        return self.artists[0] if self.artists else ""

    @property
    def duration(self) -> int:
        return (self.duration_ms or 0) // 1000


class MusicService(ABC):
    """
    Abstract base class for music service integrations.

    Each service implementation must provide:
    1. Authentication
    2. Playlist track retrieval

    La descarga no es parte del contrato: los caminos Python se retiraron en
    D14 (#126) y la descarga vive en Rust (ADR-0009).
    """
    
    def __init__(self, credentials: ServiceCredentials, verbose: bool = False):
        """
        Initialize the service.
        
        Args:
            credentials: Service authentication credentials
            verbose: Enable verbose logging
        """
        self.credentials = credentials
        self.verbose = verbose
        self._authenticated = False
    
    @abstractmethod
    async def authenticate(self) -> bool:
        """
        Authenticate with the service.
        
        Returns:
            True if authentication successful, False otherwise
        """
        pass
    
    @abstractmethod
    async def is_authenticated(self) -> bool:
        """
        Check if currently authenticated.
        
        Returns:
            True if authenticated and token valid
        """
        pass
    
    @abstractmethod
    async def get_playlist_tracks(self, playlist_id: str) -> List[TrackMetadata]:
        """
        Get all tracks in a playlist.
        
        Args:
            playlist_id: Service-specific playlist identifier
            
        Returns:
            List of TrackMetadata objects
        """
        pass
    
    @property
    @abstractmethod
    def service_name(self) -> str:
        """Human-readable service name."""
        pass
    
    @property
    @abstractmethod
    def service_type(self) -> ServiceType:
        """Service type enum."""
        pass
    
    @property
    @abstractmethod
    def supports_lossless(self) -> bool:
        """Whether service supports lossless audio."""
        pass
    
    def _log(self, message: str, level: str = "info"):
        """Internal logging helper."""
        if self.verbose or level == "error":
            prefix = f"[{self.service_name}]"
            print(f"{prefix} {message}")
