"""Authenticated, bounded one-shot diagnostic on a single T12 frozen DB.

The caller supplies a preverified SSH session and the initial recovery pair.
For the new cutover, re-run recovery_pair.verify on the still stopped host
after this command, then use stopped_match.match across all four services.
"""
from hashlib import sha256
from pathlib import Path
import re
import subprocess

import testnet12_mad2_stopped as worker
import testnet12_mad2_transport as transport
from testnet12_mad2_payments import document, require
from testnet12_mad2_stopped_match import check_pair, launch


def command(archive, unit, pair):
    require(unit in worker.cold.UNITS and pair["unit"] == unit, "unknown host")
    archived = pair["sourceCommit"] == launch.ORIGINAL
    if archived:
        check = f"systemctl is-active --quiet {unit}"
    else:
        require(pair["sourceCommit"] == launch.CANDIDATE and re.fullmatch("[1-9][0-9]*", pair["stoppedSince"])
                and re.fullmatch("[0-9a-f]{64}", pair["bootSha256"]), "invalid stop")
        check = f"""test "$(systemctl show {unit} -p ActiveState --value)" = inactive
test "$(systemctl show {unit} -p MainPID --value)" = 0
test "$(systemctl show {unit} -p InactiveEnterTimestampMonotonic --value)" = {pair['stoppedSince']}
test "$(sha256sum /proc/sys/kernel/random/boot_id | cut -d' ' -f1)" = {pair['bootSha256']}"""
    floor = (64 if unit == "misaka-t12-seat5.service" else 12) + 2
    return f"""set -eu
umask 077
ulimit -c 0
check() {{
{check}
test "$(systemctl show t12-regression322.service -p ActiveState --value)" = inactive
}}
state() {{ systemctl show {unit} -p InvocationID,MainPID,ActiveState,InactiveEnterTimestampMonotonic; }}
check
before=$(state)
test "$(awk '/^MemAvailable:/ {{print $2}}' /proc/meminfo)" -gt {10 << 20}
test "$(df -Pk /root | awk 'NR==2 {{print $4}}')" -gt {floor << 20}
p=$(mktemp -d /root/.t12-frozen-XXXXXXXX)
head -c {len(archive)} > "$p/read.pyz"
printf '%s  %s\\n' '{sha256(archive).hexdigest()}' "$p/read.pyz" | sha256sum --status -c
rc=0
systemd-run --quiet --pipe --wait --collect --working-directory="$p" \
 -p MemoryMax=7G -p MemorySwapMax=0 -p RuntimeMaxSec=540 -p CPUQuota=120% -p Nice=15 -p IOWeight=10 \
 -p IPAddressDeny=any -p IPAddressAllow=localhost -p ProtectSystem=strict -p "ReadWritePaths=$p" -p PrivateTmp=yes \
 -p "InaccessiblePaths=-/etc/misaka -/run/misaka-palw -{worker.cold.ROOT}/active" \
 /usr/bin/unshare --net --mount --propagation private --fork --kill-child=SIGTERM -- \
 /usr/bin/python3 -I -B -S "$p/read.pyz" 1 </dev/null || rc=$?
python3 -I -B -S -c 'import sys,shutil,re,pathlib
p=pathlib.Path(sys.argv[1])
if not (re.fullmatch(r"/root/[.]t12-frozen-[a-zA-Z0-9]{{8}}",str(p)) and p.resolve()==p
        and str(p) not in pathlib.Path("/proc/self/mountinfo").read_text() and (p/"read.pyz").is_file()):
    sys.exit(1)
shutil.rmtree(p)' "$p"
check
test "$before" = "$(state)"
exit "$rc"
"""


def inspect(session, operations, unit, *, db, pair, pin, tracked, archival):
    source = pair["sourceCommit"]
    require(session and pair["unit"] == unit and type(archival) is bool
            and worker.balances.digest(tracked) == worker.balances.QUERY, "wrong opening request")
    check_pair(unit, pair, pin, source=source)
    name = Path(db).name
    require(worker.location(unit, source, name) == Path(db), "wrong frozen location")
    config = dict(unit=unit, source=source, name=name, manifest=pair["manifestSha256"],
                  receipt=pair["receiptSha256"], tracked=tracked, archival=archival)
    archive = transport.pack(transport.sources(operations, stopped=True), config, stopped=True)
    result = subprocess.run([*session, command(archive, unit, pair)], input=archive,
                            capture_output=True, timeout=620)
    require(result.returncode == 0, "cold opening unconfirmed, inspect local service before retry")
    row = document(result.stdout)
    require(row["unit"] == unit and row["backupSource"] == source and row["archival"] is archival
            and row["reopenedWith"] == launch.CANDIDATE and row["binarySha256"] == worker.NODE
            and all(row[k] == pair[k] for k in ("manifestSha256", "receiptSha256", "files", "bytes"))
            and row["privateLoopback"] is row["readOnlyLower"] is row["cleanShutdown"] is True
            and row["deploymentAuthorized"] is row["activationAllowed"] is row["signingAuthorized"] is False,
            "unexpected cold opening")
    return row
