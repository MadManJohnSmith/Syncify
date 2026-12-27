"""
Tidal Authentication Service - Device Code Flow.

Based on streamrip's proven implementation.
Opens verification URL in user's browser for login.
"""

import asyncio
import json
import os
import re
import sys
import time
from pathlib import Path
from typing import Any
from urllib.parse import urlparse

import aiohttp


class MissingTidalCredentialsError(RuntimeError):
    """Raised when a required Tidal OAuth credential is not configured."""


# PUBLIC credentials of Tidal's official desktop client, the same ones
# open-source clients use (device flow and PKCE). They are NOT anyone's
# personal credentials and must NOT be replaced again with placeholders under
# the assumption that they are private secrets. The user's PERSONAL credentials
# (tokens) go through the keychain or the account configuration; environment
# variables and stored credentials take priority over these values.
PUBLIC_TIDAL_CLIENT_ID = "fX2JxdmntZWK0ixT"
PUBLIC_TIDAL_CLIENT_SECRET = "xeuPmY7nbpZ9IIbLAcQ93shka1VNheUAqN6IcszjTG8="
PUBLIC_TIDAL_CLIENT_ID_PKCE = "6BDSRdpK9hqEBTgU"


def _resolve_credential(credentials: Any, attribute: str, env_var: str, label: str) -> str:
    """Resolve a Tidal OAuth credential: stored credentials, then env, then the public client default."""
    value = getattr(credentials, attribute, None) if credentials is not None else None
    if not value:
        value = os.getenv(env_var)
    if not value or not str(value).strip():
        value = PUBLIC_TIDAL_CLIENT_CREDENTIALS.get(env_var)
    if not value or not str(value).strip():
        raise MissingTidalCredentialsError(
            f"{label} is required for Tidal authentication. Set the {env_var} environment "
            "variable (see .env.example) or store the credential in the account configuration."
        )
    return str(value).strip()


PUBLIC_TIDAL_CLIENT_CREDENTIALS = {
    "TIDAL_CLIENT_ID": PUBLIC_TIDAL_CLIENT_ID,
    "TIDAL_CLIENT_SECRET": PUBLIC_TIDAL_CLIENT_SECRET,
    "TIDAL_CLIENT_ID_PKCE": PUBLIC_TIDAL_CLIENT_ID_PKCE,
}


def resolve_tidal_client_id(credentials: Any = None) -> str:
    """Resolve the Tidal OAuth client id (device code flow)."""
    return _resolve_credential(credentials, "client_id", "TIDAL_CLIENT_ID", "Tidal client id")


def resolve_tidal_client_secret(credentials: Any = None) -> str:
    """Resolve the Tidal OAuth client secret (device code flow)."""
    return _resolve_credential(credentials, "client_secret", "TIDAL_CLIENT_SECRET", "Tidal client secret")


def resolve_tidal_pkce_client_id() -> str:
    """Resolve the Tidal PKCE client id (public client, Hi-Res / HiFi+ flow)."""
    return _resolve_credential(None, "client_id", "TIDAL_CLIENT_ID_PKCE", "Tidal PKCE client id")


_HOST_LABEL_RE = re.compile(r"^[a-z0-9-]+$")


def is_tidal_verification_url(url: str) -> bool:
    """Return True iff `url` is an HTTPS tidal.com / *.tidal.com URL without credentials.

    Matches Rust `is_tidal_browser_url` in `src-tauri/src/commands/account_login.rs`.
    """
    if not isinstance(url, str) or not url:
        return False
    if any(c.isspace() or ord(c) < 0x20 or ord(c) == 0x7f for c in url):
        return False
    try:
        parsed = urlparse(url)
    except ValueError:
        return False
    if parsed.scheme != "https":
        return False
    if parsed.username is not None or parsed.password is not None:
        return False
    if "@" in parsed.netloc or "\\" in parsed.netloc:
        return False
    hostname = (parsed.hostname or "").rstrip(".").lower()
    if not hostname:
        return False
    labels = hostname.split(".")
    if not all(_HOST_LABEL_RE.match(label) for label in labels):
        return False
    return hostname == "tidal.com" or hostname.endswith(".tidal.com")


