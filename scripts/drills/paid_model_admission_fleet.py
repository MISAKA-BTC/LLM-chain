"""Inventory BASE and six model classes on four or eight paused, isolated paid Devnet peers.

Use the paid_devnet_resume directory and repeat --model-id seven times. Exit 0
requires seven registrations and six active, authorized, bound TIR models.
BASE is tracked for recovery only. The RPC cannot establish HEX64 decoder
compatibility. Allocation and Job execution are not tested.
"""
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
import hashlib
import json
from pathlib import Path

from misaka_wrpc_json import PaidPeerRpc
from palw_fleet_pin import SelectionLost, observe
from protected_claim_observation import hash64, require

BASE = ("f1c5635c6e47e96e7af864789c94523335dc56584af297cb8cc19021c228b897"
        "bee1a50145597e45f8ca2727349bf4aa352a98cc05274b7f059a176642f623c8")


def expected_ids(models, *, initial=None):
    """Only the explicit W15 inventory changes the legacy six-model requirement."""
    ids = [hash64(model) for model in models]
    if initial is not None:
        from paid_genesis_models import _sources
        sources = _sources()
        require(isinstance(initial, list) and len(initial) == len(sources)
                and {m.get("sourceModel") for m in initial} == set(sources)
                and {hash64(m["model"]) for m in initial} == set(ids) - {BASE}
                and len({hash64(m["acceptedModel"]) for m in initial}) == len(initial),
                "different W15 source, registration or model inventory")
        for m in initial:
            source = sources[m["sourceModel"]]
            require(m.get("maxContext") == source["context"]
                    and m.get("sourceDigest") == source.get("digest", source["artifact"])
                    and (m["model"] not in sources if source["convert"] else
                         m["model"] == source["model"] and m["artifact"] == source["artifact"]),
                    "different W15 model, version or context")
    count = 6 if initial is None else len(initial)
    require(len(ids) == len(set(ids)) == count + 1, "expected distinct registered class IDs")
    require(BASE in ids, "expected BASE recovery and all paid classes")
    return ids


def score(value):
    require(type(value) is int and 0 <= value < 2**64, "invalid DAA")
    return value


class TipMoved(ValueError):
    """A read-only admission may restart on a new common point before launch."""


def pin(peers, block, manifest, *, include_parent_daa=False, map_peers=map):
    try:
        report = observe(peers, block, map_peers=map_peers, include_selected_daa=True,
                         include_parent_daa=include_parent_daa)
    except SelectionLost as exc:
        raise TipMoved("Devnet checkpoint left the selected chain") from exc
    cp = report["checkpoint"]
    require(manifest["network"] == "devnet-1" and cp["genesis"] == manifest["genesis"]
            and cp["params"] == manifest["consensusParamsId"] and cp["schedule"] == manifest["consensusScheduleId"],
            "paid Devnet profile mismatch")
    score(cp["daa"])
    dags = map_peers(lambda peer: peer.call("getBlockDagInfo"), peers)
    for dag, node in zip(dags, report["nodes"], strict=True):
        require(dag["network"] == manifest["network"], "different Devnet network")
        if hash64(dag["sink"]) != block or node["sink"] != block or score(dag["virtualDaaScore"]) != score(node["virtualDaa"]):
            raise TipMoved("Devnet tip moved")
    require(len({node["virtualDaa"] for node in report["nodes"]}) == 1, "different virtual DAA")
    return report


def check_authority(authority):
    for key in ("block", "rosterMarker", "policy"):
        hash64(authority[key])
    score(authority["version"])


