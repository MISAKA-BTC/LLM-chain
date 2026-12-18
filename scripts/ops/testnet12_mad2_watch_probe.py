"""Run the reviewed read-only watcher once per authenticated T12 host.

The transient service has no access to custody or home directories. No permanent
unit, port, file or timer is installed. A missing reading never counts as a seat.
"""
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
from io import BytesIO
from pathlib import Path
import re
import shlex
import subprocess
import zipfile

from testnet12_mad2_payments import canonical, document, require
from testnet12_mad2_watch_handoff import HOSTS, same, successor, verify

ROOT = Path(__file__).resolve().parents[2]
FILES = {
    "__main__.py": "scripts/ops/testnet12_mad2_watch.py",
    "misaka_wrpc_json.py": "scripts/drills/misaka_wrpc_json.py",
    "testnet12_public_fence_preflight.py": "scripts/ops/testnet12_public_fence_preflight.py",
}


def package(commit):
    require(re.fullmatch("[0-9a-f]{40}", commit), "expected full operator revision")
    data = BytesIO()
    with zipfile.ZipFile(data, "w") as output:
        for name, path in FILES.items():
            blob = subprocess.check_output(["git", "show", f"{commit}:{path}"], cwd=ROOT)
            require((ROOT / path).resolve(strict=True) == ROOT / path and (ROOT / path).read_bytes() == blob,
                    "watch source differs from Git")
            output.writestr(zipfile.ZipInfo(name), blob, compress_type=zipfile.ZIP_DEFLATED)
    return data.getvalue()


def _read(session, slot, config, blob):
    require(type(config["slot"]) is int and config["slot"] == slot, "wrong watch seat")
    digest = sha256(blob).hexdigest()
    args = shlex.quote(canonical(config).decode())
    cmd = f"""set -eu
umask 077
p=$(mktemp /run/t12-watch-XXXXXXXX)
trap 'rm -f -- "$p"' EXIT
cat > "$p"
printf '%s  %s\\n' '{digest}' "$p" | sha256sum --status -c
chmod 444 "$p"
systemd-run --wait --pipe --quiet --collect -p RuntimeMaxSec=60 -p DynamicUser=yes \\
 -p NoNewPrivileges=yes -p PrivateTmp=yes -p ProtectHome=yes -p ProtectSystem=strict \\
 -p InaccessiblePaths=/etc/misaka -p RestrictAddressFamilies=AF_INET -p IPAddressDeny=any \\
 -p IPAddressAllow=localhost -p TasksMax=4 -p CPUQuota=5% -p MemoryMax=96M -p Nice=15 \\
 /usr/bin/python3 -I -B -S "$p" --once {args}
"""
    result = subprocess.run([*session, cmd], input=blob, capture_output=True, timeout=90)
    require(result.returncode in (0, 1) and 0 < len(result.stdout) < 65536, "unconfirmed watch response")
    report = document(result.stdout)
    require(type(report["slot"]) is int and report["slot"] == slot
            and result.returncode == int("unavailable" in report), "wrong watch outcome")
    if not result.returncode:
        require(all(report[k] == config[k] for k in ("params", "schedule", "peer"))
                and set(report["models"]) == set(config["models"]), "different local watch")
    return report


def probe(sessions, configs, blob):
    require(set(sessions) == set(configs) == set(HOSTS) and len({s[-1] for s in sessions.values()}) == 4,
            "need four different authenticated hosts")
    def run(host):
        return _read(sessions[host], HOSTS.index(host), configs[host], blob)
    with ThreadPoolExecutor(4) as pool:
        return dict(zip(HOSTS, pool.map(run, HOSTS), strict=True))


def check(stage, prior, *, observe, sessions, commit, restart=None):
    """Require the same selected state and services on both sides of the four probes."""
    blob = package(commit)
    before = observe()
    configs = successor(stage, before, prior, restart=restart)
    reports = probe(sessions, configs, blob)
    receipt = verify(stage, before, prior, reports, restart=restart)
    after = observe()
    require(same(before["serviceObservations"], after["serviceObservations"])
            and same(receipt, verify(stage, after, prior, reports, restart=restart)), "watch handoff moved")
    return dict(receipt, packageSha256=sha256(blob).hexdigest(), configs=configs, persistent=False)
