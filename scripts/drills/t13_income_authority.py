"""Read-only signed limits for one isolated resident Job paid by native service income.

The two public policies are checked against each other, the observed network,
the income owner and the specific Job. No private key, signing or relay API.
"""
from hashlib import blake2b, sha256
import re
import struct

from t13_market_rewards import amount, hash64, require, resident, selected

PAYER = b"MISAKA/autonomous-operation-policy/v1"
WORKER = b"MISAKA/PALW/FastFinal600/resident-worker-policy/v1"
FEES = b"MISAKA/autonomous-fee-plan/v1"
LIMIT = 131072
BASE = "version genesis consensus_params consensus_schedule not_before_daa expires_daa drain_until_daa"
WINDOW = "not_before_daa expires_daa drain_until_daa"
BOUNDS = ("maximum_actions maximum_fee_per_action_sompi maximum_total_fees_sompi "
          "maximum_reserved_input_sompi maximum_signed_bytes maximum_retry_bytes")
CYCLE = ("first_sequence end_sequence_exclusive maximum_leases maximum_rounds maximum_actions "
         "maximum_signed_bytes maximum_private_bytes maximum_private_attempts_per_route maximum_pending_packets")


def fields(obj, names):
    require(type(obj) is dict and obj.keys() == set(names.split()), "unexpected signed authority fields")


def binary(text, size):
    require(type(text) is str and len(text) == 2 * size and re.fullmatch("[0-9a-f]+", text),
            "noncanonical policy bytes")
    return bytes.fromhex(text)


def raw(text):
    return bytes.fromhex(hash64(text))


def packed(obj, fmt, names):
    values = [obj[k] for k in names.split()]
    require(all(type(v) is int and 0 <= v < 1 << (8 * struct.calcsize("<" + f))
                for v, f in zip(values, fmt, strict=True)), "invalid unsigned authority counter")
    return struct.pack("<" + fmt, *values)


def scope(terms):
    require(terms["version"] == 1 and terms["not_before_daa"] < terms["expires_daa"]
            <= terms["drain_until_daa"] < 2**64-1, "invalid authority version or DAA window")
    return (raw(terms["genesis"]) + binary(terms["consensus_params"], 32)
            + binary(terms["consensus_schedule"], 32))


def worker_body(t):
    fields(t, BASE + " profile holder " + CYCLE)
    limits = packed(t, "QQQQQIIIQQBI", WINDOW + " " + CYCLE)
    require(0 < t["end_sequence_exclusive"] - t["first_sequence"] <= 1120
            and 0 < t["maximum_leases"] <= 256 and 0 < t["maximum_rounds"] <= 16384
            and 0 < t["maximum_actions"] <= LIMIT and t["maximum_signed_bytes"] and t["maximum_private_bytes"]
            and 0 < t["maximum_private_attempts_per_route"] <= 5 and 0 < t["maximum_pending_packets"] <= 256,
            "invalid worker bounds")
    return packed(t, "H", "version") + scope(t) + raw(t["profile"]) + raw(t["holder"]) + limits