def read_admission(peer, model, point):
    reply = peer.call("getPalwFenceSchedule", {"view": "mad2-admission", "key": model})
    require(type(reply["available"]) is bool and type(reply["found"]) is bool, "invalid availability")
    if not reply["available"]:
        return {"status": "unavailable"}
    if not reply["found"]:
        return {"status": "not_found"}
    require(isinstance(reply["viewJson"], str), "invalid admission JSON")
    doc = json.loads(reply["viewJson"])
    require(doc["kind"] == "palwMad2Admission" and type(doc["version"]) is int and doc["version"] == 1,
            "unexpected admission view")
    if (doc["selectedBlock"] != point["block"] or score(doc["selectedDaa"]) != point["daa"]
            or score(reply["nowDaa"]) != score(doc["nowDaa"]) or doc["nowDaa"] != point["nowDaa"]):
        return {"status": "point_mismatch"}
    enrolled = doc["authorityEnrolled"]
    authority = doc["authority"]
    # Earlier versions omitted this candidate-clock flag. Preserve their other
    # observations without inferring activation from the selected DAA.
    active = doc.get("commonAdmissionActive")
    require(type(enrolled) is bool and (active is None or type(active) is bool), "invalid committee flags")
    if enrolled:
        check_authority(authority)
    else:
        require(authority is None, "unexpected authority")
    result = dict(status="observed", authorityEnrolled=enrolled, authority=authority,
                  commonAdmissionActive=active)
    row = doc["model"]
    if not model:
        require(row is None, "unexpected model")
        return result
    if row is None:
        return {"status": "missing_model"}
    if row["model"] != model:
        return {"status": "model_mismatch"}
    for key in ("authorized", "miningAuthorized", "stopped"):
        require(type(row[key]) is bool, "invalid model flag")
    yes = row["effectiveAdmissionYes"]
    require(yes is None or type(yes) is bool, "invalid vote")
    root = row["registeredTirInventoryRoot"]
    if root is not None:
        hash64(root)
    binding = row["containerBinding"]
    if binding is not None:
        hash64(binding["containerRoot"])
        require(root is not None and score(binding["boundDaa"]) <= point["daa"], "invalid TIR binding")
    latest = row["latestProposal"]
    if latest is not None:
        hash64(latest["anchor"])
        require(isinstance(latest["state"], str) and latest["state"], "invalid proposal")
        if latest["deadlineExclusive"] is not None:
            score(latest["deadlineExclusive"])
    # The latest proposal can be a different generation from the effective YES.
    if yes is not None:
        for key in ("effectiveAdmissionAnchor", "effectiveAdmissionBlock", "effectiveAdmissionMarker"):
            hash64(row[key])
        opening = row["effectiveAdmissionOpening"]
        artifact = hash64(opening["artifactRoot"])
        for key in ("registrationRef", "descriptor", "kernelContract"):
            hash64(opening[key])
        require(score(opening["generation"]) > 0, "invalid opening generation")
        if row["effectiveAdmissionAuthority"] is not None:
            check_authority(row["effectiveAdmissionAuthority"])
        if root is not None and artifact != root:
            return {"status": "opening_mismatch"}
    else:
        require(all(row[key] is None for key in ("effectiveAdmissionAnchor", "effectiveAdmissionBlock",
                "effectiveAdmissionMarker", "effectiveAdmissionOpening", "effectiveAdmissionAuthority")),
                "unexpected effective admission without a decision")
    result["model"] = {k: row[k] for k in (
        "model", "registeredTirInventoryRoot", "containerBinding", "latestProposal", "effectiveAdmissionYes",
        "effectiveAdmissionAnchor", "effectiveAdmissionBlock", "effectiveAdmissionMarker",
        "effectiveAdmissionOpening", "effectiveAdmissionAuthority", "authorized", "miningAuthorized", "stopped")}
    # Retain exactly the selected-parent economic fields. Older sources
    # can lack them. Absence is not an observed allocation or an empty one.
    fields = ("marketExists", "selectedEpochAllocation", "selectedAllocationEpoch", "genesisMarket")
    if row.get("selectedAllocationBootstrap") is not None:
        fields += ("selectedAllocationBootstrap", "nextAllocationBoundaryDaa")
    for field in fields:
        if field in row:
            result["model"][field] = row[field]
    return result


