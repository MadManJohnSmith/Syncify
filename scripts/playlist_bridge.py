#!/usr/bin/env python3
"""
Playlist Bridge - Sync playlists between streaming services and local library.

Usage:
    python playlist_bridge.py list <service>  # List playlists from service (spotify, qobuz, tidal, deezer, soundcloud, local)
    python playlist_bridge.py get <service> <playlist_id>  # Get playlist tracks
    python playlist_bridge.py export <service> <playlist_id> [--format json|m3u|m3u8] [--output <path>]
    python playlist_bridge.py match <playlist_file> <target_service>  # Classify tracks by ISRC availability

Returns JSON:
    {"success": true/false, "data": {...}, "error": "..."}
"""

import json
import sys
import os
import re
from pathlib import Path
from typing import Optional, List, Dict, Any
import asyncio

# Ensure scripts directory is in sys.path
SCRIPTS_DIR = Path(__file__).resolve().parent
if str(SCRIPTS_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPTS_DIR))

# .env is loaded only in development runs (SYNCIFY_ENV=development);
# release builds rely on the OS environment / keyring for credentials.
if os.getenv("SYNCIFY_ENV", "").strip().lower() in ("development", "dev"):
    try:
        from dotenv import load_dotenv
        load_dotenv(SCRIPTS_DIR.parent / ".env")
    except ImportError:
        pass


from services.bridge_protocol import BridgeFailure, run  # noqa: E402


# ==============================================================================
# SPOTIFY SERVICE IMPLEMENTATION (Standard spotipy)
# ==============================================================================

def get_spotify_client():
    """Get authenticated spotipy client using env credentials or cached tokens."""
    try:
        import spotipy
        from spotipy.oauth2 import SpotifyOAuth
    except ImportError:
        raise Exception("The 'spotipy' package is not installed. Please install spotipy.")

    access_token = os.getenv("SPOTIFY_ACCESS_TOKEN") or os.getenv("SPOTIPY_ACCESS_TOKEN")
    if access_token:
        return spotipy.Spotify(auth=access_token)

    client_id = os.getenv("SPOTIPY_CLIENT_ID") or os.getenv("SPOTIFY_CLIENT_ID")
    client_secret = os.getenv("SPOTIPY_CLIENT_SECRET") or os.getenv("SPOTIFY_CLIENT_SECRET")
    redirect_uri = (
        os.getenv("SPOTIPY_REDIRECT_URI")
        or os.getenv("SPOTIFY_REDIRECT_URI")
        or "http://localhost:8888/callback"
    )
    cache_path = os.getenv("SPOTIPY_CACHE_PATH") or str(SCRIPTS_DIR.parent / ".spotify_token_cache.json")

    if not client_id or not client_secret:
        raise Exception("Spotify credentials not configured (SPOTIPY_CLIENT_ID / SPOTIPY_CLIENT_SECRET missing)")

    auth_manager = SpotifyOAuth(
        client_id=client_id,
        client_secret=client_secret,
        redirect_uri=redirect_uri,
        scope="playlist-read-private playlist-read-collaborative user-library-read",
        cache_path=cache_path,
        open_browser=False,
    )
    return spotipy.Spotify(auth_manager=auth_manager)


def get_spotify_playlists() -> List[Dict[str, Any]]:
    """Get playlists from Spotify."""
    try:
        sp = get_spotify_client()
        playlists = []
        results = sp.current_user_playlists(limit=50)

        while results:
            for item in results.get("items", []):
                owner_obj = item.get("owner")
                owner_name = owner_obj.get("display_name", "Unknown") if isinstance(owner_obj, dict) else "Unknown"
                tracks_obj = item.get("tracks")
                track_total = tracks_obj.get("total", 0) if isinstance(tracks_obj, dict) else 0
                images = item.get("images") or []
                image_url = images[0].get("url") if images and isinstance(images[0], dict) else None

                playlists.append({
                    "id": item.get("id"),
                    "name": item.get("name"),
                    "description": item.get("description", ""),
                    "track_count": track_total,
                    "owner": owner_name,
                    "public": item.get("public", False),
                    "image_url": image_url,
                })

            if results.get("next"):
                results = sp.next(results)
            else:
                break

        return playlists
    except Exception as e:
        raise Exception(f"Spotify error: {e}")


def get_spotify_playlist_tracks(playlist_id: str) -> List[Dict[str, Any]]:
    """Get tracks from a Spotify playlist."""
    try:
        sp = get_spotify_client()
        tracks = []
        results = sp.playlist_tracks(playlist_id, limit=100)

        while results:
            for item in results.get("items", []):
                track = item.get("track")
                if track:
                    artists = track.get("artists") or []
                    artist_str = ", ".join(a.get("name", "") for a in artists if isinstance(a, dict))
                    album_obj = track.get("album") or {}
                    ext_ids = track.get("external_ids") or {}
                    ext_urls = track.get("external_urls") or {}

                    tracks.append({
                        "id": track.get("id"),
                        "title": track.get("name", "Unknown"),
                        "artist": artist_str or "Unknown",
                        "album": album_obj.get("name", ""),
                        "duration_ms": track.get("duration_ms", 0),
                        "isrc": ext_ids.get("isrc") if isinstance(ext_ids, dict) else None,
                        "uri": track.get("uri"),
                        "url": ext_urls.get("spotify") if isinstance(ext_urls, dict) else None,
                        "file_path": None,
                        "added_at": item.get("added_at"),
                    })

            if results.get("next"):
                results = sp.next(results)
            else:
                break

        return tracks
    except Exception as e:
        raise Exception(f"Spotify error: {e}")