def operation_body(t):
    fields(t, BASE + " network gc2_profile fast_final_profile payer change_recipient fee_plan "
           "authorized_sources service_income confirmed_change " + BOUNDS)
    limits = packed(t, "QQQIQQQQQ", WINDOW + " " + BOUNDS)
    require(t["payer"] == t["change_recipient"] and 0 < t["maximum_actions"] <= LIMIT
            and 0 < t["maximum_fee_per_action_sompi"] <= t["maximum_total_fees_sompi"] <= t["maximum_reserved_input_sompi"]
            and 0 < 5*t["maximum_signed_bytes"] <= t["maximum_retry_bytes"], "invalid payer bounds")
    sources = t["authorized_sources"]
    require(type(sources) is list and len(sources) <= LIMIT, "invalid static source count")
    points = []
    for item in sources:
        fields(item, "transactionId index")
        points.append(raw(item["transactionId"]) + packed(item, "I", "index"))
    require(len(set(points)) == len(points), "duplicate static source")
    income = t["service_income"]
    require(income is not None, "no signed service income authority")
    fields(income, "from_block maximum_outputs maximum_sompi")
    authority = raw(income["from_block"]) + packed(income, "IQ", "maximum_outputs maximum_sompi")
    require(0 < income["maximum_outputs"] <= LIMIT and income["maximum_sompi"], "invalid income bounds")
    change = t["confirmed_change"]
    suffix = b"\x00"
    if change is not None:
        names = "maximum_depth maximum_outputs maximum_total_sompi"
        fields(change, names)
        suffix = b"\x01" + packed(change, "IIQ", names)
        require(0 < change["maximum_depth"] <= LIMIT and 0 < change["maximum_outputs"] <= LIMIT
                and change["maximum_total_sompi"], "invalid change bounds")
    # Both profile Options are required for a service-funded resident v2 Job.
    return (packed(t, "H", "version") + raw(t["network"]) + scope(t)
            + b"\x01" + raw(t["gc2_profile"]) + b"\x01" + raw(t["fast_final_profile"])
            + raw(t["payer"]) + raw(t["change_recipient"]) + raw(t["fee_plan"]) + limits
            + struct.pack("<I", len(points)) + b"".join(points) + b"\x01" + authority + suffix)


def signed(doc, domain, encode, principal):
    from cryptography.exceptions import InvalidSignature
    from cryptography.hazmat.primitives.asymmetric.mldsa import MLDSA87PublicKey

    fields(doc, "terms verification_key_hex signature_hex")
    key = binary(doc["verification_key_hex"], 2592)
    signature = binary(doc["signature_hex"], 4627)
    terms = doc["terms"]
    body = encode(terms)
    require(blake2b(key, key=b"kaspa-pq-v2/address/mldsa87").hexdigest() == terms[principal],
            "policy signer differs from named owner")
    try:
        MLDSA87PublicKey.from_public_bytes(key).verify(signature, body, domain)
    except InvalidSignature as exc:
        raise ValueError("invalid signed authority") from exc
    return terms, blake2b(domain + body).hexdigest(), body + signature


def plan_binding(plan, worker):
    fields(plan, "genesis maximum_fee_sompi entries")
    rows = plan["entries"]
    require(type(rows) is list and 0 < len(rows) <= LIMIT, "empty or oversized fee plan")
    body = bytearray(raw(plan["genesis"]) + packed(plan, "Q", "maximum_fee_sompi") + struct.pack("<I", len(rows)))
    seen = set()
    for entry in rows:
        fields(entry, "assignment packet outpoint")
        key = entry["assignment"], entry["packet"]
        require(key not in seen and re.fullmatch(r"[a-zA-Z0-9.-]{1,255}", key[1]), "invalid or duplicate fee scope")
        seen.add(key)
        body.extend(binary(key[0], 64))
        for field in ("packet", "outpoint"):
            text = entry[field].encode("ascii")
            body.extend(struct.pack("<I", len(text)) + text)
    require(plan["maximum_fee_sompi"] and any(e["assignment"] == worker and e["packet"] == "resident-job-v2.packet"
            and e["outpoint"] == "ordinary-policy" for e in rows), "no resident Job grant for this worker")
    return blake2b(FEES + body).hexdigest()


