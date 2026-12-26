"""Preconnect the ordinary services, then stage exactly one first-boundary candidate.

This command path has no stop/start, activation, feed, signing or payment operation.
Open before the window. Discard all previews if the final parent check fails.
"""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from hashlib import sha256

import testnet12_mad2_stage as staging
from testnet12_mad2_native_worker import FAILURES
import testnet12_mad2_transport as transport
import testnet12_mad2_window as window
from testnet12_mad2_balances import verify_four
from testnet12_mad2_payments import canonical, document, require
from testnet12_mad2_prepare import prepare
from testnet12_mad2_stage import PORTS, same


class NativeChannel(window.Channel):
    command = staticmethod(transport.command)

    def __init__(self, session, blob, peer, comparison):
        self.peer = peer
        self.comparison = comparison
        self.epoch = comparison["reader"]["importEpoch"] if comparison is not None else None
        super().__init__(session, blob, peer)

    def evaluate(self, tip, activation):
        require(self.seq == 0, "already requested a profile")
        self.seq += 1
        data = canonical(dict(tip=tip.hex(), activation=activation))+b"\n"
        require(len(data) <= window.LIMIT, "oversized receipt")
        self.process.stdin.write(data)
        self.process.stdin.close()
        result = self.receive()
        require(self.process.wait(timeout=10) == 0 and not self.process.stdout.read(1), "unconfirmed host result")
        return result


def validate_release(release, peer_pins, comparison):
    verify_four(comparison, PORTS)
    for unit, row in comparison.items():
        view = row["result"]
        require(row["reader"]["peerSha256"] == peer_pins[unit] and view["successorCompared"] is True
                and view["feeInputsSha256"] == window.FEE_INPUTS
                and view["successorCommit"] == staging.bundle.SOURCE and same(view["successorRelease"], release),
                "missing pinned comparison")


@contextmanager
def connect(commit, sessions, peers, node, seeder, *, release=None, comparison=None):
    require(set(sessions) == set(peers) and set(peers) <= set(PORTS) and peers
            and len(set(peers.values())) == len(peers) == len({s[-1] for s in sessions.values()}),
            "wrong native destinations")
    if release is not None:
        require(set(sessions) == set(PORTS) and comparison is not None, "need all four services and comparison")
        validate_release(release, peers, comparison)
    else:
        require(comparison is None, "no downgrade to rehearsal")
    files = transport.sources(commit, native=True)
    def start(unit):
        policy = dict(unit=unit, peer=peers[unit], node=node, seeder=seeder, release=release)
        return NativeChannel(sessions[unit], transport.pack(files, policy, native=True), peers[unit],
                             comparison[unit] if comparison is not None else None)
    with ThreadPoolExecutor(4) as pool:
        jobs = {u: pool.submit(start, u) for u in peers}
        try:
            channels = {u: job.result() for u, job in jobs.items()}
            for channel in channels.values():
                channel.commit = commit
            yield channels
        finally:
            for job in jobs.values():
                if not job.exception():
                    pool.submit(job.result().close)


def read(channels, tip, activation, *, archive=None):
    def request(unit):
        result = channels[unit].evaluate(tip, activation)
        if archive is not None and "rejected" not in result:
            archive.host(unit, result)
        return result

    with ThreadPoolExecutor(4) as pool:
        jobs = {unit: pool.submit(request, unit) for unit in channels}
    rows, failures = {}, {}
    for unit, job in jobs.items():
        if job.exception() is not None:
            failures[unit] = "unconfirmed"
            continue
        row = job.result()
        if isinstance(row, dict) and "rejected" in row:
            phase = row["rejected"]
            failures[unit] = phase if set(row) == {"rejected"} and isinstance(phase, str) and phase in FAILURES else "unknown"
        else:
            rows[unit] = row
    if failures and archive is not None:
        archive.rejections(failures)
    if any(isinstance(job.exception(), TimeoutError) for job in jobs.values()):
        raise TimeoutError("native preflight timed out on " + ", ".join(failures))
    require(not failures, "native preflight rejected: " + ", ".join(f"{u} {v}" for u, v in failures.items()))
    check_results(rows, activation)
    return rows


def check_results(rows, activation):
    require(all(row["unit"] == u and same(row["activationDaa"], activation) and row["diagnosticOnly"] is True
                and row["deploymentAuthorized"] is row["activationAllowed"] is row["signingAuthorized"] is False
                and same(row["before"], row["after"]) for u, row in rows.items()), "mixed native results")
    require(len({row["native"] for row in rows.values()}) == 1 and len({row["stageId"] for row in rows.values()}) == 1,
            "different native results")


def collect(channels, readers, original, node, seeder, release, activation, *, archive=None):
    require(set(channels) == set(readers) == set(PORTS) and release is not None, "missing release services")
    require(all(c.tracked is True for c in readers.values()), "missing final reward checks")
    observation = window.capture(readers, original, activation)
    if observation is None:
        return None
    tip = observation["tip"]
    report = document(tip)
    epochs = {sha256(n["peer"].encode()).hexdigest(): n["importEpoch"] for n in report["before"]["nodes"]}
    require(len(epochs) == 4 and all(window.tip.gate.uint(c.epoch) for c in channels.values())
            and same({c.peer: c.epoch for c in channels.values()}, epochs), "changed peer or import since CLI checks")
    if archive is not None:
        archive.begin(channels, readers, original, node, seeder, release, activation, observation)
    results = read(channels, tip, activation, archive=archive)
    inputs = checked_inputs(original, node, seeder, release, activation, observation, results)
    for unit, channel in channels.items():
        svc = inputs["ordinary_after"][unit]["service"]
        require(channel.peer == sha256(svc["peer"].encode()).hexdigest()
                and same(channel.epoch, svc["importEpoch"]), "different per-unit CLI mapping")
    final = window.final_read(readers, report, inputs["ordinary_after"])
    closing = dict(zip(readers, window.scan(readers), strict=True))
    check_closing(closing, report)
    if archive is not None:
        archive.finish(final, closing, results, inputs)
    return inputs


def check_closing(closing, report):
    cp = report["before"]["checkpoint"]
    candidate = report["candidate"]
    expected = dict(block=cp["block"], daa=cp["daa"], virtual=candidate["daa"], parents=candidate["parents"])
    require(set(closing) == set(PORTS) and all(same(row, expected) for row in closing.values()),
            "expired after native staging")


def checked_inputs(original, node, seeder, release, activation, observation, results):
    """Derive running.collect inputs again from the original native responses."""
    tip = observation["tip"]
    native = bytes.fromhex(next(iter(results.values()))["native"])
    profile, review = prepare(original, tip, sha256(tip).hexdigest(), activation)
    require(profile == observation["profile"] and same(review, observation["review"]), "changed captured profile")
    pins = dict(node=node, seeder=seeder, profile=review["profileSha256"], tip=review["tipSha256"],
                native=sha256(native).hexdigest())
    require(all(row["stageId"] == review["stageId"] and row["staged"] is not None and same(row["pins"], pins)
                for row in results.values()), "wrong boundary, profile or decoder")
    before = {u: row["before"] for u, row in results.items()}
    after = {u: row["after"] for u, row in results.items()}
    rows = {u: row["staged"] for u, row in results.items()}
    previews = [v["review"] for v in rows.values()]
    inputs = dict(pins=pins, original=original, profile=profile, native=native, tip=tip)
    launchers = staging.match(rows, before, previews, after, release=release, **inputs)
    return dict(ordinary_before=before, ordinary_after=after, previews=previews, launchers=launchers,
                release=release, **inputs)