# ==============================================================================
# QOBUZ SERVICE IMPLEMENTATION
# ==============================================================================

def _qobuz_configuration():
    """Resolve Qobuz credentials from the environment.

    The app_id/app_secret pair is the PUBLIC Qobuz API bundle (the same one the
    Rust core ships in src-tauri/src/services/qobuz.rs and QobuzService resolves
    by default), so the QOBUZ_APP_ID / QOBUZ_APP_SECRET variables only override
    it. The user auth token is personal and is required; both the bridge's
    historical name (QOBUZ_AUTH_TOKEN) and the app-wide one (QOBUZ_USER_TOKEN,
    read by src-tauri/src/download/qobuz.rs) are accepted.
    """
    token = os.getenv("QOBUZ_AUTH_TOKEN") or os.getenv("QOBUZ_USER_TOKEN")
    if not token:
        raise Exception("Qobuz not authenticated (QOBUZ_AUTH_TOKEN or QOBUZ_USER_TOKEN missing)")
    return os.getenv("QOBUZ_APP_ID"), os.getenv("QOBUZ_APP_SECRET"), token


async def _with_qobuz_service(operation):
    import aiohttp
    from services.qobuz_service import QobuzService
    from services.service_base import ServiceCredentials, ServiceType

    app_id, app_secret, token = _qobuz_configuration()
    credentials = ServiceCredentials(
        service_type=ServiceType.QOBUZ,
        token=token,
        app_id=app_id,
        app_secret=app_secret,
    )
    service = QobuzService(credentials)
    # The service constructor resolves the public bundle when the environment
    # does not override it; do not clobber that resolution with empty values.
    service.user_auth_token = token
    service._authenticated = True
    service.session = aiohttp.ClientSession(headers={"X-App-Id": service.APP_ID})
    try:
        return await operation(service)
    finally:
        await service.close()


def get_qobuz_playlists() -> List[Dict[str, Any]]:
    """Get playlists from Qobuz using the current service contract."""
    try:
        return asyncio.run(_with_qobuz_service(lambda service: service.get_user_playlists()))
    except Exception as e:
        raise Exception(f"Qobuz error: {e}")


def get_qobuz_playlist_tracks(playlist_id: str) -> List[Dict[str, Any]]:
    """Get tracks from a Qobuz playlist."""
    async def fetch(service):
        tracks_meta = await service.get_playlist_tracks(playlist_id)
        return [{
            "id": str(t.service_id),
            "title": t.title or "Unknown",
            "artist": ", ".join(t.artists) if t.artists else "Unknown",
            "album": t.album or "",
            "duration_ms": t.duration_ms or 0,
            "isrc": t.isrc,
            "file_path": None,
            "url": getattr(t, "url", None),
        } for t in tracks_meta]

    try:
        return asyncio.run(_with_qobuz_service(fetch))
    except Exception as e:
        raise Exception(f"Qobuz error: {e}")


# ==============================================================================
# TIDAL SERVICE IMPLEMENTATION
# ==============================================================================

def _tidal_configuration():
    """Resolve Tidal credentials from the environment.

    The access token is personal and required. The user id and country code are
    optional: a valid token yields both from the /sessions endpoint, the
    environment variables only override what the session reports.
    """
    token = os.getenv("TIDAL_ACCESS_TOKEN")
    if not token:
        raise Exception("Tidal not authenticated (TIDAL_ACCESS_TOKEN missing)")
    user_id = os.getenv("TIDAL_USER_ID")
    if user_id is not None:
        try:
            user_id = int(user_id)
        except ValueError as exc:
            raise Exception("TIDAL_USER_ID must be an integer") from exc
    return token, user_id, os.getenv("TIDAL_COUNTRY_CODE")


async def _with_tidal_service(operation):
    import aiohttp
    from services.tidal_service import TidalService
    from services.service_base import ServiceCredentials, ServiceType

    token, user_id, country_code = _tidal_configuration()
    credentials = ServiceCredentials(service_type=ServiceType.TIDAL, token=token)
    service = TidalService(credentials)
    service.access_token = token
    service.session = aiohttp.ClientSession()
    try:
        # is_authenticated() requires session_id: without validating the token
        # against /sessions every playlist call silently returned []. The
        # public authenticate() is deliberately avoided here — with a rejected
        # token it falls into the interactive PKCE/OAuth flows, which would
        # corrupt the bridge's JSON stdout and hang until the Rust timeout.
        if not await service._validate_session():
            raise Exception("Tidal authentication failed (TIDAL_ACCESS_TOKEN rejected)")
        if user_id is not None:
            service.user_id = user_id
        service.country_code = country_code or service.country_code or "US"
        return await operation(service)
    finally:
        await service.close()


