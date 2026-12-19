"""Classify selected and merged traffic after RC3 native body verification."""
from collections import Counter
from hashlib import sha256

from testnet12_tb1_cut_bodies import load_section
from testnet12_tb1_native_preview import E, read, require
from testnet12_registrant_observation import digest


def readiness(tx, labels):
    # PalwLifecycleTxPayloadV2 version 1, SeatReadinessProvedV2, bond,
    # class_id, span. Decode the prefix only, never infer acceptance.
    raw = bytes.fromhex(tx["payload"])
    require(tx["subnetworkId"] == "4b"+"00"*19 and raw[:3] == b"\x01\x00\x32"
            and len(raw) > 143 and raw[71:135].hex() in labels, "unexpected lifecycle carrier")
    return labels[raw[71:135].hex()], int.from_bytes(raw[135:143], "little")


def classify(scores, flags, merges, blocks, labels):
    seen, selected, sides = set(), Counter(), Counter()
    spans = []
    active = 0
    require(len(flags) == len(scores), "wrong occupancy length")
    groups = {m["child"]: m for m in merges}
    require(len(groups) == len(merges), "repeated merge")
    for row, busy in zip(scores[1:], flags[1:], strict=True):
        h = row[0]
        group = groups.pop(h, None)
        children = [h] + ([x["block"] for x in group["sideBlues"]] if group else [])
        for key in children:
            body = blocks[key]
            txs = body["transactions"]
            require(key not in seen and body["header"]["hash"] == key
                    and txs and txs[0]["subnetworkId"] == "01"+"00"*19, "wrong body")
            seen.add(key)
            if key == h:
                require(busy is (len(txs) > 1), "wrong occupancy")
                active += busy
            for tx in txs[1:]:
                name, span = readiness(tx, labels)
                (selected if key == h else sides)[name] += 1
                spans.append(span)
    require(not groups, "unmatched merge")
    return dict(edges=len(scores)-1, extraBlue=len(seen)-len(scores)+1, occupied=active,
                selected=dict(selected), side=dict(sides), spans=sorted(set(spans)))


def review(folder):
    old = read(E/"tb1-rc3-room-603.json")
    current = read(E/"tb1-rc3-room-636.json")
    registry = E.parent/"devnet-seven-1216/registry.json"
    require(sha256(registry.read_bytes()).hexdigest() == read(registry.with_name("verification.json"))["registrySha256"]
            and current["previous"] == digest(old) and current["peers"] == 4
            and sha256((folder/"end.json").read_bytes()).hexdigest() == current["captureSha256"],
            "wrong capture")
    labels = {r["classId"]: r["label"] for r in read(registry)["classes"]}
    start = len(old["selectedScores"])-1
    require(all(current[k][:start+1] == old[k] for k in ("selectedScores", "occupied"))
            and current["mergeHistory"][:len(old["mergeHistory"])] == old["mergeHistory"], "wrong prefix")
    rows = current["selectedScores"][start:]
    merges = current["mergeHistory"][len(old["mergeHistory"]):]
    peers = read(folder/"end.json")
    require(len(peers) == len({p["who"]["peer"] for p in peers}) == 4, "wrong peer set")
    results = []
    for i, p in enumerate(peers):
        require(p["observation"] == current["observation"], "different fleet observation")
        _, raw = load_section(folder/str(i), p["who"], rows)
        results.append(classify(rows, current["occupied"][start:], merges, raw, labels))
    require(all(r == results[0] for r in results), "different readiness traffic")
    return dict(source=digest(current), scope="Selected children and merged Blues after prior tip. "
                "Wire prefixes only. No acceptance or mining authorization inferred.", **results[0])


def projections():
    from testnet12_tb1_cli_timing import smol_final_slots, rolling_closes, late_exec_rounds
    r = read(E/"tb1-rc3-room-636.json")
    old = read(E/"tb1-rc3-room-603.json")
    mac = smol_final_slots()["mac"]
    require(r["previous"] == digest(old) == mac["source"] and r["finalWidth"] == 16, "wrong baseline")
    shared = None
    cases = {}
    for start in (2, 94, len(old["selectedScores"])-1):
        rows = r["selectedScores"][start:]
        flags = r["occupied"][start+1:]
        counts = rolling_closes(rows, late_exec_rounds(), 16, 368, generations=4, lifecycle=flags,
                                local_packets=True, timing=(mac["minerMs"], mac["replayMs"]))
        cases[str(start)] = dict(edges=len(flags), occupied=sum(flags), blue=rows[-1][1]-rows[0][1],
                                 daa=rows[-1][2]-rows[0][2], calendars=list(map(len, counts)))
        shared = [set(c) for c in counts] if shared is None else [
            s.intersection(c) for s, c in zip(shared, counts, strict=True)]
    return dict(source=digest(r), scope="Repeated suffixes, timing and local slots only. No ROLE, Ready or award.",
                cases=cases, common=list(map(len, shared)))
