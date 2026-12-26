"""Build a participant descriptor from a verified ordinary release and running.collect.
No publication, registration or voting. Re-run release smoke on the exact output.
"""
from hashlib import sha256, sha3_512
import json

from testnet12_mad2_artifacts import validate
from testnet12_mad2_follow import DOMAIN, check_inputs, encoded, first, gate, require
from testnet12_mad2_unit import SOURCE, PINS
from testnet12_mad2_handoff import same


def descriptor(previous, previous_sha, original, profile, native, pins, release, live):
    validate(release)
    require(sha256(previous).hexdigest() == previous_sha, "wrong previous release")
    doc = first.document(previous)
    ext = doc["external_profile"]
    require(doc["network"] == "testnet-12" and doc["schema"] == "misaka/release/v1"
            and doc["genesis"] == gate.IDENTITY["genesis"]
            and doc["consensus_params_fingerprint"] == gate.IDENTITY["params"]
            and doc["consensus_schedule_id"] == gate.IDENTITY["schedule"]
            and ext["profile_sha256"] == gate.PROFILE_SHA256, "not the original T12 profile")
    identity, stage = check_inputs(original, native, pins["native"], profile, pins["profile"])
    stage_id = sha3_512(DOMAIN + encoded(stage)).hexdigest()
    history, edge = live["history"], live["crossing"]
    cp, nodes = live["before"]["checkpoint"], live["before"]["nodes"]
    anchor = stage["adoption_anchor"]
    cut = stage["activation_daa"]
    require(history["phase"] in ("boundary_only", "registered") and history["stageId"] == stage_id
            and edge and edge["parent"] == anchor["block"] and edge["palwCommitment"] == anchor["palw_state"]
            and anchor["daa_score"] < cut <= edge["daa"] <= cp["parentDaa"] <= cp["daa"]
            and edge["daa"] < cut + first.SERVICE_DURATION and anchor["blue_score"] < edge["blue"] < cp["blue"], "unconfirmed first boundary")
    parent = live["parent"]
    require(all(gate.digest64(h["block"]) and h["block"] != anchor["block"] for h in (cp, parent, edge))
            and cp["parent"] == parent["block"] and cp["parentDaa"] == parent["daa"]
            and cp["block"] not in (parent["block"], edge["block"])
            and cp["palwCommitment"] == cp["parentStateRoot"] and gate.digest64(cp["parentStateRoot"])
            and parent["blue"] < cp["blue"]
            and (same(parent, edge) or (edge["block"] != parent["block"] and edge["blue"] < parent["blue"])),
            "wrong committed parent or crossing")
    services = live["serviceObservations"]
    require(live["matchingPeers"] == live["matchedServices"] == len(nodes) == len(services) == 4
            and set(services) == set(PINS) and same(cp, live["after"]["checkpoint"])
            and same(nodes, live["after"]["nodes"])
            and all(cp[k] == v for k, v in identity.items()), "unstable successor")
    peers = {n["peer"]: n["importEpoch"] for n in nodes}
    require(len(peers) == 4 and all(n["sink"] == cp["block"] and n["selectedDaa"] == cp["daa"]
            and gate.uint(n["importEpoch"]) for n in nodes)
            and set(peers) == {r["service"]["peer"] for r in services.values()}, "different peers")
    expected = dict(**identity, activationDaa=cut, sourceCommit=SOURCE, binarySha256=release["kaspad"],
                    cliSha256=release["misaka"], seederSha256=release["misaka-dnsseeder"],
                    profileSha256=pins["profile"], nativeSha256=pins["native"])
    for unit, row in services.items():
        svc = row["service"]
        require(row["unit"] == unit and all(row[k] == v for k, v in expected.items())
                and gate.uint(svc["importEpoch"]) and svc["importEpoch"] == peers[svc["peer"]], "different running release")
    ext["profile_sha256"] = pins["profile"]
    doc.update(source_commit=SOURCE, consensus_params_fingerprint=identity["params"],
               consensus_schedule_id=identity["schedule"])
    return (json.dumps(doc, sort_keys=True, indent=2, allow_nan=False) + "\n").encode()
