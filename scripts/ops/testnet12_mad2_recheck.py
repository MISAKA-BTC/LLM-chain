"""Fresh local RPC phases for repeated running.collect calls before and after enrollment.

Use fresh registered=True sessions after the first submission. The ordinary
profile supports diagnostics only. Four verified services are required for operations.
"""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from hashlib import sha256

import testnet12_mad2_follow as follow
import testnet12_mad2_inputs as inputs
import testnet12_mad2_receipt_reads as receipts
from testnet12_ordinary_launcher import IBM
import testnet12_mad2_transport as transport
import testnet12_mad2_window as window
from testnet12_mad2_handoff import same
from testnet12_mad2_payments import canonical, document, require
from testnet12_mad2_recheck_worker import BINDING, PORTS, config
from smol_admission_carriers import FeeIndexPeer
from smol_fee_budget import lookup


class ReceiptChannel(window.TrackedChannel):
    response_limit = receipts.LIMIT


class IssuerChannel(window.TrackedChannel):
    response_limit = inputs.LIMIT


def model_points(db, operation):
    """Use the original reserved transaction IDs, never a caller-selected address."""
    require(operation in ("proposal", "vote"), "unknown model fee stage")
    if operation == "vote":
        return [lookup(db, "proposal")["txid"] + ":0"]
    require(lookup(db, "binding")["txid"] == BINDING, "different binding")
    return sorted([BINDING + ":0", lookup(db, "enrollment")["txid"] + ":0"])


def model_peer(channel, rpc):
    """Keep direct RPC for virtual UTXOs, peer and clock, locks, bonds and mempool."""
    require(isinstance(channel, ReceiptChannel) and channel.points, "missing IBM model reader")

    def fetch(raw):
        request = document(raw)
        require(request["outpoints"] == channel.points, "unapproved model change")
        return canonical(channel.read("model-index", request["sink"]))

    return FeeIndexPeer(rpc, fetch)


def digest(policy):
    return sha256(canonical(policy)).hexdigest()


@contextmanager
def connect(commit, sessions, peers, identity, stage, models, *, registered=False, model_points=None):
    require(sessions and set(sessions) == set(peers) and set(peers) <= set(PORTS)
            and (stage is None or set(peers) == set(PORTS))
            and len({s[-1] for s in sessions.values()}) == len(set(peers.values())) == len(peers),
            "different or missing recheck destinations")
    require(model_points is None or registered and IBM in peers, "missing registered issuer")
    files = transport.sources(commit, recheck=True)

    def start(unit):
        policy = config(peers[unit], PORTS[unit], identity, stage, models, registered=registered,
                        model_points=model_points if unit == IBM else None)
        blob = transport.pack(files, policy, recheck=True)
        reader = IssuerChannel if unit == IBM else window.Channel
        if registered:
            reader = ReceiptChannel
        channel = reader(sessions[unit], blob, digest(policy))
        if registered:
            channel.replay = receipts.Replay()
        channel.points = policy.get("model_points")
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


def collect(channels, identity, stage, models, services, *, submission=None):
    registered = submission is not None
    require(stage is not None and set(channels) == set(services) == set(PORTS)
            and len({c.commit for c in channels.values()}) == 1, "need four successor readers")
    readers = {}
    for unit, channel in channels.items():
        svc = services[unit]["service"]
        peer = sha256(svc["peer"].encode()).hexdigest()
        points = getattr(channel, "points", None) if registered and unit == IBM else None
        require(channel.policy == digest(config(peer, PORTS[unit], identity, stage, models,
                                                registered=registered, model_points=points)),
                "different successor policy")
        readers[channel] = (peer, svc["importEpoch"])
    require(len(readers) == 4, "duplicate reader")
    scans = window.scan(channels)
    require(all(same(s, scans[0]) for s in scans), "changing successor tip")
    block = scans[0]["block"]

    def read(channel, cp, virtual):
        row = channel.read("receipts" if registered else "follow", block)
        peer, epoch = readers[channel]
        require(row["peer"] == peer and same(row["epoch"], epoch) and row["block"] == block
                and same(row["virtual"], virtual) and virtual == scans[0]["virtual"]
                and cp["daa"] == scans[0]["daa"], "different successor snapshot")
        if registered:
            return channel.replay.read(row["rows"], cp, virtual, sorted(models), stage, submission)
        view = row["view"]
        require(set(view) == {"history", "crossing", "models", "parent", "currentAuthority"}
                and view["history"]["phase"] == "boundary_only" and view["currentAuthority"] is None
                and set(view["models"]) == set(models)
                and all(v["miningAuthorized"] is False for v in view["models"].values()),
                "not a fresh pre-enrollment reading")
        return view

    return follow.collect_phases(list(channels.values()), identity, block, window._fleet, read)
