"""#672 B7: la documentación versionada no lleva rutas del home de nadie.

Una ruta absoluta del home delata el usuario local y la estructura del
disco del propietario en un repo público; `~` dice lo mismo sin delatarlo.
"""

import re
import subprocess
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parents[2]
PERSONAL_HOME = re.compile(r"(?:/home|/Users)/[a-z_][a-z0-9_.-]*|[A-Za-z]:\\Users\\[A-Za-z0-9_.-]+")
DOC_PATHSPECS = ["docs", "*.md"]


class DocsPersonalPathsTests(unittest.TestCase):
    def test_tracked_docs_have_no_absolute_home_paths(self):
        files = subprocess.run(
            ["git", "ls-files", "-z", "--", *DOC_PATHSPECS],
            cwd=REPO_ROOT,
            capture_output=True,
            check=True,
        ).stdout.decode().split("\0")
        offenders = []
        for name in filter(None, files):
            path = REPO_ROOT / name
            if not path.is_file() or path.suffix not in {".md", ".txt", ".html", ".json", ".yml", ".yaml"}:
                continue
            for number, line in enumerate(path.read_text(encoding="utf-8", errors="replace").splitlines(), 1):
                if PERSONAL_HOME.search(line):
                    offenders.append(f"{name}:{number}")
        self.assertEqual(offenders, [], "rutas personales; usa ~ o $HOME")

    def test_pattern_spares_placeholders_and_bare_home(self):
        for text in ("`/home`", "/home/<user>/x", "~/.cache/syncify", "$HOME/.cache"):
            self.assertIsNone(PERSONAL_HOME.search(text), text)
        for text in ("/home/someone/.cache", "/Users/someone/Music", r"C:\Users\someone\Music"):
            self.assertIsNotNone(PERSONAL_HOME.search(text), text)


if __name__ == "__main__":
    unittest.main()
