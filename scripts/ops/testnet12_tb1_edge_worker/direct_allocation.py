"""First owner-funded W10 allocations on the bare, normal-speed predecessor.

Each of four owners starts at 41+i, plus 49+i only under W14. Each
chain spends only its own selected change. The supervisor owns exclusive authority,
session deadlines, uncommitted reservations, processes and private stdin.
No command line, implicit approval, retry of a signed request or new key.
"""
from hashlib import blake2b, sha256, sha3_512
import json
import os
from types import SimpleNamespace

from protected_claim_observation import hash64, require, unsigned
from tb1_paid_limits import CEILINGS
from testnet12_tb1_edge_model_gate import prebound_fleet
from testnet12_mad2_room import LIMIT as BLOCK_MASS_LIMIT
from testnet12_mad2_payments import canonical, private_directory, retained, sync_directory
from testnet12_selected_carrier import receipt
from testnet12_tb1_edge_float import sponsor_public
import testnet12_tb1_edge_payments as pay
from . import direct_launch as launch
from .direct_fleet import common_tip, same, Pending

f = pay.f
OWNER_FLOAT = 100 * 10**8


def _budget(budget, reserved, fixed, rows, *, admission=None):
    require(set(budget) == set(reserved) == set(CEILINGS)
            and all(unsigned(reserved[k]) <= unsigned(budget[k]) <= cap for k,cap in CEILINGS.items())
            and reserved["splitFees"] <= reserved["allocationsIncludingSplit"],
            "invalid or increased session ceilings")
    split = len(rows)*f.CAP
    held = dict.fromkeys(budget, 0)
    held.update(splitFees=split, allocationsIncludingSplit=split+sum(r["allocationTargetSompi"] for r in rows),
                roles=fixed["cumulativeCapSompi"]+sum(r["capSompi"] for r in rows if r["stage"] == "ready"),
                committee=4*fixed["exposureSompi"])
    if admission is not None:
        # Four independent MAD2 consents (bonds 4..7). TB1 service exposure
        # on 0..3 must fit alongside its fees under the ROLE ceiling.
        held["roles"] += held["committee"]
        held["committee"] = 4 * unsigned(admission["serviceBondSompi"])
        held["capital"] = unsigned(admission["assignmentSompi"])
        held["dedicatedGenesisFees"] = unsigned(admission["bindingCapSompi"])
        require(min(held[k] for k in ("capital","committee")) > 0
                and (held["dedicatedGenesisFees"] == 0) == (admission.get("boundAtGenesis") is True),
                "missing initial MAD2 obligations")
    remaining = {k:budget[k]-reserved[k]-held[k] for k in budget}
    require(min(remaining.values()) >= 0, "insufficient uncommitted session budget")
    return dict(budgetSompi=budget, otherReservationsSompi=reserved, heldSompi=held, remainingSompi=remaining)


def _addresses(root, wire, seat, i):
    keys = root/f"node-{i+1}"/"keys"
    owner = sponsor_public(keys/f"bond-{i}-owner.seed")
    begin = 10644 + 2592 + i*5184
    require(seat["bond"]["index"] == i and owner == wire[begin:begin+2592], "wrong original owner")
    direct = launch.local.dev_address(sponsor_public(keys/"direct-payer.seed"))
    ready = launch.local.dev_address(sponsor_public(keys/"ready-fee.seed"))
    require(f.script(direct) == "000076c440"+seat["payer"]+"88a6", "wrong W10 payment custody")
    return launch.local.dev_address(owner), direct, ready


