"""Run in an isolated Chrome profile with a web binding of t12-history-store.rs."""
from pathlib import Path
import runpy
import shutil
import sys


def main():
    p = Path(sys.argv[1])
    test = runpy.run_path(str(Path(__file__).with_name("t12-unsigned-browser.py")))
    driver = Path(__file__).with_name("t12-history-migration.mjs").read_bytes()
    chrome = (shutil.which("google-chrome") or shutil.which("chromium") or
              "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome")
    stages = ("legacy", "missing", "insert", "note", "timestamp", "read", "range", "duplicate", "backup", "upgrade", "rollback")
    assets = [(p / f).read_bytes() for f in ("kaspa.js", "kaspa_bg.wasm")]
    for v in (0, 2, 1):
        result = test["compare"](chrome, assets, b"{}", driver.replace(b"VERSION", str(v).encode()),
                                 success="pass", extra_stages=stages)
        print("IndexedDB", v, result, flush=True)
        if result != "pass":
            raise RuntimeError(f"IndexedDB version {v} failed at {result}")


if __name__ == "__main__":
    main()