def get_tidal_playlists() -> List[Dict[str, Any]]:
    """Get playlists from Tidal using the current service contract."""
    try:
        return asyncio.run(_with_tidal_service(lambda service: service.get_user_playlists()))
    except Exception as e:
        raise Exception(f"Tidal error: {e}")


def get_tidal_playlist_tracks(playlist_id: str) -> List[Dict[str, Any]]:
    """Get tracks from a Tidal playlist."""
    try:
        tracks_meta = asyncio.run(
            _with_tidal_service(lambda service: service.get_playlist_tracks(playlist_id))
        )
        tracks = []
        for t in tracks_meta:
            tracks.append({
                "id": str(t.service_id),
                "title": t.title or "Unknown",
                "artist": ", ".join(t.artists) if t.artists else "Unknown",
                "album": t.album or "",
                "duration_ms": t.duration_ms or 0,
                "isrc": t.isrc,
                "file_path": None,
                "url": getattr(t, "url", None),
            })
        return tracks
    except Exception as e:
        raise Exception(f"Tidal error: {e}")


# ==============================================================================
# DEEZER SERVICE IMPLEMENTATION
# ==============================================================================

def _deezer_configuration():
    arl = os.getenv("DEEZER_ARL")
    if not arl:
        raise Exception("Deezer not authenticated (DEEZER_ARL missing)")
    return arl, os.getenv("DEEZER_BLOWFISH_KEY")


async def _with_deezer_service(operation):
    from services.deezer_service import DeezerService
    from services.service_base import ServiceCredentials, ServiceType

    arl, blowfish_key = _deezer_configuration()
    extra = {"arl": arl}
    if blowfish_key:
        extra["blowfish_key"] = blowfish_key
    credentials = ServiceCredentials(
        service_type=ServiceType.DEEZER,
        token=arl,
        extra=extra,
    )
    service = DeezerService(credentials)
    # Without authenticate() the service reports is_authenticated() == False and
    # every playlist call silently returns [].
    if not await service.authenticate():
        await service.close()
        raise Exception("Deezer authentication failed")
    try:
        return await operation(service)
    finally:
        await service.close()


def get_deezer_playlists() -> List[Dict[str, Any]]:
    """Get playlists from Deezer."""
    try:
        return asyncio.run(_with_deezer_service(lambda service: service.get_user_playlists()))
    except Exception as e:
        raise Exception(f"Deezer error: {e}")


def get_deezer_playlist_tracks(playlist_id: str) -> List[Dict[str, Any]]:
    """Get tracks from a Deezer playlist."""
    async def fetch(service):
        tracks_meta = await service.get_playlist_tracks(playlist_id)
        tracks = []
        for t in tracks_meta:
            tracks.append({
                "id": str(t.service_id),
                "title": t.title or "Unknown",
                "artist": ", ".join(t.artists) if t.artists else "Unknown",
                "album": t.album or "",
                "duration_ms": t.duration_ms or 0,
                "isrc": t.isrc,
                "file_path": None,
                "url": getattr(t, "url", None),
            })
        return tracks

    try:
        return asyncio.run(_with_deezer_service(fetch))
    except Exception as e:
        raise Exception(f"Deezer error: {e}")


# ==============================================================================
# SOUNDCLOUD SERVICE IMPLEMENTATION
# ==============================================================================

def _soundcloud_configuration():
    return os.getenv("SOUNDCLOUD_CLIENT_ID") or None, os.getenv("SOUNDCLOUD_AUTH_TOKEN") or None


async def _with_soundcloud_service(operation):
    from services.soundcloud_service import SoundCloudService
    from services.service_base import ServiceCredentials, ServiceType

    client_id, auth_token = _soundcloud_configuration()
    credentials = None
    if client_id or auth_token:
        credentials = ServiceCredentials(
            service_type=ServiceType.SOUNDCLOUD,
            token=auth_token,
            client_id=client_id,
            extra={"client_id": client_id} if client_id else None,
        )
    service = SoundCloudService(credentials)
    # authenticate() creates the aiohttp session the playlist calls rely on and
    # resolves/refreshes the public client_id + app_version pair.
    try:
        if not await service.authenticate():
            raise Exception("SoundCloud authentication failed")
        return await operation(service)
    finally:
        await service.close()


def get_soundcloud_playlists() -> List[Dict[str, Any]]:
    """Get playlists from SoundCloud."""
    try:
        return asyncio.run(_with_soundcloud_service(lambda service: service.get_user_playlists()))
    except Exception as e:
        raise Exception(f"SoundCloud error: {e}")


def get_soundcloud_playlist_tracks(playlist_id: str) -> List[Dict[str, Any]]:
    """Get tracks from a SoundCloud playlist."""
    async def fetch(service):
        tracks_meta = await service.get_playlist_tracks(playlist_id)
        tracks = []
        for t in tracks_meta:
            tracks.append({
                "id": str(t.service_id),
                "title": t.title or "Unknown",
                "artist": ", ".join(t.artists) if t.artists else "Unknown",
                "album": t.album or "",
                "duration_ms": t.duration_ms or 0,
                "isrc": t.isrc,
                "file_path": None,
                "url": getattr(t, "url", None),
            })
        return tracks

    try:
        return asyncio.run(_with_soundcloud_service(fetch))
    except Exception as e:
        raise Exception(f"SoundCloud error: {e}")


