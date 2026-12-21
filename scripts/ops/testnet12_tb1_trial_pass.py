"""One isolated eight-node pass under the caller's exclusive progress lock.

Keep the existing source, fee, signed original and template checks in
proposal(row). Keep the session deadline, clock, worker and stop checks in
guard(). tick(stop) waits for the original wall ceiling, calls stop() before
moving the clock, then advances one bounded interval, synchronizes all clocks
and waits for the miner. The caller retains the same clock across cancellation.

    child, req = advance_pass(f, drive, permit, row, proposal=proposal, tick=tick, guard=guard)
    if req is not None:
        got = f.inclusion(row, child, req)
        # Retain the original body, check funding and reconcile later receipts.

Requires the private revocable empty wire. Never sign or resubmit here.
An interrupted intent remains sealed, even if no child was recorded.
"""
import os
import time

import testnet12_tb1_trial_progress as prog
from testnet12_tb1_trial_empty import EmptyPass
from testnet12_public_fence_preflight import digest64, require


def advance_pass(fleet, directory, path, before, *, proposal, tick, guard):
    """Return a journal-confirmed direct child and the exact request or None."""
    guard()
    prog.private_directory(directory)
    empty = EmptyPass(path, before)
    parent = empty.parent
    intent = directory / f'request-{parent}.json'
    replacement = directory / f'replacement-{parent}.json'
    arrivals = directory / f'arrivals-{parent}.json'
    blocked = (intent, replacement, arrivals, directory / f"request-{before['blue']}.json",
               directory / f'carry-{parent}.json', path, empty.record)
    require(not any(os.path.lexists(p) for p in blocked), 'prior permit or request requires reconciliation')
    require(digest64(before['parent']), 'expected prior selected heartbeat')
    prior = before['parent'] + parent

    def submitted():
        require(not os.path.lexists(empty.temp), 'partial native submission')
        raw = prog.read(empty.journal, private=True).hex()
        require(not os.path.lexists(empty.temp) and (raw == prior or
                (raw[:128] == parent and digest64(raw[128:]))), 'unexpected native submission')
        return None if raw == prior else raw[128:]

    def same_parent():
        guard()
        require(not submitted() and fleet.fleet(synced=True) == before and not submitted(), 'changed pass parent')

    def persist(file, data):
        prog.issue_once(file, data)
        require(prog.read(file, private=True) == prog.canonical(data), 'incomplete pass intent')

    def fresh_proposal(point):
        guard()
        batch = proposal(point)
        require(batch is not None, 'late batch disappeared')
        proposed = {row['transactionId']: row for row in batch['transactions']}
        require(all(proposed.get(k) == v for k, v in late.items()), 'changed late transaction original')
        return batch

    same_parent()
    req = proposal(before)
    same_parent()
    persist(intent, dict(before=before, request=req))
    late = {}
    remaining = 60

    def run(wire):
        nonlocal remaining

        def stop():
            guard()
            require(prog.read(path, private=True) == wire, 'changed active permit')
            if submitted() or fleet.fleet(synced=True) != before or submitted():
                return True
            if req is None:
                if late or os.path.lexists(empty.record):
                    return True
                # Preserve even a leaf-only arrival before waiting for hub
                # propagation. The proposal must later contain the same bytes.
                seen, _, _ = fleet._observed()
                if seen:
                    late.update(seen)
                    return True
            else:
                require(fleet.pending(before, anchor=req['transactionId']) == req, 'changed permitted batch')
            guard()
            return bool(submitted())

        while not stop():
            if not remaining:
                raise TimeoutError('no solution within the parent clock budget')
            remaining -= 1
            tick(stop)

    if req is None:
        guard()
        with empty.active():
            run(empty.wire)
            if late:
                persist(arrivals, dict(before=before, transactions=late))
                guard()
                empty.cancel()  # Only an exclusive create can set cancelled.
        if empty.cancelled:
            empty.check_cancelled()
            same_parent()
            req = fresh_proposal(before)
            same_parent()
            persist(replacement, dict(before=before, request=req))
            empty.check_cancelled()
        else:
            require(len(prog.read(empty.record, private=True)) == 64, 'incomplete native empty decision')

    if req is not None:
        require(remaining > 0, 'no clock budget left for transaction')
        anchor = req['transactionId']
        require(digest64(anchor) and fleet.pending(before, anchor=anchor) == req, 'different proposed batch')
        same_parent()
        if empty.cancelled:
            empty.check_cancelled()
        else:
            require(not os.path.lexists(empty.record), 'unexpected empty decision')
        guard()
        wire = prog.canonical(dict(sink=parent, daa=empty.daa, transactionId=anchor))
        with prog.permit(path, before, anchor):
            run(wire)

    finish = time.monotonic() + 30
    while True:
        guard()
        child = fleet.fleet(synced=True)
        if child != before:
            break
        if time.monotonic() >= finish:
            raise TimeoutError('unconfirmed submission on the original parent')
        time.sleep(.1)
    require(submitted() == child['sink'] and child['blue'] == before['blue'] + 1, 'different submitted child')
    prog.verify_child(before, child, transactions=child['transactions'] if req else 1)
    if req is None:
        empty.check_submitted(child['sink'])
        if late:
            # Native won during cancellation. Recheck originals on the new
            # parent and defer any new authorization to its own pass.
            deferred = fresh_proposal(child)
            require(fleet.pending(child, anchor=deferred['transactionId']) == deferred, 'changed deferred batch')
            empty.check_submitted(child['sink'])
    else:
        require(child['transactions'] > 1, 'empty child for transaction permit')
        if empty.cancelled:
            require(prog.document(empty.record) == dict(cancelEmpty=parent, daa=empty.daa), 'changed cancellation')
        else:
            require(not os.path.lexists(empty.record), 'unexpected empty decision')
    guard()
    return child, req
