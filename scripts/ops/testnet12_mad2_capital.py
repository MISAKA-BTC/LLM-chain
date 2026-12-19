"""Check the original SmolLM2 1.7B capital terms, selected owner and fee. No signatures or spending."""
from concurrent.futures import ThreadPoolExecutor
from hashlib import blake2b, sha256

import smol_admission_carriers as c
from testnet12_mad2_decision import collect as decision
from testnet12_mad2_fee_probe import MATURITY_DAA
from testnet12_mad2_follow import model_digest
from testnet12_mad2_handoff import same
from testnet12_mad2_payments import document, gate, require
from testnet12_mad2_reservation import BINDING
from testnet12_paid_producer import _pin, _view, REFERENCE, producer_reference, LARGE

TERMS = REFERENCE.parent.parent / "testnet12-smol-assignment-funding-23792.json"
DIGEST = "8324a0d366177cf2e6a98c229ec636134bda69e161c301e4f48a0f49056a8f0a"


def terms(raw=None):
    if raw is None:
        raw = TERMS.read_bytes()
    require(sha256(raw).hexdigest() == DIGEST, "changed capital terms")
    row = document(raw)
    require(row["network"] == "testnet-12" and row["modelClass"] == c.CLASS and row["registrantBond"] == c.REGISTRANT_BOND
            and row["changeAddress"] == c.ADDRESS and row["assignmentSompi"] == 20_165_333_013
            and row["input"] not in {*c.ROOTS, c.CONSENT_FEE_INPUT, BINDING+":0", c.REGISTRANT_BOND},
            "unexpected model assignment or overlapping input")
    return row


def check_quote(quote, profile, *, raw=None):
    term = terms(raw)
    require(set(profile) == set(gate.IDENTITY) and profile["genesis"] == c.TESTNET12_GENESIS
            and all(quote[k] == v for k, v in profile.items())
            and quote["unsignedOnly"] is True and quote["blockMassLimit"] == 500000
            and quote["inputSompi"] == term["inputSompi"], "wrong assignment fee profile or amount")
    q = quote["assignment"]
    require(all(gate.uint(q[k]) for k in ("computeMass", "transientMass", "storageMass", "feeSompi",
                                           "minimumRelaySompi", "minimumChangeSompi", "bytes"))
            and q["bytes"] == term["payloadBytes"] and q["computeMass"] == term["estimatedComputeMass"]
            and max(q["computeMass"], q["transientMass"], q["storageMass"]) <= 480000,
            "different capital carrier size or mass")
    floor = 10*q["computeMass"]
    require(q["minimumRelaySompi"] == floor and 0 < q["feeSompi"] == floor+floor//4 <= term["maxFeeSompi"]
            and q["positiveChange"] is q["nonDustChange"] is True
            and term["inputSompi"]-q["feeSompi"] >= q["minimumChangeSompi"] == 221910,
            "capital fee exceeds limit or change is insufficient")
    return q["feeSompi"]


def registrant_key(facts):
    key = bytes.fromhex(facts["bondRegisteredPubkey"])
    address = blake2b(key, key=b"kaspa-pq-v2/address/mldsa87").hexdigest()
    require(len(key) == 2592 and facts["bondRegisteredPubkey"] == key.hex()
            and "000076c440"+address+"88a6" == c.SCRIPT, "assignment payer is not the registered owner")
    return key.hex()


