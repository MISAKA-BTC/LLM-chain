"""Prepare the December 16 public fee replay and cross-check the separate merge observations.

Offline only. Reads the original audit directory layout. No inference about payment,
authorization or reorg success follows from the number or colour of carriers.
"""
import argparse
from collections import Counter
from hashlib import sha256
import json
from pathlib import Path

INPUTS = {
    "exit13/reserved-audit.json": "238adf167b2171059474e93986665ba70b1c132d32e46d4a26fcb804b11e5f6d",
    "merge20/triple.json": "dc25d8488b19636607ad6e77523cc111c7a57ebed1356043ec83ebc7d5664345",
    "merge20/origins.json": "138afcd913ba595c8cf64ce9bc4258802d57be780d3d654b9d39101a9f131c41",
    "merge20/cases.json": "fbf99a5d6295d17ef6716e7319c0b7bea030372f80a79967971490108427d711",
    "vest16/result19.json": "f1372a1bbdc5aa55facbeedf8238aa9420c5836d9cbcefc2f4800413c7fb4085",
}


def require(test, reason):
    if not test:
        raise ValueError(reason)


def read(root, path):
    raw = (root / path).read_bytes()
    require(sha256(raw).hexdigest() == INPUTS[path], "changed audit fixture " + path)
    return json.loads(raw)


def fee_rows(audit):
    edges = {r[0]: r[2] for r in audit["spent"]}
    require(len(audit["spent"]) == len(edges) == len(set(edges.values())) == 756, "ambiguous fee lineage")
    rows = [f"spent {src} {dst}" for src, dst in edges.items()]
    live, unknown = {}, set()
    for peer in audit["results"].values():
        live.update((outpoint, peer["spent"]) for outpoint, *_ in peer["live"])
        unknown.update(peer["unseen"])
        rows.extend(f"live {r[0]} {peer['spent']}" for r in peer["live"])
        rows.extend(f"unknown {point}" for point in peer["unseen"])
    require(len(rows) == len(edges.keys() | live.keys() | unknown) == 763, "reservation overlap")
    require(sorted(live.values()) == [209, 232, 315] and len(unknown) == 4, "unexpected live / unknown split")
    observed, visited = {}, set()
    for head in edges.keys() - set(edges.values()):
        count = 0
        while head in edges:
            require(head not in visited, "cyclic or shared lineage")
            visited.add(head)
            head = edges[head]
            count += 1
        observed[head] = count
    require(observed == live and len(visited) == len(edges), "unconfirmed endpoint or missing ancestors")
    return ("\n".join(rows) + "\n").encode()


def check_merge(peers, origins, cases, coverage):
    require(set(peers) == set("abcd"), "four peer reports required")
    base = peers["a"]
    for peer in peers.values():
        require(all(peer[k] == base[k] for k in ("digest", "mergeDaa", "members", "sources")), "peer divergence")
    require((base["mergeDaa"], base["members"]) == (18287, 106), "wrong merge")
    matches = [r for r in origins["rows"] if r["tx"].startswith("069b2ac821235f1")]
    require(len(matches) == 1 and matches[0]["accept"].startswith("e789bfd37279b2c"), "wrong acceptance")
    sources = matches[0]["sources"]
    blocks = {r[0] for r in sources}
    require(len(sources) == len(blocks) == len(base["sources"]) == 3 and blocks == {r[0] for r in base["sources"]},
            "source mismatch")
    require({r[1] for r in sources} == {"round"} and len({r[2] for r in sources}) == 1, "different role or transaction")
    claims = {r["cid"]: r for r in coverage["rows"]}
    require(len(claims) == len(coverage["rows"]) == len(cases) == len({r["cid"] for r in cases}) == 62, "duplicate claim")
    for r in cases:
        c = claims.get(r["cid"])
        require(c and all(c[k] == r[k] for k in ("carrier", "daa", "final")), "claim mismatch")
        require(c["chain"] == (r["role"] == "parent"), "chain membership mismatch")
    counts = Counter(r["role"] for r in cases)
    require(counts == {"blue": 38, "parent": 23, "red": 1}, "unexpected coverage classification")
    return dict(peers=len(peers), mergeDaa=base["mergeDaa"], roundSources=len(blocks), acceptanceRows=len(matches),
                coverage=counts, ledgerReplayVerified=False, feeAccountingVerified=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("--fees", required=True, type=Path, help="new T12_FEE_AUDIT file for the Rust regression")
    args = parser.parse_args()
    audit, *merge = [read(args.root, name) for name in INPUTS]
    rows = fee_rows(audit)
    report = check_merge(*merge)
    with args.fees.open("xb") as out:
        out.write(rows)
    print(json.dumps(dict(report, feeFixtureSha256=sha256(rows).hexdigest()), sort_keys=True))


if __name__ == "__main__":
    main()