# ==============================================================================
# LOCAL PLAYLIST & DATABASE INTEGRATION
# ==============================================================================

def _app_data_db_candidates() -> List[Path]:
    """OS-native locations of the app profile database, per platform.

    Mirrors Tauri's `app_local_data_dir` for the `com.syncify.app` identifier:
    %LOCALAPPDATA% on Windows, ~/Library/Application Support on macOS and
    XDG_DATA_HOME (~/.local/share) on Linux. The Rust host also publishes
    `SYNCIFY_DB_PATH`, which find_syncify_db() prefers before these.
    """
    candidates: List[Path] = []

    local_appdata = os.getenv("LOCALAPPDATA")
    if local_appdata:
        candidates.append(Path(local_appdata) / "com.syncify.app" / "syncify.db")

    candidates.append(
        Path.home() / "Library" / "Application Support" / "com.syncify.app" / "syncify.db"
    )

    xdg_data_home = os.getenv("XDG_DATA_HOME")
    if xdg_data_home:
        candidates.append(Path(xdg_data_home) / "com.syncify.app" / "syncify.db")
    candidates.append(Path.home() / ".local" / "share" / "com.syncify.app" / "syncify.db")

    return candidates


def find_syncify_db() -> Optional[Path]:
    """Find syncify.db on the local machine."""
    env_path = os.getenv("SYNCIFY_DB_PATH")
    if env_path and Path(env_path).is_file():
        return Path(env_path)

    candidates = _app_data_db_candidates() + [
        SCRIPTS_DIR.parent / "src-tauri" / "data" / "syncify.db",
        SCRIPTS_DIR.parent / "data" / "syncify.db",
        SCRIPTS_DIR.parent / "syncify.db",
    ]
    for c in candidates:
        if c.is_file():
            return c
    return None


def get_local_playlists() -> List[Dict[str, Any]]:
    """Get local playlists from SQLite database."""
    db_path = find_syncify_db()
    if not db_path:
        return []

    import sqlite3
    try:
        conn = sqlite3.connect(str(db_path))
        conn.row_factory = sqlite3.Row
        cur = conn.cursor()
        cur.execute("SELECT id, name, description, track_count FROM playlists ORDER BY id ASC")
        rows = cur.fetchall()
        conn.close()
        return [
            {
                "id": str(r["id"]),
                "name": r["name"],
                "description": r["description"] or "",
                "track_count": r["track_count"] or 0,
                "owner": "Local Library",
                "type": "local",
            }
            for r in rows
        ]
    except Exception:
        return []


def parse_m3u_file(path: Path) -> List[Dict[str, Any]]:
    """Parse an existing M3U or M3U8 file into unified track dictionaries."""
    tracks = []
    with open(path, "r", encoding="utf-8", errors="replace") as f:
        lines = [line.strip() for line in f if line.strip()]

    current_title = "Unknown"
    current_artist = "Unknown"
    current_duration_ms = 0
    current_isrc = None

    for line in lines:
        if line.startswith("#EXTINF:"):
            info = line[8:]
            parts = info.split(",", 1)
            try:
                sec = int(parts[0].strip())
                current_duration_ms = max(0, sec * 1000)
            except ValueError:
                current_duration_ms = 0
            if len(parts) > 1:
                artist_title = parts[1].split(" - ", 1)
                if len(artist_title) == 2:
                    current_artist = artist_title[0].strip()
                    current_title = artist_title[1].strip()
                else:
                    current_artist = "Unknown"
                    current_title = parts[1].strip()
        elif line.startswith("# ISRC:"):
            current_isrc = line[7:].strip()
        elif line.startswith("#"):
            continue
        else:
            file_path = line
            if not os.path.isabs(file_path) and not file_path.startswith(("http://", "https://", "file://")):
                file_path = str((path.parent / file_path).resolve())
            tracks.append({
                "id": str(len(tracks) + 1),
                "title": current_title,
                "artist": current_artist,
                "album": "",
                "duration_ms": current_duration_ms,
                "isrc": current_isrc,
                "file_path": file_path,
            })
            current_title = "Unknown"
            current_artist = "Unknown"
            current_duration_ms = 0
            current_isrc = None

    return tracks


ALLOWED_PLAYLIST_EXTENSIONS = (".json", ".m3u", ".m3u8")
MAX_PLAYLIST_FILE_SIZE_BYTES = 10 * 1024 * 1024  # 10 MB

_PROTECTED_UNIX_ROOTS = (
    "/etc",
    "/proc",
    "/sys",
    "/dev",
    "/var",
    "/usr",
    "/bin",
    "/sbin",
    "/boot",
    "/lib",
)

_PROTECTED_PATH_SUBSTRINGS = (
    "/.ssh",
    "/.gnupg",
    "/.aws",
    "/.config/autostart",
    "/.local/bin",
    ":/windows/",
    ":/program files",
)


