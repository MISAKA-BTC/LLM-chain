"""Offline testnet-12 browser comparison. Python 3.14, local Chrome, no WebDriver.

python3 wasm/tests/t12-unsigned-browser.py B/overlap.json B/c859bcf98-native.json B/c859bcf98
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import signal
import subprocess
import tempfile
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

OVERLAP = "f223429ca916984669ccd95af5a00882759e391fc3effeaa7056189233761ae0"
PAGE = b"""<!doctype html><meta charset="utf-8"><title>Unsigned comparison</title>
<body><output id="result">pending</output><img src="./hold" alt="">
<script type="module" src="./driver.mjs"></script></body>"""
POLICY = ("default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'; "
          "img-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'; worker-src 'none'")


def require(ok):
    if not ok:
        raise ValueError("unexpected input")


def cases(fixture, reference):
    raw = fixture.read_bytes()
    require(hashlib.sha256(raw).hexdigest() == OVERLAP)
    accounts = []
    for row in json.loads(raw)["rows"]:
        balance = row["machine"][2]
        coins = [x for x in balance["recent"] if x["mature"] and not x["bonded"] and not x["reserved"]]
        require(len(coins) == balance["mature"]["count"])
        require(sum(int(x["sompi"]) for x in coins) == int(balance["mature"]["sompi"]))
        if coins:
            # Never serve the raw audit. Decimal strings keep all sompi and DAA bits.
            accounts.append({"address": balance["address"], "coins": [
                {"outpoint": x["outpoint"], "sompi": str(x["sompi"]),
                 "blockDaaScore": str(x["blockDaaScore"]), "coinbase": x["coinbase"]} for x in coins
            ]})
    native = json.loads(reference.read_bytes())
    require(isinstance(native, list) and len(native) == len(accounts) == 6)
    require(sum(len(a["coins"]) for a in accounts) == 73)
    for txs in native:
        require(isinstance(txs, list) and txs)
        for tx in txs:
            require(set(tx) == {"id", "fees", "mass", "change", "input", "output"})
            require(re.fullmatch("[0-9a-f]{128}", tx["id"]))
            require(all(re.fullmatch("[0-9]+", value) for key, value in tx.items() if key != "id"))
    return json.dumps({"accounts": accounts, "native": native}).encode()


class PrivateServer(ThreadingHTTPServer):
    def handle_error(self, request, client_address):
        # Do not log requests, token URLs, addresses or browser diagnostics.
        pass


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        server = self.server
        route = server.routes.get(self.path)
        if (not route or self.headers.get("Host") != server.authority
                or self.headers.get("Sec-Fetch-Site") != ("none" if self.path == server.prefix else "same-origin")
                or self.headers.get("Origin", server.origin) != server.origin):
            self.send_error(404)
            return
        mime, body = route
        if self.path == server.prefix + "hold":
            # Chrome --dump-dom may snapshot before async module initialization.
            # Keep window.load pending until the fixed, empty completion GET.
            server.finished.wait(30)
        elif self.path == server.prefix + "finish":
            server.finished.set()
        self.send_response(200 if body else 204)
        self.send_header("Content-Type", mime)
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Cache-Control", "no-store")
        self.send_header("Referrer-Policy", "no-referrer")
        self.send_header("Cross-Origin-Resource-Policy", "same-origin")
        self.send_header("Content-Security-Policy", POLICY)
        self.send_header("X-Content-Type-Options", "nosniff")
        self.end_headers()
        self.wfile.write(body)


def compare(chrome, assets, cases_json, driver, *, success="pass:6:73", extra_stages=()):
    with tempfile.TemporaryDirectory(prefix="t12-unsigned-") as profile, PrivateServer(("127.0.0.1", 0), Handler) as server:
        server.authority = f"127.0.0.1:{server.server_port}"
        server.origin = "http://" + server.authority
        server.prefix = "/" + secrets.token_urlsafe(32) + "/"
        server.finished = threading.Event()
        server.routes = {server.prefix + name: route for name, route in {
            "": ("text/html", PAGE), "driver.mjs": ("text/javascript", driver),
            "kaspa.js": ("text/javascript", assets[0]), "kaspa_bg.wasm": ("application/wasm", assets[1]),
            "cases.json": ("application/json", cases_json),
            "hold": ("image/png", b""), "finish": ("text/plain", b""),
        }.items()}
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            cmd = [
                chrome, "--headless", "--dump-dom", "--incognito", "--user-data-dir=" + profile,
                "--no-first-run", "--no-default-browser-check", "--disable-background-networking",
                "--disable-component-update", "--disable-sync", "--disable-extensions", "--disable-default-apps",
                "--disable-breakpad", "--disable-crash-reporter", "--disable-domain-reliability",
                "--disable-client-side-phishing-detection", "--disable-quic", "--disable-logging",
                "--disable-features=MediaRouter,OptimizationHints,AutofillServerCommunication",
                "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
                # Non-loopback proxy requests fail closed at this same exact-path server.
                "--proxy-server=" + server.origin, "--proxy-bypass-list=127.0.0.1",
                server.origin + server.prefix,
            ]
            with subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                  start_new_session=True) as proc:
                try:
                    dom, _ = proc.communicate(timeout=45)
                except BaseException:
                    try:
                        os.killpg(proc.pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                    raise
            if proc.returncode or not server.finished.is_set():
                return "browser"
            if f'<output id="result">{success}</output>'.encode() in dom:
                return "pass"
            for stage in ("load", "inputs", "trap", "dynamic-code", "refusal", "retry", "control", "parity", "network", "storage") + extra_stages:
                if f'<output id="result">fail:{stage}</output>'.encode() in dom:
                    return stage
            return "incomplete"
        finally:
            server.finished.set()
            server.shutdown()
            thread.join()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("fixture", type=Path)
    parser.add_argument("reference", type=Path)
    parser.add_argument("bindings", type=Path)
    parser.add_argument("--chrome", default=shutil.which("google-chrome") or shutil.which("chromium")
                        or "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome")
    args = parser.parse_args()
    data = cases(args.fixture, args.reference)
    driver = Path(__file__).with_suffix(".mjs").read_bytes()
    versions = {}
    for target in ("web-core", "web-sdk"):
        versions[target] = tuple((args.bindings / target / name).read_bytes() for name in ("kaspa.js", "kaspa_bg.wasm"))
    require(versions["web-core"][1] != versions["web-sdk"][1])
    results = []
    for target, assets in versions.items():
        try:
            stage = compare(args.chrome, assets, data, driver)
        except subprocess.TimeoutExpired:
            stage = "timeout"
        except Exception:
            stage = "runner"
        result = {"target": target, "status": stage}
        if stage == "pass":
            result.update(tested=6, eligible=73, unsigned=True, massRefusals=18, terminalRefusals=12)
        results.append(result)
    print(json.dumps({"results": results}))
    return 0 if all(row["status"] == "pass" for row in results) else 1


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except Exception:
        print('{"status":"input-or-runner-error"}')
        raise SystemExit(1) from None