def normalize_tidal_verification_url(raw_url: str) -> str:
    """Normalize a Tidal verification URL and enforce the HTTPS tidal.com allowlist.

    Tidal's API can omit the scheme (e.g. ``link.tidal.com/ABC123``). Only
    prepend ``https://`` when ``://`` is absent, the string does not start with
    ``/``, and no ``:`` precedes the first ``/``.
    """
    if not isinstance(raw_url, str):
        raise ValueError(f"Invalid Tidal verification URL: {raw_url!r}")
    candidate = raw_url.strip()
    if not candidate:
        raise ValueError("Invalid Tidal verification URL: empty URL")
    first_slash = candidate.find("/")
    prefix = candidate if first_slash == -1 else candidate[:first_slash]
    if "://" not in candidate and not candidate.startswith("/") and ":" not in prefix:
        candidate = f"https://{candidate}"
    if not is_tidal_verification_url(candidate):
        raise ValueError(f"Invalid Tidal verification URL: {raw_url!r}")
    return candidate


class TidalAuth:
    """
    Tidal authentication via OAuth device code flow.

    Credentials are resolved from the stored account configuration, the
    environment (TIDAL_CLIENT_ID / TIDAL_CLIENT_SECRET), or the public desktop
    client defaults; user tokens are never embedded in the source tree.
    """

    # OAuth endpoints
    AUTH_URL = "https://auth.tidal.com/v1/oauth2"
    API_BASE = "https://api.tidal.com/v1"

    @property
    def client_id(self) -> str:
        """Tidal OAuth client id resolved from the environment."""
        return resolve_tidal_client_id()

    @property
    def client_secret(self) -> str:
        """Tidal OAuth client secret resolved from the environment."""
        return resolve_tidal_client_secret()

    def __init__(self, credentials_file: Path | None = None, verbose: bool = False):
        self.credentials_file = credentials_file
        self.verbose = verbose
        self.session: aiohttp.ClientSession | None = None
        self._stored_tokens: dict[str, Any] | None = None
    
    def _log(self, message: str):
        if self.verbose:
            print(f"[Tidal Auth] {message}", flush=True)
    
    def get_stored_tokens(self) -> dict[str, Any] | None:
        """Get stored tokens from memory or credentials cache file."""
        if self._stored_tokens and self._stored_tokens.get("access_token"):
            return self._stored_tokens
        try:
            if self.credentials_file and self.credentials_file.exists():
                with open(self.credentials_file) as f:
                    cache = json.load(f)
                    tidal_data = cache.get("tidal", {})
                    if tidal_data.get("access_token"):
                        return tidal_data
        except Exception as e:
            self._log(f"Error reading credentials: {e}")
        return None
    
    def save_tokens(self, tokens: dict[str, Any]) -> bool:
        """Save tokens in memory (and to credentials cache only if explicitly configured)."""
        self._stored_tokens = tokens
        if self.credentials_file:
            try:
                cache = {}
                if self.credentials_file.exists():
                    with open(self.credentials_file) as f:
                        cache = json.load(f)
                
                cache["tidal"] = tokens
                
                with open(self.credentials_file, 'w') as f:
                    json.dump(cache, f, indent=2)
                
                self._log("Tokens saved successfully")
                return True
            except Exception as e:
                self._log(f"Error saving tokens: {e}")
                return False
        return True
    
    def clear_tokens(self) -> bool:
        """Clear stored tokens."""
        self._stored_tokens = None
        if self.credentials_file and self.credentials_file.exists():
            try:
                with open(self.credentials_file) as f:
                    cache = json.load(f)
                
                if "tidal" in cache:
                    del cache["tidal"]
                    
                    with open(self.credentials_file, 'w') as f:
                        json.dump(cache, f, indent=2)
            
                self._log("Tokens cleared")
                return True
            except Exception as e:
                self._log(f"Error clearing tokens: {e}")
                return False
        return True
    
    async def refresh_access_token(self) -> tuple[bool, str]:
        """Refresh the access token using stored refresh_token."""
        tokens = self.get_stored_tokens()
        if not tokens or not tokens.get("refresh_token"):
            return False, "No refresh token available"
        
        self._log("Refreshing access token...")
        
        try:
            async with aiohttp.ClientSession() as session:
                data = {
                    "client_id": self.client_id,
                    "refresh_token": tokens["refresh_token"],
                    "grant_type": "refresh_token",
                    "scope": "r_usr+w_usr+w_sub",
                }
                auth = aiohttp.BasicAuth(login=self.client_id, password=self.client_secret)
                
                async with session.post(f"{self.AUTH_URL}/token", data=data, auth=auth) as resp:
                    http_status = getattr(resp, "status", None)
                    result = await resp.json()

                has_access_token = isinstance(result, dict) and "access_token" in result
                has_refresh_token = isinstance(result, dict) and "refresh_token" in result
                self._log(
                    f"Refresh response: status={http_status} "
                    f"has_access_token={has_access_token} "
                    f"has_refresh_token={has_refresh_token}"
                )
                
                if "access_token" in result:
                    # Update stored tokens
                    tokens["access_token"] = result["access_token"]
                    tokens["token_expiry"] = result.get("expires_in", 14400) + time.time()
                    if "refresh_token" in result:
                        tokens["refresh_token"] = result["refresh_token"]
                    
                    self.save_tokens(tokens)
                    return True, "Token refreshed successfully"
                else:
                    return False, result.get("error_description", "Refresh failed")
        except Exception as e:
            self._log(f"Refresh error: {e}")
            return False, str(e)
    
    async def _api_post(self, url: str, data: dict, auth: aiohttp.BasicAuth | None = None) -> dict:
        """Post to the Tidal API."""
        async with self.session.post(url, data=data, auth=auth) as resp:
            return await resp.json()
    
    async def _get_device_code(self) -> tuple[str, str]:
        """Get the device code and verification URL."""
        data = {
            "client_id": self.client_id,
            "scope": "r_usr+w_usr+w_sub",
        }
        resp = await self._api_post(f"{self.AUTH_URL}/device_authorization", data)
        
        if resp.get("status", 200) != 200:
            raise Exception(f"Device authorization failed: {resp}")
        
        verification_url = normalize_tidal_verification_url(
            resp.get("verificationUriComplete", "")
        )
        
        return resp["deviceCode"], verification_url
    
    async def _get_auth_status(self, device_code: str) -> tuple[int, dict[str, Any]]:
        """
        Check if the user has logged in.
        
        Returns:
            (status_code, auth_info)
            status_code: 0 = success, 1 = error, 2 = pending
        """
        data = {
            "client_id": self.client_id,
            "device_code": device_code,
            "grant_type": "urn:ietf:params:oauth:grant-type:device_code",
            "scope": "r_usr+w_usr+w_sub",
        }

        auth = aiohttp.BasicAuth(login=self.client_id, password=self.client_secret)
        resp = await self._api_post(f"{self.AUTH_URL}/token", data, auth)

        resp_status = resp.get("status", 200) if isinstance(resp, dict) else None
        has_access_token = isinstance(resp, dict) and "access_token" in resp
        has_refresh_token = isinstance(resp, dict) and "refresh_token" in resp
        self._log(
            f"Token response: status={resp_status} "
            f"has_access_token={has_access_token} "
            f"has_refresh_token={has_refresh_token}"
        )
        
        if "status" in resp and resp["status"] != 200:
            if resp["status"] == 400 and resp.get("sub_status") == 1002:
                # Authorization pending
                return 2, {}
            else:
                return 1, {}
        
        # Success!
        ret = {
            "user_id": resp["user"]["userId"],
            "country_code": resp["user"]["countryCode"],
            "access_token": resp["access_token"],
            "refresh_token": resp["refresh_token"],
            "token_expiry": resp["expires_in"] + time.time(),
            # Identity hint: the token response user object may carry the
            # username/email such a session would otherwise need a second API
            # call for. Rust validates it before showing anything.
            "user": resp.get("user", {}),
        }
        return 0, ret
    
    async def login_with_device_code(self, timeout_seconds: int = 300) -> tuple[bool, str, dict[str, Any]]:
        """
        Authenticate using OAuth device code flow.
        
        Opens verification URL in user's real browser (no bot detection).
        
        Returns:
            (success, message, device_info)
        """
        from services.browser_launcher import open_in_system_browser
        
        self._log("Starting device code authorization flow...")
        
        try:
            self.session = aiohttp.ClientSession()
            
            # Step 1: Get device code
            device_code, verification_url = await self._get_device_code()
            verification_url = normalize_tidal_verification_url(verification_url)
            
            device_info = {
                "verification_url": verification_url,
                "device_code": device_code,
            }
            
            self._log(f"Got device code. URL: {verification_url}")
            
            # Step 2: Open browser IMMEDIATELY so user can log in while we poll.
            # The URL is announced on stderr before trying: stdout stays
            # reserved for auth_bridge.py's JSON and Rust logs stderr, so
            # that is the only thing that survives if the process dies or swallows
            # the error. `open_in_system_browser` returns False without raising when
            # the desktop has no URL handler, and that used to pass for
            # "connected": the user was left waiting without seeing anything.
            print(f"[Tidal Auth] Open this URL to continue: {verification_url}", file=sys.stderr, flush=True)
            opened = False
            try:
                opened = open_in_system_browser(verification_url)
            except Exception as e:
                print(f"[Tidal Auth] Failed to open browser: {e}", file=sys.stderr, flush=True)

            if not opened:
                message = (
                    "Could not open the browser automatically. "
                    f"Open this URL to connect Tidal: {verification_url}"
                )
                print(f"[Tidal Auth] {message}", file=sys.stderr, flush=True)
                await self.session.close()
                return False, message, device_info
            
            # Step 3: Poll for authorization
            interval = 2  # seconds
            elapsed = 0
            self._log(f"Polling for authorization (timeout: {timeout_seconds}s)...")
            
            while elapsed < timeout_seconds:
                await asyncio.sleep(interval)
                elapsed += interval
                
                status, auth_info = await self._get_auth_status(device_code)
                
                if status == 0:
                    # Success!
                    self.save_tokens(auth_info)
                    await self.session.close()
                    return True, "Successfully connected to Tidal", device_info
                elif status == 1:
                    # Error
                    await self.session.close()
                    return False, "Authorization failed", device_info
                # status == 2: pending, continue polling
            
            await self.session.close()
            return False, "Authorization timed out", device_info
            
        except Exception as e:
            self._log(f"Device code flow error: {e}")
            if self.session:
                await self.session.close()
            return False, f"Error: {str(e)}", {}
    
    def get_status(self) -> dict[str, Any]:
        """Get current Tidal connection status."""
        tokens = self.get_stored_tokens()
        
        if not tokens or not tokens.get("access_token"):
            return {
                "status": "success",
                "connected": False,
                "message": "Not connected",
                "user_id": None
            }
        
        # Check if token is expired
        token_expiry = tokens.get("token_expiry", 0)
        if token_expiry and time.time() > token_expiry:
            return {
                "status": "success",
                "connected": False,
                "message": "Token expired",
                "user_id": None
            }
        
        return {
            "status": "success",
            "connected": True,
            "message": "Connected",
            "user_id": tokens.get("user_id")
        }


