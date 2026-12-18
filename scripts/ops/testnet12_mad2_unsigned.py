"""Compare unsigned T12 fee estimates with observable output amounts. No signing or selection."""
import argparse
from contextlib import ExitStack, closing
from pathlib import Path
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import json
import subprocess

from smol_admission_carriers import ADDRESS, CONSENT_FEE_INPUT, CONSENT_INPUT_SOMPI, SCRIPT, point
from testnet12_public_fence_observe import WsRpc
from testnet12_public_fence_preflight import PROFILE_SHA256, IDENTITY, uint, require, unique_object
from testnet12_registrant_observation import REFERENCE, MATURITY_DAA, sample, summarize, expected_ids


def check_quote(report, enrollment_amount):
    require(all(report[k] == v for k, v in IDENTITY.items()) and report["unsignedOnly"] is True
            and uint(report["blockMassLimit"]) and report["blockMassLimit"] == 500000, "wrong quote profile")
    masses = ("computeMass", "transientMass", "storageMass")
    pair = [report["enrollment"], report["consent"]]
    require(all(set(row) == {"bytes", *masses, "minimumChangeSompi", "minimumRelaySompi", "feeSompi",
                              "positiveChange", "nonDustChange"} for row in pair), "unexpected quote output")
    for row, size, value in zip(pair, (20980, 39524), (enrollment_amount, CONSENT_INPUT_SOMPI), strict=True):
        require(uint(value) and uint(row["bytes"]) and row["bytes"] == size
                and all(uint(row[k]) for k in ("computeMass", "transientMass", "minimumRelaySompi",
                                               "feeSompi", "minimumChangeSompi")), "malformed fee quote")
        floor = 10 * row["computeMass"]
        fee = floor + floor//4
        require(floor == row["minimumRelaySompi"] > 0 and row["feeSompi"] == fee
                and row["minimumChangeSompi"] == 221910 and row["positiveChange"] is (value > fee)
                and row["nonDustChange"] is (value >= fee + 221910)
                and (uint(row["storageMass"]) if value > fee else row["storageMass"] is None),
                "incorrect change or fee")
    enough = all(row["positiveChange"] for row in pair)
    total = {k: sum(row[k] for row in pair) for k in masses} if enough else None
    return dict(enrollment=pair[0], consent=pair[1], combinedFeeSompi=sum(row["feeSompi"] for row in pair),
                combinedMass=total, bothNonDust=all(row["nonDustChange"] for row in pair),
                pairAloneWithinMass=enough and max(total.values()) <= report["blockMassLimit"]
                and all(row[k] <= 480000 for k in masses for row in pair))


def consent_amount(peer, cp, locks):
    reply = peer.call("getPalwAcceptanceReads", dict(reserveBlocks=[], outpoints=[CONSENT_FEE_INPUT]))
    require(reply["available"] is True and reply["sink"] == cp["block"] and uint(reply["virtualDaa"])
            and reply["virtualDaa"] == cp["virtualDaa"] and reply["reserveBalances"] == [], "moved consent read")
    coin, = reply["outpoints"]
    require(coin["outpoint"] == CONSENT_FEE_INPUT and coin["outpoint"] not in locks and coin["present"] is True
            and uint(coin["amount"]) and coin["amount"] == CONSENT_INPUT_SOMPI and uint(coin["scriptVersion"])
            and format(coin["scriptVersion"], "04x")+coin["scriptHex"] == SCRIPT and uint(coin["blockDaaScore"])
            and coin["blockDaaScore"] < cp["daa"] and type(coin["isCoinbase"]) is bool
            and (not coin["isCoinbase"] or coin["blockDaaScore"]+MATURITY_DAA <= cp["daa"]),
            "unexpected or locked consent output")
    require(peer.call("getStakeBond", dict(bondOutpoint=CONSENT_FEE_INPUT))["available"] is False,
            "consent output is a stake bond or unknown")
    pool = peer.call("getMempoolEntriesByAddresses", dict(addresses=[ADDRESS], includeOrphanPool=True,
                                                          filterTransactionPool=False))["entries"]
    require(isinstance(pool, list) and all(point(i["previousOutpoint"]) != CONSENT_FEE_INPUT
            for group in pool for e in group["sending"]+group["receiving"] for i in e["transaction"]["inputs"]),
            "pending consent spend")
    return coin["amount"]


def collect(peers, executable, binary_sha, profile):
    require(len(peers) in (3, 4), "expected three or four peers")
    require(sha256(profile.read_bytes()).hexdigest() == PROFILE_SHA256
            and sha256(executable.read_bytes()).hexdigest() == binary_sha, "wrong profile or quote tool")
    refs = json.loads(REFERENCE.read_bytes())["classes"]
    expected_ids([r["classId"] for r in refs])

    def compare(peer, cp, amounts, locks):
        companion = consent_amount(peer, cp, locks)
        trials = []
        for amount in sorted(amounts):
            result = subprocess.run([str(executable.resolve()), str(profile)], input=json.dumps([amount, companion]),
                                    text=True, capture_output=True, check=True, timeout=20)
            trials.append(check_quote(json.loads(result.stdout, object_pairs_hook=unique_object), amount))
        return dict(quotes=trials, fundingSelected=False, templateFitProven=False,
                    nativeQuoteSha256=binary_sha, profileSha256=PROFILE_SHA256)

    with ThreadPoolExecutor(len(peers)) as pool:
        return summarize(list(pool.map(lambda peer: sample(peer, refs, pricing=compare), peers)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--quote", type=Path, required=True)
    parser.add_argument("--quote-sha256", required=True)
    parser.add_argument("--profile", type=Path, required=True)
    parser.add_argument("--ports", type=int, nargs="+", required=True)
    args = parser.parse_args()
    require(len(args.ports) in (3, 4) and len(args.ports) == len(set(args.ports))
            and all(0 < port < 65536 for port in args.ports), "invalid ports")
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=p, timeout=60))) for p in args.ports]
        print(json.dumps(collect(peers, args.quote, args.quote_sha256, args.profile), indent=2))