def _priced_transfer(source, payer, row):
    # Project the ordinary two-output ID before signing. The ID excludes the
    # witness. The signed hash and native receipt are independently required.
    amount = row["allocationTargetSompi"]
    total = source["utxoEntry"]["amount"]
    require(0 < row["capSompi"] < amount < total-f.CAP, "invalid allocation, authority or change")
    tx = dict(version=0, inputs=[dict(previousOutpoint=source["outpoint"], signatureScript="00"*7226,
                                      sigOpCount=1, sequence=f.MAX)], outputs=[
        dict(value=amount, scriptPublicKey=f.script(row["address"])),
        dict(value=0, scriptPublicKey=f.script(payer))], lockTime=0, subnetworkId="00"*20, gas=0, payload="", mass=0)
    compute, transient, _ = f.mass(tx)
    fee = max(250000, compute*10 + compute*10//4)
    change = total-amount-fee
    storage = max(0, 4*10**12//amount + 4*10**12//change - 2*(10**12//(total//2)))
    require(0 < fee <= f.CAP and max(compute, transient, storage) <= 480000, "wallet mass or split fee outside limits")
    tx["outputs"][1]["value"] = change
    tid = f.transaction_hash(tx, identifier=True)
    return dict(transactionId=tid, feeSompi=fee, changeSompi=change), (compute, transient, storage)


def _transfer(source, payer, row):
    return _priced_transfer(source, payer, row)[0]


def funding_rounds(lanes):
    """Replay the planned outpoints and price each concurrent owner batch.

    A round assumes one source followed by its real accepting child. This
    checks a necessary bound only. Live wallets still check the selected
    UTXOs, native quotes and receipts on every peer before using change.
    """
    require(len(lanes) == 4 and all(lane["seat"] == i for i,lane in enumerate(lanes)),
            "expected four ordered funding owners")
    counts = {len(chains(lane)) for lane in lanes}
    require(len(counts)==1, "mixed owner Genesis versions")
    return _price_chains([chain for lane in lanes for chain in chains(lane)])


def chains(lane):
    """The plan seals one or two independent journals per owner."""
    if 'secondRoot' not in lane:
        return [lane]
    i = unsigned(lane['seat'])
    tx = hash64(lane['root']['outpoint']['transactionId'])
    payer = lane['payer']
    rows = lane['rows']
    cut = 4 if len(rows)>3 and rows[3]["stage"] in {kind+"2" for kind in PAIR_FEES} else 3
    width = 4
    if lane.get("initialModels") is True:
        width = 4 if i == 1 and not lane.get("boundAtGenesis") else 3
    require(i<4 and len(rows) == cut+width
            and (cut==3 or rows[3]["stage"] in {kind+"2" for kind in PAIR_FEES})
            and [r['stage'] for r in rows[:3]]==['join','registration','ready']
            and lane['root']==f.coin(tx,41+i,OWNER_FLOAT//2,payer,0)
            and lane['secondRoot']==f.coin(tx,49+i,OWNER_FLOAT//2,payer,0), "invalid W14 owner roots or purposes")
    return [dict(root=lane['root'],payer=payer,rows=rows[:cut]),
            dict(root=lane['secondRoot'],payer=payer,rows=rows[cut:])]


def _price_chains(chains):
    spent, created, totals = set(), set(), []
    for lane in chains:
        require(lane["rows"], "empty funding chain")
        source = lane["root"]
        for depth, row in enumerate(lane["rows"]):
            point = f.point(source["outpoint"])
            require(point not in spent and source["outpoint"] == row["source"]
                    and source["address"] == lane["payer"], "detached or reused owner funding")
            spent.add(point)
            price, mass = _priced_transfer(source, lane["payer"], row)
            tid = price["transactionId"]
            require(tid not in created and all(row[k] == v for k, v in price.items()),
                    "different projected owner payment")
            created.add(tid)
            require(2*(depth+1) <= unsigned(row["matureDaa"]), "owner funding after deadline")
            if len(totals) == depth:
                totals.append(dict(sourceDaa=2*depth+1, childDaa=2*depth+2, transactions=0,
                                   computeMass=0, transientMass=0, storageMass=0))
            batch = totals[depth]
            batch["transactions"] += 1
            for name, cost in zip(("computeMass", "transientMass", "storageMass"), mass, strict=True):
                batch[name] += cost
                require(batch[name] <= BLOCK_MASS_LIMIT,
                        f'owner funding round {depth+1} {name} requires {batch[name]}, available {BLOCK_MASS_LIMIT}')
            source = f.coin(tid, 1, price["changeSompi"], lane["payer"], 0)
    return totals


def _lane(i, native, seat, spec, addresses, until, extra=(), *, follow=None):
    owner, direct, ready = addresses
    require(set(spec) == {"join", "registration", "ready"} and type(spec["ready"]) is list
            and 1 <= len(spec["ready"]) <= CEILINGS["splitFees"]//f.CAP, "missing or unbounded Ready funding")
    split = native.get("splitGenesis") is True
    origin = f.coin(native["premineTxid"], 41+i, OWNER_FLOAT//2 if split else OWNER_FLOAT, owner, 0)
    roots = {}
    if split:
        if "genesisModels" in native:
            roots["initialModels"] = True
        if prebound_fleet(native):
            roots["boundAtGenesis"] = True
            require(all(role != "modelBinding" for role, _, _ in extra), "unexpected Genesis binding fee")
        short = "genesisModels" in native and (i != 1 or prebound_fleet(native))
        require(len(spec['ready'])==1 and len(extra)==(3 if short else 4), "W14 requires a complete two-Job funding inventory")
        roots['secondRoot'] = f.coin(native['premineTxid'],49+i,OWNER_FLOAT//2,owner,0)
        # Place the small binding output in the last round, away from Ready.
        extra = sorted(extra, key=lambda item:item[0]=='modelBinding')
    source, rows, points = origin, [], []
    previous = 0
    stages = [("join", spec["join"], direct), ("registration", spec["registration"], direct),
              *(("ready", r, ready) for r in spec["ready"])]
    if follow is not None:
        require(split and follow[0] in {kind+"2" for kind in PAIR_FEES} and follow[2]!=owner,
                "unexpected continuation fee route")
        stages.append(follow)
    for j, (kind, item, address) in enumerate([*stages, *extra]):
        if split and j==len(stages):
            source, previous = roots['secondRoot'], 0
        require(set(item) == {"availableSompi", "capSompi", "matureDaa"}
                and previous <= unsigned(item["matureDaa"]) < until, "late or reordered direct funds")
        previous = item["matureDaa"]
        row = dict(label=f"owner{i}.{kind}.{j}", stage=kind, address=address,
                   allocationTargetSompi=unsigned(item["availableSompi"]), capSompi=unsigned(item["capSompi"]),
                   matureDaa=previous, source=source["outpoint"])
        row.update(_transfer(source, owner, row))
        rows.append(row)
        points.append(dict(item, transactionId=row["transactionId"], index=0))
        source = f.coin(row["transactionId"], 1, row["changeSompi"], owner, 0)
    require(rows[0]["capSompi"] + rows[1]["capSompi"] <= seat["feeCapSompi"], "registration fee authority exceeded")
    return dict(seat=i, payer=owner, root=origin, rows=rows, readyAddress=ready, ready=points[2:2+len(spec["ready"])],
                registration=dict(seat, join=points[0], registration=points[1]), **roots)


PAIR_FEES = ("original", "review", "reply", "reference")


def _pair_routes(pair, addresses, wire):
    """Only internal destinations. Two independent payment pairs and two supplier pairs."""
    require(set(pair) == {"supplier", "producer", "jobs", "operatorCapsSompi"}
            and unsigned(pair["supplier"]) < 8 and type(pair["jobs"]) is list and len(pair["jobs"]) == 2
            and type(pair["operatorCapsSompi"]) is list and len(pair["operatorCapsSompi"]) == 3
            and all(0 < unsigned(c) < OWNER_FLOAT for c in pair["operatorCapsSompi"]),
            "expected two Jobs and three operator fee caps")
    offset = 13236 + 5184*pair["supplier"]
    supplier = launch.local.dev_address(wire[offset:offset+2592])
    lanes = [[] for _ in range(4)]
    for ordinal, job in enumerate(pair["jobs"]):
        require(set(job) == set(PAIR_FEES), "incomplete Job or response fees")
        for k, kind in enumerate(PAIR_FEES):
            # Seat 0's publication key pays both Job fees. The response pair
            # must pay the supplier Bond owner. Never use an operator key.
            target = addresses[0][2] if k < 2 else supplier
            lane = ordinal if k < 2 else 2 + ordinal
            if target == addresses[lane][0]:
                lane = 5 - lane  # the other supplier funding lane
            lanes[lane].append((f"{kind}{ordinal}", job[kind], target))
    lanes[3].append(("producer", pair["producer"], addresses[0][0]))
    return lanes


def _continuation_routes(native, pair, addresses, wire):
    """Use the four free final turns only with a separate third Job mandate."""
    require(native.get("splitGenesis") is True and set(pair["continuation"]) == set(PAIR_FEES)
            and unsigned(pair["supplier"]) < 8, "expected four W14 continuation payments")
    start = 13236 + 5184*pair["supplier"]
    supplier = launch.local.dev_address(wire[start:start+2592])
    routes = [(kind+"2", pair["continuation"][kind], addresses[0][2] if i<2 else supplier)
              for i,kind in enumerate(PAIR_FEES)]
    if supplier in (addresses[2][0],addresses[3][0]):
        routes = routes[2:] + routes[:2]
    return routes


def _check_admission_custody(root, wire):
    """The four MAD2 seats use ballot keys 0..3 and bond owners 4..7."""
    from testnet12_tb1_isolated_holders import BOND_START, KEY_WIDTH
    expected = [(root/"node-1"/"keys"/"treasury.seed", -1)]
    for i in range(4):
        home = root/f"node-{i+1}"/"keys"
        expected.append((root/f"node-{i+5}"/"keys"/f"bond-{i+4}-owner.seed", 2*(i+4)))
        for j,role in enumerate(("ballot","stop","resume")):
            expected.append((home/f"mad2-{role}.seed", 16+j*4+i))
    for path, index in expected:
        begin = BOND_START + index*KEY_WIDTH
        require(sponsor_public(path) == wire[begin:begin+KEY_WIDTH], "different MAD2 payer, consent or roster key")


def _first_listing(root, native, admission):
    """Cross-check the native opening with the fixed local program and Genesis roster."""
    import testnet12_tb1_paired_model as model
    listing = pay._read(root/"direct-first-listing.json")
    opening, window = listing["opening"], listing["window"]
    end = unsigned(window["untilExclusive"])
    start = unsigned(window["allocationFromDaa"])
    width = unsigned(window["epochDaa"])
    require(start+4 == native["fullDaa"] and width > 0 and end == min(start+width, admission["serviceUntilExclusive"])
            and pay._same(window, dict(fromDaa=admission["serviceFromDaa"], untilExclusive=end,
            bindingFromDaa=0 if prebound_fleet(native) else admission["serviceFromDaa"]-2, heartbeatIntervalMs=120_000,
            allocationFromDaa=start, epochDaa=width, seasoningEpochs=1,
            serviceUntilExclusive=admission["serviceUntilExclusive"], serviceBondSompi=admission["serviceBondSompi"],
            planId=admission["planId"], policy=admission["authority"]["policy"]))
            and admission["serviceFromDaa"] < end <= admission["serviceUntilExclusive"]
            and set(opening) == {"generation","artifactRoot","registrationRef","descriptor","kernelContract"},
            "wrong first MAD2 term or authority")
    _, candidate = model.materials(opening)
    candidate.pop("tokenizerId")
    require(pay._same(dict(candidate,container=model.g.CONTAINER),dict(launch.local.first_candidate(),network="devnet-1")),
            "different Genesis program disclosure")
    proposal = sha3_512(b"MISAKA/private/isolated/admission/v1" +
                        bytes.fromhex(native["genesis"]+opening["registrationRef"])).hexdigest()
    initial = {}
    if "genesisModels" in native:
        first = native["genesisModels"][0]
        require(first["model"] == model.g.SMOL and first["artifact"] == opening["artifactRoot"]
                and first["container"] == model.g.CONTAINER and first["descriptor"] == opening["descriptor"]
                and first["registrationRef"] == opening["registrationRef"], "unmatched W15 registration")
        initial["genesisReference"] = hash64(first["acceptedModel"])
        if prebound_fleet(native):
            initial["boundAtGenesis"] = True
        proposal = None
    return dict(**initial,opening=opening, proposalId=proposal, deadlineExclusive=end, allocationFromDaa=start, epochDaa=width,
                bindingFromDaa=unsigned(window["bindingFromDaa"]), heartbeatIntervalMs=unsigned(window["heartbeatIntervalMs"]))


def _admission_routes(root, native, wire, addresses, routes, duty, mature):
    """Route only applicable lifecycle fees without sharing Job/ROLE inputs."""
    import testnet12_tb1_paired_model as model
    from testnet12_tb1_edge_treasury import BINDING_FLOAT
    manifest, terms, owner, treasury = model.direct_committee(wire, native)
    _check_admission_custody(root, wire)
    payer = launch.local.dev_address(sponsor_public(root/"node-1"/"model-payer.seed"))
    require(owner == addresses[0][0] and payer not in sum(addresses, ())
            and all(launch.local.dev_address(wire[i:i+2592]) != payer for i in range(10644,85812,2592)),
            "shared model fee key or changed binding owner")
    # The fee UTXO is independent of the designated signer. Select a different
    # source lane for owner 0 and distribute the two proposal carriers.
    targets = {"modelBinding": (1,owner), "committeeEnrollment": (0,treasury),
               "committeeBondConsent": (2,payer), "proposalCarrier1": (3,payer),
               "proposalCarrier2": (0,payer), "quorumCarrier": (1,payer),
               "capitalAssignmentCarrier": (2,payer)}
    require(targets.keys() == model.m.CAPS.keys(), "different MAD2 carrier inventory")
    if "genesisModels" in native:
        for role in ("proposalCarrier1","proposalCarrier2","quorumCarrier"):
            del targets[role]
        if prebound_fleet(native):
            del targets["modelBinding"]
        # Use the freed quorum lane for the actual capital assignment.
        targets["capitalAssignmentCarrier"] = (1,payer)
    for name,(index,address) in targets.items():
        amount = BINDING_FLOAT if name == "modelBinding" else 416_625_000
        routes[index].append((name, dict(availableSompi=amount, capSompi=model.m.CAPS[name],
                                         matureDaa=unsigned(mature)), address))
    gov = duty["model_governance"]
    opened = unsigned(native["tb1DirectService"]["openDaa"])
    term = unsigned(gov["service_until_exclusive"]) - unsigned(gov["activation_daa"])
    require(term > 0, "expired governance term")
    return dict(planId=manifest["planId"], committeeSha256=f.pin(manifest), authority=terms,
                serviceBondSompi=unsigned(gov["service_bond_sompi"]), serviceFromDaa=opened,
                serviceUntilExclusive=unsigned(opened + term), voteSlots=[] if "genesisModels" in native else model.m.private_vote_slots(),
                bindingCapSompi=0 if prebound_fleet(native) else model.m.CAPS["modelBinding"], payerAddress=payer,
                assignmentSompi=unsigned(duty["bond_policy"]["registrant_principal"]))


def _duty(root):
    data = launch.document(root/"economics.json", 8<<20)
    require(sha256(data).hexdigest() == launch.RELEASE_PROFILE_SHA256, "different paid duty")
    return json.loads(data)["palw_common_duty"]


def plan(root, native, *, seats, budget_sompi, reserved_sompi, protected, paid_pair=None):
    """Pin the exact funding graph before the first quote. No funds are spent here."""
    prepared = pay._read(root/"direct-predecessor-launch.json")
    cfg = prepared["launch"]
    profile, wire = launch.profile(root)
    require(prepared["kind"] == "w10-predecessor-v1" and cfg["network"] == native["network"] == "devnet-1"
            and cfg["clock"] == {"mode":"wall"} and cfg["session"] and cfg["verification"]["planSha256"]
            and all(cfg[k] == native[k] for k in launch.IDENTITY)
            and cfg["sourceCommit"] == native["build"]["sourceCommit"]
            and native["build"]["privateIntegrationConfig"] is True
            and not set(native).intersection(("isolatedGc2","minimalGc2Activation","tb1Generation"))
            and launch._json(root, cfg["topology"], 1<<20) == prepared["topology"]
            and prepared["topology"]["profile"] == profile and len(seats) == 4, "unsealed W10 predecessor")
    fixed = launch.readback(native, wire)
    require(native["premineTxid"] == blake2b(sha256(wire).digest(), key=b"misaka/paid-devnet-1/premine").hexdigest(),
            "different Genesis payment root")
    launch.check_custody(root)
    from . import direct_fees
    direct_fees.check(native, fixed, seats)
    bindings = fixed["registrations"]
    addresses = [_addresses(root, wire, s, i) for i,s in enumerate(bindings)]
    protected_owners = {launch.local.dev_address(wire[10644:13236])}
    protected_owners.update(launch.local.dev_address(wire[start:start+2592])
                            for start in (13236+5184*i for i in range(4,8)))
    require(len(set(sum(addresses, ()))) == 12 and protected_owners.isdisjoint(sum(addresses, ())),
            "shared owner, direct or Ready authority")
    follows = [None] * 4
    routes = [()] * 4
    pair = {}
    if paid_pair is not None:
        from paid_direct_genesis import RESERVED_VERSION
        require(native.get("tb1CarriageVersion") == RESERVED_VERSION, "paid pair requires W13")
        routes = _pair_routes({k:v for k,v in paid_pair.items() if k!="continuation"}, addresses, wire)
        if "continuation" in paid_pair:
            follows = _continuation_routes(native, paid_pair, addresses, wire)
        protected = [*protected, *(f.out(native["premineTxid"], 41+i) for i in (5, 6, 7))]
        duty = _duty(root)
        admission = _admission_routes(root, native, wire, addresses, routes, duty,
                                      max(r[1]["matureDaa"] for items in routes for r in items))
        admission.update(_first_listing(root, native, admission))
        pair = dict(paidPair=paid_pair, admission=admission)
        if "genesisModels" in native:
            pair["genesisModels"] = native["genesisModels"]
            for item in native["genesisModels"][1:]:
                protected.extend(f.out(native["premineTxid"],row["index"]) for row in item["funding"])
    lanes = [_lane(i, native, s, seats[i], addresses[i], fixed["startUntilDaa"], routes[i], follow=follows[i])
             for i,s in enumerate(bindings)]
    rows = [r for lane in lanes for r in lane["rows"]]
    blocked = {f.point(p) for p in protected}
    original = {f.point(chain["root"]["outpoint"]) for lane in lanes for chain in chains(lane)}
    roots = 8 if native.get('splitGenesis') else 4
    new = {(r["transactionId"],j) for r in rows for j in (0,1)}
    require(len(blocked) == len(protected) and len(new | original) == 2*len(rows)+roots
            and blocked.isdisjoint(new | original), "shared or reserved owner payment")
    limits = _budget(budget_sompi, reserved_sompi, fixed, rows, admission=pair.get("admission"))
    if paid_pair is not None:
        post = native["v5Registration"]["postFinalPolicy"]
        pair["supplierPrincipalSompi"] = unsigned(duty["bond_policy"]["registrant_principal"])
        claims = 2 * (pair["supplierPrincipalSompi"] + unsigned(post["miner_liability_sompi"])
                      + unsigned(post["panel_liability_sompi"]))
        require(0 < claims <= limits["remainingSompi"]["twoClaims"], "two-Claim liability exceeds the original budget")
        limits["heldSompi"]["twoClaims"] = claims
        limits["remainingSompi"]["twoClaims"] -= claims
        require(sum(paid_pair["operatorCapsSompi"]) <= limits["remainingSompi"]["roles"],
                "operator fees exceed remaining ROLE funds")
    return dict(version=1, launchSha256=f.pin(prepared), identity={**{k:cfg[k] for k in launch.IDENTITY},
                "network":cfg["network"],"sourceCommit":cfg["sourceCommit"]}, session=cfg["session"],
                protected=protected, lanes=lanes, **pair, **limits)


class _QuoteMoved(Pending):
    """Only a verified clock or import transition may retire an unsigned quote."""
    def __init__(self, before, after):
        super().__init__("initial allocation snapshot changed")
        self.before, self.after = before, after


def _alive(peers, profile):
    cuts = [pay.gate._cut(profile, i, pay.audit.endpoint(p)) for i,p in enumerate(peers)]
    for cut in cuts[1:]:
        if cut[:2] != cuts[0][:2]:
            raise _QuoteMoved(cuts[0][:2], cut[:2])
    return cuts


def _free(peers, cuts, coins):
    tokens = [pay.gate._token(c["outpoint"]) for c in coins]
    for peer, (sink, virtual, _) in zip(peers, cuts, strict=True):
        data = peer.call("getPalwAcceptanceReads", dict(reserveBlocks=[], outpoints=tokens))
        stakes = {t:peer.call("getStakeBond", dict(bondOutpoint=t)) for t in tokens}
        point = hash64(data["sink"]), unsigned(data["virtualDaa"])
        pay.gate._reads(dict(reads=data, stakes=stakes), dict(sink=point[0], virtual=point[1]), coins)
        facts = peer.call("getPalwProducerFacts", dict(classId="", bondTransactionId="", bondIndex=0, withBond=False))
        pool = peer.call("getMempoolEntries", dict(includeOrphanPool=True, filterTransactionPool=False))["mempoolEntries"]
        require(facts["available"] is True and isinstance(facts["lockedBondOutpoints"], list) and isinstance(pool, list)
                and set(tokens).isdisjoint(facts["lockedBondOutpoints"])
                and set(tokens).isdisjoint(pay.gate._token(u["previousOutpoint"])
                    for item in pool for u in item["transaction"]["inputs"]), "occupied owner input")
        for observed in (point, (hash64(facts["chainPoint"]), unsigned(facts["daaScore"]))):
            if observed != (sink, virtual):
                raise _QuoteMoved((sink, virtual), observed)


def _checked_quote(folder, profile, row, source):
    q = pay._quote(folder, pay._read(folder/"quote-reply.json"))
    f.check_quote(profile, row, source, q)
    require(q["feeSompi"] == row["feeSompi"] and q["changeSompi"] == row["changeSompi"]
            and q["virtualDaaScore"] < row["matureDaa"], "fee or original funding deadline changed")
    return q


def _unsigned_files(folder, request, q, profile, row, source):
    names = {"quote.json", "review.json", "quote-reply.json"}
    require(pay._names(folder) == names and pay._same(request, pay._read(folder/"review.json"))
            and pay._same(q, _checked_quote(folder, profile, row, source)), "changed initial wallet quote")
    return {name: sha256(pay._bytes(folder/name)).hexdigest() for name in names}


def _quote_attempt(cwd, folder, request, profile, row, source):
    # Keep the active wallet journal in its original layout. A numbered
    # attempt is reusable only as evidence of a complete, unsigned retirement.
    history = cwd.parent/f"direct-quotes-{row['label']}"
    if not os.path.lexists(history):
        pay._mkdir(history)
    names = pay._names(history)
    require(names == {str(i) for i in range(len(names))}, "missing allocation quote history")
    for i in range(len(names)):
        attempt = history/str(i)
        old = attempt/folder.parent.name/folder.name
        require(pay._names(attempt) == {folder.parent.name, "moved.json"}
                and pay._names(old.parent) == {folder.name}, "incomplete allocation quote history")
        record = pay._read(attempt/"moved.json")
        q = _checked_quote(old, profile, row, source)
        files = _unsigned_files(old, request, q, profile, row, source)
        before, after = record["before"], record["after"]
        expected = dict(before=before, after=after, files=files, rowSha256=f.pin(row), attempt=i)
        require(before != after and max(unsigned(before[1]), unsigned(after[1])) < row["matureDaa"]
                and pay._same(record, dict(expected, sha256=f.pin(expected))),
                "changed allocation quote history")
    attempt = history/str(len(names))
    pay._mkdir(attempt)
    return attempt


def _issue(cwd, command, owner, terms, profile, row, source, pin, cuts, guard, check, invoke):
    folder = cwd/terms["journalId"]
    marker = cwd.parent/f"direct-dispatch-{row['label']}.json"
    guard()
    require(not os.path.lexists(folder) and not os.path.lexists(marker)
            and cuts[0][1] < row["matureDaa"], "expired or previously issued allocation")
    request = dict(planSha256=pin, label=row["label"], source=source, argv=command+terms["quoteArgs"])
    attempt = _quote_attempt(cwd, folder, request, profile, row, source)
    pay._mkdir(folder)
    pay._save(folder/"review.json", request)
    guard()
    reply = invoke(command+terms["quoteArgs"], cwd=cwd, key_path=None)
    pay._save(folder/"quote-reply.json", reply)
    q = _checked_quote(folder, profile, row, source)
    files = _unsigned_files(folder, request, q, profile, row, source)
    send = command+pay._send(terms["walletFields"])
    dispatch = dict(planSha256=pin, reviewSha256=f.pin(request), quoteSha256=f.pin(q), argv=send)
    try:
        point = q["checkpoint"], q["virtualDaaScore"]
        if point != cuts[0][:2]:
            raise _QuoteMoved(cuts[0][:2], point)
        check()
    except _QuoteMoved as moved:
        guard()
        require(not os.path.lexists(marker) and max(moved.before[1], moved.after[1]) < row["matureDaa"]
                and files == _unsigned_files(folder, request, q, profile, row, source),
                "expired, dispatched or changed allocation quote")
        # Preserve every original byte. A crash before the final record
        # leaves a non-retryable attempt. No signing call is in this scope.
        archive = attempt/folder.parent.name
        pay._mkdir(archive)
        folder.rename(archive/folder.name)
        sync_directory(archive)
        sync_directory(folder.parent)
        record = dict(before=moved.before, after=moved.after, files=files,
                      rowSha256=f.pin(row), attempt=int(attempt.name))
        pay._save(attempt/"moved.json", dict(record, sha256=f.pin(record)))
        raise
    require(not os.path.lexists(marker) and files == _unsigned_files(folder, request, q, profile, row, source),
            "changed initial wallet quote")
    # Exclusive write before transferring control to the parent. The CLI
    # persists the native signing intent, signed bytes and dispatch separately.
    pay._save(folder/"dispatch.json", dispatch)
    pay._save(marker, dispatch)
    guard()
    reply = invoke(send, cwd=cwd, key_path=owner)
    pay._save(folder/"reply.json", reply)
    guard()


def _original(folder, command, terms, profile, row, source, pin, header):
    q = _checked_quote(folder, profile, row, source)
    request = dict(planSha256=pin, label=row["label"], source=source, argv=command+terms["quoteArgs"])
    expected = dict(planSha256=pin, reviewSha256=f.pin(request), quoteSha256=f.pin(q),
                    argv=command+pay._send(terms["walletFields"]))
    required = {"review.json","quote.json","quote-reply.json","dispatch.json","native"}
    require(required <= pay._names(folder) <= required | {"receipt.json","reply.json"}
            and pay._same(request, pay._read(folder/"review.json"))
            and pay._same(expected, pay._read(folder.parents[2]/f"direct-dispatch-{row['label']}.json"))
            and pay._same(expected, pay._read(folder/"dispatch.json")), "unknown or incomplete direct dispatch")
    native = folder/"native"
    names = pay._names(native)
    # A transport error may leave a dispatch with no ack. The signed bytes
    # and the authentic selected receipt still have to match independently.
    require(names in (pay.DELIVERED.keys(), pay.DELIVERED.keys()-{"ack.json"}), "missing native dispatch, preserve original")
    journal = {k:pay._read(native/k, pay.DELIVERED[k]) for k in names}
    core = {k:journal[k] for k in pay.NATIVE}
    tid, body = f.wallet_packet(q, core)
    endpoint = "ws://"+command[command.index("--rpc")+1]
    block = header(q["checkpoint"])
    if "ack.json" in journal:
        f.check_delivery(q, journal, body, endpoint=endpoint, header=block)
    else:
        target = dict(version=1, purpose="ordinary-wallet-send-v1", subject=journal["scope.json"]["binding"],
                      genesis=q["genesis"], parameters=q["consensusParamsId"], schedule=q["consensusScheduleId"],
                      endpoint=f.jd(["service-wrpc-v1",endpoint]), parent=q["checkpoint"],
                      headerCommitment=hash64(block["palwStateRoot"]), nativePostState=None, importEpoch=0)
        dispatch = dict(destination=target, binding=f.quote_binding(q), signedPacket=f.jd(["ordinary-wallet-send-v1",list(body)]),
                        attempt=1, remaining=0)
        require(block["hash"] == q["checkpoint"] and pay._same(target, journal["destination.json"])
                and pay._same(dispatch, journal["dispatch.json"]) and "reply.json" not in pay._names(folder),
                "unresolved or altered wallet handoff")
    if "reply.json" in pay._names(folder):
        f.check_reply(q, journal, tid, pay._read(folder/"reply.json"))
    require(tid == row["transactionId"], "native split differs from approved output")
    return q["checkpoint"], f.transaction_hash(pay._packet(q, core)), f.pin(journal)


def _directory(path):
    if not os.path.lexists(path):
        pay._mkdir(path)
    private_directory(path)
    return path


def wallet_command(cli, topology, i):
    port = unsigned(topology["node"][i]["ports"]["borsh"], 16)
    require(port and f"--rpclisten-borsh=127.0.0.1:{port}" in topology["node"][i]["argv"], "wrong wallet endpoint")
    return [str(cli), "--network","devnet-1","--rpc",f"127.0.0.1:{port}",
               "--paid-devnet-profile",*topology["profile"][1:],"--output","json"]


def check_journal_prefixes(branches, account, observed):
    # Either root can advance while the other is awaiting selection. A gap
    # within one chain still means its original signing journal was lost.
    expected = set()
    for chain in branches:
        labels = [f.terms(account,r,dict(outpoint=r["source"]))["journalId"].split("/")[1] for r in chain["rows"]]
        require(len(set(labels))==len(labels) and expected.isdisjoint(labels), "duplicate owner payment journal")
        count = len(observed.intersection(labels))
        expected.update(labels[:count])
    require(observed == expected, "extra or missing wallet original")


def advance(root, native, *, approved_sha256, rpc, guard, invoke, observe=None, **inputs):
    """One pass. Parent guard raises on loss of budget, original time, lock or approvals.

    invoke(argv, cwd=..., key_path=...) runs the fixed CLI, piping only the
    specified owner's seed to stdin for a dispatch. Never log private input.
    """
    guard()
    allocation = plan(root, native, **inputs)
    prepared = pay._read(root/"direct-predecessor-launch.json")
    require(f.pin(allocation) == approved_sha256 and f.pin(prepared) == allocation["launchSha256"],
            "different W10 allocation approval")
    retained(root/"direct-allocation.json", canonical(allocation))
    cfg, topology = prepared["launch"], prepared["topology"]
    nodes = topology["node"]
    peer_ids, sink = common_tip(nodes, native, rpc)
    peers = [SimpleNamespace(call=lambda method, args=None, n=n:rpc(n,method,args or {})) for n in nodes]
    profile = dict(identity=allocation["identity"], peers=peer_ids)
    cuts = _alive(peers, profile)
    if cuts[0][0] != sink:
        raise Pending("changed funding sink")
    cli = launch.executable(cfg["workerBinary"], cfg["sourceCommit"])
    receipts, coins, pending, changes = [], [], [], []

    def stable():
        guard()
        for before, after in zip(cuts, _alive(peers, profile), strict=True):
            if before != after:
                raise _QuoteMoved(before, after)

    for lane in allocation["lanes"]:
        guard()
        i = lane["seat"]
        home = root/f"node-{i+1}"
        cwd = _directory(home/"journal")
        genesis = _directory(cwd/native["genesis"])
        retained(cwd/"allocation.json", canonical(dict(planSha256=approved_sha256, seat=i, root=lane["root"])))
        command = wallet_command(cli,topology,i)
        account = dict(profile, payer=lane["payer"])
        branches = chains(lane)
        observed = pay._names(genesis)
        require(pay._names(cwd) == {native["genesis"],"allocation.json"}, "extra or missing wallet original")
        check_journal_prefixes(branches, account, observed)
        for chain in branches:
            source = chain["root"]
            for row in chain["rows"]:
                require(source["outpoint"] == row["source"], "detached owner change")
                terms = f.terms(account,row,source)
                folder = cwd/terms["journalId"]
                if not os.path.lexists(folder):
                    require(cuts[0][1] < row["matureDaa"]
                            and not os.path.lexists(home/f"direct-dispatch-{row['label']}.json"),
                            "original funding deadline passed or native signing record missing")
                    owner = home/"keys"/f"bond-{i}-owner.seed"

                    def check():
                        _free(peers, cuts, [*coins,source])
                        require(launch.local.dev_address(sponsor_public(owner)) == lane["payer"]
                                and launch.executable(cfg["workerBinary"], cfg["sourceCommit"]) == cli
                                and f.pin(pay._read(root/"direct-allocation.json")) == approved_sha256, "changed signer or plan")
                        stable()

                    check()
                    _issue(cwd, command, owner, terms, account, row, source, approved_sha256, cuts, guard, check, invoke)
                def header(block):
                    return peers[i].call("getBlock", dict(hash=block, includeTransactions=False))["block"]["header"]
                start, signed, journal = _original(folder, command, terms, account, row, source, approved_sha256, header)
                found = same([receipt(p, start, sink, row["transactionId"], signed) for p in peers])
                if found is None:
                    require(not os.path.lexists(folder/"receipt.json"), "reorg of a sealed owner payment")
                    pending.append(row["label"])
                    break
                daa = unsigned(found["acceptingDaa"])
                require(daa <= row["matureDaa"], "selected allocation missed its original deadline")
                entry = dict(label=row["label"], journalSha256=journal, receipt=found)
                retained(folder/"receipt.json", canonical(entry))
                receipts.append(entry)
                coins.append(f.coin(row["transactionId"], 0, row["allocationTargetSompi"], row["address"], daa))
                source = f.coin(row["transactionId"], 1, row["changeSompi"], lane["payer"], daa)
            else:
                changes.append(source)
    stable()
    if pending:
        return dict(kind="await-selection", planSha256=approved_sha256, pending=pending, receipts=receipts)
    _free(peers, cuts, coins+changes)
    stable()
    if observe is not None:
        observe(peers, sink, receipts)
        stable()
    result = dict(kind="confirmed", planSha256=approved_sha256, receipts=receipts, outputs=coins, ownerChanges=changes,
                  registrations=[s["registration"] for s in allocation["lanes"]],
                  ready=[s["ready"] for s in allocation["lanes"]], remainingSompi=allocation["remainingSompi"],
                  splitFeesSompi=sum(r["feeSompi"] for s in allocation["lanes"] for r in s["rows"]))
    retained(root/"direct-allocation-confirmed.json", canonical(result))
    return result


def _paired_rows(book):
    rows = [r for lane in book["lanes"] for r in lane["rows"]
            if r["stage"] not in ("join", "registration", "ready")]
    wanted = {f"{name}{i}" for name in PAIR_FEES for i in range(2)} | {"producer"}
    if "continuation" in book["paidPair"]:
        require(len(book["lanes"]) == 4 and all("secondRoot" in lane and len(chains(lane)[0]["rows"]) == 4
                                               for lane in book["lanes"]),
                "incomplete W14 continuation split")
        wanted.update(name+"2" for name in PAIR_FEES)
    if "admission" in book:
        from testnet12_tb1_edge_model_packets import CAPS
        carriers = set(CAPS)
        if "genesisReference" in book["admission"]:
            carriers -= {"proposalCarrier1","proposalCarrier2","quorumCarrier"}
        require((book["admission"].get("boundAtGenesis") is True) == prebound_fleet(book),
                "different Genesis opening in allocation")
        if prebound_fleet(book):
            require("genesisReference" in book["admission"], "missing Genesis authority")
            carriers.remove("modelBinding")
        require(len(rows) == len(wanted) + len(carriers) and {r["stage"] for r in rows} == wanted | carriers,
                "missing or duplicate MAD2 output")
        rows = [r for r in rows if r["stage"] not in carriers]
    require(len(rows) == len(wanted) and {r["stage"] for r in rows} == wanted,
            "incomplete or duplicate paid funding")
    return {r["stage"]: r for r in rows}


def selected_producer(book, confirmation, checkpoint):
    """Require the exact selected output. Never infer a UTXO from the unsigned quote."""
    require(confirmation["kind"] == "confirmed" and confirmation["planSha256"] == f.pin(book)
            and checkpoint["confirmationSha256"] == f.pin(confirmation)
            and checkpoint["checkpoint"]["genesis"] == book["identity"]["genesis"],
            "unconfirmed or foreign paid funding")
    outputs = confirmation["outputs"]
    rows = [r for lane in book["lanes"] for r in lane["rows"]]
    require(len(outputs) == len(rows) == len(confirmation["receipts"]), "incomplete selected paid stock")
    producer = _paired_rows(book)["producer"]
    for row, proof, output in zip(rows, confirmation["receipts"], outputs, strict=True):
        receipt = proof["receipt"]
        daa = unsigned(receipt["acceptingDaa"])
        require(row["label"] == proof["label"] and receipt["transactionId"] == row["transactionId"]
                and hash64(receipt["signedHash"]) and daa <= row["matureDaa"]
                and pay._same(output, f.coin(row["transactionId"], 0, row["allocationTargetSompi"], row["address"], daa)),
                "different selected fee, address or maturity")
    return next(o for o in outputs if o["outpoint"] == f.out(producer["transactionId"], 0))


def selected_admission(root, native, book, confirmation, checkpoint):
    """Re-open the selected fee outputs, never a quote or a change output."""
    import testnet12_tb1_paired_model as model
    selected_producer(book, confirmation, checkpoint)
    meta = book["admission"]
    listing = _first_listing(root, native, meta)
    require(all(pay._same(meta[k],v) for k,v in listing.items()), "changed MAD2 opening or deadline")
    wire = launch.profile(root)[1]
    manifest, terms, owner, treasury = model.direct_committee(wire, native)
    _check_admission_custody(root, wire)
    payer = root/"node-1"/"model-payer.seed"
    plan = dict(payerKeyFile=str(payer), payerAddress=launch.local.dev_address(sponsor_public(payer)))
    require(book["identity"]["genesis"] == native["genesis"] and f.pin(manifest) == meta["committeeSha256"]
            and pay._same(terms,meta["authority"]) and manifest["planId"] == meta["planId"]
            and plan["payerAddress"] == meta["payerAddress"] and plan["payerAddress"] not in (owner,treasury),
            "different selected MAD2 roster or payer")
    coins = {}
    rows = [row for lane in book["lanes"] for row in lane["rows"]]
    for row, proof in zip(rows, confirmation["receipts"], strict=True):
        role = row["stage"]
        if role not in model.m.CAPS:
            continue
        address = {"modelBinding":owner, "committeeEnrollment":treasury}.get(role, plan["payerAddress"])
        require(row["address"] == address and row["capSompi"] == model.m.CAPS[role]
                and role not in coins, "different selected MAD2 destination or maximum")
        coins[role] = dict(transactionId=row["transactionId"], index=0, address=address,
                           amountSompi=row["allocationTargetSompi"], accepted=proof["receipt"]["acceptingDaa"])
    expected = set(model.m.CAPS)
    if "genesisModels" in native:
        expected -= {"proposalCarrier1","proposalCarrier2","quorumCarrier"}
    if prebound_fleet(native):
        expected.remove("modelBinding")
    require(coins.keys() == expected and len({c["transactionId"] for c in coins.values()}) == len(coins)
            and (prebound_fleet(native) or coins["modelBinding"]["amountSompi"] == model.f.treasury.BINDING_FLOAT),
            "incomplete or shared MAD2 payments")
    grants = {k:model.grant(coins,k,plan,root) for k in coins if k != "modelBinding"}
    return dict(manifest=manifest, coins=coins, grants=grants, **plan)


def continuation_budget(book, limits):
    """Reject known unbacked mandates before the first owner transfer.

    The pair already consumes its own two liability lots. Each additional
    supplier principal needs an independent reservation in this same book.
    No future award, refund or returned change contributes to this floor.
    """
    from .job_plan import SMOL
    from paid_model_admission_fleet import BASE, expected_ids
    require(limits is not None and pay._same(book["budgetSompi"],limits["budgetSompi"])
            and all("secondRoot" in lane for lane in book["lanes"]),
            "missing W14 long-session allocation")
    counts = limits["modelJobCounts"]
    require(SMOL in expected_ids([BASE,*counts], initial=book.get("genesisModels")) and all(unsigned(n)>=2 for n in counts.values())
            and 3<=counts[SMOL]<=512 and 0<unsigned(limits["sessionMaxRequests"],16),
            "expected all paid models and a separate resident continuation")
    fees = limits["followerFeesSompi"]
    extra = book["otherReservationsSompi"]
    free = unsigned(extra["allocationsIncludingSplit"])-unsigned(extra["splitFees"])
    principal = unsigned((counts[SMOL]-2)*unsigned(book["supplierPrincipalSompi"]))
    require(set(fees)=={"replay","final","award"} and all(unsigned(n)>0 for n in fees.values())
            and 0<principal<unsigned(limits["fundingLimitSompi"])
            and principal+sum(fees.values()) < free
            and limits["fundingLimitSompi"]+sum(fees.values())+book["budgetSompi"]["splitFees"]
            <=book["budgetSompi"]["allocationsIncludingSplit"],
            "missing independently reserved supplier principal or follower fees")
    # The minimum independent Original/review pairs must already be
    # protected. Do not count an operator, a Genesis bond or any pair input.
    premine = book["lanes"][0]["root"]["outpoint"]["transactionId"]
    protected = {f.point(p) for p in book["protected"] if p["transactionId"] != premine}
    if "genesisModels" in book:
        rows = book["genesisModels"]
        require(len(rows) == 5 and rows[0]["model"] == SMOL and set(counts) == {m["model"] for m in rows},
                "missing W15 fleet registration")
        first = 53
        reserved = set()
        amount = 0
        for m in rows[1:]:
            for coin in m["funding"]:
                require(coin["index"] == first and unsigned(coin["amountSompi"]) > 0, "different W15 funding order")
                reserved.add((premine,first))
                first += 1
                amount = unsigned(amount+coin["amountSompi"])
        require(reserved <= {f.point(p) for p in book["protected"]}
                and amount+principal+sum(fees.values()) <= free and amount+principal <= limits["fundingLimitSompi"],
                "missing or overcommitted W15 fleet funds")
        protected.update(reserved)
    funded = 3 if "continuation" in book["paidPair"] else 2
    require(len(protected) >= 2*(sum(counts.values())-counts[SMOL])+4*(counts[SMOL]-funded),
            "missing separate fee inputs for the paid fleet")


def _long_pair_stock(book, service, resident, rows):
    """A long grant may include the two W14 ordinals, never inherit their scope.

    Account for every additional coin under the pre-existing reservation.
    Native owner, maturity and selected-unspent checks remain mandatory.
    """
    from .job_plan import SMOL
    from . import direct_preflight
    launch = service["launch"]
    limits = launch["longRunLimits"]
    require(len(book["lanes"]) == 4 and all("secondRoot" in lane for lane in book["lanes"])
            and "admission" in book and service["firstModel"] == resident["model"] == SMOL
            and launch["sourceProducer"] == 0 and "publication" in resident
            and "continuationSha256" not in resident and pay._same(book["budgetSompi"],limits["budgetSompi"]),
            "different W14 long-session allocation")
    continuation_budget(book,limits)
    direct_preflight._fleet(service,direct_preflight.Timeline(service))
    stock = service["models"][SMOL]
    pair = {f.point(f.out(r["transactionId"],0)) for k,r in rows.items() if k != "producer"}
    protected = {f.point(p) for p in book["protected"]}
    premine = book["lanes"][0]["root"]["outpoint"]["transactionId"]
    protected.difference_update((premine,i) for i in range(53))
    available = 0
    initial = {m["model"]: m for m in book.get("genesisModels", [])}
    dedicated = {(premine, coin["index"]): (model, coin["amountSompi"])
                 for model, item in initial.items() for coin in item["funding"]}
    for model, grant in service["models"].items():
        points = {f.point(p) for p in grant["inputs"]}
        if initial:
            item = initial[model]
            require(grant["decision"] == item["acceptedModel"], "model authorization differs from Genesis")
            # An optional Genesis output belongs to exactly one model. Other
            # confirmed inputs may come from this session's protected inventory.
            reserved = points.intersection(dedicated)
            amount = sum(dedicated[k][1] for k in reserved)
            require(all(dedicated[k][0] == model for k in reserved)
                    and (grant["availableSompi"] == amount if points == reserved else grant["availableSompi"] > amount),
                    "cross-model or unconfirmed W15 funds")
        if model == SMOL:
            require(pair <= points and ("continuation" in book["paidPair"] or pair < points),
                    "initial pair cannot fund a continuation")
            points -= pair
        require((points or model == SMOL) and points <= protected, "unreserved additional model input")
        available = unsigned(available + unsigned(grant["availableSompi"]))
    split = sum(r["allocationTargetSompi"] for k,r in rows.items() if k != "producer")
    extra = book["otherReservationsSompi"]
    require(split <= unsigned(stock["availableSompi"]) and available-split+sum(limits["followerFeesSompi"].values())
            <= unsigned(extra["allocationsIncludingSplit"])-unsigned(extra["splitFees"]),
            "additional funds exceed the pre-reserved allocation")
    orders = resident["originalProduction"]["jobs"]
    count = len(orders)
    require(3 <= count == unsigned(limits["modelJobCounts"][SMOL])
            and all(len(resident["job"][kind+"_fee_inputs"]) == count for kind in ("original","review")),
            "missing continuation ordinals")
    return count


def bind_pair(book, service, resident, job, duty, *, long_session=False):
    """Fill only deterministic payment fields, rejecting substitutions even before funding."""
    from copy import deepcopy
    from .direct_operators import SEATS
    from .job_plan import SMOL
    service, resident = deepcopy((service, resident))
    pair = book["paidPair"]
    rows = _paired_rows(book)
    premine = book["lanes"][0]["root"]["outpoint"]["transactionId"]
    count = _long_pair_stock(book,service,resident,rows) if long_session else 2
    require(long_session or ("longRunLimits" not in service["launch"] and service["launch"]["sourceProducer"] == 0
            and service["firstModel"] == resident["model"] == SMOL and set(service["models"]) == {SMOL}
            and pay._same(service["pin"]["modelJobCounts"], {SMOL: 2})
            and pay._same(book["budgetSompi"], service["budgetSompi"])
            and "publication" in resident and "continuationSha256" not in resident),
            "expected the original two-Job session")
    def bind(target, key, value):
        require(key not in target or pay._same(target[key], value), "different authorized " + key)
        target[key] = value

    def point(kind, ordinal):
        return f.out(rows[f"{kind}{ordinal}"]["transactionId"], 0)

    model = service["models"][SMOL]
    bind(model, "twoClaimReserveSompi", book["heldSompi"]["twoClaims"])
    allocated = [*pair["jobs"]]
    if "continuation" in pair:
        require(long_session, "continuation requires a long session")
        allocated.append(pair["continuation"])
    if not long_session:
        bind(model, "inputs", [point(kind, i) for i in range(2) for kind in PAIR_FEES])
        bind(model, "availableSompi", sum(row["allocationTargetSompi"] for name,row in rows.items() if name != "producer"))
    require(0 < unsigned(model["limitSompi"]) <= model["availableSompi"], "insufficient allocated Job funds")
    for kind in ("original", "review"):
        first = [point(kind, i) for i in range(len(allocated))]
        if long_session:
            require(pay._same(resident["job"][kind+"_fee_inputs"][:len(allocated)],first), "different initial Job stock")
        else:
            bind(resident["job"], kind+"_fee_inputs", first)
    for operator, i, cap in zip(resident["operators"], SEATS, pair["operatorCapsSompi"], strict=True):
        outpoint = f.out(premine, 41+i)
        require(unsigned(operator["seat"]) == i and outpoint in book["protected"], "unreserved operator")
        bind(operator, "fee", dict(outpoint, availableSompi=OWNER_FLOAT, capSompi=cap, matureDaa=0))
    local = duty["local_evidence"]
    turns = unsigned(local["concurrent_cases"]) * unsigned(local["openings_per_case"])
    supplier = f.out(premine, pair["supplier"])
    miner = job["review"]["miner_bond"]
    require(miner["transactionId"] == premine and unsigned(miner["index"]) < 8 and miner["index"] not in SEATS
            and miner != supplier
            and turns > 0, "different miner and supplier required")
    production = resident["originalProduction"]
    require(unsigned(production["maximum_total_supplier_principal_sompi"]) == count * book["supplierPrincipalSompi"],
            "supplier grant differs from the two reserved liabilities")
    for i, (order, approved) in enumerate(zip(production["jobs"][:len(allocated)] if long_session else production["jobs"], allocated, strict=True)):
        spec = order["supplier"]
        bind(spec, "principal", book["supplierPrincipalSompi"])
        bind(spec, "bond", supplier)
        bind(spec, "responseInputs", [point("reply", i), point("reference", i)])
        fees = spec["responseFees"]
        require(unsigned(order["ordinal"]) == i and len(fees) == 2 and spec["reuseResponseChange"] is True
                and all(0 < unsigned(fee)*turns <= approved[key]["capSompi"]
                        for key, fee in zip(("reply","reference"), fees, strict=True))
                and sum(fees)*turns <= unsigned(spec["maximumTotalFee"]) <= sum(
                    approved[key]["capSompi"] for key in ("reply","reference"))
                and 0 < unsigned(job["original"]["maximum_fee"]) <= approved["original"]["capSompi"]
                and 0 < unsigned(job["review"]["fee_maximum_sompi"]) <= approved["review"]["capSompi"],
                "insufficient original, review or full response stock")
    if long_session:
        for i,order in enumerate(production["jobs"][len(allocated):],len(allocated)):
            spec = order["supplier"]
            require(unsigned(order["ordinal"])==i and spec["bond"] == supplier
                    and unsigned(spec["principal"]) == book["supplierPrincipalSompi"]
                    and spec["reuseResponseChange"] is True and len(spec["responseFees"])==2
                    and 0 < sum(map(unsigned,spec["responseFees"]))*turns <= unsigned(spec["maximumTotalFee"]),
                    "insufficient continuation response stock")
    from .direct_original import CAPS
    fees = [unsigned(production[name]) for name in CAPS[1:]]
    grant = resident["job"]
    costs = [unsigned(grant[name]) for name in ("maximum_total_reward_sompi",
             "maximum_total_original_fees_sompi", "maximum_total_review_fees_sompi")]
    suppliers = [order["supplier"] for order in production["jobs"]]
    require(0 < sum(s["maximumTotalFee"] for s in suppliers) <= fees[0]
            and 0 < sum(sum(s["responseFees"]) for s in suppliers) <= fees[1]
            and 0 < costs[0] and count*job["original"]["maximum_fee"] <= costs[1]
            and count*job["review"]["fee_maximum_sompi"] <= costs[2]
            and sum(costs) + sum(fees) + (count-2)*book["supplierPrincipalSompi"] <= model["limitSompi"],
            "insufficient total supplier or Job authority")
    return service, resident
