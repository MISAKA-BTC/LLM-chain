"""Reserve the five approved testnet-12 SmolLM2 admission fees before dispatch.

Use the same durable local database for all five carriers and every retry.
The caller verifies the selected-chain input, its authorization and the signed
transaction's actual fee before reserving. Reservations survive reorgs.
"""
import argparse
import json
from pathlib import Path
import re
import sqlite3
from contextlib import closing

LIMITS = {"binding": 469687, "enrollment": 489762, "proposal": 263950,
          "disclosure": 250000, "vote": 531837}
TOTAL = 2005236
TXID = re.compile(r"[0-9a-f]{128}")
OUTPOINT = re.compile(r"([0-9a-f]{128}):(0|[1-9][0-9]{0,9})")


def reserve(db, entries, *, signed_transactions=None, packet=None):
    """Atomically bind each stage to one native txid, input and actual fee."""
    entries = list(entries)
    stages = {row[0] for row in entries}
    if not entries or len(stages) != len(entries):
        raise ValueError("expected distinct transaction stages")
    if stages.intersection({"proposal", "disclosure"}) and stages != {"proposal", "disclosure"}:
        raise ValueError("reserve proposal and disclosure together")
    for stage, txid, point, fee in entries:
        match = OUTPOINT.fullmatch(point)
        if stage not in LIMITS or not TXID.fullmatch(txid) or not match or int(match[2]) > 0xffffffff:
            raise ValueError("invalid stage, transaction id or fee outpoint")
        if type(fee) is not int or not 0 < fee <= LIMITS[stage]:
            raise ValueError(f"{stage} exceeds its approved fee or has no fee")
    if packet is not None:
        if stages == {"proposal", "disclosure"}:
            stage = "proposal"
            by_stage = {row[0]: row[1] for row in entries}
            ids = [by_stage["proposal"], by_stage["disclosure"]]
            bodies = packet.get("transactions")
            matches_ids = packet.get("transactionIds") == ids
        elif stages in ({"vote"}, {"enrollment"}):
            stage, txid, _, _ = entries[0]
            ids = [txid]
            bodies = [packet.get("transaction")]
            matches_ids = packet.get("transactionId") == txid
        else:
            raise ValueError("unexpected admission packet stage")
        if (not matches_ids or signed_transactions is None
                or bodies != [signed_transactions.get(txid) for txid in ids]
                or not TXID.fullmatch(packet.get("selectedParent", ""))):
            raise ValueError("admission packet differs from reviewed transactions or parent")
        packet_stage = stage
        encoded_packet = json.dumps(packet, sort_keys=True, separators=(',', ':'), allow_nan=False)
    with closing(sqlite3.connect(db, timeout=10)) as connection, connection:
        connection.execute("BEGIN IMMEDIATE")
        connection.execute("""CREATE TABLE IF NOT EXISTS reservations (
            stage TEXT PRIMARY KEY, txid TEXT UNIQUE NOT NULL,
            outpoint TEXT UNIQUE NOT NULL, fee INTEGER NOT NULL)""")
        if signed_transactions is not None:
            if set(signed_transactions) != {entry[1] for entry in entries}:
                raise ValueError("signed transaction set differs from fee reservations")
            connection.execute("""CREATE TABLE IF NOT EXISTS signed_carriers (
                txid TEXT PRIMARY KEY, transaction_json TEXT NOT NULL)""")
        for stage, txid, point, fee in entries:
            row = connection.execute("SELECT txid, outpoint, fee FROM reservations WHERE stage=?", (stage,)).fetchone()
            if row is None:
                connection.execute("INSERT INTO reservations VALUES (?,?,?,?)", (stage, txid, point, fee))
            elif row != (txid, point, fee):
                raise ValueError(f"{stage} already reserved for a different transaction")
            if signed_transactions is not None:
                encoded = json.dumps(signed_transactions[txid], sort_keys=True, separators=(',', ':'), allow_nan=False)
                connection.execute("INSERT OR IGNORE INTO signed_carriers VALUES (?,?)", (txid, encoded))
                stored, = connection.execute("SELECT transaction_json FROM signed_carriers WHERE txid=?", (txid,)).fetchone()
                if stored != encoded:
                    raise ValueError(f"{stage} differs from its saved signed transaction")
        if packet is not None:
            connection.execute("""CREATE TABLE IF NOT EXISTS admission_packets (
                stage TEXT PRIMARY KEY, packet_json TEXT NOT NULL)""")
            connection.execute("INSERT OR IGNORE INTO admission_packets VALUES (?,?)", (packet_stage, encoded_packet))
            saved, = connection.execute("SELECT packet_json FROM admission_packets WHERE stage=?", (packet_stage,)).fetchone()
            if saved != encoded_packet:
                raise ValueError("admission packet differs from its saved submission")
        if connection.execute("SELECT SUM(fee) FROM reservations").fetchone()[0] > TOTAL:
            raise ValueError("approved combined fee exceeded")


