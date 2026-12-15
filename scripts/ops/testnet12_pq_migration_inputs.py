"""Check public T12 PQ migration records against independent inventory exports.

Identifiers are nonzero lower-case Hash64 commitments to canonical identifiers.
Evidence references are SHA-256 digests of independently authenticated public
records. The caller must authenticate those records and pin their selected
checkpoint before passing their projections here. This module checks the join
and conservation. It does not verify signatures or confer ledger authority.
"""
import re

KINDS = (
    "nativeUtxo", "evmBalance", "nativeDeposit", "withdrawal", "reserve",
    "allowance", "lp", "position", "token", "nft", "bond", "reward",
    "admin", "proxy", "session", "nonce",
)
MARKET_COUNTS = (
    "openOrders", "unpaidRefunds", "unpaidSales", "unsettledLegs",
    "nextChildSettlements", "deferredRefunds", "unpaidFees",
)
RIGHT_FIELDS = ("id", "kind", "asset", "owner", "quantity", "terms")
OBLIGATION_FIELDS = ("id", "asset", "beneficiary", "liableParty", "quantity", "contract", "dueDaa", "status", "reader")
REGISTRATION_FIELDS = ("owner", "recipient", "pqKey", "statement", "legacySignature", "pqPossessionSignature",
                       "verificationReceipt")


def template():
    return {
        "version": 1,
        "inventory": {"coverage": dict.fromkeys(KINDS), "rights": [], "obligations": [], "market": _market_template()},
        "migration": {"registrations": [], "rights": [], "obligations": [], "market": _market_template()},
    }


def _market_template():
    return {"reconciliation": None, **dict.fromkeys(MARKET_COUNTS)}


def _require(ok, field):
    if not ok:
        raise ValueError(field)


def _keys(row, required, field):
    _require(type(row) is dict and set(row) == set(required), field)


def _hash(value, width, field):
    _require(type(value) is str and re.fullmatch(f"[0-9a-f]{{{width}}}", value) and value != "0" * width, field)


def _daa(value, field):
    _require(type(value) is int and 0 <= value < 2**64 - 1, field)


def _quantity(value, field):
    _require(type(value) is str and re.fullmatch(r"0|[1-9][0-9]{0,77}", value) and int(value) < 2**256, field)


def _rows(rows, required, field, key="id"):
    _require(type(rows) is list, field)
    indexed = {}
    for row in rows:
        _keys(row, required, field)
        identity = row[key]
        _hash(identity, 128, field)
        _require(identity not in indexed, f"duplicate {field}")
        indexed[identity] = row
    return indexed


def _market(row):
    _keys(row, ("reconciliation", *MARKET_COUNTS), "market reconciliation fields")
    _hash(row["reconciliation"], 64, "market reconciliation evidence")
    for count in MARKET_COUNTS:
        _require(row[count] is not None, "market reconciliation count missing")
        _daa(row[count], "market reconciliation count")
        _require(row[count] == 0, "legacy market settlement incomplete")


