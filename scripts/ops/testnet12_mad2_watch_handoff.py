"""Prepare the read-only T12 watchers after running.collect observes the first boundary.

Use the authenticated old per-host configurations and the same integrated observations
as owner review. Neither CLI telemetry nor journal rows grant signing authority.
"""
from hashlib import sha256
import re

from testnet12_mad2_ballots import roster
from testnet12_mad2_bundle import SOURCE, same
from testnet12_mad2_issuer import HOSTS, UNITS
from testnet12_mad2_owners import SERVICE_SEATS, gate, read_manifest, require, signing_point
from testnet12_mad2_watch import PORTS
from testnet12_ordinary_service import PORTS as LOCAL


def successor(stage, live, prior, *, restart=None):
    """Only an unused committed boundary can start a first committee handoff."""
    point = signing_point(stage, live)
    manifest = SERVICE_SEATS.read_bytes()
    authority, _, _ = roster(manifest)
    require(read_manifest(stage["activation_daa"], manifest)["planId"] == stage["admission_plan"],
            "wrong first plan")
    services = point["services"]
    cp = live["before"]["checkpoint"]
    require(set(prior) == set(HOSTS) and set(services) == set(UNITS.values())
            and cp["genesis"] == gate.IDENTITY["genesis"], "missing watch seat or wrong chain")
    identity = {key: cp[key] for key in ("params", "schedule")}
    require(all(re.fullmatch("[0-9a-f]{64}", v) and int(v, 16) and v != gate.IDENTITY[k]
                for k, v in identity.items()), "not a successor profile")
    models = sorted(live["models"])
    gate.validate_model_ids(models)
    require(len(models) == 7, "incomplete admission set")
    epochs = dict(point["peers"])
    if restart is not None:
        from testnet12_mad2_running import successor_peers
        successor_peers(observed=services, **restart)
    configs = {}
    for slot, host in enumerate(HOSTS):
        unit = UNITS[host]
        row = services[unit]
        service = row["service"]
        peer, epoch = service["peer"], service["importEpoch"]
        require(row["unit"] == unit and LOCAL[unit] == PORTS[slot] and row["sourceCommit"] == SOURCE
                and row["signingAuthorized"] is False and gate.uint(epoch) and epochs[peer] == epoch
                and all(row[k] == cp[k] for k in gate.IDENTITY), "wrong successor seat")
        previous = peer if restart is None else restart["ordinary"][unit]["service"]["peer"]
        original = dict(slot=slot, peer=sha256(previous.encode()).hexdigest(), models=models,
                        params=gate.IDENTITY["params"], schedule=gate.IDENTITY["schedule"], **authority)
        require(same(original, prior[host]), "changed seat, peer, model list or committee")
        configs[host] = dict(original, peer=sha256(peer.encode()).hexdigest(), **identity, importEpoch=epoch, activationDaa=stage["activation_daa"])
    return configs


def verify(stage, live, prior, readings, *, restart=None):
    """Check all four fresh --once results against the complete admission views."""
    configs = successor(stage, live, prior, restart=restart)
    require(set(readings) == set(configs), "missing local observation")
    tip = live["before"]["checkpoint"]
    virtual = live["before"]["nodes"][0]["virtualDaa"]
    expected = {}
    for model, data in live["models"].items():
        digest = data["modelViewSha256"]
        require(re.fullmatch("[0-9a-f]{64}", digest) and int(digest, 16)
                and data["miningAuthorized"] is False, "unexpected pre-registration model")
        expected[model] = dict(modelViewSha256=digest, miningAuthorized=False, voting=None)
    for host, cfg in configs.items():
        row = dict(slot=cfg["slot"], params=cfg["params"], schedule=cfg["schedule"],
                   epoch=cfg["importEpoch"], peer=cfg["peer"], block=tip["block"], daa=tip["daa"],
                   virtual=virtual, authority=None, models=expected)
        require(same(readings[host], row), "inconsistent local MAD2 observation")
    return dict(matchedWatchers=4, stageId=live["history"]["stageId"], block=tip["block"],
                selectedDaa=tip["daa"], models=7, signingAuthorized=False, activationAllowed=False)
