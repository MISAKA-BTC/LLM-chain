"""Read the live MAD2 window over preconnected SSH sessions. Never stop a node or sign."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from hashlib import sha256
import os
import select
import subprocess
import time

import palw_fleet_pin as pin
import testnet12_mad2_tip as tip
import testnet12_mad2_transport as transport
from testnet12_mad2_handoff import same, check_views
import testnet12_mad2_balances as balances
from testnet12_mad2_payments import canonical, document, require
from testnet12_mad2_prepare import prepare
from testnet12_mad2_window_worker import LIMIT, FEE_INPUTS, FAILURES
from testnet12_ordinary_service import PORTS


def _command(blob, *, tracked=False):
    # The full address-index read is CPU-bound. Keep the low scheduling
    # priority and reserve the higher limit for audited reward checks.
    quota = 65 if tracked else 10
    return f"""set -eu
umask 077
p=$(mktemp /run/t12-tip-XXXXXXXX)
trap 'rm -f -- "$p"' EXIT
head -c {len(blob)} > "$p"
printf '%s  %s\\n' '{sha256(blob).hexdigest()}' "$p" | sha256sum --status -c
chmod 444 "$p"
systemd-run --wait --pipe --quiet --collect -p RuntimeMaxSec=900 -p DynamicUser=yes \\
 -p NoNewPrivileges=yes -p ProtectHome=yes -p PrivateTmp=yes -p ProtectSystem=strict \\
 -p InaccessiblePaths=/etc/misaka -p RestrictAddressFamilies=AF_INET -p IPAddressDeny=any \\
 -p IPAddressAllow=localhost -p TasksMax=4 -p CPUQuota={quota}% -p MemoryMax=192M -p Nice=15 \\
 /usr/bin/python3 -I -B -S "$p"
