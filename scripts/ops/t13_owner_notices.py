"""Emit local wallet notifications for one trusted, complete private replay snapshot.

Invoke once per pinned selected view. Input is never authorization or an RPC
response from an untrusted peer. The cursor is per network, genesis and owner.
"""
import argparse
import fcntl
import json
import os
from pathlib import Path
import re
import sys
import tempfile

MAX = (1 << 64) - 1
LABEL = {
    "waiting": "復旧申請を受理しました。実行可能DAAまで待機中です",
    "eligible": "復旧申請が実行可能期間に入りました",
    "expired": "復旧申請の期限が切れました",
    "cancelled": "復旧申請が取り消されました",
    "finalized": "後継鍵への復旧が確定しました",
    "retracted": "選択枝の変更で以前の通知を撤回します",
}


def require(condition):
    if not condition:
        raise ValueError("invalid private owner snapshot or inconsistent cursor")


def unique(pairs):
    result = dict(pairs)
    require(len(pairs) == len(result))
    return result


def fields(obj, names):
    require(type(obj) is dict and set(obj) == set(names.split()))


def number(n, limit=MAX):
    require(type(n) is int and 0 <= n <= limit)
    return n


def hashes(obj, names):
    for key in names.split():
        h = obj[key]
        require(type(h) is str and re.fullmatch("[0-9a-f]{128}", h) and h != "0" * 128)


def load(path):
    data = json.loads(path.read_text(encoding="utf-8"), object_pairs_hook=unique)
    fields(data, "schema tip daa history")
    require(data["schema"] == "isolated-owner-notices-v1")
    hashes(data, "tip")
    tip_daa = number(data["daa"])
    h = data["history"]
    ids = "network genesis owner plan freeze_block freeze_id successor_policy binding"
    fields(h, ids + " generation initial_nonce wait max_lifetime requests")
    hashes(h, ids)
    require(0 < number(h["wait"]) <= number(h["max_lifetime"]))
    require(type(h["requests"]) is list)
    generation = number(h["generation"])
    nonce = number(h["initial_nonce"])
    minimum = 0
    seen_blocks, seen_txs, seen_ids = set(), set(), set()

    def position(at, earliest):
        fields(at, "block txid index daa")
        hashes(at, "block txid")
        number(at["index"], (1 << 32) - 1)
        require(earliest <= number(at["daa"]) <= tip_daa)
        # The private journal admits one paid owner operation per block.
        require(at["block"] not in seen_blocks and at["txid"] not in seen_txs)
        seen_blocks.add(at["block"])
        seen_txs.add(at["txid"])
        return at["daa"]

    for r in h["requests"]:
        fields(r, "id nonce successor_key accepted earliest expires resolution")
        hashes(r, "id successor_key")
        require(r["id"] not in seen_ids and generation < MAX)
        seen_ids.add(r["id"])
        require(number(r["nonce"]) == nonce < MAX)
        nonce += 1
        start = position(r["accepted"], minimum)
        require(number(r["earliest"]) == start + h["wait"])
        require(r["earliest"] <= number(r["expires"]) <= start + h["max_lifetime"])
        minimum = r["expires"] + 1
        end = r["resolution"]
        if end is not None:
            fields(end, "outcome at")
            require(end["outcome"] in ("cancelled", "finalized"))
            final = end["outcome"] == "finalized"
            score = position(end["at"], r["earliest"] if final else start)
            require(score <= r["expires"])
            minimum = MAX + 1 if final else score
    return data


def states(snapshot):
    if snapshot is None:
        return {}
    h = snapshot["history"]
    terms = {k: v for k, v in h.items() if k != "requests"}
    result = {}
    for r in h["requests"]:
        if r["resolution"] is not None:
            status = r["resolution"]["outcome"]
        elif snapshot["daa"] > r["expires"]:
            status = "expired"
        elif snapshot["daa"] >= r["earliest"]:
            status = "eligible"
        else:
            status = "waiting"
        result[r["id"]] = dict(status=status, terms=terms, request=r)
    return result


def changes(previous, current):
    if previous is not None:
        for k in ("network", "genesis", "owner"):
            require(previous["history"][k] == current["history"][k])
        if previous["tip"] == current["tip"]:
            require(previous == current)
    old, new = states(previous), states(current)
    # Retract detached requests/resolutions in reverse acceptance order.
    # Ordinary progress (waiting -> eligible, etc.) only needs the new state.
    for key, before in reversed(old.items()):
        after = new.get(key)
        if before == after:
            continue
        if after and before["terms"] == after["terms"]:
            a, b = before["request"], after["request"]
            if {**a, "resolution": None} == {**b, "resolution": None}:
                if not a["resolution"] and current["daa"] >= previous["daa"]:
                    continue
        yield dict(**before, status_before=before["status"], previous_tip=previous["tip"]) | {"status": "retracted"}
    for key, after in new.items():
        if old.get(key) != after:
            yield after


def notify(source, cursor, sink, *, identity, selected):
    # Serialize local readers before opening the source, including first use.
    fd = os.open(cursor.parent, os.O_RDONLY | os.O_DIRECTORY)
    try:
        fcntl.flock(fd, fcntl.LOCK_EX)
        require(not cursor.is_symlink() and source.resolve() != cursor.resolve())
        previous = load(cursor) if cursor.exists() else None
        current = load(source)
        fields(identity, "network genesis owner")
        require(all(current["history"][key] == value for key, value in identity.items()))
        # The host reports a pinned selected tip independently of the export.
        # Missing, pending or lagging publication must not roll the wallet back.
        head = json.loads(selected.read_text(encoding="utf-8"), object_pairs_hook=unique)
        fields(head, "tip daa")
        require(head["tip"] == current["tip"] and number(head["daa"]) == current["daa"])
        for event in changes(previous, current):
            event.update(message=LABEL[event["status"]], tip=current["tip"], daa=current["daa"])
            line = json.dumps(event, ensure_ascii=False) + "\n"
            if sink.write(line) != len(line):
                raise OSError("incomplete notification output")
        sink.flush()
        if previous == current:
            return
        # A crash between output and replace may repeat a notice on retry.
        with tempfile.NamedTemporaryFile(dir=cursor.parent, delete=False) as tmp:
            name = Path(tmp.name)
            try:
                tmp.write(json.dumps(current).encode())
                tmp.flush()
                os.fsync(tmp.fileno())
                os.replace(name, cursor)
            finally:
                name.unlink(missing_ok=True)
    finally:
        os.close(fd)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("snapshot", type=Path)
    parser.add_argument("cursor", type=Path, help="dedicated wallet cursor in an existing local directory")
    parser.add_argument("--identity", type=Path, required=True, help="trusted wallet JSON with network, genesis and owner")
    parser.add_argument("--selected", type=Path, required=True, help="independent selected header JSON with tip and daa")
    args = parser.parse_args()
    try:
        require(len({path.resolve() for path in (args.identity, args.cursor, args.selected, args.snapshot)}) == 4)
        identity = json.loads(args.identity.read_text(encoding="utf-8"), object_pairs_hook=unique)
        notify(args.snapshot, args.cursor, sys.stdout, identity=identity, selected=args.selected)
    except (OSError, ValueError, RecursionError) as error:
        parser.exit(1, f"notification failed: {error}\n")
