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


def sibling_pairs(merges, bodies, producers):
    """Compare actual parents and complete transaction bytes, ignoring RPC child metadata."""
    pairs = []
    for merge in merges:
        parent = merge["parent"]
        for side in merge["sideBlues"]:
            other = side["block"]
            a, b = bodies[parent], bodies[other]
            for key, body in ((parent, a), (other, b)):
                require(body["header"]["hash"] == key and body["verboseData"]["blockKind"] == "LEGACY_HEARTBEAT"
                        and body["transactions"] and body["transactions"][0]["subnetworkId"] == "01"+"00"*19,
                        "expected verified heartbeat body")
            delta = b["header"]["timestamp"]-a["header"]["timestamp"]
            require(delta == side["offsetFromParentMs"], "wrong heartbeat offset")
            pairs.append(dict(mergeDaa=merge["childDaa"], selectedProducer=producers[parent],
                              sideProducer=producers[other], offsetMs=delta,
                              sameParents=a["header"]["parentsByLevel"] == b["header"]["parentsByLevel"],
                              sameSelectedParent=a["verboseData"]["selectedParentHash"] == b["verboseData"]["selectedParentHash"],
                              sameNonCoinbase=a["transactions"][1:] == b["transactions"][1:],
                              selectedNonCoinbase=len(a["transactions"])-1, sideNonCoinbase=len(b["transactions"])-1))
    return pairs


def attribute(folder, journal):
    """Join process-pinned journal hits to the exact 636 capture, including its anchor."""
    current = read(E/"tb1-rc3-room-636.json")
    require(digest(current) == "1f83d18b6817efc8c0c31aac26e54c7677a05eea30f2a355571db1655bd1138c"
            and review(folder) == read(E/"tb1-traffic-636.json"), "different traffic capture")
    rows = current["selectedScores"][316:]
    merges = current["mergeHistory"][-2:]
    keys = [r[0] for r in rows] + [s["block"] for m in merges for s in m["sideBlues"]]
    producers = assign(keys, journal)
    pairs = []
    for i, peer in enumerate(read(folder/"end.json")):
        _, raw = load_section(folder/str(i), peer["who"], rows)
        pairs.append(sibling_pairs(merges, raw, producers))
    require(all(p == pairs[0] for p in pairs), "different sibling comparison")
    return dict(source=digest(current), journalHits=journal, pairs=pairs[0],
                selectedAfterAnchor=dict(Counter(producers[k] for k in keys[1:len(rows)])),
                scope="Journal indices in selected order including anchor, then merged Blues in merge order. "
                      "Header offsets are not network delays or publication times.")


def assign(keys, journal):
    require(set(journal) == {"IBM", "seat5", "seat7", "Host95"} and len(set(keys)) == len(keys),
            "wrong heartbeat attribution scope")
    hits = [(i, host) for host, indices in journal.items() for i in indices]
    require(all(type(i) is int for i, _ in hits) and sorted(i for i, _ in hits) == list(range(len(keys))),
            "missing or ambiguous producer")
    return {keys[i]: host for i, host in hits}


def sibling_order(local, remote):
    """Compare entry samples inside one authenticated process invocation only."""
    require(local["invocation"] and local["invocation"] == remote["invocation"]
            and local["host"] and local["host"] == remote["host"]
            and local["pid"] == remote["pid"] and type(local["pid"]) is int and local["pid"] > 0,
            "unrelated process clocks")
    import re
    pattern = (r"HB_LOCAL_V1 block=([0-9a-f]{128}) route=(submit|relay) entry_ns=([0-9]+):([0-9]+) "
               r"entry_sink=([0-9a-f]{128}) post_relay_ns=([0-9]+):([0-9]+) "
               r"post_relay_sink=([0-9a-f]{128}) announced=(true|false)")
    def sample(row, route):
        m = re.fullmatch(pattern, row["message"])
        require(m is not None and m[2] == route, "unexpected trace")
        times = tuple(int(m[k]) for k in (3, 4, 6, 7))
        require(times == tuple(sorted(times)), "nonmonotonic sample")
        return m[1], m[5], times

    a, sink, x = sample(local, "submit")
    b, _, y = sample(remote, "relay")
    require(a != b, "same block")
    order = "overlapping" if x[1] >= y[0] and y[1] >= x[0] else "submitFirst" if x[1] < y[0] else "relayFirst"
    return dict(entrySampleOrder=order, remoteWasEntrySink=sink == b,
                relayMinusSubmitNs=[y[0]-x[1], y[1]-x[0]])


def accepted_readiness(rows, raw, groups, labels):
    """Only for a suffix where the selected parent explains the entire ID set."""
    from testnet12_selected_carrier import chained, transaction_hash
    accepted = Counter()
    seen = set()
    require(len(rows) > 1 and len(groups) == len(rows)-1, "incomplete acceptance coverage")
    for prev, cur, group in zip(rows[:-1], rows[1:], groups, strict=True):
        parent, child = raw[prev[0]], raw[cur[0]]
        ids = group["acceptedTransactionIds"]
        require(child["verboseData"]["selectedParentHash"] == prev[0]
                and group["acceptingBlockHash"] == cur[0]
                and chained(parent["header"]["acceptedIdMerkleRoot"], ids) == child["header"]["acceptedIdMerkleRoot"],
                "different acceptance edge")
        txs = parent["transactions"]
        require(txs and txs[0]["subnetworkId"] == "01"+"00"*19 and len(txs) == len(ids)
                and set(ids) == {transaction_hash(tx, identifier=True) for tx in txs}
                and seen.isdisjoint(ids), "unresolved acceptance sources")
        seen.update(ids)
        for tx in txs[1:]:
            name, _ = readiness(tx, labels)
            accepted[name] += 1
    return dict(edges=len(groups), acceptedIds=len(seen), readiness=dict(accepted))