def selected_economics(row, point):
    """Check the model side only. Effective bond assignment is a separate view."""
    allocation = row.get("selectedEpochAllocation")
    if row.get("marketExists") is not True:
        return "market_unconfirmed"
    empty = row.get("selectedAllocationBootstrap")
    if empty is not None:
        # Empty capital is an explicit consensus observation. It supplies
        # neither a per-model allocation nor a reserved first EXEC.
        try:
            if (row["selectedEpochAllocation"] is not None or empty["sumA"] != "0"
                    or score(empty["epoch"]) != score(row["selectedAllocationEpoch"])
                    or score(empty["untilExclusive"]) != score(row["nextAllocationBoundaryDaa"])
                    or not score(empty["epochStartDaa"]) <= score(point["daa"]) < score(point["nowDaa"]) < empty["untilExclusive"]):
                return "invalid_allocation_bootstrap"
        except (KeyError, ValueError, TypeError):
            return "invalid_allocation_bootstrap"
        return "observed"
    if not isinstance(allocation, dict):
        return "allocation_unconfirmed"
    try:
        if (score(allocation["epoch"]) != score(row["selectedAllocationEpoch"])
                or score(allocation["epochStartDaa"]) > point["daa"]):
            return "wrong_allocation_epoch"
        score(allocation["availableSompi"])
        # The native view can omit the block-unit limit during bootstrap.
        if allocation["availableBlockUnits"] is not None:
            score(allocation["availableBlockUnits"])
        weight = allocation["weight"]
        require(isinstance(weight, str) and weight.isascii() and weight.isdecimal(), "invalid weight")
    except (KeyError, ValueError, TypeError):
        return "invalid_allocation"
    return "observed"


def read_classes(peer, point):
    # This response carries only the virtual DAA. Registration also needs the
    # inventory root in the hash-bound model view, between the two fleet pins.
    reply = peer.call("getPalwClasses")
    if reply["available"] is False:
        return {"status": "unavailable"}
    require(reply["available"] is True and isinstance(reply["classes"], list), "invalid class table")
    if score(reply["tipDaa"]) != point["virtualDaa"]:
        return {"status": "clock_mismatch"}
    return dict(status="observed", rows=reply["classes"])


def registration(table, model, point):
    if table["status"] != "observed":
        return table
    rows = [r for r in table["rows"] if isinstance(r, dict) and r.get("classId") == model]
    if not rows:
        return {"status": "missing_class"}
    if len(rows) != 1:
        return {"status": "duplicate_class"}
    row = rows[0]
    require(isinstance(row["status"], str) and row["status"] and type(row["isBaseClass"]) is bool,
            "invalid class status")
    require(score(row["registeredDaa"]) <= point["daa"], "future registration")
    if row["isBaseClass"] != (model == BASE):
        return {"status": "base_mismatch"}
    return dict(status="observed", classStatus=row["status"], registeredDaa=row["registeredDaa"],
                artifactRoot=hash64(row["artifactRoot"]), isBaseClass=row["isBaseClass"])


def read(function, *args):
    try:
        return function(*args)
    except (OSError, RuntimeError):
        return {"status": "rpc_error"}
    except (KeyError, TypeError, ValueError):
        return {"status": "unknown"}


def selected_reference(row):
    """A selected genesis market has no proposal or vote. Never mix the two."""
    if row.get("genesisMarket") is True:
        require(row.get("effectiveAdmissionYes") is None and row.get("effectiveAdmissionBlock") is None
                and row.get("marketExists") is True and row["authorized"] is row["miningAuthorized"] is True
                and row["stopped"] is False, "inactive or ambiguous Genesis authorization")
        return hash64(row["genesisReference"])
    require(row["effectiveAdmissionYes"] is True, "missing effective YES")
    return hash64(row["effectiveAdmissionBlock"])


def bind_initial(manifest, model, row):
    if "genesisModels" not in manifest:
        return
    items = [m for m in manifest["genesisModels"] if m["model"] == model]
    if not items:
        return
    require(len(items) == 1 and row.get("genesisMarket") is True and row["model"] == model
            and row["registeredTirInventoryRoot"] == items[0]["artifact"]
            and row["containerBinding"] is not None and row["containerBinding"]["containerRoot"] == items[0]["container"]
            and (manifest["genesisModels"][0].get("boundAtGenesis") is not True
                 or score(row["containerBinding"]["boundDaa"]) == 0)
            and row["effectiveAdmissionYes"] is None, "wrong selected genesis model")
    row["genesisReference"] = hash64(items[0]["acceptedModel"])
    row["genesisOpening"] = dict(artifactRoot=items[0]["artifact"], descriptor=hash64(items[0]["descriptor"]),
                                 registrationRef=hash64(items[0]["registrationRef"]))


