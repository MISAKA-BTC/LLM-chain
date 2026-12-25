"""Review four authenticated Testnet12 inventories without opening any signing keys."""
from hashlib import sha256

import testnet12_tb1_generation_candidate as candidate
import testnet12_tb1_holder_inventory as local
from tb1_successor_peer_review import peer_settings
from testnet12_mad2_payments import canonical
from testnet12_public_fence_preflight import require, uint

PUBLIC = candidate.review.E.parent / "testnet12-tb1-successor-public"
# Order of the four authenticated RC3 tunnels, independent of operator sort.
TUNNEL_BONDS = (0, 7, 5, 6)


def fingerprint(raw):
    return sha256(raw).hexdigest()


def configuration(endpoints):
    """Generate the exact public routing documents for the four existing custodians."""
    _, roster, _, _ = candidate.review.sources()
    return {s["index"]: peer_settings(PUBLIC, s["index"], endpoints) for s in roster["seats"]}


def owner_for(roster, owners, bond):
    """Match the native outpoint and operator-sorted seat, independently of tunnel order."""
    binding, = (s for s in roster["seats"] if s["index"] == bond)
    owner, = (s for s in owners["candidates"] if s["bondIndex"] == bond)
    require(owners["network"] == roster["network"] == "testnet-12"
            and owners["genesis"] == roster["genesis"] == candidate.tb.GENESIS
            and owners["rosterCommitment"] == roster["rosterCommitment"]
            and owner["seat"] == binding["seat"] and owner["bondTransactionId"] == binding["transactionId"]
            and owner["ownerCustodian"] and owner["roleCustodian"], "wrong owner or service seat")
    return owner


def review(inventory, expected, *, terms_sha256=None):
    _, roster, funding, owners = candidate.review.sources()
    rows = inventory["seats"]
    require(len(rows) == len(expected) == 4 and len({w["peer"] for w in expected}) == 4
            and all(w["peer"] and w["genesis"] == candidate.tb.GENESIS for w in expected), "wrong RC3 peers")
    for row, pin, bond in zip(rows, expected, TUNNEL_BONDS, strict=True):
        require(row["peer"] == pin["peer"] and uint(row["bond"]) and row["bond"] == bond,
                "holder differs from pinned custodian")
    routes = configuration({r["bond"]: r["endpoint"] for r in rows})
    by_bond = {r["bond"]: r["snapshot"] for r in rows}
    fees = {r["stage"]: r for r in funding["transactions"]}
    checked = []
    for binding in roster["seats"]:
        i = binding["index"]
        owner = owner_for(roster, owners, i)
        s = by_bond[i]
        keys, files = s["keys"], s["configs"]
        require(uint(s["schema"]) and s["schema"] == 1 and uint(s["freeBytes"]) and s["conflicts"] == []
                and set(keys) == set(local.KEYS+local.COMMON) and set(files) == set(local.CONFIGS) | {"public.json"},
                "conflicting or incomplete custody inventory")
        require(files["public.json"] == fingerprint((PUBLIC/f"bond-{i}.json").read_bytes())
                and files["successor-peers.json"] == fingerprint(canonical(routes[i])), "different key or routing document")
        require(all(keys[k] == "metadataOnly" for k in local.COMMON)
                and all(keys[k] in ("missing", "metadataOnly") for k in local.KEYS), "unsafe key metadata")
        for digest in files.values():
            if digest != "missing":
                candidate.tb.digest(digest, 32)
        if terms_sha256 is not None:
            candidate.tb.digest(terms_sha256, 32)
            require(files["initial-role-terms.borsh"] in ("missing", terms_sha256), "different ROLE terms")
        split = owner["roleCustodian"] != owner["ownerCustodian"]
        # Split KEY02 duty keeps the owner seed exclusively with the owner.
        # Never instruct the operator to copy that seed to the worker.
        if split:
            require(keys[local.KEYS[0]] == "missing", "owner material at split worker")
        missing = sorted(k for k, value in {**keys, **files}.items()
                         if value == "missing" and not (split and k == local.KEYS[0]))
        holds = []
        if split:
            holds.append("splitCustodyPairUnverified")
        if missing:
            holds.append("missingCustodyFiles")
        if terms_sha256 is None:
            holds.append("roleTermsNotCompared")
        fee = fees[f"bond-{i}"]
        checked.append(dict(seat=binding["seat"], bond=i, splitOwner=split, missing=missing,
                            ownerCustodian=owner["ownerCustodian"], roleCustodian=owner["roleCustodian"],
                            ownerPublicKeySha256=owner["ownerKeySha256"], initialPossessionTransfer="TB1KPF01" if split else None,
                            missingConfigs=sorted(set(missing) & files.keys()), missingKeyMetadata=sorted(set(missing) & keys.keys()),
                            keyCommitment=binding["keyCommitment"], freeBytes=s["freeBytes"],
                            initialFeeCapSompi=fee["feeCapSompi"], initialFeeOutpoint=fee["outpoint"],
                            peerConfigSha256=files["successor-peers.json"], inventoryHolds=holds,
                            localCustodySupported=not split))
    return dict(seats=checked, routingMatches=4, recoveryFeeCapSompi=fees["recovery"]["feeCapSompi"],
                recoveryFeeOutpoint=fees["recovery"]["outpoint"], selectedSourcesVerified=False,
                inventoryHeldBonds=[s["bond"] for s in checked if s["inventoryHolds"]],
                missingConfigCount=sum(len(s["missingConfigs"]) for s in checked),
                missingKeyMetadataCount=sum(len(s["missingKeyMetadata"]) for s in checked),
                localKeysVerified=False, archivePathsVerified=False, runtimeConfigurationInstalled=False,
                inventorySha256=fingerprint(canonical(inventory)), metadataOnly=True,
                signingAuthorized=False, paymentAuthorized=False, nativeAdmissionConfirmed=False, submitted=False)