def sample(peer, profile, *, raw=None):
    term = terms(raw)
    who, cp, parents = _pin(peer, profile)
    bond, key = c.REGISTRANT_BOND, term["input"]
    txid, n = key.split(":")

    def funding():
        return c.spendable(peer, [dict(point=dict(transactionId=txid, index=int(n)))],
                           expected_sink=cp["block"], expected_virtual_daa=cp["virtualDaa"])

    coins = funding()
    reply = peer.call("getPalwAcceptanceReads", dict(reserveBlocks=[], outpoints=[key, bond]))
    require(reply["available"] is True and reply["sink"] == cp["block"] and gate.uint(reply["virtualDaa"])
            and reply["virtualDaa"] == cp["virtualDaa"] and reply["reserveBalances"] == []
            and [r["outpoint"] for r in reply["outpoints"]] == [key, bond], "different capital input clock")
    fee, owner = reply["outpoints"]
    coin = coins.get(key)
    require(coin and fee["present"] is owner["present"] is True and gate.uint(owner["amount"])
            and gate.uint(fee["amount"]) and gate.uint(coin["amount"])
            and fee["amount"] == coin["amount"] == term["inputSompi"]
            and gate.uint(fee["scriptVersion"]) and fee["scriptVersion"] == 0 and fee["scriptHex"] == c.SCRIPT[4:]
            and coin["scriptPublicKey"] == c.SCRIPT and coin["blockDaaScore"] == term["confirmedDaa"],
            "capital input or registrant output differs")
    parent = c.block(peer, cp["parent"])
    require(parent["header"]["hash"] == cp["parent"] and parent["verboseData"]["isChainBlock"] is True
            and parent["header"]["daaScore"] <= cp["daa"], "wrong capital review parent")
    c.check_coin_maturity(coin, parent["header"]["daaScore"], MATURITY_DAA)
    tx, idx = bond.split(":")
    facts = peer.call("getPalwProducerFacts", dict(classId=c.CLASS, withBond=True,
                      bondTransactionId=tx, bondIndex=int(idx)))
    require(facts["available"] is facts["bondKnown"] is True and facts["classId"] == c.CLASS
            and facts["chainPoint"] == cp["block"] and facts["daaScore"] == cp["virtualDaa"]
            and gate.uint(facts["bondCollateral"]) and owner["amount"] >= facts["bondCollateral"] >= term["assignmentSompi"],
            "insufficient posted capital")
    a = _view(peer, "capital-assignment", bond)
    r = _view(peer, "mad2-admission", c.CLASS)
    model = r["model"]
    require(a["tipBlock"] == r["selectedBlock"] == cp["block"] and r["selectedDaa"] == cp["daa"]
            and a["nowDaa"] == r["nowDaa"] == cp["nowDaa"] and a["bondActive"] is True and a["bond"] == bond
            and a["assigned"] is False and all(a[k] is None for k in ("pending","effective","sequence",
                "pendingSinceEpoch","pendingPromotionEpoch","pendingPromotionDaa"))
            and a["fence"]["status"] == "active" and gate.uint(a["fence"]["allocationEpoch"]),
            "capital assignment occupied or inactive")
    # The mempool and address index can change without moving the selected block.
    require(same(coins, funding()), "capital funding changed during admission review")
    binding = (producer_reference(LARGE)["containerBinding"] if raw is None else
               dict(containerRoot=c.CONTAINER, boundDaa=31891))
    require(model["model"] == c.CLASS and model["activeContainerRegistrantBond"] == bond
            and model["registeredTirInventoryRoot"] == c.INVENTORY
            and same(model["containerBinding"], binding)
            and _pin(peer, profile) == (who, cp, parents), "capital owner, model or tip changed")
    return who, dict(cp=cp, parents=parents, assignment=a, admission=r, collateral=facts["bondCollateral"],
                     feeInput=coin, ownerAmount=owner["amount"], ownerPublic=registrant_key(facts))


def observation_point(live):
    # Each RPC sweep has a different observedAt even if every chain and service pin is unchanged.
    return dict(services=live["serviceObservations"], history=live["history"], models=live["models"],
                checkpoint=live["before"]["checkpoint"], nodes=live["before"]["nodes"])


def market_ready(model):
    return (model.get("marketExists") is True and model.get("marketMigrationPending") is False
            and "marketMigrationWaitingClaim" in model and model["marketMigrationWaitingClaim"] is None)


