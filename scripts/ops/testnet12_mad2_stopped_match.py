"""Compare four offline ordinary openings to a pinned pre-stop capture. No deployment."""
from hashlib import sha256
import json
import re

import testnet12_mad2_cutover as capture
from testnet12_mad2_stopped import NODE, balances, launch
from testnet12_mad2_payments import document, require
from testnet12_mad2_stage import PORTS, same


def check_pair(unit, pair, pin, *, source=launch.CANDIDATE):
    extra = {"pairSha256", "files", "bytes", "stoppedRestoredFilesMatched"}
    fields = {"unit", "bootSha256", "stoppedSince", "manifestSha256", "receiptSha256",
              "overlaySha256", "ledger", "sourceCommit", "deploymentAuthorized", "restored"}
    require(set(pair) == fields | extra and pair["unit"] == unit and pair["sourceCommit"] == source
            and source in (launch.CANDIDATE, launch.ORIGINAL)
            and pair["deploymentAuthorized"] is pair["restored"] is pair["stoppedRestoredFilesMatched"] is False
            and all(type(pair[k]) is int and pair[k] > 0 for k in ("files", "bytes"))
            and re.fullmatch("[1-9][0-9]*", pair["stoppedSince"])
            and all(re.fullmatch("[0-9a-f]{64}", pair[k]) and int(pair[k], 16)
                    for k in ("bootSha256", "manifestSha256", "receiptSha256", "overlaySha256"))
            and (pair["ledger"] == "present" or (unit == launch.RELAY and pair["ledger"] == "absent")),
            "wrong ordinary recovery pair")
    encoded = json.dumps({k: pair[k] for k in fields}, sort_keys=True).encode()
    require(sha256(encoded).hexdigest() == pair["pairSha256"] == pin, "different stopped generation")


def match(root, expected, *, operations, release, pins, pairs, openings):
    """Use independent pair pins and fresh verify(..., expected=None) results after the openings."""
    inputs = capture.restore(root, expected, operations=operations, release=release)
    require(inputs["pins"]["node"] == NODE, "wrong captured ordinary binary")
    report = document(inputs["tip"])
    cp = report["before"]["checkpoint"]
    candidate = report["candidate"]
    require(set(pins) == set(pairs) == set(openings) == set(PORTS) and len(set(pins.values())) == 4,
            "four distinct stopped generations required")
    for unit in PORTS:
        pair, row = pairs[unit], openings[unit]
        check_pair(unit, pair, pins[unit])
        svc = inputs["ordinary_after"][unit]["service"]
        require(row["unit"] == unit and row["backupSource"] == row["reopenedWith"] == launch.CANDIDATE
                and row["binarySha256"] == NODE and type(row["archival"]) is bool
                and row["archival"] is svc["archivalFlag"]
                and all(same(row[k], pair[k]) for k in ("manifestSha256", "receiptSha256", "files", "bytes"))
                and row["privateLoopback"] is row["readOnlyLower"] is row["cleanShutdown"] is True
                and row["deploymentAuthorized"] is row["activationAllowed"] is row["signingAuthorized"] is False,
                "wrong offline opening")
        state = dict(checkpoint=cp, virtual=candidate["daa"], parents=candidate["parents"],
                     importEpoch=svc["importEpoch"], connectedPeers=0,
                     tracked=dict(balancesSha256=balances.BALANCES, parentsSha256=balances.digest(candidate["parents"])),
                     **{k: report[k] for k in ("nativePostStateRoot", "history", "courtRows", "kernel")})
        require(same(row["state"], state), "frozen state differs from last ordinary capture")
    return dict(receipt=expected, pairPins=dict(pins), selected=cp["block"], daa=cp["daa"], virtual=candidate["daa"],
                matched=4, diagnosticOnly=True, deploymentAuthorized=False, activationAllowed=False, signingAuthorized=False)
