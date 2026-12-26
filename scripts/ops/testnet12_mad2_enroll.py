"""One fresh FirstEnrollmentV1 attempt on four already verified integrated services.

observe runs running.collect with the approved release and launchers. invoke
routes to issuer.execute, install to dispatch.execute. Both transports must
authenticate the host and supply independent local pins. Never retry a lost
reply here. Use the retained reservation or dispatch recovery path instead.
"""
from copy import deepcopy
from pathlib import Path

import testnet12_mad2_dispatch as dispatch
import testnet12_mad2_owners as owners
import testnet12_mad2_reservation as reservation
from testnet12_mad2_bundle import SOURCE
from testnet12_mad2_fee_probe import MATURITY_DAA, check_inputs
from testnet12_mad2_handoff import same
from testnet12_mad2_issuer import UNITS
from testnet12_mad2_payments import canonical, document, require


def enroll(db, stage, *, peer, seats, observe, invoke, install, inputs_channel=None):
    """Collect the original owners, reserve both fees, then hand off once.

    A successful return only confirms mailbox installation. Verify the actual
    submission and committed authority separately on all four peers.
    """
    db = Path(db).resolve(strict=True)
    stage = deepcopy(stage)
    require(all(callable(f) for f in (observe, invoke, install)), "missing enrollment transport")
    initial = observe()
    point = owners.signing_point(stage, initial)
    cp = deepcopy(initial["before"]["checkpoint"])
    services = point["services"]
    require(set(services) == set(UNITS.values()), "missing integrated committee host")
    for unit, row in services.items():
        require(row["unit"] == unit and row["sourceCommit"] == SOURCE
                and (row["service"]["peer"], row["service"]["importEpoch"]) in point["peers"],
                "not the reviewed integrated committee")
    ibm = services[UNITS["IBM"]]
    require(peer.call("getInfo")["p2pId"] == ibm["service"]["peer"], "wrong enrollment issuer")

    def fixed():
        live = observe()
        require(same(owners.signing_point(stage, live), point) and same(live["before"]["checkpoint"], cp),
                "changed first enrollment point, preserve original journals")
        return live

    def send(host, action, raw):
        return invoke(host, deepcopy(services[UNITS[host]]), action, raw)

    def review(host, tip):
        return document(send(host, "review", canonical(dict(tip=tip))))

    def sign(host, tip, slot, message):
        return document(send(host, "owner", canonical(dict(tip=tip, slot=slot, message=message))))

    def issue(raw):
        return send("IBM", "issue", raw)

    replies = []
    before = None

    def collect(keys):
        nonlocal before
        if inputs_channel is None:
            check_inputs(peer, cp, point["virtual"], MATURITY_DAA)
            before = dispatch.template(peer, cp, point["virtual"], ibm["service"]["importEpoch"])
        else:
            from testnet12_mad2_inputs import confirm
            before = confirm(inputs_channel, peer, cp, point["virtual"], ibm["service"])
        replies.extend(owners.collect(stage, keys, seats, observe=fixed, review=review, sign=sign))
        return replies

    def before_intent():
        # Even the final fleet read can outlast the template without a DAA change.
        # Leave owner journals intact and do not create a fee intent on stale evidence.
        require(same(before, dispatch.template(peer, cp, point["virtual"], ibm["service"]["importEpoch"])),
                "changed heartbeat template after owner consent")

    reservation.reserve(db, stage, None, peer=peer, observe=fixed, invoke=issue, collect=collect,
                        before_intent=before_intent)
    return dispatch.publish(db, stage, replies, peer=peer, observe=fixed, invoke=install)
