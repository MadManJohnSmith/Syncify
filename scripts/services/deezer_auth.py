"""
Deezer Authentication Service - Browser-based ARL cookie extraction.

Opens a browser for user to log in to Deezer, then extracts the ARL cookie.
"""

import asyncio
import json
import time
from pathlib import Path
from typing import Optional, Tuple, Dict, Any

from services._browser_auth_session import (
    DEFAULT_CLOSED_MESSAGE,
    PlaywrightNotInstalledError,
    WEBDRIVER_INIT_SCRIPT,
    open_browser_auth_session,
)


class DeezerAuth:
    """
    Deezer authentication via browser automation.
    
    Launches browser to deezer.com login, waits for user to authenticate,
    then extracts the ARL cookie automatically.
    """
    
    DEEZER_URL = "https://www.deezer.com/login"
    
    def __init__(self, credentials_file: Optional[Path] = None, verbose: bool = False):
        self.credentials_file = credentials_file
        self.verbose = verbose
        self._arl: Optional[str] = None
    
    def _log(self, message: str):
        if self.verbose:
            print(f"[Deezer Auth] {message}", flush=True)
    
    def get_stored_arl(self) -> Optional[str]:
        """Get stored ARL from memory."""
        return self._arl
    
    def save_arl(self, arl: str) -> bool:
        """Save ARL in memory.
        
        Credentials and tokens are NEVER persisted to plaintext files on disk.
        Authentication results are returned ephemerally to the caller via stdout (JSON)
        and persisted securely via AES-256-GCM in SQLite.
        """
        self._arl = arl
        return True
    
    def clear_arl(self) -> bool:
        """Clear stored ARL (logout)."""
        self._arl = None
        if self.credentials_file and self.credentials_file.exists():
            try:
                with open(self.credentials_file, 'r') as f:
                    cache = json.load(f)
                
                if "deezer" in cache:
                    del cache["deezer"]
                    with open(self.credentials_file, 'w') as f:
                        json.dump(cache, f, indent=2)
                
                self._log("ARL cleared")
                return True
            except Exception as e:
                self._log(f"Error clearing ARL: {e}")
                return False
        return True
    
    async def login_with_browser(self, timeout_seconds: int = 300) -> Tuple[bool, str]:
        """
        Open browser for user to log in and capture the ARL cookie.
        
        Returns:
            (success, arl_or_error_message)
        """
        self._log("Starting browser login flow...")

        arl = None

        try:
            async with open_browser_auth_session(
                profile_name="deezer",
                use_chrome_channel_fallback=True,
                ignore_default_args=["--enable-automation"],
                init_script=WEBDRIVER_INIT_SCRIPT,
                log_fn=self._log,
                closed_message=DEFAULT_CLOSED_MESSAGE,
            ) as session:
                context = session.context
                page = session.page

                self._log("Navigating to Deezer login...")
                await page.goto(self.DEEZER_URL, wait_until="domcontentloaded", timeout=30000)

                # Wait for user to log in and ARL cookie to appear
                self._log(f"Waiting for login (timeout: {timeout_seconds}s)...")

                start_time = time.time()

                while time.time() - start_time < timeout_seconds:
                    if session.is_closed:
                        return False, session.closed_message

                    cookies = await context.cookies()

                    for cookie in cookies:
                        if cookie["name"] == "arl" and cookie.get("value"):
                            arl = cookie["value"]
                            # ARL should be a long string (typically 192 chars)
                            if len(arl) > 100:
                                self._log("ARL cookie captured!")
                                break

                    if arl and len(arl) > 100:
                        break

                    await asyncio.sleep(2)
        except PlaywrightNotInstalledError as exc:
            return False, str(exc)

        if arl and len(arl) > 100:
            self.save_arl(arl)
            return True, arl
        else:
            return False, "Login timed out or cancelled"
    
    def get_status(self) -> Dict[str, Any]:
        """Get current Deezer connection status."""
        arl = self.get_stored_arl()
        
        if not arl:
            return {
                "status": "success",
                "connected": False,
                "message": "Not connected"
            }
        
        return {
            "status": "success",
            "connected": True,
            "message": "Connected"
        }


# Convenience functions for GUI bridge
def deezer_login() -> dict:
    """Start Deezer browser login flow."""
    auth = DeezerAuth(verbose=True)
    
    loop = asyncio.new_event_loop()
    asyncio.set_event_loop(loop)
    try:
        success, result = loop.run_until_complete(auth.login_with_browser())
        return {
            "status": "success" if success else "error",
            "message": "Successfully connected to Deezer" if success else result,
            "arl": result if success else None,
        }
    finally:
        loop.close()


def deezer_status() -> dict:
    """Get Deezer connection status."""
    auth = DeezerAuth(verbose=False)
    return auth.get_status()


def deezer_logout() -> dict:
    """Log out from Deezer (clear ARL)."""
    auth = DeezerAuth(verbose=True)
    success = auth.clear_arl()
    return {
        "status": "success" if success else "error",
        "message": "Logged out from Deezer" if success else "Failed to log out"
    }


if __name__ == "__main__":
    import sys
    
    if len(sys.argv) > 1 and sys.argv[1] == "login":
        print("Starting Deezer login...")
        result = deezer_login()
        print(f"Result: {result}")
    else:
        print("Checking Deezer status...")
        result = deezer_status()
        print(f"Status: {result}")