# Convenience functions for GUI bridge
async def _async_tidal_login_start(auth: TidalAuth | None = None) -> dict:
    """Start of the device code flow WITHOUT opening any browser.

    In-app webview login (issue #84): returns the device code and the FULL
    verification URL so the app can open it in its own window; polling happens
    separately in `_async_tidal_login_poll`. No `open_in_system_browser` here —
    the bridge must not launch a browser on this path.
    """
    if auth is None:
        auth = TidalAuth(verbose=True)
    auth.session = aiohttp.ClientSession()
    try:
        device_code, verification_url = await auth._get_device_code()
        verification_url = normalize_tidal_verification_url(verification_url)
        # The device code is issued here; each subprocess owns its own session
        # (start and poll are separate invocations from Rust), so no session
        # survives this call.
        if auth.session:
            await auth.session.close()
            auth.session = None
        return {
            "status": "success",
            "message": "Device code created; waiting for user authorization",
            "device_code": device_code,
            "verification_url": verification_url,
        }
    except Exception as e:
        if auth.session:
            await auth.session.close()
            auth.session = None
        return {"status": "error", "message": f"Error: {str(e)}"}


async def _async_tidal_login_poll(device_code: str, auth: TidalAuth | None = None,
                                  timeout_seconds: int = 300) -> dict:
    """Poll for authorization of a device code started with login_start.

    Same polling contract as `login_with_device_code` (status 0/1/2) but WITHOUT
    opening a browser: the app's webview is the only surface the user sees.
    Returns the token payload shape the auth bridge expects on success.
    """
    if auth is None:
        auth = TidalAuth(verbose=False)
    if not device_code or not str(device_code).strip():
        return {"status": "error", "message": "No device code provided", "device_info": {}}

    own_session = auth.session is None
    if own_session:
        auth.session = aiohttp.ClientSession()
    try:
        interval = 2  # seconds
        elapsed = 0
        while elapsed < timeout_seconds:
            await asyncio.sleep(interval)
            elapsed += interval
            status, auth_info = await auth._get_auth_status(device_code)
            if status == 0:
                auth.save_tokens(auth_info)
                device_info = {"device_code": device_code}
                return {"status": "success", "message": "Successfully connected to Tidal",
                        "device_info": device_info}
            if status == 1:
                return {"status": "error", "message": "Authorization failed", "device_info": {}}
        return {"status": "error", "message": "Authorization timed out", "device_info": {}}
    except Exception as e:
        return {"status": "error", "message": f"Error: {str(e)}", "device_info": {}}
    finally:
        if own_session and auth.session:
            await auth.session.close()
            auth.session = None