def lookup(db, stage, *, include_transaction=False):
    """Recover a reserved transaction after restart without creating a budget."""
    uri = Path(db).resolve().as_uri() + '?mode=ro'
    with closing(sqlite3.connect(uri, uri=True)) as connection:
        row = connection.execute("SELECT txid, outpoint, fee FROM reservations WHERE stage=?", (stage,)).fetchone()
        if row is None:
            raise ValueError(f"{stage} has no reserved transaction")
        result = dict(txid=row[0], outpoint=row[1], fee=row[2])
        if include_transaction:
            exists = connection.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='signed_carriers'").fetchone()
            saved = exists and connection.execute("SELECT transaction_json FROM signed_carriers WHERE txid=?", (row[0],)).fetchone()
            if not saved:
                raise ValueError(f"{stage} has no saved signed transaction")
            result['transaction'] = json.loads(saved[0])
        return result


def lookup_packet(db, stage):
    """Read the original parent-pinned builder output, including its marker and signed carriers."""
    uri = Path(db).resolve().as_uri() + '?mode=ro'
    with closing(sqlite3.connect(uri, uri=True)) as connection:
        exists = connection.execute("SELECT 1 FROM sqlite_master WHERE type='table' AND name='admission_packets'").fetchone()
        saved = exists and connection.execute("SELECT packet_json FROM admission_packets WHERE stage=?", (stage,)).fetchone()
        if not saved:
            raise ValueError(f"{stage} has no saved submission packet")
        return json.loads(saved[0])


def heartbeat_packet(db, stage):
    """Recover an exact, previously reserved submission for the local heartbeat miner."""
    packet = lookup_packet(db, stage)
    parent = packet.get("templateParent")
    if not isinstance(parent, str) or not TXID.fullmatch(parent) or parent == packet["selectedParent"]:
        raise ValueError("saved packet has no reviewed template parent")
    if stage == "proposal":
        return packet
    marker = packet.get({"enrollment": "rosterMarker", "vote": "decisionMarker"}[stage])
    if not isinstance(marker, str) or not TXID.fullmatch(marker) or not int(marker, 16):
        raise ValueError("missing native admission marker")
    output = dict(stage=stage, selectedParent=packet["selectedParent"], templateParent=parent, marker=marker,
                  transactionId=packet["transactionId"], transaction=packet["transaction"])
    if stage == "vote":
        end = packet.get("deadlineExclusive")
        if type(end) is not int or not 0 < end < 2**64:
            raise ValueError("saved vote has no certified proposal deadline")
        output["deadlineExclusive"] = end
    return output


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--db", required=True)
    commands = parser.add_subparsers(dest="command", required=True)
    write = commands.add_parser("reserve")
    write.add_argument("stage", choices=LIMITS)
    write.add_argument("txid")
    write.add_argument("outpoint")
    write.add_argument("fee", type=int)
    read = commands.add_parser("lookup")
    read.add_argument("stage", choices=LIMITS)
    read.add_argument("--include-transaction", action="store_true")
    packet = commands.add_parser("lookup-packet")
    packet.add_argument("stage", choices=["enrollment", "proposal", "vote"])
    heartbeat = commands.add_parser("heartbeat-packet")
    heartbeat.add_argument("stage", choices=["enrollment", "proposal", "vote"])
    args = parser.parse_args()
    if args.command == "heartbeat-packet":
        print(json.dumps(heartbeat_packet(args.db, args.stage)))
    elif args.command == "lookup-packet":
        print(json.dumps(lookup_packet(args.db, args.stage)))
    elif args.command == "lookup":
        print(json.dumps(lookup(args.db, args.stage, include_transaction=args.include_transaction)))
    else:
        reserve(args.db, [(args.stage, args.txid, args.outpoint, args.fee)])
