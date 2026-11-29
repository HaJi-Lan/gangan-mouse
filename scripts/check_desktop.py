"""Run the desktop regression suite in the repository's tests directory."""
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]

if __name__ == '__main__':
    suite = unittest.defaultTestLoader.discover(str(ROOT / 'tests'))
    result = unittest.TextTestRunner(verbosity=2).run(suite)
    raise SystemExit(not result.wasSuccessful())