def check_grants(read, network, row, worker):
    """Check the signed Job row and the complete ordered fee-plan digest."""
    def document(name, size=1 << 20):
        return resident.strict_json(read(name, size))

    payer, policy, canonical = signed(document("autonomous-operation-policy-v1.json"), PAYER, operation_body, "payer")
    cycle, identity, _ = signed(document("fast-cycle-worker-policy-v1.json", 65536), WORKER, worker_body, "holder")
    plan = document("common-fees.json")
    name = b"devnet-1"
    domain = blake2b(struct.pack("<Q", len(name)) + name + raw(network["genesis"]),
                     key=b"misaka-palw/attempt-v2/network-domain/v1").hexdigest()
    require(worker == identity and plan["genesis"] == network["genesis"]
            and payer["network"] == domain and payer["payer"] == row["recipient"]
            and payer["gc2_profile"] == row["protocolProfile"] and payer["fast_final_profile"] == cycle["profile"]
            and all((t["genesis"], t["consensus_params"], t["consensus_schedule"]) ==
                    (network["genesis"], network["params"], network["schedule"]) for t in (payer, cycle)),
            "different worker, service recipient, network or profile")
    require(plan_binding(plan, worker) == payer["fee_plan"], "ordered fee plan differs from signed authority")
    require(read("fast-cycle-authority", 64) == raw(worker)
            and read("autonomous-policy-" + policy, 1 << 20) == canonical, "changed retained authority")
    return payer, cycle, policy, plan["maximum_fee_sompi"]


# NativeServiceIncomeV1 and ServiceIncomeEventV1 in Borsh field order.
HEADER = struct.Struct("<64s64s64s64s64s64sIQQI")
EVENT = struct.Struct("<64s64s64s64s64sI64sQ64sQ")
ACTION = struct.Struct("<64s64sQQ")


def retained_income(body, terms):
    require(len(body) >= HEADER.size, "short native income record")
    genesis, owner, block, _, payment, tx, index, value, daa, count = HEADER.unpack_from(body)
    require(1 <= count <= 64 and len(body) == HEADER.size + count*EVENT.size
            and genesis == raw(terms["genesis"]) and owner == raw(terms["payer"]) and block != payment,
            "invalid income header or policy owner")
    last, works, sources, total, at = b"", set(), set(), 0, None
    for claim, work, profile, _, funding, n, allocation, height, recipient, share in EVENT.iter_unpack(body[HEADER.size:]):
        require(claim > last and share and work not in works and (funding, n) not in sources
                and profile == raw(terms["gc2_profile"]) and recipient == owner and allocation == block
                and height <= daa and at in (None, height), "invalid retained income contribution")
        works.add(work)
        sources.add((funding, n))
        total += share
        last, at = claim, height
    require(total == value, "income does not balance")
    return (tx.hex(), index), total


def inventory(directory, prefix, limit):
    indices = set()
    for path in directory.iterdir():
        if path.name.startswith(prefix):
            suffix = path.name[len(prefix):]
            require(re.fullmatch(r"0|[1-9][0-9]{0,5}", suffix) and int(suffix) < limit,
                    "unexpected journal index")
            indices.add(int(suffix))
    require(indices and len(indices) == max(indices) + 1, "missing or discontinuous journal")
    return len(indices)