def _is_protected_system_path(path: Path) -> bool:
    """Return True if path points into a protected OS or credential directory."""
    path_str = str(path).replace("\\", "/")
    lower = path_str.lower()
    in_unix_root = any(
        path_str == root or path_str.startswith(f"{root}/")
        for root in _PROTECTED_UNIX_ROOTS
    ) and not path_str.startswith("/var/home/")
    if in_unix_root:
        return True
    return any(part in lower for part in _PROTECTED_PATH_SUBSTRINGS)


def _configured_library_roots_from_db() -> List[Path]:
    """Read configured library roots from syncify.db if available."""
    db_path = find_syncify_db()
    if not db_path:
        return []

    import sqlite3

    roots: List[Path] = []
    try:
        conn = sqlite3.connect(str(db_path))
        cur = conn.cursor()
        try:
            row = cur.execute(
                "SELECT value FROM settings WHERE key = 'library_roots'"
            ).fetchone()
            if row and row[0]:
                stored = json.loads(row[0])
                if isinstance(stored, list):
                    for item in stored:
                        if isinstance(item, dict) and not item.get("removed", False):
                            raw = str(item.get("path") or "").strip()
                            if raw:
                                roots.append(Path(raw))
        except Exception:
            pass

        try:
            row = cur.execute(
                "SELECT base_folder FROM folder_settings WHERE id = 1 "
                "AND base_folder IS NOT NULL AND TRIM(base_folder) != ''"
            ).fetchone()
            if row and row[0]:
                roots.append(Path(str(row[0]).strip()))
        except Exception:
            pass

        try:
            row = cur.execute(
                "SELECT value FROM settings "
                "WHERE key IN ('dl_download_path', 'download_dir', 'download_path') "
                "AND value IS NOT NULL AND TRIM(value) != '' "
                "ORDER BY CASE key WHEN 'dl_download_path' THEN 1 "
                "WHEN 'download_dir' THEN 2 ELSE 3 END LIMIT 1"
            ).fetchone()
            if row and row[0]:
                roots.append(Path(str(row[0]).strip()))
        except Exception:
            pass

        conn.close()
    except Exception:
        return []

    return roots


def _get_allowed_playlist_read_directories() -> List[Path]:
    """Return allowed base directories for local playlist file reads.

    Confined to app data, Music, Downloads, Documents, and configured library roots.
    """
    candidates: List[Path] = []

    local_appdata = os.getenv("LOCALAPPDATA")
    if local_appdata:
        candidates.append(Path(local_appdata) / "com.syncify.app")

    appdata = os.getenv("APPDATA")
    if appdata:
        candidates.append(Path(appdata) / "com.syncify.app")

    xdg_data_home = os.getenv("XDG_DATA_HOME")
    if xdg_data_home:
        candidates.append(Path(xdg_data_home) / "com.syncify.app")

    home = Path.home()
    candidates.extend([
        home / "Library" / "Application Support" / "com.syncify.app",
        home / ".local" / "share" / "com.syncify.app",
        home / "Music",
        home / "Downloads",
        home / "Documents",
    ])

    for env_var in ("XDG_MUSIC_DIR", "XDG_DOWNLOAD_DIR", "XDG_DOCUMENTS_DIR"):
        env_dir = os.getenv(env_var)
        if env_dir:
            candidates.append(Path(env_dir))

    candidates.extend(_configured_library_roots_from_db())

    allowed: List[Path] = []
    seen = set()
    for base in candidates:
        if not base.is_absolute() or _is_protected_system_path(base):
            continue
        try:
            resolved = base.resolve(strict=False)
        except OSError:
            continue
        if _is_protected_system_path(resolved):
            continue
        key = str(resolved)
        if key not in seen:
            seen.add(key)
            allowed.append(resolved)
    return allowed


def _looks_like_local_playlist_path(playlist_id: str) -> bool:
    """Return True if playlist_id looks like a filesystem path rather than a DB ID/name."""
    if "/" in playlist_id or "\\" in playlist_id:
        return True
    return Path(playlist_id).suffix.lower() in ALLOWED_PLAYLIST_EXTENSIONS


