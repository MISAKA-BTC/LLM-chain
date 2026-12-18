"""Authenticated one-shot SSH callbacks for the T12 operator.

Supply preverified SSH argv (including destination) per host. Pin the chosen
Git source and the reviewed per-host configuration independently of requests.
No retries. A disconnect can follow a durable signature or submission.
"""
import ast
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha1, sha256
from io import BytesIO
from pathlib import Path
import subprocess
import zipfile

import testnet12_mad2_endpoint as endpoint
from testnet12_mad2_issuer import HOSTS, UNITS
from testnet12_mad2_payments import canonical, document, require

ROOT = Path(__file__).resolve().parents[2]
ENTRY = b"from testnet12_mad2_endpoint import main\nmain()\n"


def sources(commit, *, artifacts=False, window=False, native=False, stopped=False, install=False):
    """Collect only tracked local Python dependencies, including function-local imports."""
    require(len(commit) == 40 and all(c in "0123456789abcdef" for c in commit), "expected full operations commit")
    tree = subprocess.check_output(["git", "ls-tree", "-rz", commit, "--", "scripts/ops", "scripts/drills"], cwd=ROOT)
    blobs = {}
    for row in tree.split(b"\0"):
        if not row:
            continue
        meta, path = row.decode().split("\t", 1)
        mode, kind, oid = meta.split()
        if kind == "blob" and mode in ("100644", "100755"):
            blobs[path] = oid
    files = {}
    entry = "testnet12_mad2_artifacts" if artifacts else "testnet12_mad2_endpoint"
    if window:
        require(not artifacts, "ambiguous entry")
        entry = "testnet12_mad2_window_worker"
    if native:
        require(not artifacts and not window, "ambiguous entry")
        entry = "testnet12_mad2_native_worker"
    if stopped:
        require(not artifacts and not window and not native, "ambiguous entry")
        entry = "testnet12_mad2_stopped"
    if install:
        require(not artifacts and not window and not native and not stopped, "ambiguous entry")
        entry = "testnet12_mad2_install"
    queue = [entry]
    while queue:
        name = queue.pop()
        if not name or name in files:
            continue
        paths = [f"scripts/{folder}/{name}.py" for folder in ("ops", "drills")]
        paths = [p for p in paths if p in blobs]
        if not paths:
            continue
        require(len(paths) == 1, "ambiguous local dependency")
        path = ROOT / paths[0]
        require(path.resolve(strict=True) == path, "indirect module")
        data = path.read_bytes()
        require(sha1(b"blob "+str(len(data)).encode()+b"\0"+data).hexdigest() == blobs[paths[0]],
                "source changed since operations commit")
        files[name] = data
        for node in ast.walk(ast.parse(data)):
            if isinstance(node, ast.Import):
                queue.extend(alias.name for alias in node.names)
            elif isinstance(node, ast.ImportFrom):
                queue.append(node.module)
    require(entry in files, "missing pinned endpoint")
    return files


def pack(files, policy, *, artifacts=False, window=False, native=False, stopped=False, install=False):
    output = BytesIO()
    with zipfile.ZipFile(output, "w") as archive:
        def write(name, content):
            archive.writestr(zipfile.ZipInfo(name), content, compress_type=zipfile.ZIP_DEFLATED)
        for name, data in sorted(files.items()):
            write(name+".py", data)
        entry = b"from testnet12_mad2_artifacts import main\nmain()\n" if artifacts else ENTRY
        if window:
            require(not artifacts, "ambiguous entry")
            entry = b"from testnet12_mad2_window_worker import main\nmain()\n"
        if native:
            require(not artifacts and not window, "ambiguous entry")
            entry = b"from testnet12_mad2_native_worker import main\nmain()\n"
        if stopped:
            require(not artifacts and not window and not native, "ambiguous entry")
            entry = b"from testnet12_mad2_stopped import main\nmain()\n"
        if install:
            require(not artifacts and not window and not native and not stopped, "ambiguous entry")
            entry = b"from testnet12_mad2_install import main\nmain()\n"
        write("__main__.py", entry)
        write("policy.json", canonical(policy))
    return output.getvalue()


def command(archive):
    # Only integers and the SHA256 of the exact action archive enter shell text.
    return f"""set -eu
umask 077
ulimit -c 0
p=$(mktemp /root/.t12-once-XXXXXXXX)
trap 'rm -f -- "$p"' EXIT
head -c {len(archive)} > "$p"
printf '%s  %s\\n' '{sha256(archive).hexdigest()}' "$p" | sha256sum --status -c
python3 -I -B -S "$p"
"""


class Transport:
    def __init__(self, commit, sessions, policies):
        require(set(sessions) == set(policies) == set(HOSTS), "need four authenticated destinations")
        self.sessions = {h: tuple(sessions[h]) for h in HOSTS}
        require(all(self.sessions.values()) and len({s[-1] for s in self.sessions.values()}) == 4,
                "duplicate SSH destination")
        self.policies = document(canonical(policies))
        self.files = sources(commit)

    def invoke(self, host, expected, action, raw):
        require(isinstance(raw, bytes) and 0 < len(raw) <= endpoint.LIMIT, "invalid request length")
        pins = self.policies[host]
        endpoint.check_route(host, action, pins, expected)
        archive = pack(self.files, dict(host=host, pins=pins, expected=expected, action=action,
                                       requestSha256=sha256(raw).hexdigest()))
        result = subprocess.run([*self.sessions[host], command(archive)], input=archive+raw,
                                capture_output=True, timeout=180)
        require(result.returncode == 0 and 0 < len(result.stdout) <= endpoint.LIMIT,
                f"{host} {action} outcome unconfirmed (exit {result.returncode}), inspect original records")
        return result.stdout

    def services(self, action="inspect", *, tracked=None):
        require(action in (*endpoint.ORDINARY, "inspect"), "read-only service inspection")
        require(tracked is None or action in endpoint.ORDINARY, "reward checks require ordinary services")
        require(action != "compare" or tracked is not None, "missing reward query")
        raw = canonical(tracked) if tracked is not None else b"{}"
        def read(host):
            result = document(self.invoke(host, None, action, raw))
            require(result["unit"] == UNITS[host], "different remote unit")
            return result
        with ThreadPoolExecutor(4) as pool:
            rows = dict(zip((UNITS[h] for h in HOSTS), pool.map(read, HOSTS), strict=True))
        if action in endpoint.ORDINARY:
            failures = [f"{unit} {row['rejected']}" for unit, row in rows.items() if "rejected" in row]
            require(not failures, ", ".join(failures))
        if action == "compare":
            endpoint.compat.balances.verify_four(rows, UNITS.values())
            for host, unit in UNITS.items():
                reviewed = rows[unit]["result"]
                require(reviewed["successorCompared"] is True
                        and reviewed["successorCommit"] == endpoint.bundle.SOURCE
                        and reviewed["successorRelease"] == self.policies[host]["release"],
                        "wrong successor comparison")
        return rows

    def install(self, host, expected, raw):
        return self.invoke(host, expected, "install", raw)

    def sealed(self, host, expected, raw):
        return self.invoke(host, expected, "sealed", raw)

    def native(self, host, raw):
        return self.invoke(host, None, "native", raw)