def verdict(reg, admission, committee):
    if reg["status"] != "observed":
        return reg["status"]
    if admission["status"] != "observed":
        return admission["status"]
    model = admission["model"]
    if (model["registeredTirInventoryRoot"] not in (None, reg["artifactRoot"])
            or model["effectiveAdmissionYes"] is not None
            and model["effectiveAdmissionOpening"]["artifactRoot"] != reg["artifactRoot"]):
        return "registration_mismatch"
    if committee["status"] != "observed":
        return "committee_unknown"
    if committee["commonAdmissionActive"] is None or admission["commonAdmissionActive"] is None:
        return "activation_unknown"
    if any(admission[k] != v for k, v in committee.items()):
        return "committee_mismatch"
    if reg["isBaseClass"]:
        return "recovery_only"
    if "genesisReference" in model:
        if reg.get("registeredDaa") != 0 or model.get("genesisMarket") is not True or not selected_reference(model):
            return "registration_mismatch"
    elif not committee["authorityEnrolled"] or not committee["commonAdmissionActive"]:
        return "committee_inactive"
    elif model["effectiveAdmissionYes"] is not True:
        return "no_effective_vote" if model["effectiveAdmissionYes"] is None else "effective_no"
    if not model["miningAuthorized"] or not model["authorized"] or model["stopped"]:
        return "not_authorized"
    return "authorized"


def summarize(readings, committees, *, initial=None):
    results = {}
    for model, rows in readings.items():
        first = rows[0]
        reg = first["registration"]
        registered = reg["status"] == "observed" and all(
            r["registration"] == reg and r["status"] != "registration_mismatch" for r in rows)
        agree = all(row == first for row in rows) and all(c == committees[0] for c in committees)
        result = dict(first) if agree else dict(status="peer_mismatch", byPeer=rows)
        admission = first["admission"]
        route = "unknown"
        if model == BASE:
            route = "recovery_only"
        elif registered and agree and admission["status"] == "observed":
            row = admission["model"]
            if row["registeredTirInventoryRoot"] is None:
                route = "non_tir"
            elif row["containerBinding"] is None:
                route = "tir_unbound"
            else:
                route = "tir_bound"
        authorized = model != BASE and result["status"] == "authorized"
        result.update(registered=registered, route=route, authorizationConfirmed=authorized,
                      paidAdmissionConfirmed=authorized and route == "tir_bound" and reg["classStatus"] == "Active")
        results[model] = result
    registered = sum(r["registered"] for r in results.values())
    authorized = sum(r["authorizationConfirmed"] for r in results.values())
    paid = sum(r["paidAdmissionConfirmed"] for r in results.values())
    routes = {route: [k for k, r in results.items() if r["route"] == route]
              for route in ("recovery_only", "non_tir", "tir_unbound", "tir_bound", "unknown")}
    unsupported = routes["non_tir"] + routes["tir_unbound"]
    base_observed = results[BASE]["status"] == "recovery_only"
    count = 6 if initial is None else len(initial)
    return dict(models=results, registeredCount=registered, allSevenRegistered=registered == 7,
                recoveryBaseRegistered=results[BASE]["registered"], routes=routes,
                recoveryBaseObserved=base_observed, recoveryExecution="not_checked",
                scope="registration_and_admission_only", hex64Compatibility="not_checked",
                authorizedNonBaseCount=authorized, allSixAuthorized=authorized == 6,
                boundTirCount=len(routes["tir_bound"]), unsupportedOrUnbound=unsupported, paidAdmissionCount=paid,
                allSixPaidAdmissions=paid == 6, complete=registered == count + 1 and base_observed and paid == count,
                **({"expectedPaidCount":count,"allFivePaidAdmissions":paid == count} if initial is not None else {}))


def admission_pin(peers, block, manifest, map_peers):
    """Bracket all model reads, including when the second group is still catching up."""
    first = pin(peers[:4], block, manifest, map_peers=map_peers)
    if len(peers) == 4:
        return first
    last = pin(peers[4:], block, manifest, map_peers=map_peers)
    nodes = first["nodes"] + last["nodes"]
    require(len({node["peer"] for node in nodes}) == 8, "duplicate node identity")
    require(first["checkpoint"] == last["checkpoint"], "different eight-node checkpoints")
    require(len({n["virtualDaa"] for n in nodes}) == 1, "different virtual DAA")
    return dict(last, nodes=nodes)