def _validate_local_playlist_path(
    path_str: str,
    allowed_bases: Optional[List[Path]] = None,
) -> Path:
    """Validate and canonicalize a local playlist path before opening it.

    Enforces:
    - Non-empty, non-flag, absolute path
    - No '..' traversal segments (POSIX or Windows separators)
    - No hidden files (before or after symlink resolution)
    - Extension whitelist: .json, .m3u, .m3u8 (case-insensitive, before and after resolution)
    - No protected system/credential directories
    - Containment inside allowed base directories after symlink resolution
    - Existing regular file within MAX_PLAYLIST_FILE_SIZE_BYTES (10 MB)
    """
    raw = (path_str or "").strip()
    if not raw:
        raise PermissionError("Access denied: playlist path cannot be empty")
    if raw.startswith("-"):
        raise PermissionError("Access denied: playlist path cannot start with '-'")

    if any(seg == ".." for seg in re.split(r"[/\\]", raw)):
        raise PermissionError("Access denied: playlist path cannot contain '..'")

    p = Path(raw)
    if not p.is_absolute():
        raise PermissionError("Access denied: playlist path must be absolute")

    if _is_protected_system_path(p):
        raise PermissionError("Access denied: protected system path is not allowed")

    if not p.name or p.name.startswith("."):
        raise PermissionError("Access denied: hidden or configuration files cannot be read")

    if p.suffix.lower() not in ALLOWED_PLAYLIST_EXTENSIONS:
        raise PermissionError(
            f"Access denied: '{p.suffix or '(none)'}' files cannot be read as playlists. "
            f"Allowed: {', '.join(ALLOWED_PLAYLIST_EXTENSIONS)}"
        )

    bases = (
        [b.resolve(strict=False) for b in allowed_bases if not _is_protected_system_path(b)]
        if allowed_bases is not None
        else _get_allowed_playlist_read_directories()
    )
    if not bases:
        raise PermissionError("Access denied: no allowed playlist directories are defined")

    try:
        if p.is_symlink() or p.exists():
            lstat = os.lstat(p)
            if lstat.st_size > MAX_PLAYLIST_FILE_SIZE_BYTES:
                raise PermissionError(
                    f"Access denied: playlist file exceeds 10 MB limit ({lstat.st_size} bytes)"
                )
    except PermissionError:
        raise
    except OSError:
        pass

    try:
        resolved = p.resolve(strict=False)
    except OSError as exc:
        raise PermissionError(f"Access denied: could not resolve playlist path: {exc}") from exc

    if _is_protected_system_path(resolved):
        raise PermissionError("Access denied: protected system path is not allowed")

    if not resolved.name or resolved.name.startswith("."):
        raise PermissionError("Access denied: hidden or configuration files cannot be read")

    if resolved.suffix.lower() not in ALLOWED_PLAYLIST_EXTENSIONS:
        raise PermissionError(
            f"Access denied: resolved file '{resolved.suffix or '(none)'}' is not an allowed playlist extension"
        )

    in_allowed_base = False
    for base in bases:
        if resolved != base and resolved.is_relative_to(base):
            in_allowed_base = True
            break

    if not in_allowed_base:
        raise PermissionError(
            "Access denied: playlist file is outside the allowed directories"
        )

    if not resolved.exists():
        raise FileNotFoundError(f"Local playlist file not found: {path_str}")

    if not resolved.is_file():
        raise PermissionError("Access denied: playlist path must point to a regular file")

    size = resolved.stat().st_size
    if size > MAX_PLAYLIST_FILE_SIZE_BYTES:
        raise PermissionError(
            f"Access denied: playlist file exceeds 10 MB limit ({size} bytes)"
        )

    return resolved


def get_local_playlist_tracks(playlist_id: str) -> List[Dict[str, Any]]:
    """Get tracks from a local file (JSON / M3U / M3U8) or from the local SQLite database."""
    p = Path(playlist_id)
    if _looks_like_local_playlist_path(playlist_id) or p.is_file():
        safe_path = _validate_local_playlist_path(playlist_id)
        suffix = safe_path.suffix.lower()
        if suffix == ".json":
            with open(safe_path, "r", encoding="utf-8") as f:
                data = json.load(f)
            raw = data if isinstance(data, list) else data.get("tracks", [])
            tracks = []
            for t in raw:
                tracks.append({
                    "id": str(t.get("id", "")),
                    "title": t.get("title") or t.get("name") or "Unknown",
                    "artist": t.get("artist") or t.get("artist_name") or "Unknown",
                    "album": t.get("album") or t.get("album_title") or "",
                    "duration_ms": t.get("duration_ms", 0),
                    "isrc": t.get("isrc"),
                    "file_path": t.get("file_path") or t.get("path"),
                    "uri": t.get("uri"),
                    "url": t.get("url"),
                })
            return tracks

        if suffix in (".m3u", ".m3u8"):
            return parse_m3u_file(safe_path)

    db_path = find_syncify_db()
    if db_path:
        import sqlite3
        try:
            conn = sqlite3.connect(str(db_path))
            conn.row_factory = sqlite3.Row
            cur = conn.cursor()
            query = """
                SELECT 
                    t.id,
                    t.title,
                    t.artist_name,
                    t.album_title,
                    t.duration_ms,
                    t.isrc,
                    d.file_path
                FROM playlist_tracks pt
                INNER JOIN tracks t ON t.id = pt.track_id
                LEFT JOIN downloads d ON d.track_id = t.id
                WHERE pt.playlist_id = ? 
                   OR pt.playlist_id IN (SELECT id FROM playlists WHERE service_playlist_id = ? OR name = ?)
                ORDER BY pt.position ASC, t.id ASC
            """
            cur.execute(query, (playlist_id, playlist_id, playlist_id))
            rows = cur.fetchall()
            conn.close()
            if rows:
                return [
                    {
                        "id": str(r["id"]),
                        "title": r["title"] or "Unknown",
                        "artist": r["artist_name"] or "Unknown",
                        "album": r["album_title"] or "",
                        "duration_ms": r["duration_ms"] or 0,
                        "isrc": r["isrc"],
                        "file_path": r["file_path"],
                    }
                    for r in rows
                ]
        except Exception:
            pass

    if p.suffix.lower() in (".json", ".m3u", ".m3u8") or "/" in playlist_id or "\\" in playlist_id:
        raise FileNotFoundError(f"Local playlist file not found: {playlist_id}")
    raise Exception(f"Local playlist '{playlist_id}' not found in database or filesystem")