def check_spend(directory, read, spent, worker, policy, slot, record, daa, wire_size, income_index, template, ordinal):
    row = spent["observation"]["receipt"]
    spend = row["directSpend"]
    payer, cycle, identity, cap = check_grants(read, spent["network"], row, worker)
    require(policy == identity and slot < payer["maximum_actions"]
            and payer["not_before_daa"] <= daa < payer["expires_daa"]
            and cycle["not_before_daa"] <= daa <= cycle["drain_until_daa"],
            "reservation outside signed operation scope")
    require(amount(spend["feeSompi"]) <= min(cap, payer["maximum_fee_per_action_sompi"])
            and amount(row["outputSompi"]) <= payer["maximum_reserved_input_sompi"]
            and wire_size <= payer["maximum_signed_bytes"], "Job exceeds single reservation limits")
    require(read(f"autonomous-commit-v1-{policy}-{slot}", 64) == blake2b(record).digest(),
            "reservation commit differs")
    authority = payer["service_income"]
    income_prefix = f"autonomous-income-{policy}-"
    count = inventory(directory, income_prefix, authority["maximum_outputs"])
    require(0 <= income_index < count, "income outside signed history")
    used = {(item["transactionId"], item["index"]) for item in payer["authorized_sources"]}
    total = 0
    for number in range(count):
        body = read(income_prefix + str(number), 64 << 10)
        point, value = retained_income(body, payer)
        require(point not in used, "duplicate income or static source")
        used.add(point)
        total += value
        if number == income_index:
            require(point == (row["transactionId"], row["index"]) and sha256(body).hexdigest() == row["incomeJournalSha256"],
                    "worker retained another income")
    require(total <= authority["maximum_sompi"], "cumulative income exceeds signed limit")

    offer = spend["acceptedOffer"]
    require(cycle["first_sequence"] <= amount(offer["sequence"]) < cycle["end_sequence_exclusive"],
            "Job outside authorized sequence")
    prefix = f"fast-cycle-action-{worker}-"
    actions = inventory(directory, prefix, cycle["maximum_actions"])
    domain = b"cycle-job-offer"
    job = blake2b(struct.pack("<I", len(domain)) + domain + raw(template) + struct.pack("<Q", ordinal)).digest()
    size = resident.integer(offer["signingMessageBytes"], 1, 1 << 20)
    payload = read(spent["journal"]["file"], 1 << 20)
    require(len(payload) == size + 3*4627 and sha256(payload).hexdigest() == spend["payloadSha256"],
            "wrong signed Job length or payload")
    seen, public, private = set(), 0, 0
    for number in range(actions):
        data = read(prefix + str(number), ACTION.size)
        require(len(data) == ACTION.size, "truncated worker action")
        action, binding, signed_bytes, private_bytes = ACTION.unpack(data)
        require(action not in seen, "duplicate worker action")
        seen.add(action)
        public += signed_bytes
        private += private_bytes
        if action == job:
            require(binding == blake2b(payload[:size]).digest() and signed_bytes == len(payload)
                    and private_bytes == 0, "worker reserved another Job")
    require(job in seen and public <= cycle["maximum_signed_bytes"] and private <= cycle["maximum_private_bytes"],
            "missing Job or worker actions over budget")
    require(inventory(directory, income_prefix, authority["maximum_outputs"]) == count
            and inventory(directory, prefix, cycle["maximum_actions"]) == actions, "journal grew during inspection")
    return dict(payerPolicy=policy, workerPolicy=worker, feePlan=payer["fee_plan"], fromBlock=authority["from_block"],
                incomeOutputs=count, incomeSompi=str(total), workerActions=actions, signedBytes=str(public),
                privateBytes=str(private), jobReservation=job.hex(), spendingAuthorized=False)


def preflight(directory, worker, network, row):
    """Record the exact signed scope observed before reuse and compare it after."""
    pins = {}

    def read(name, bound):
        info, data = resident.read_file((directory / name).absolute(), bound, collect=True)
        pins[name] = info["sha256"]
        return data

    payer, cycle, policy, cap = check_grants(read, network, row, hash64(worker))
    point = dict(transactionId=row["transactionId"], index=row["index"])
    income = payer["service_income"]
    require(point not in payer["authorized_sources"]
            and amount(row["outputSompi"]) <= min(income["maximum_sompi"], payer["maximum_reserved_input_sompi"]),
            "income is a static source or exceeds the signed input ceiling")
    return dict(workerPolicy=worker, payerPolicy=policy, feePlan=payer["fee_plan"], fromBlock=income["from_block"],
                notBefore=max(t["not_before_daa"] for t in (payer, cycle)),
                expires=min(t["expires_daa"] for t in (payer, cycle)),
                feeCap=min(cap, payer["maximum_fee_per_action_sompi"]), sha256=pins, spendingAuthorized=False)


def selected_anchor(peer, lower, genesis, allocation):
    # Selected blocks have strictly increasing Blue. Genesis has no parent.
    if lower == genesis:
        return dict(block=lower)
    anchor = selected(peer, lower)
    require(anchor["block"] == allocation["block"] or anchor["blue"] < allocation["blue"],
            "income predates signed lower bound")
    return anchor
