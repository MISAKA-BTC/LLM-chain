"""One isolated eight-node pass under the caller's exclusive progress lock.

Keep the existing source, fee, signed original and template checks in
proposal(row). It may be called again when additional signed originals
arrive under the same permit. Ready batches and ROLE key choices freeze their
signed originals before publication. A ROLE key choice permits one original.
A Ready child must contain the initial anchor and may carry other listed
originals. Keep the session deadline, clock, worker and stop checks in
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
import stat
import time
from copy import deepcopy

import testnet12_tb1_trial_progress as prog
from testnet12_tb1_trial_empty import EmptyPass
from testnet12_tb1_trial_fleet import PendingPropagation, role_key_choice
from testnet12_public_fence_preflight import digest64, require


WRITE_WAIT_SECONDS = 2.0
SETTLE_SECONDS = .25
PROPAGATION_SECONDS = 10.0


# Isolated pacing only. No virtual tick, expiry change, or fresh signature.
# A sponsor must prepare a 5- or 13-input group before it can relay a wire.
BOOKING_PREP_SECONDS = 80.0
BOOKING_PHASES = ('awaitConsentIntent', 'awaitConsentSignature', 'awaitReservation',
                  'awaitFundingIntent', 'awaitSignedOriginal', 'awaitRelay')


class BookingWait:
    def __init__(self, audit, expected, point, now, emit):
        self.audit, self.expected, self.point = audit, deepcopy(expected), deepcopy(point)
        self.start, self.phase, self.emit = now, -1, emit
        self.deadline = now + BOOKING_PREP_SECONDS

    def observe(self, now):
        phase = self.audit.booking_phase(self.expected, self.point)
        require(self.phase <= phase < len(BOOKING_PHASES) and phase >= 0,
                'sponsor journal regressed')
        if now >= self.deadline:
            raise TimeoutError('missing initial TB1 booking at ' + BOOKING_PHASES[max(0,self.phase)])
        if phase != self.phase:
            self.phase = phase
            if phase == len(BOOKING_PHASES)-1:
                self.deadline = now + PROPAGATION_SECONDS
            self.emit(dict(parent=self.point['sink'], assignment=self.expected['assignment'],
                           phase=BOOKING_PHASES[phase], elapsedMs=int((now-self.start)*1000),
                           signingAuthorized=False, qualification=False))


def advance_pass(fleet, directory, path, before, *, proposal, tick, guard, source=None):
    """Return a journal-confirmed direct child and the exact request or None."""
    guard()
    prog.private_directory(directory)
    empty = EmptyPass(path, before)
    parent = empty.parent
    intent = directory / f'request-{parent}.json'
    replacement = directory / f'replacement-{parent}.json'
    arrivals = directory / f'arrivals-{parent}.json'

    def role_files(sink):
        # One to four original keys, hence at most three later arrivals.
        return tuple(directory / f'role-arrival-{sink}-{i}.json' for i in range(3))

    blocked = (*role_files(parent), intent, replacement, arrivals, directory / f"request-{before['blue']}.json",
               directory / f'carry-{parent}.json', path, empty.record)
    require(not any(os.path.lexists(p) for p in blocked), 'prior permit or request requires reconciliation')
    require(digest64(before['parent']), 'expected prior selected heartbeat')
    prior = before['parent'] + parent
    if source is not None:
        from testnet12_tb1_trial_source import SourceStep
        require(type(source) is SourceStep and fleet.source_turns is True, 'unbound source transition')
        prior = source.prior(fleet,directory,path,before)
    elif getattr(fleet,'source_turns',False) is True:
        require(before['algo']==8,'native source requires explicit handoff')

    def submitted():
        require(not os.path.lexists(empty.temp), 'partial native submission')
        raw = prog.read(empty.journal, private=True).hex()
        require(not os.path.lexists(empty.temp) and (raw == prior or
                (raw[:128] == parent and digest64(raw[128:]))), 'unexpected native submission')
        return None if raw == prior else raw[128:]

    def same_parent():
        guard()
        require(not submitted() and fleet.fleet(synced=True) == before and not submitted(), 'changed pass parent')

    retained = {}

    def persist(file, data):
        prog.issue_once(file, data)
        retained[file] = prog.canonical(data)
        require(prog.read(file, private=True) == retained[file], 'incomplete pass intent')

    def seal(batch):
        ready = prog.ready_batch_permit(before, batch['transactions'], batch['transactionId'])
        if ready:
            return dict(deepcopy(batch), readyBatchPermit=ready)
        choice = role_key_choice(before, batch['transactions'])
        require(choice is not None or not all(row['tag'] == 'TB1KEY02' for row in batch['transactions']),
                'invalid ROLE key count')
        return dict(deepcopy(batch), roleKeyChoice=choice) if choice else batch

    role_arrivals = {}

    def pin_role_arrivals(batch, rows):
        # The permit, anchor and request are immutable. Retain additional
        # signed originals separately, never as authorization for this child.
        keys = {row['transactionId']: row for row in batch['transactions']}
        for row in rows:
            txid = row['transactionId']
            if row['tag'] != 'TB1KEY02' or txid in keys:
                continue
            if txid in role_arrivals:
                require(role_arrivals[txid] == row, 'changed late ROLE key')
                continue
            require(len(keys) + len(role_arrivals) < 4, 'invalid ROLE key count')
            persist(role_files(parent)[len(role_arrivals)],
                    dict(before=before, roleKeyChoice=batch['roleKeyChoice'], transaction=row))
            role_arrivals[txid] = row

    def fresh_proposal(point):
        guard()
        batch = proposal(point)
        require(batch is not None, 'late batch disappeared')
        proposed = {row['transactionId']: row for row in batch['transactions']}
        require(all(proposed.get(k) == v for k, v in late.items()), 'changed late transaction original')
        return batch

    def review_batch(batch, active=None):
        """Wait on the same parent, with no clock ticks. None means native submission."""
        deadline = time.monotonic() + PROPAGATION_SECONDS
        error = 'changed permitted batch' if active else 'different proposed batch'
        expected = {}

        def remember(rows):
            seen = {row['transactionId']: row for row in rows}
            require(len(rows) == len(seen) and all(seen.get(k) == v for k, v in expected.items()), error)
            expected.update(seen)

        def native_won(exc):
            # Only pool drain/selection races can yield to a native child.
            # A witness, conflict, fee or other validation failure must stop.
            if not active or str(exc) not in (
                    'different parent before batch', 'changed parent during batch review',
                    'empty batch or changed parent', 'missing requested heartbeat transaction'):
                return False
            return active() or active(required=fleet.fleet(synced=True) != before)

        remember(batch['transactions'])
        approved = dict(expected)
        anchor = batch['transactionId']
        require(digest64(anchor) and anchor in expected, error)
        while True:
            if active:
                if active():
                    return None
            else:
                same_parent()
                if SETTLE_SECONDS:
                    time.sleep(SETTLE_SECONDS)
                same_parent()
            require(time.monotonic() < deadline, 'TB1 batch did not stabilize')
            try:
                if active and 'readyBatchPermit' in batch:
                    current = fleet.pending(before, anchor=anchor, frozen_ready=expected)
                elif active and 'roleKeyChoice' in batch:
                    current = fleet.pending(before, anchor=anchor, frozen_role=approved)
                else:
                    current = fleet.pending(before, anchor=anchor)
            except PendingPropagation:
                # Pin even leaf-only originals while the hub catches up.
                seen, _, _ = fleet._observed()
                if active and active():
                    return None
                remember(list(seen.values()))
                if active and 'roleKeyChoice' in batch:
                    pin_role_arrivals(batch, seen.values())
                time.sleep(.05)
                continue
            except ValueError as exc:
                if native_won(exc):
                    return None
                raise
            if active and 'roleKeyChoice' in batch:
                pin_role_arrivals(batch, current['transactions'])
            if active and active():
                return None
            remember(current['transactions'])
            if active and 'readyBatchPermit' in batch:
                require(dict(current, readyBatchPermit=batch['readyBatchPermit']) == batch, error)
                return batch
            if active and 'roleKeyChoice' in batch:
                # remember() rechecked every original. Keep the exact permit,
                # even if another signed key reached the hub after publication.
                require(dict(current, transactions=batch['transactions'], roleKeyChoice=batch['roleKeyChoice']) == batch, error)
                return batch
            if current == batch:
                return batch
            require(current == dict(batch, transactions=current['transactions'])
                    and len(current['transactions']) > len(batch['transactions']), error)
            # A larger batch needs the caller's complete original and budget
            # checks. Template ordering may vary between reads. Only the
            # originally permitted transaction can authorize the native child.
            if not active:
                same_parent()
            try:
                fresh = proposal(before)
            except PendingPropagation:
                time.sleep(.05)
                continue
            except ValueError as exc:
                if native_won(exc):
                    return None
                raise
            if active and active():
                return None
            require(fresh is not None and dict(fresh, transactionId=anchor) ==
                    dict(batch, transactions=fresh['transactions']), error)
            remember(fresh['transactions'])
            require(fresh['transactionId'] in expected, error)
            if not active:
                anchor = fresh['transactionId']
            batch = dict(fresh, transactionId=anchor)

    def previous_carrier(point, *, include_partial_ready=False):
        """Recheck uncarried originals and ROLE handovers without changing a permit."""
        require(digest64(point['parent']), 'invalid retained handover parent')
        previous = preceding = None
        for prefix in ('request', 'replacement'):
            file = directory / f"{prefix}-{point['parent']}.json"
            if not os.path.lexists(file):
                continue
            data = prog.document(file)
            if 'before' not in data:
                require('request' not in data, 'missing retained handover parent')
                continue  # Standalone empty-watch records have their own reconciliation.
            require(data['before']['sink'] == point['parent'] and preceding in (None, data['before']),
                    'different retained handover parent')
            preceding = data['before']
            prior_req = data.get('request')
            if not prior_req:
                continue
            rows = prior_req['transactions']
            partial_ready = (include_partial_ready and 'readyBatchPermit' in prior_req
                             and point['transactions'] < len(rows) + 1)
            if partial_ready or 'roleKeyChoice' in prior_req or (point['transactions'] == 2 and len(rows) == 1
                    and rows[0]['tag'] in ('TB1KEY02', 'TB1HCR01', 'TB1CHO01')):
                require(previous is None, 'ambiguous previous carrier')
                previous = (preceding, point, prior_req)
                retained[file] = prog.canonical(data)
        return previous, preceding

    def confirm_role(carried, accepting):
        report = fleet.receipts(*carried, accepting)
        accepted = [row for row in report['transactions'] if row['state'] == 'Accepted']
        require(len(accepted) == 1 and report['included'] == [accepted[0]['transactionId']]
                and accepted[0]['receipt']['acceptingBlock'] == accepting['sink'],
                'missing direct ROLE handover acceptance')

    same_parent()
    previous, preceding = previous_carrier(before, include_partial_ready=True)
    if preceding and preceding.get('parent'):
        # A restart may have happened after the accepting child was selected
        # but before the previous pass checked its receipt. Do not skip it.
        earlier, _ = previous_carrier(preceding)
        if earlier:
            confirm_role(earlier, before)
            same_parent()
    deferred_rows = {}
    if previous:
        included = fleet.inclusion(*previous)['included']
        deferred_rows = {r['transactionId']: r for r in previous[2]['transactions']
                         if r['transactionId'] not in included}
        if 'roleKeyChoice' in previous[2]:
            # Restart uses the same parent-specific side records. The next
            # proposal must recheck all originals, sources and fee budgets.
            for index, file in enumerate(role_files(before['parent'])):
                if not os.path.lexists(file):
                    continue
                data = prog.document(file)
                row = data['transaction']
                txid = row['transactionId']
                expected = dict(before=previous[0], roleKeyChoice=previous[2]['roleKeyChoice'], transaction=row)
                require(prog.canonical(data) == prog.canonical(expected)
                        and row['tag'] == 'TB1KEY02' and txid not in deferred_rows and txid not in included
                        and len(deferred_rows) + 1 == len(previous[2]['transactions']) + index
                        and len(deferred_rows) < 3, 'invalid retained late ROLE key')
                retained[file] = prog.canonical(data)
                deferred_rows[txid] = row
    cut = getattr(fleet, "role_freeze_cut", None)
    freeze = cut is not None and before["blue"] + 1 == cut[0]
    if freeze:
        require(before["virtual"] < cut[1], "ROLE freeze outside signed release boundary")
    if getattr(fleet, 'edge_current', None):
        from testnet12_tb1_trial_edge import freeze_required
        freeze = freeze_required(fleet, before)
    expected = getattr(fleet, 'edge_expected', None)
    booking = expected is not None and expected['parent'] == before['sink']
    if expected is not None and not booking:
        require(before['parent'] == expected['parent'] and before['transactions'] == 2
                and 'transactionId' in expected, 'missing direct child for sponsor receipt')
    started = time.monotonic()
    deadline = started + PROPAGATION_SECONDS
    audit = getattr(fleet, 'sponsor_audit', None)
    wait = None
    if booking and not freeze and audit is not None:
        def emit(row):
            persist(directory/f"booking-{parent}-{row['phase']}.json",row)
        wait = BookingWait(audit,expected,before,started,emit)
        wait.observe(started)
    req = proposal(before)
    # On a private single-parent clock a heartbeat could otherwise consume
    # the only exact Blue while the holder is still preparing its payment.
    # Never move a cut, tick the test clock, sign, or retry a sealed intent.
    while (freeze or booking) and req is None:
        if wait is not None:
            require(fleet.edge_expected is expected and before == wait.point,
                    'changed booking while waiting')
            wait.observe(time.monotonic())
        elif time.monotonic() >= deadline:
            if booking:
                raise TimeoutError("missing initial TB1 booking at the approved parent")
            raise TimeoutError("missing ROLE freeze on the only eligible edge")
        time.sleep(.05)
        same_parent()
        req = proposal(before)
    if source is not None:
        require(req and any(t['tag']=='MOE3PAY1' for t in req['transactions']),
                'a funded parent requires a reviewed award')
    if req is not None:
        req = seal(review_batch(req))
        if booking:
            require(len(req['transactions']) == 1 and req['transactions'][0]['tag'] == 'TB1EBK01'
                    and req['transactionId'] == expected['transactionId']
                    and req['transactions'][0]['signedHash'] == expected['signedHash'], 'unreviewed booking permit')
        if freeze:
            require(any(r["tag"] == "TB1CRF01" and r["transactionId"] == req["transactionId"]
                        for r in req["transactions"]), "template does not carry required ROLE freeze")
    if deferred_rows:
        current = {r['transactionId']: r for r in req['transactions']} if req else {}
        kind = 'Ready original' if 'readyBatchPermit' in previous[2] else 'ROLE key'
        require(all(current.get(k) == v for k, v in deferred_rows.items()), f'missing or changed deferred {kind}')
    same_parent()
    persist(intent, dict(before=before, request=req))
    late = {}
    remaining = 60
    sealed = None

    def run(wire):
        nonlocal remaining
        identity = path.lstat()
        claim = decision = None

        def check_live():
            guard()
            require(os.path.samestat(identity, path.lstat()) and prog.read(path, private=True) == wire,
                    'changed active permit')

        def active_submission(required=False):
            # Rust creates the empty decision, syncs its 64 bytes, then
            # writes and renames the 128-byte child pointer. Once any write
            # starts, never return to ticking or cancellation on the old tip.
            nonlocal claim, decision, sealed
            deadline = time.monotonic() + WRITE_WAIT_SECONDS
            while True:
                check_live()
                if req is None:
                    if os.path.lexists(empty.record):
                        meta = empty.record.lstat()
                        require(stat.S_ISREG(meta.st_mode) and meta.st_nlink == 1 and meta.st_uid == os.geteuid()
                                and not meta.st_mode & 0o077 and meta.st_size <= 64
                                and (claim is None or os.path.samestat(claim, meta)), 'invalid native empty decision')
                        claim = meta
                        if meta.st_size == 64:
                            child_id = prog.read(empty.record, private=True).hex()
                            require(digest64(child_id) and decision in (None, child_id), 'invalid native empty child')
                            decision = child_id
                        else:
                            require(decision is None, 'native empty decision truncated')
                    else:
                        require(claim is None, 'native empty decision disappeared')
                elif empty.cancelled:
                    require(prog.document(empty.record) == dict(cancelEmpty=parent, daa=empty.daa), 'changed cancellation')
                else:
                    require(not os.path.lexists(empty.record), 'unexpected empty decision')

                pointer = empty.journal.lstat()
                try:
                    child = submitted()
                except ValueError:
                    # A rename can unlink the old inode between open and fstat.
                    if not os.path.lexists(empty.temp) and os.path.samestat(pointer, empty.journal.lstat()):
                        raise
                    required = True
                else:
                    if child is not None and (req is not None or decision is not None):
                        require((decision is None or child == decision) and sealed in (None, child),
                                'different submitted child')
                        sealed = child
                        check_live()
                        return True
                    if not required and not child and claim is None and sealed is None:
                        return False
                require(time.monotonic() < deadline,
                        'incomplete native empty decision' if req is None else 'partial native submission')
                time.sleep(.02)

        def stop():
            nonlocal req
            if active_submission():
                return True
            observed = fleet.fleet(synced=True)
            if observed != before:
                active_submission(required=True)
                require(observed['sink'] == sealed, 'different submitted child')
                return True
            if active_submission():
                return True
            if req is None:
                if late:
                    return True
                # Preserve even a leaf-only arrival before waiting for hub
                # propagation. The proposal must later contain the same bytes.
                seen, _, _ = fleet._observed()
                if seen:
                    late.update(seen)
                    return True
            else:
                checked = review_batch(req, active_submission)
                if checked is None:
                    return True
                if checked != req:
                    persist(directory / f"expanded-{parent}-{len(checked['transactions'])}.json",
                            dict(before=before, request=checked))
                    req = checked
            return active_submission()

        while not stop():
            if not remaining:
                raise TimeoutError('no solution within the parent clock budget')
            remaining -= 1
            tick(stop)
        if req is None and late:
            persist(arrivals, dict(before=before, transactions=late))
            check_live()
            if sealed is None and empty.cancel():
                return
        # This also covers selection observed during fleet() and a native
        # create_new winner whose claim was still empty at cancellation.
        active_submission(required=True)

    if req is None:
        guard()
        with empty.active():
            run(empty.wire)
        if empty.cancelled:
            empty.check_cancelled()
            same_parent()
            req = seal(review_batch(fresh_proposal(before)))
            same_parent()
            persist(replacement, dict(before=before, request=req))
            empty.check_cancelled()
        else:
            require(len(prog.read(empty.record, private=True)) == 64, 'incomplete native empty decision')

    def wait_for_selection(active=None):
        finish = time.monotonic() + 30
        while True:
            guard()
            if active is not None:
                inode, wire = active
                require(os.path.samestat(inode, path.lstat()) and prog.read(path, private=True) == wire
                        and submitted() == sealed, 'changed ROLE permit or submitted child'
                        if 'roleKeyChoice' in req else 'changed Ready permit or submitted child')
            selected = fleet.fleet(synced=True)
            if selected != before:
                return selected
            if time.monotonic() >= finish:
                raise TimeoutError('unconfirmed submission on the original parent')
            time.sleep(.1)

    child = None
    if req is not None:
        require(remaining > 0, 'no clock budget left for transaction')
        anchor = req['transactionId']
        same_parent()
        if empty.cancelled:
            empty.check_cancelled()
        else:
            require(not os.path.lexists(empty.record), 'unexpected empty decision')
        guard()
        frozen = 'roleKeyChoice' in req or 'readyBatchPermit' in req
        if frozen:
            if 'readyBatchPermit' in req:
                wire = prog.check_ready_permit(before, req, req['transactions'])
            else:
                wire = prog.check_role_key_choice(before, req, req['transactions'])
            require(all(prog.read(file, private=True) == data for file, data in retained.items()),
                    'changed frozen permit intent')
            grant = prog.linked_permit(path, wire)
        else:
            wire = prog.canonical(dict(sink=parent, daa=empty.daa, transactionId=anchor))
            grant = prog.permit(path, before, anchor)
        with grant:
            inode = path.lstat()
            run(wire)
            if frozen:
                # Native submission checks this same permit after journaling.
                # Keep it live without ticking, replacing the choice or retrying.
                child = wait_for_selection((inode, wire))

    if child is None:
        child = wait_for_selection()
    require(submitted() == sealed == child['sink'], 'different submitted child')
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
        fleet.inclusion(before, child, req)
        if empty.cancelled:
            require(prog.document(empty.record) == dict(cancelEmpty=parent, daa=empty.daa), 'changed cancellation')
        else:
            require(not os.path.lexists(empty.record), 'unexpected empty decision')
    if previous and 'readyBatchPermit' not in previous[2]:
        confirm_role(previous, child)
    guard()
    require(submitted() == sealed and not os.path.lexists(path)
            and all(prog.read(file, private=True) == data for file, data in retained.items()),
            'changed pass intent or active permit')
    return child, req