# ==============================================================================
# DISPATCHER & EXPORT FUNCTIONS
# ==============================================================================

def get_tracks_for_service(service: str, playlist_id: str) -> List[Dict[str, Any]]:
    """Retrieve tracks for any supported streaming service or local playlist."""
    svc = service.lower()
    if svc == "spotify":
        return get_spotify_playlist_tracks(playlist_id)
    elif svc == "qobuz":
        return get_qobuz_playlist_tracks(playlist_id)
    elif svc == "tidal":
        return get_tidal_playlist_tracks(playlist_id)
    elif svc == "deezer":
        return get_deezer_playlist_tracks(playlist_id)
    elif svc == "soundcloud":
        return get_soundcloud_playlist_tracks(playlist_id)
    elif svc in ("local", "file", "library"):
        return get_local_playlist_tracks(playlist_id)
    else:
        raise ValueError(f"Unsupported service: {service}")


def build_m3u_content(tracks: List[Dict[str, Any]]) -> str:
    """Generate valid M3U / M3U8 formatted playlist text with #EXTM3U and file paths."""
    lines = ["#EXTM3U"]
    for track in tracks:
        duration_ms = track.get("duration_ms")
        try:
            secs = max(0, int(duration_ms) // 1000) if duration_ms is not None else 0
        except (ValueError, TypeError):
            secs = 0

        artist = (track.get("artist") or track.get("artist_name") or "Unknown").strip()
        title = (track.get("title") or track.get("name") or "Unknown").strip()
        lines.append(f"#EXTINF:{secs},{artist} - {title}")

        # Resource line (file path, URI, URL, or fallback)
        file_path = track.get("file_path") or track.get("path")
        if file_path:
            lines.append(str(file_path))
        elif track.get("uri"):
            lines.append(str(track["uri"]))
        elif track.get("url"):
            lines.append(str(track["url"]))
        else:
            lines.append(f"{artist} - {title}.mp3")

    return "\n".join(lines) + "\n"


def export_playlist_data(
    service: str,
    playlist_id: str,
    format_type: str = "json",
    output_path: Optional[str] = None,
) -> Dict[str, Any]:
    """Retrieve tracks and generate export payload in the requested format (json, m3u, m3u8)."""
    service_norm = service.lower()
    fmt_norm = format_type.lower()
    tracks = get_tracks_for_service(service_norm, playlist_id)

    if fmt_norm == "json":
        result = {
            "service": service_norm,
            "playlist_id": playlist_id,
            "track_count": len(tracks),
            "tracks": tracks,
        }
        if output_path:
            out_p = Path(output_path)
            out_p.parent.mkdir(parents=True, exist_ok=True)
            with open(out_p, "w", encoding="utf-8") as f:
                json.dump(result, f, indent=2, ensure_ascii=False)
            result["output_file"] = str(out_p)
        return result

    elif fmt_norm in ("m3u", "m3u8"):
        content = build_m3u_content(tracks)
        result = {
            "service": service_norm,
            "playlist_id": playlist_id,
            "format": fmt_norm,
            "track_count": len(tracks),
            "content": content,
        }
        if output_path:
            out_p = Path(output_path)
            out_p.parent.mkdir(parents=True, exist_ok=True)
            with open(out_p, "w", encoding="utf-8") as f:
                f.write(content)
            result["output_file"] = str(out_p)
        return result

    else:
        raise ValueError(f"Unknown format: {format_type}. Allowed: json, m3u, m3u8")


# ==============================================================================
# CLI COMMAND HANDLERS
# ==============================================================================

def list_playlists(service: str):
    """List playlists from a service."""
    service_norm = service.lower()
    try:
        if service_norm == "spotify":
            playlists = get_spotify_playlists()
        elif service_norm == "qobuz":
            playlists = get_qobuz_playlists()
        elif service_norm == "tidal":
            playlists = get_tidal_playlists()
        elif service_norm == "deezer":
            playlists = get_deezer_playlists()
        elif service_norm == "soundcloud":
            playlists = get_soundcloud_playlists()
        elif service_norm in ("local", "library"):
            playlists = get_local_playlists()
        else:
            raise BridgeFailure(f"Unsupported service: {service}")

        return {
            "service": service_norm,
            "count": len(playlists),
            "playlists": playlists,
        }
    except Exception as e:
        raise BridgeFailure(str(e))


def get_playlist(service: str, playlist_id: str):
    """Get playlist tracks from a service or local source."""
    try:
        tracks = get_tracks_for_service(service, playlist_id)
        return {
            "service": service.lower(),
            "playlist_id": playlist_id,
            "track_count": len(tracks),
            "tracks": tracks,
        }
    except Exception as e:
        raise BridgeFailure(str(e))


def export_playlist(service: str, playlist_id: str, format_type: str = "json", output_path: Optional[str] = None):
    """Export playlist to a file format (json, m3u, m3u8)."""
    try:
        data = export_playlist_data(service, playlist_id, format_type, output_path)
        return data
    except Exception as e:
        raise BridgeFailure(str(e))


# Services whose catalogs can address a track by ISRC. SoundCloud is absent on
# purpose: its API does not expose ISRCs, so an ISRC transfer to it is impossible.
ISRC_TARGET_SERVICES = ("spotify", "qobuz", "tidal", "deezer")

MATCH_NOTE = (
    "ISRC availability is evaluated locally: the target service catalog is NOT queried. "
    "Entries without an ISRC need title/artist matching before they can be transferred."
)


def normalize_isrc(value: Any) -> str:
    """Normalize an ISRC (uppercase, separators removed) as the rest of the codebase does."""
    if not value:
        return ""
    return re.sub(r"[\s\-_]", "", str(value)).upper()


def classify_playlist_by_isrc(playlist_file: str, target_service: str) -> Dict[str, Any]:
    """
    Split the entries of a playlist file into those carrying an ISRC and those that do not.

    The target service catalog is deliberately NOT queried: no service in the stack
    exposes an ISRC lookup, so the only answer this bridge can give offline is whether
    each entry carries the identifier a cross-service transfer needs. Real ISRC
    resolution happens in Rust against the local library
    (src-tauri/src/commands/playlists.rs::match_entry_to_track).
    """
    service_norm = target_service.lower()
    if service_norm not in ISRC_TARGET_SERVICES:
        raise ValueError(
            f"Unsupported target service for ISRC transfer: {target_service}. "
            f"Supported: {', '.join(ISRC_TARGET_SERVICES)}"
        )

    safe_path = _validate_local_playlist_path(playlist_file)
    suffix = safe_path.suffix.lower()
    if suffix in (".m3u", ".m3u8"):
        tracks = parse_m3u_file(safe_path)
    elif suffix == ".json":
        with open(safe_path, "r", encoding="utf-8") as f:
            playlist_data = json.load(f)
        tracks = playlist_data.get("tracks", []) if isinstance(playlist_data, dict) else playlist_data
    else:
        raise PermissionError(
            f"Access denied: unsupported playlist file extension '{suffix or '(none)'}'"
        )

    matchable = []
    unmatchable = []

    for track in tracks:
        isrc = normalize_isrc(track.get("isrc"))
        entry = {
            "title": track.get("title"),
            "artist": track.get("artist"),
        }
        if isrc:
            matchable.append({**entry, "isrc": isrc})
        else:
            unmatchable.append(entry)

    return {
        "target_service": service_norm,
        "service_queried": False,
        "matching": "isrc-availability",
        "total_tracks": len(tracks),
        "matchable": len(matchable),
        "unmatchable": len(unmatchable),
        "matchable_tracks": matchable,
        "unmatchable_tracks": unmatchable,
        "note": MATCH_NOTE,
    }


def match_playlist_tracks(playlist_file: str, target_service: str):
    """Classify playlist entries by ISRC availability for a transfer to `target_service`."""
    try:
        return classify_playlist_by_isrc(playlist_file, target_service)
    except Exception as e:
        raise BridgeFailure(str(e))


def main():
    import argparse

    parser = argparse.ArgumentParser(description="Playlist sync between services and local library")
    subparsers = parser.add_subparsers(dest="command", required=True)

    # List command
    list_parser = subparsers.add_parser("list", help="List playlists from service")
    list_parser.add_argument("service", help="Service name (spotify, qobuz, tidal, deezer, soundcloud, local)")

    # Get command
    get_parser = subparsers.add_parser("get", help="Get playlist tracks")
    get_parser.add_argument("service", help="Service name")
    get_parser.add_argument("playlist_id", help="Playlist ID or path to local playlist")

    # Export command
    export_parser = subparsers.add_parser("export", help="Export playlist")
    export_parser.add_argument("service", help="Service name (spotify, qobuz, tidal, deezer, soundcloud, local)")
    export_parser.add_argument("playlist_id", help="Playlist ID or path to local playlist")
    export_parser.add_argument(
        "--format", "-f", default="json",
        choices=["json", "m3u", "m3u8"], help="Export format (json, m3u, m3u8)"
    )
    export_parser.add_argument("--output", "-o", default=None, help="Optional output file destination")

    # Match command
    match_parser = subparsers.add_parser(
        "match",
        help="Classify playlist entries by ISRC availability for a transfer (no service query)",
    )
    match_parser.add_argument("playlist_file", help="Path to exported playlist file (JSON, M3U, M3U8)")
    match_parser.add_argument(
        "target_service",
        help="Target service the playlist would be transferred to (spotify, qobuz, tidal, deezer)",
    )

    return run(_handle, parse=parser.parse_args)


def _handle(args):
    if args.command == "list":
        return list_playlists(args.service)
    elif args.command == "get":
        return get_playlist(args.service, args.playlist_id)
    elif args.command == "export":
        return export_playlist(args.service, args.playlist_id, args.format, args.output)
    elif args.command == "match":
        return match_playlist_tracks(args.playlist_file, args.target_service)
    raise BridgeFailure("Unknown command: %s" % args.command)


if __name__ == "__main__":
    sys.exit(main())