def collect(peers, quote, *, args=None, observe=None, bracket=False):
    """Ordinary three-peer diagnostics or the integrated four-service check after a verified decision."""
    current = None
    profile = gate.IDENTITY
    require((args is None) == (observe is None), "partial decision check")
    def samples(profile):
        with ThreadPoolExecutor(len(peers)) as pool:
            return list(pool.map(lambda peer: sample(peer, profile), peers))

    if bracket:
        # Use the two full decision observations to bracket both reads.
        # Read the fee and bond after checking the decision on every peer.
        require(args is not None and len(peers) == 4, "four integrated capital readers required")
        live = observe()
        expected = observation_point(live)
        profile = {k:live["before"]["checkpoint"][k] for k in gate.IDENTITY}
        rows = []
        first = True

        def boundary():
            nonlocal first
            if first:
                first = False
                return live
            require(not rows, "unexpected decision observation")
            rows.extend(samples(profile))
            end = observe()
            require(same(expected, observation_point(end)), "capital review moved")
            return end

        current = decision(args, peers, observe=boundary)
        require(len(rows) == 4, "missing final capital observation")
    elif observe is not None:
        live = observe()
        expected = observation_point(live)

        def checked():
            report = observe()
            require(same(expected, observation_point(report)), "capital review moved")
            return report

        current = decision(args, peers, observe=checked)
        profile = {k:live["before"]["checkpoint"][k] for k in gate.IDENTITY}
    require(len(peers) == 4 or (current is None and len(peers) == 3), "insufficient capital readers")
    cost = check_quote(quote, profile)
    if not bracket:
        rows = samples(profile)
    data = rows[0][1]
    require(len({who["peer"] for who,_ in rows}) == len(peers) and all(same(row, data) for _,row in rows),
            "different capital readers or selected state")
    cp, a, r = data["cp"], data["assignment"], data["admission"]
    model = r["model"]
    if current is not None:
        require(same(live["before"]["checkpoint"]["block"], cp["block"]) and live["matchedServices"] == 4
                and {who["peer"]:who["importEpoch"] for who,_ in rows}
                == {n["peer"]:n["importEpoch"] for n in live["before"]["nodes"]}
                and current["matchingPeers"] == 4 and current["selectedTip"] == cp["block"]
                and current["modelViewSha256"] == model_digest(model) and current["candidateMiningAuthorized"] is True
                and model["effectiveAdmissionOpening"]["descriptor"] == current["descriptor"]
                and r["authorityEnrolled"] is model["effectiveAdmissionYes"] is True and market_ready(model)
                and model["miningAuthorized"] is True and model["stopped"] is model["burnPaused"] is False
                and model["effectiveAdmissionBlock"] == current["decisionBlock"]
                and model["effectiveAdmissionMarker"] == current["decisionMarker"],
                "different registered decision, service or capital point")
        if not bracket:
            checked()
    return dict(matchingPeers=len(rows), ownerPublic=data["ownerPublic"], selectedParent=cp["parent"],
                decisionBlock=model.get("effectiveAdmissionBlock"), decisionMarker=model.get("effectiveAdmissionMarker"),
                descriptor=current["descriptor"] if current is not None else None, modelViewSha256=model_digest(model),
                selectedBlock=cp["block"], selectedDaa=cp["daa"], virtualDaa=cp["virtualDaa"],
                assigned=False, epoch=a["fence"]["allocationEpoch"], authorityEnrolled=r["authorityEnrolled"],
                marketExists=model["marketExists"], miningAuthorized=model["miningAuthorized"],
                feeInputSompi=data["feeInput"]["amount"], feeSompi=cost, changeSompi=data["feeInput"]["amount"]-cost,
                assignmentSompi=terms()["assignmentSompi"], collateralSompi=data["collateral"], termsSha256=DIGEST,
                decisionVerified=current is not None, signingAuthorized=False, submitted=False)
