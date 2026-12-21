"""Read four RC3 services for the offline autonomous_t12_selected_preflight test."""
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import json
from pathlib import Path

from palw_devnet_spent import pinned_carriage
from palw_fleet_pin import observe, selected
from testnet12_first_lead import _read_fleet
from testnet12_mad2_first_preflight import document
from testnet12_mad2_handoff import same
from testnet12_mad2_models import REFERENCE
from testnet12_paid_producer import _pin
from testnet12_public_fence_preflight import require
from testnet12_tb1_rc3 import pins


def capture(directory, clients, expected, original, profile, release):
    """Use a fresh directory. Only a complete capture receives a receipt and anchor."""
    prior, _ = pins(original, profile, release)
    roster = sorted(row["classId"] for row in document(REFERENCE.read_bytes())["classes"])
    reads = _read_fleet(clients, expected, roster, prior)
    snap = reads[0][1]
    require(len({n["peer"] for n, _ in reads}) == 4 and all(same(s, snap) for _, s in reads),
            "different censuses or repeated peer")
    point = snap["point"]
    models = [m for m in roster if snap["models"][m]["miningAuthorized"] is True]
    require(models and all(snap["models"][m]["marketExists"] is True
                           and all(snap["models"][m][k] is False for k in ("stopped", "burnPaused", "marketMigrationPending"))
                           for m in models), "missing or conflicting authorized markets")
    dest = Path(directory)
    dest.mkdir(mode=0o700)

    def save(name, value):
        with (dest / name).open("x") as f:
            json.dump(value, f, sort_keys=True)

    def download(i):
        rpc = clients[i]
        parent = selected(rpc, point["parent"])
        with (dest / f"car{i}.bin").open("xb") as f:
            receipt = pinned_carriage(rpc, point["block"], f)
        require(receipt["parent"] == parent["block"] and receipt["root"] == point["palwCommitment"],
                "carriage disagrees with selected child")
        return parent, receipt

    def recheck(i):
        who, current, parents = _pin(clients[i], prior)
        require(same(who, reads[i][0]) and same(current, point) and same(sorted(parents), snap["parents"]),
                "import, tip or parents changed after capture")

    with ThreadPoolExecutor(max_workers=4) as pool:
        report = observe(clients, point["block"], map_peers=pool.map, include_parent_daa=True)
        cp = report["checkpoint"]
        require(all(cp[k] == v for k, v in prior.items()) and all(cp[k] == point[k] for k in
                ("block", "parent", "blue", "daa", "palwCommitment", "utxoCommitment"))
                and cp["parentStateRoot"] == point["palwCommitment"]
                and all(all(node[k] == v for k, v in peer.items())
                        for node, (peer, _) in zip(report["nodes"], reads)), "checkpoint does not match census")
        fetched = list(pool.map(download, range(4)))
        parent, receipt = fetched[0]
        require(parent["daa"] == cp["parentDaa"] and parent["blue"] < point["blue"]
                and all(p == parent and r == receipt for p, r in fetched), "inconsistent parent or carriage bytes")
        list(pool.map(recheck, range(4)))

    anchor = dict(block=parent["block"], daa_score=parent["daa"], blue_score=parent["blue"],
                  palw_state=receipt["root"])
    with (dest / "prior.json").open("xb") as f:
        f.write(profile)
    save("models.json", models)
    save("census.json", dict(observations=reads))
    save("checkpoint.json", report)
    save("receipt.json", dict(parent=parent, carriages=[r for _, r in fetched],
                              profileSha256=sha256(profile).hexdigest(), deploymentAuthorized=False, signingAuthorized=False))
    save("anchor.json", anchor)
    return anchor, models
