"""Compare a GC2PLAN6 unsigned reservation on four selected isolated nodes."""
import argparse
import hashlib
import json
import struct
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

from misaka_wrpc_json import WsRpc
from protected_claim_observation import hash64, require, unsigned
from protected_registration_workflow import chain_identity, write_new


def packet(grant, policy, stages):
    for p, limit in ((grant, 24 << 10), (policy, 4096), (stages, 4096)):
        require(0 < p.stat().st_size <= limit, "quote input exceeds its native bound")
    windows = json.loads(stages.read_bytes())
    require(isinstance(windows, list) and len(windows) == 7, "expected seven signed stages")
    raw = grant.read_bytes() + policy.read_bytes()
    for row in windows:
        low, high = unsigned(row["earliestDaa"]), unsigned(row["deadlineDaa"])
        require(low <= high, "inverted stage deadline")
        raw += struct.pack("<QQ", low, high)
    require(len(raw) <= 24 << 10, "quote packet exceeds native RPC bound")
    return raw


def verify_quote(row, tip, origin, profile, daa):
    require(row["point"] == tip and row["origin"] == origin and row["profile"] == profile
            and row["version"] == 6 and row["acceptedDaa"] == daa, "another contract, point or clock")
    quotas = row["conditionalQuotas"]
    counts = quotas["stage_units"]
    require(counts == [48, 16, 16, 16, 3, 1, 1] and quotas["original"] == quotas["g14"] == 1,
            "unexpected isolated service quotas")
    require(row["placements"] == [] and row.get("claimEdges") is None, "unexpected fixed future positions")
    message = (b"MISAKA/PALW/GC2/conditional-marker-allocation/v6" + struct.pack("<H", 6)
               + bytes.fromhex(hash64(origin)) + bytes.fromhex(hash64(row["terms"]))
               + struct.pack("<7HBB", *counts, 1, 1))
    require(hashlib.sha3_512(message).hexdigest() == hash64(row["commitment"]), "quota commitment mismatch")
    adopted, signable = row.get("adopted"), row.get("signableAtCandidate")
    require(type(adopted) is bool and type(signable) is bool, "missing selected-cohort or live signing status")
    unsigned(row["currentCandidateBlue"])
    candidate_daa = unsigned(row["currentCandidateDaa"])
    require(not signable or (adopted and origin == tip and daa == candidate_daa),
            "signable quote does not match the live origin and candidate")


def verify_claim_use(use):
    claim, original, g14 = use["claim"], use["originalBlock"], use["g14Block"]
    require((claim is None) == (original is None), "missing Original or Claim identity")
    if claim is not None:
        hash64(claim)
        hash64(original)
    if g14 is not None:
        require(original is not None and hash64(g14) != original, "G14 lacks a distinct selected Original block")


def verify_status(row, tip, reservation, blue, daa):
    require(row.get("statusViewVersion") == 6 and row.get("point") == tip and row.get("reservation") == reservation
            and row.get("candidateBlue") == blue and row.get("candidateDaa") == daa, "wrong status point or reservation")
    if row.get("status") == "unactivatedTerminal":
        require(unsigned(row["evidenceDeadlineDaa"]) < unsigned(row["settledDaa"])
                <= unsigned(row["stateDaa"]), "invalid unactivated terminal receipt")
        hash64(row["serviceBudget"])
        if row.get("version") is None:
            require(row.get("claimUse") is None, "unversioned terminal cannot report a conditional pair")
        else:
            require(row["version"] == 6 and isinstance(row.get("claimUse"), dict), "missing conditional terminal evidence")
            verify_claim_use(row["claimUse"])
        return
    require(row.get("version") == 6 and isinstance(row.get("status"), str) and row["status"],
            "missing conditional service status")
    hash64(row["profile"])
    hash64(row["commitment"])
    hash64(row["slot"])
    stages = row["stages"]
    require(len(stages) == 7 and [r["stage"] for r in stages] == list(range(7)), "invalid signed stage order")
    limits = [48, 16, 16, 16, 3, 1, 1]
    require([r["unitQuota"] for r in stages] == limits, "unexpected isolated signed limits")
    for key in ("sourceUnits", "paidUnits"):
        require(len(row[key]) == 7 and all(unsigned(v) <= limit for v, limit in zip(row[key], limits)),
                "service counter exceeds its signed quota")
    verify_claim_use(row["claimUse"])