def check(data):
    """Return counts after strict reconciliation, or raise ValueError."""
    _keys(data, ("version", "inventory", "migration"), "migration input fields")
    _require(type(data["version"]) is int and data["version"] == 1, "unsupported migration input version")
    inventory, migration = data["inventory"], data["migration"]
    _keys(inventory, ("coverage", "rights", "obligations", "market"), "independent inventory fields")
    _keys(migration, ("registrations", "rights", "obligations", "market"), "migration fields")
    _keys(inventory["coverage"], KINDS, "incomplete independent category coverage")
    for evidence in inventory["coverage"].values():
        _hash(evidence, 64, "independent category evidence")
    _market(inventory["market"])
    _market(migration["market"])
    _require(inventory["market"] == migration["market"], "market reconciliation differs from inventory")

    rights = _rows(inventory["rights"], RIGHT_FIELDS, "inventory right")
    dispositions = _rows(migration["rights"], (*RIGHT_FIELDS, "disposition", "recipient"), "migration right")
    obligations = _rows(inventory["obligations"], OBLIGATION_FIELDS, "inventory obligation")
    preserved = _rows(migration["obligations"], OBLIGATION_FIELDS, "preserved obligation")
    _require(rights.keys() == dispositions.keys(), "rights do not match independent inventory")
    _require(obligations == preserved, "old obligations do not match independent inventory")
    for row in obligations.values():
        for key in ("asset", "beneficiary", "liableParty", "contract", "reader"):
            _hash(row[key], 128, "preserved obligation identity")
        _quantity(row["quantity"], "preserved obligation quantity")
        _daa(row["dueDaa"], "preserved obligation deadline")
        _require(row["status"] in ("pending", "contested", "matureUnpaid"), "preserved obligation status")
    for row in preserved.values():
        # Equality alone accepts True == 1 in Python.
        _daa(row["dueDaa"], "preserved obligation deadline")

    registrations = _rows(
        migration["registrations"],
        REGISTRATION_FIELDS,
        "owner registration", key="owner",
    )
    recipient_keys = set()
    recipients = set()
    statements = set()
    signatures = set()
    for owner, row in registrations.items():
        for field in ("recipient", "pqKey", "statement"):
            _hash(row[field], 128, "owner registration commitment")
        for field in ("legacySignature", "pqPossessionSignature", "verificationReceipt"):
            _hash(row[field], 64, "missing authenticated owner registration evidence")
        for field in ("legacySignature", "pqPossessionSignature", "verificationReceipt"):
            _require(row[field] not in signatures, "ambiguous owner authorization evidence")
            signatures.add(row[field])
        _require(row["recipient"] not in recipients and row["statement"] not in statements, "ambiguous owner registration")
        _require(row["pqKey"] not in recipient_keys, "ambiguous owner key")
        recipient_keys.add(row["pqKey"])
        recipients.add(row["recipient"])
        statements.add(row["statement"])

    for row in rights.values():
        _hash(row["owner"], 128, "inventory right owner")
    legacy_owners = {row["owner"] for row in rights.values()}
    legacy_owners.update(row["beneficiary"] for row in obligations.values())
    legacy_owners.update(row["liableParty"] for row in obligations.values())
    _require(all(row["recipient"] == owner or row["recipient"] not in legacy_owners for owner, row in registrations.items()),
             "migration recipient overlaps a different legacy owner")

    counts = dict.fromkeys(KINDS, 0)
    migrated = frozen = 0
    used = set()
    for identity, row in rights.items():
        kind = row["kind"]
        _require(kind in KINDS, "unknown right kind")
        for field in ("asset", "owner", "terms"):
            _hash(row[field], 128, "inventory right commitment")
        _quantity(row["quantity"], "inventory right quantity")
        planned = dispositions[identity]
        _require(all(planned[field] == row[field] for field in RIGHT_FIELDS), "right changed from independent inventory")
        counts[kind] += 1
        owner = row["owner"]
        if planned["disposition"] == "migrate":
            _require(owner in registrations and planned["recipient"] == registrations[owner]["recipient"],
                     "unregistered or unauthorized right recipient")
            used.add(owner)
            migrated += 1
        elif planned["disposition"] == "freeze":
            _require(planned["recipient"] == owner, "frozen right changes owner")
            frozen += 1
        else:
            raise ValueError("unknown right disposition")
    _require(used == registrations.keys(), "unreferenced or stale owner registration")
    return {
        "version": 1,
        "rightsByKind": counts,
        "migratedRights": migrated,
        "frozenRights": frozen,
        "preservedObligations": len(obligations),
        "matchedRegistrations": len(registrations),
        "marketCountsMatch": True,
        "marketSettlementVerified": False,
    }


def compare_inventory(inventory, independent):
    """Require a separate projection of the complete rights and obligations at the same pin."""
    fields = ("coverage", "rights", "obligations")
    _keys(independent, fields, "independent inventory projection")
    _keys(independent["coverage"], KINDS, "incomplete independent category coverage")
    _require(independent["coverage"] == inventory["coverage"], "category evidence differs from independent export")
    _require(_rows(independent["rights"], RIGHT_FIELDS, "independent right") ==
             _rows(inventory["rights"], RIGHT_FIELDS, "inventory right"),
             "rights differ from independent export")
    external = _rows(independent["obligations"], OBLIGATION_FIELDS, "independent obligation")
    for row in external.values():
        _daa(row["dueDaa"], "independent obligation deadline")
    _require(external == _rows(inventory["obligations"], OBLIGATION_FIELDS, "inventory obligation"),
             "obligations differ from independent export")
