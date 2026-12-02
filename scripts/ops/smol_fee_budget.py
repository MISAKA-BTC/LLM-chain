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


def reserve(db, entries):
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
    with closing(sqlite3.connect(db, timeout=10)) as connection, connection:
        connection.execute("BEGIN IMMEDIATE")
        connection.execute("""CREATE TABLE IF NOT EXISTS reservations (
            stage TEXT PRIMARY KEY, txid TEXT UNIQUE NOT NULL,
            outpoint TEXT UNIQUE NOT NULL, fee INTEGER NOT NULL)""")
        for stage, txid, point, fee in entries:
            row = connection.execute("SELECT txid, outpoint, fee FROM reservations WHERE stage=?", (stage,)).fetchone()
            if row is None:
                connection.execute("INSERT INTO reservations VALUES (?,?,?,?)", (stage, txid, point, fee))
            elif row != (txid, point, fee):
                raise ValueError(f"{stage} already reserved for a different transaction")
        if connection.execute("SELECT SUM(fee) FROM reservations").fetchone()[0] > TOTAL:
            raise ValueError("approved combined fee exceeded")


def lookup(db, stage):
    """Recover a reserved transaction after restart without creating a budget."""
    uri = Path(db).resolve().as_uri() + '?mode=ro'
    with closing(sqlite3.connect(uri, uri=True)) as connection:
        row = connection.execute("SELECT txid, outpoint, fee FROM reservations WHERE stage=?", (stage,)).fetchone()
    if row is None:
        raise ValueError(f"{stage} has no reserved transaction")
    return dict(txid=row[0], outpoint=row[1], fee=row[2])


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
    args = parser.parse_args()
    if args.command == "lookup":
        print(json.dumps(lookup(args.db, args.stage)))
    else:
        reserve(args.db, [(args.stage, args.txid, args.outpoint, args.fee)])