"""


class Channel:
    response_limit = LIMIT
    tracked = False
    command = staticmethod(_command)

    def __init__(self, session, blob, expected):
        self.process = subprocess.Popen([*session, self.command(blob)], stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        self.seq = 0
        try:
            self.process.stdin.write(blob)
            self.process.stdin.flush()
            require(self.receive() == dict(ready=expected), "unverified window reader")
        except BaseException:
            self.close()
            raise

    def receive(self):
        until = time.monotonic() + 55
        data = bytearray()
        fd = self.process.stdout.fileno()
        while not data.endswith(b"\n"):
            require(select.select([fd], [], [], max(0, until-time.monotonic()))[0], "window reader timeout")
            block = os.read(fd, self.response_limit)
            require(block and len(data)+len(block) <= self.response_limit, "truncated or oversized window reply")
            data.extend(block)
        return document(bytes(data))

    def read(self, action, block=None):
        self.process.stdin.write(canonical(dict(seq=self.seq, action=action, block=block))+b"\n")
        self.process.stdin.flush()
        row = self.receive()
        require(type(row["seq"]) is int and row["seq"] == self.seq, "out-of-order window reply")
        self.seq += 1
        if "rejected" in row:
            require(set(row) == {"seq", "rejected"} and row["rejected"] in FAILURES, "invalid window rejection")
            raise ValueError("window rejected: " + row["rejected"])
        require(set(row) == {"seq", "result"}, "unexpected window fields")
        return row["result"]

    def close(self):
        try:
            self.process.stdin.close()
        except BrokenPipeError:
            pass
        try:
            self.process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()
        self.process.stdout.close()


class TrackedChannel(Channel):
    tracked = True

    @staticmethod
    def command(blob):
        return _command(blob, tracked=True)


@contextmanager
def connect(commit, sessions, expected, *, tracked=None):
    """Key both maps by unit. A subset may be used for diagnostics only."""
    require(set(sessions) == set(expected) and set(sessions) <= set(PORTS) and sessions
            and len(set(expected.values())) == len(sessions) == len({s[-1] for s in sessions.values()}),
            "wrong window destinations")
    files = transport.sources(commit, window=True)
    require(tracked is None or balances.digest(tracked) == balances.QUERY, "wrong final reward query")
    blobs = {u: transport.pack(files, dict(peer=expected[u], port=PORTS[u], tracked=tracked), window=True)
             for u in sessions}
    with ThreadPoolExecutor(4) as pool:
        channel = TrackedChannel if tracked is not None else Channel
        jobs = {u: pool.submit(channel, sessions[u], blobs[u], expected[u]) for u in sessions}
        try:
            channels = {u: job.result() for u, job in jobs.items()}
            for channel in channels.values():
                channel.commit = commit
            yield channels
        finally:
            for job in jobs.values():
                if not job.exception():
                    pool.submit(job.result().close)


def _fleet(peers, block, *, map_peers, include_selected_daa, include_parent_daa):
    require(include_selected_daa and include_parent_daa, "missing selected clocks")
    def confirm(peer, node, cp):
        row = peer.read("confirm", block)
        require(all(row[k] == v for k, v in node.items()) and row["selectedDaa"] == cp["daa"]
                and row["sink"] == block, "wrong checkpoint confirmation")
        return row
    return pin.observe_phases(peers, block, lambda peer: peer.read("open", block), confirm, map_peers=map_peers)


def scan(channels):
    with ThreadPoolExecutor(4) as pool:
        return list(pool.map(lambda peer: peer.read("scan"), channels.values()))


def capture(channels, original, activation):
    """Return None for a non-crossing scan. A changed parent invalidates the whole attempt."""
    require(set(channels) == set(PORTS), "four live ordinary readers required")
    require(tip.gate.uint(activation), "invalid explicit activation")
    scans = scan(channels)
    start = scans[0]
    if not all(same(row, start) for row in scans) or not start["daa"] < activation <= start["virtual"]:
        return None
    block = start["block"]

    def view(peer, node, cp, legacy):
        require(cp["block"] == block and cp["daa"] == start["daa"] and node["virtualDaa"] == start["virtual"]
                and not legacy, "window moved before sampling")
        return peer.read("view", block)

    report = tip.collect_phases(list(channels.values()), block, _fleet, view)
    require(report["candidate"]["parents"] == start["parents"], "different template parents")
    raw = canonical(report)
    profile, review = prepare(original, raw, sha256(raw).hexdigest(), activation)
    require(all(same(row, start) for row in scan(channels)), "window moved during preparation")
    return dict(tip=raw, profile=profile, review=review)


def final_read(channels, report, services):
    """Consume the second confirmation of capture(). No retry on a stale observation."""
    require(set(channels) == set(services) == set(PORTS), "four final readers required")
    block = report["before"]["checkpoint"]["block"]
    with ThreadPoolExecutor(4) as pool:
        results = pool.map(lambda c: c.read("final", block), channels.values())
        rows = dict(zip(channels, results, strict=True))
    verify_final(rows, report, services)
    return rows


def verify_final(rows, report, services):
    """Applicable to original replies or a pinned recording, without any RPC."""
    require(set(rows) == set(services) == set(PORTS), "four final readings required")
    block = report["before"]["checkpoint"]["block"]
    expected_view = balances.digest(check_views(report))
    expected_tracked = dict(balancesSha256=balances.BALANCES,
                            parentsSha256=balances.digest(report["candidate"]["parents"]))

    for unit, row in rows.items():
        svc = services[unit]["service"]
        expected = dict(block=block, peerSha256=sha256(svc["peer"].encode()).hexdigest(),
                        importEpoch=svc["importEpoch"], tracked=expected_tracked, feeInputsSha256=FEE_INPUTS,
                        viewSha256=expected_view, signingAuthorized=False, activationAllowed=False)
        require(same(row, expected), "different final service, rewards, fees or candidate")
    require(len({r["peerSha256"] for r in rows.values()}) == 4, "duplicate final reader")