def tidal_login_start(auth: TidalAuth | None = None) -> dict:
    """Start device code login WITHOUT opening a browser (in-app webview login)."""
    return asyncio.run(_async_tidal_login_start(auth))


def tidal_login_poll(device_code: str, auth: TidalAuth | None = None,
                     timeout_seconds: int = 300) -> dict:
    """Poll device code authorization WITHOUT opening a browser (in-app webview login)."""
    return asyncio.run(_async_tidal_login_poll(device_code, auth, timeout_seconds))


async def _async_tidal_login(auth: TidalAuth | None = None) -> dict:
    """Async login helper."""
    if auth is None:
        auth = TidalAuth(verbose=True)
    success, message, device_info = await auth.login_with_device_code()
    
    # Browser is opened inside login_with_device_code() now
    
    return {
        "status": "success" if success else "error",
        "message": message,
        "device_info": device_info,
        "tokens": auth.get_stored_tokens(),
    }


def tidal_login(auth: TidalAuth | None = None) -> dict:
    """Start Tidal device code login flow."""
    return asyncio.run(_async_tidal_login(auth))


def tidal_status() -> dict:
    """Get Tidal connection status."""
    auth = TidalAuth(verbose=False)
    return auth.get_status()


def tidal_logout() -> dict:
    """Log out from Tidal (clear tokens)."""
    auth = TidalAuth(verbose=True)
    success = auth.clear_tokens()
    return {
        "status": "success" if success else "error",
        "message": "Logged out from Tidal" if success else "Failed to log out"
    }


def tidal_refresh() -> dict:
    """Refresh Tidal access token."""
    auth = TidalAuth(verbose=True)
    success, message = asyncio.run(auth.refresh_access_token())
    return {
        "status": "success" if success else "error",
        "message": message
    }

if __name__ == "__main__":
    import sys
    
    if len(sys.argv) > 1 and sys.argv[1] == "login":
        print("Starting Tidal login...")
        result = tidal_login()
        print(f"Result: status={result.get('status')} message={result.get('message')}")
    else:
        print("Checking Tidal status...")
        result = tidal_status()
        print(f"Status: {result}")
