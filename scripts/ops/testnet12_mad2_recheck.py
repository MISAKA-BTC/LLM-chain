"""Fresh local RPC phases for repeated running.collect calls before enrollment.

Never use after a submission. The ordinary profile supports timing diagnostics
on a subset only. The enrollment path requires four verified live services.
"""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from hashlib import sha256

import testnet12_mad2_follow as follow
import testnet12_mad2_inputs as inputs
from testnet12_ordinary_launcher import IBM
import testnet12_mad2_transport as transport
import testnet12_mad2_window as window
from testnet12_mad2_handoff import same
from testnet12_mad2_payments import canonical, require
from testnet12_mad2_recheck_worker import PORTS, config


class IssuerChannel(window.TrackedChannel):
    response_limit = inputs.LIMIT


def digest(policy):
    return sha256(canonical(policy)).hexdigest()


@contextmanager
def connect(commit, sessions, peers, identity, stage, models):
    require(sessions and set(sessions) == set(peers) and set(peers) <= set(PORTS)
            and (stage is None or set(peers) == set(PORTS))
            and len({s[-1] for s in sessions.values()}) == len(set(peers.values())) == len(peers),
            "different or missing recheck destinations")
    files = transport.sources(commit, recheck=True)

    def start(unit):
        policy = config(peers[unit], PORTS[unit], identity, stage, models)
        blob = transport.pack(files, policy, recheck=True)
        reader = IssuerChannel if unit == IBM else window.Channel
        channel = reader(sessions[unit], blob, digest(policy))
        channel.policy = digest(policy)
        channel.commit = commit
        return channel

    with ThreadPoolExecutor(4) as pool:
        jobs = {u: pool.submit(start, u) for u in peers}
        try:
            yield {u: job.result() for u, job in jobs.items()}
        finally:
            for job in jobs.values():
                if not job.exception():
                    pool.submit(job.result().close)


def collect(channels, identity, stage, models, services):
    require(stage is not None and set(channels) == set(services) == set(PORTS)
            and len({c.commit for c in channels.values()}) == 1, "need four successor readers")
    readers = {}
    for unit, channel in channels.items():
        svc = services[unit]["service"]
        peer = sha256(svc["peer"].encode()).hexdigest()
        require(channel.policy == digest(config(peer, PORTS[unit], identity, stage, models)),
                "different successor policy")
        readers[channel] = (peer, svc["importEpoch"])
    require(len(readers) == 4, "duplicate reader")
    scans = window.scan(channels)
    require(all(same(s, scans[0]) for s in scans), "changing successor tip")
    block = scans[0]["block"]

    def read(channel, cp, virtual):
        row = channel.read("follow", block)
        peer, epoch = readers[channel]
        require(row["peer"] == peer and same(row["epoch"], epoch) and row["block"] == block
                and same(row["virtual"], virtual) and virtual == scans[0]["virtual"]
                and cp["daa"] == scans[0]["daa"], "different successor snapshot")
        view = row["view"]
        require(set(view) == {"history", "crossing", "models", "parent", "currentAuthority"}
                and view["history"]["phase"] == "boundary_only" and view["currentAuthority"] is None
                and set(view["models"]) == set(models)
                and all(v["miningAuthorized"] is False for v in view["models"].values()),
                "not a fresh pre-enrollment reading")
        return view

    return follow.collect_phases(list(channels.values()), identity, block, window._fleet, read)
