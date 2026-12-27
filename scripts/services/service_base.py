"""
Abstract base class for music service integrations.
All service implementations (Qobuz, Tidal, Deezer, etc.) must inherit from this.
"""

from abc import ABC, abstractmethod
from dataclasses import dataclass
from typing import Any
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
    service_type: ServiceType | None = None
    username: str | None = None
    password: str | None = None
    token: str | None = None
    refresh_token: str | None = None
    client_id: str | None = None
    client_secret: str | None = None
    extra: dict[str, Any] | None = None
    # Compatibility keyword arguments
    access_token: str | None = None
    arl: str | None = None
    app_id: str | None = None
    app_secret: str | None = None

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
    artists: list[str]
    album: str
    album_artist: str | None = None
    
    # Track details
    track_number: int | None = None
    disc_number: int | None = None
    duration_ms: int | None = None
    
    # Release info
    release_date: str | None = None
    year: int | None = None
    label: str | None = None
    
    # Classification
    genres: list[str] | None = None
    release_type: str | None = None  # "album", "single", "compilation", "live", etc.
    
    # Quality
    quality: DownloadQuality | None = None
    sample_rate: int | None = None
    bit_depth: int | None = None
    
    # Media
    artwork_url: str | None = None
    lyrics: str | None = None
    
    # Identifiers
    isrc: str | None = None
    upc: str | None = None
    
    # Custom tags
    custom_tags: dict[str, str] | None = None
    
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


@dataclass
class AlbumMetadata:
    """Unified album metadata."""
    service_id: str
    service_type: ServiceType
    title: str
    artist: str
    artists: list[str]
    release_date: str | None = None
    year: int | None = None
    label: str | None = None
    genres: list[str] | None = None
    track_count: int | None = None
    artwork_url: str | None = None
    upc: str | None = None


@dataclass
class PlaylistMetadata:
    """Unified playlist metadata."""
    service_id: str
    service_type: ServiceType
    name: str
    description: str | None = None
    owner: str | None = None
    track_count: int | None = None
    is_public: bool = False
    artwork_url: str | None = None


@dataclass
class SearchResult:
    """Unified search result."""
    result_type: str  # "track", "album", "artist", "playlist"
    service_id: str
    service_type: ServiceType
    title: str
    artist: str | None = None
    album: str | None = None
    year: int | None = None
    duration_ms: int | None = None
    artwork_url: str | None = None
    quality: DownloadQuality | None = None

    @property
    def id(self) -> str:
        return self.service_id

    @property
    def duration(self) -> int:
        return (self.duration_ms or 0) // 1000


class MusicService(ABC):
    """
    Abstract base class for music service integrations.
    
    Each service implementation must provide:
    1. Authentication
    2. Search functionality
    3. Metadata retrieval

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
    async def search(self, query: str, result_type: str = "track", limit: int = 10) -> list[SearchResult]:
        """
        Search the service catalog.
        
        Args:
            query: Search query string
            result_type: Type of results ("track", "album", "artist", "playlist")
            limit: Maximum number of results
            
        Returns:
            List of search results
        """
        pass
    
    @abstractmethod
    async def get_track_metadata(self, track_id: str) -> TrackMetadata | None:
        """
        Retrieve detailed metadata for a track.
        
        Args:
            track_id: Service-specific track identifier
            
        Returns:
            TrackMetadata object or None if not found
        """
        pass
    
    @abstractmethod
    async def get_album_metadata(self, album_id: str) -> AlbumMetadata | None:
        """
        Retrieve album metadata.
        
        Args:
            album_id: Service-specific album identifier
            
        Returns:
            AlbumMetadata object or None if not found
        """
        pass
    
    @abstractmethod
    async def get_album_tracks(self, album_id: str) -> list[TrackMetadata]:
        """
        Get all tracks in an album.
        
        Args:
            album_id: Service-specific album identifier
            
        Returns:
            List of TrackMetadata objects
        """
        pass
    
    @abstractmethod
    async def get_playlist_metadata(self, playlist_id: str) -> PlaylistMetadata | None:
        """
        Retrieve playlist metadata.
        
        Args:
            playlist_id: Service-specific playlist identifier
            
        Returns:
            PlaylistMetadata object or None if not found
        """
        pass
    
    @abstractmethod
    async def get_playlist_tracks(self, playlist_id: str) -> list[TrackMetadata]:
        """
        Get all tracks in a playlist.
        
        Args:
            playlist_id: Service-specific playlist identifier
            
        Returns:
            List of TrackMetadata objects
        """
        pass
    
    @abstractmethod
    async def get_available_qualities(self, track_id: str) -> list[DownloadQuality]:
        """
        Get available quality options for a track.
        
        Args:
            track_id: Service-specific track identifier
            
        Returns:
            List of available quality levels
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