def inspect_fleet(peers, block, models, manifest):
    ids = expected_ids(models, initial=manifest.get("genesisModels"))
    require(len(peers) in (4, 8), "expected four or eight observers")
    committees, readings = [], {model: [] for model in ids}

    def read_peer(peer):
        table = read(read_classes, peer, point)
        committee = read(read_admission, peer, "", point)
        results = {}
        for model in ids:
            reg = read(registration, table, model, point)
            admission = read(read_admission, peer, model, point)
            if admission["status"] == "observed":
                bind_initial(manifest, model, admission["model"])
            results[model] = dict(status=verdict(reg, admission, committee),
                                  registration=reg, admission=admission)
        return committee, results

    with ExitStack() as stack:
        # One request at a time per connection. Keep the existing four-peer path serial.
        mapper = map if len(peers) == 4 else stack.enter_context(ThreadPoolExecutor(8)).map
        before = admission_pin(peers, block, manifest, mapper)
        cp = before["checkpoint"]
        virtual = before["nodes"][0]["virtualDaa"]
        point = dict(block=block, daa=cp["daa"], virtualDaa=virtual,
                     nowDaa=max(virtual, min(cp["daa"] + 1, 2**64 - 1)))
        for committee, results in mapper(read_peer, peers):
            committees.append(committee)
            for model in ids:
                readings[model].append(results[model])
        after = admission_pin(peers, block, manifest, mapper)
    require(before["checkpoint"] == after["checkpoint"] and before["nodes"] == after["nodes"],
            "checkpoint, peer or import generation changed")
    return dict(identity=before, observerCount=len(peers), paidExecution="not_checked",
                settlement="not_checked", finishedAt=after["observedAt"], point=point, committees=committees,
                **summarize(readings, committees, initial=manifest.get("genesisModels")))


def observer_ports(nodes, *, eight=False):
    require(isinstance(nodes, list) and len(nodes) in (4, 8), "expected four or eight configured nodes")
    ports = [node["ports"]["json"] for node in nodes]
    require(all(type(p) is int and 0 < p < 65536 for p in ports) and len(set(ports)) == len(nodes),
            "expected distinct local ports")
    stores = set()
    count = 8 if eight else 4
    require(len(nodes) >= count, "missing configured observers")
    for node in nodes[:count]:
        appdir, = [arg.split("=", 1)[1] for arg in node["argv"] if arg.startswith("--appdir=")]
        info = Path(appdir).stat()
        stores.add((info.st_dev, info.st_ino))
    require(len(stores) == count, "observers share a data directory")
    return ports[:count]


def inspect_directory(directory, block, models, *, eight=False):
    hash64(block)
    local = json.loads((directory / "local-nodes.json").read_bytes())
    manifest = json.loads((directory / "manifest-summary.json").read_bytes())
    ids = expected_ids(models, initial=manifest.get("genesisModels"))
    network, wire, digest, _ = local["profile"]
    require(network == manifest["network"] == "devnet-1", "expected isolated paid Devnet")
    require(hashlib.sha256(Path(wire).read_bytes()).hexdigest() == digest == manifest["manifestSha256"],
            "paid genesis manifest pin differs")
    ports = observer_ports(local["node"], eight=eight)
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(PaidPeerRpc("127.0.0.1", port, timeout=10))) for port in ports]
        return dict(manifest=digest, **inspect_fleet(peers, block, ids, manifest))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    parser.add_argument("--block", required=True, type=hash64)
    parser.add_argument("--model-id", "--model", action="append", required=True, type=hash64)
    parser.add_argument("--eight", action="store_true", help="require all eight isolated peers")
    args = parser.parse_args()
    try:
        report = inspect_directory(args.directory, args.block, args.model_id, eight=args.eight)
    except (ValueError, KeyError, TypeError, OSError, RuntimeError) as exc:
        parser.error(str(exc))
    print(json.dumps(report, indent=2))
    return 0 if report["complete"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