def observe(endpoint, chain, tip, profile, origin, daa, raw, reservation=None, blue=None):
    host, port = endpoint.rsplit(":", 1)
    rpc = WsRpc(host, int(port))
    try:
        dag, before = chain_identity(rpc, chain)
        require(dag["sink"] == tip, "requested selected parent has moved")
        peer = rpc.call("getInfo")["p2pId"]
        require(isinstance(peer, str) and peer.strip(), "missing native peer ID")
        header = rpc.call("getBlock", {"hash": tip, "includeTransactions": False})["block"]["header"]
        require(header["hash"] == tip and unsigned(header["daaScore"]) <= daa, "invalid proposed acceptance DAA")
        if reservation is None:
            request = {"view": "gc2-selected-calendar-v6", "key": f"{tip}/{origin}/{daa}/{raw.hex()}"}
        else:
            require(blue > unsigned(header["blueScore"]), "candidate must follow the selected parent")
            request = {"view": "gc2-conditional-status-v6", "key": f"{tip}/{reservation}/{blue}/{daa}"}
        reply = rpc.call("getPalwFenceSchedule", request)
        require(len(reply["viewJson"]) <= 64 << 10, "oversized reply")
        row = json.loads(reply["viewJson"])
        if reservation is not None:
            require(reply["available"] and reply["nowDaa"] == header["daaScore"], "uncertain status state")
            if reply["found"]:
                verify_status(row, tip, reservation, blue, daa)
            else:
                require(row == {}, "unrecognized missing-status response")
        elif reply["found"]:
            require(reply["available"] and reply["nowDaa"] == header["daaScore"], "uncertain quote state")
            verify_quote(row, tip, origin, profile, daa)
        else:
            require(row.get("point") == tip and row.get("origin") == origin and row.get("version") == 6
                    and row.get("acceptedDaa") == daa, "unrecognized refusal or wrong parent")
            require(isinstance(row.get("reason"), str) and row["reason"] and row.get("category"), "missing refusal reason")
        _, after = chain_identity(rpc, chain)
        require(before == after, "node changed selected state or import generation during quote")
        return {"peer": peer, "header": {"hash": tip, "blue": header["blueScore"], "daa": header["daaScore"],
                "palw": header["palwStateRoot"], "utxo": header["utxoCommitment"]},
                "reply": {"available": reply["available"], "found": reply["found"], "row": row}}
    finally:
        rpc.close()


def compare(rows, status=False):
    require(len(rows) == 4 and len({r["peer"] for r in rows}) == 4, "four distinct node identities are required")
    require(all((r["header"], r["reply"]) == (rows[0]["header"], rows[0]["reply"]) for r in rows),
            "nodes disagree on selected commitments or quote")
    reply = rows[0]["reply"]
    if status:
        return reply["row"]["status"] if reply["found"] else "noSelectedStatus"
    if not reply["found"]:
        return "unavailable" if not reply["available"] else "refused"
    if reply["row"]["signableAtCandidate"]:
        return "conditionalOffer"
    return "reviewOnly" if reply["row"]["adopted"] else "unsignedPreview"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rpc", action="append", required=True, help="isolated wRPC JSON host:port, once per node")
    for name in ("genesis", "params", "tip"):
        parser.add_argument("--" + name, required=True)
    for name in ("grant", "policy", "stages"):
        parser.add_argument("--" + name, type=Path)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--profile")
    parser.add_argument("--origin")
    parser.add_argument("--accepted-daa", type=int)
    parser.add_argument("--reservation", help="read an accepted reservation on four nodes")
    parser.add_argument("--candidate-blue", type=int)
    parser.add_argument("--candidate-daa", type=int)
    args = parser.parse_args()
    require(len(args.rpc) == 4 and len(set(args.rpc)) == 4, "expected four distinct endpoints")
    chain = {"genesisHash": hash64(args.genesis), "consensusParamsId": args.params}
    quote_inputs = (args.grant, args.policy, args.stages, args.profile, args.origin, args.accepted_daa)
    if args.reservation is None:
        require(all(v is not None for v in quote_inputs) and args.candidate_blue is None and args.candidate_daa is None,
                "quote requires grant, policy, stages, profile, origin and accepted DAA")
        raw = packet(args.grant, args.policy, args.stages)
        values = (chain, hash64(args.tip), hash64(args.profile), hash64(args.origin), unsigned(args.accepted_daa), raw)
        request = {"requestSha256": hashlib.sha256(raw).hexdigest()}
    else:
        require(all(v is None for v in quote_inputs), "reservation status accepts only candidate clocks")
        rid = hash64(args.reservation)
        values = (chain, hash64(args.tip), None, None, unsigned(args.candidate_daa), None, rid, unsigned(args.candidate_blue))
        request = {"reservation": rid, "candidateBlue": args.candidate_blue, "candidateDaa": args.candidate_daa}
    with ThreadPoolExecutor(max_workers=4) as pool:
        rows = list(pool.map(lambda endpoint: observe(endpoint, *values), args.rpc))
    result = compare(rows, status=args.reservation is not None)
    write_new(args.out, {"result": result, "chain": chain, **request, "nodes": rows})
    print(result)


if __name__ == "__main__":
    main()
