"""Dispose of private Windows CLI test files after all subprocesses have exited."""
from contextlib import contextmanager
from pathlib import Path
import tempfile
import time


@contextmanager
def private_fixture(prefix):
    temporary = tempfile.TemporaryDirectory(prefix=prefix)
    try:
        yield Path(temporary.name)
    finally:
        # Windows can keep a single-file helper's image mapped briefly after exit.
        deadline = time.monotonic() + 5
        while True:
            try:
                temporary.cleanup()
                break
            except PermissionError as error:
                if getattr(error, "winerror", None) != 32 or time.monotonic() >= deadline:
                    raise
                time.sleep(0.1)
