"""Observe both private G5/G6 jobs on the selected branch, using their signed deadlines."""
from copy import deepcopy
from dataclasses import dataclass, field
from hashlib import sha256
from struct import unpack_from

from . import paired_clock as horizon


DOMAIN = b'MISAKA/PALW/FOW1/registered-hex64/paid/v4'
QUOTE = b'MISAKA/private/FOW1/MOE2/pre-draw-quote/v1'
CLOCK = ('from_daa notice hard material liability data reexecution filing adjudication inclusion '
         'daa_per_service_unit replay_units_per_daa network_stock_bytes evidence_bytes source_body_bytes '
         'max_position_tiles').split()
PAID = dict(EXEC='TB1EXC01', Original='TB1ORG01', PANEL='TB1PNC01', G14='TB1RPL01', Final='FOW1FN01')


def need(ok, why):
    if not ok:
        raise ValueError(why)


def slot(i):
    need(type(i) is int and i in (0, 1), 'unexpected job index')
    return i


def _terms(payload, job, clock, post, role, actual):
    """Only parse a reviewed packet or an independently reconciled EXEC body.

    exec_close_carrier.rs::POST_FINAL_CONTEXT_BYTES, ExecRegistration::decode,
    winner_clock::Policy and Moe2PreDrawQuote. No arbitrary version fallback.
    """
    raw = bytes.fromhex(payload)
    need(raw[:8] == b'TB1EXC01' and raw[561:563] == b'\0\1'
         and int.from_bytes(raw[563:571], 'big') == slot(job.index), 'wrong EXEC count or slot')
    n = int.from_bytes(raw[635:637], 'big')
    ctx = raw[637:637+n]
    need(ctx == job.context and ctx.startswith(DOMAIN) and len(raw) == 637+n+9255
         and raw[-4628] == 1 and any(raw[-9255:-4628]) and any(raw[-4627:]),
         'unmatched v4 registration or consent')
    dims = len(DOMAIN) + 15*64 + 2592 + 32 + 33
    opened, end = unpack_from('>QQ', ctx, dims+24)
    b = dims + 40
    policy = dict(zip(CLOCK, unpack_from('<15QI', ctx, b), strict=True))
    need(all(type(clock[k]) is int and clock[k] == v for k, v in policy.items()), 'different signed Court policy')
    b += 124
    need(ctx[b:b+8] == b'G14LEVP1' and ctx[b+32:b+40] == b'G14SPLT1', 'missing v4 evidence policies')
    b += 32 + 36
    last, width, miner, panel = unpack_from('<4Q', ctx, b)
    b += 32
    need(ctx[b:b+len(QUOTE)] == QUOTE and len(ctx) == b+len(QUOTE)+395, 'unrecognized quote or trailing bytes')
    quote = ctx[b+len(QUOTE):]
    valid_from, funded = unpack_from('<QQ', quote, 68+4*64)
    need(quote[388] == 2 and valid_from == job.reg['quote']['valid_from'] == role['earliestServiceDaa']
         and valid_from <= opened <= actual < end <= funded < horizon.MAX
         and funded == job.reg['quote']['deadline'] == role['quoteDeadline']
         and end == job.reg['deadline_exclusive'] == role['deadlineExclusive']
         and (width, miner, panel) == (post['notice_width_daa'], post['miner_liability_sompi'],
                                      post['panel_liability_sompi'])
         and last == opened + policy['notice'] - width == opened+16 and last < end,
         'signed opening, post-Final or original funding differs')
    registration = dict(slot=job.index, open_daa=opened, deadline_exclusive_daa=end,
                        post_final=dict(last_final_daa=last, notice_width_daa=width),
                        gc2_terms=None, fast_final=None, deferred_award=None, ticket_qualified_panel=True)
    return registration, funded+1, sha256(ctx).hexdigest()


@dataclass(frozen=True)
class Check:
    status: str
    reason: str
    # True only for a prospective, still unsigned EXEC whose necessary
    # clock conditions fit. Never a permit to start, sign, send or retry.
    new_job_time_possible: bool = False
    last_final_daa: int | None = None
    remaining_edges: int | None = None
    registration_sha256: str | None = None

    def __bool__(self):
        raise TypeError('check status or new_job_time_possible explicitly')


@dataclass
class _Job:
    rounds: dict
    assignment: str
    authority: str
    history: dict = field(default_factory=dict)
    registration: dict | None = None
    expiry: int | None = None
    digest: str | None = None
    final: Check | None = None

    def limits(self):
        if not self.registration:
            return {}
        return dict(registration=self.registration,
                    draw_deadline=self.registration['deadline_exclusive_daa'],
                    reservation_expiry=self.expiry)


def _point(row):
    return {k:row[k] for k in ('sink', 'daa', 'blue')}


def _digest(s):
    return type(s) is str and len(s) == 128 and s != '0'*128 and all(t in '0123456789abcdef' for t in s)


class _Horizon:
    """Create once on attach and observe every direct selected edge thereafter."""
    def __init__(self, *, rt, session, rounds):
        # Use the runtime's pinned RoundCapture import, not a legacy fallback.
        from . import paid_runtime as runtime
        self.transition = runtime.transition
        self.rt, self.session, self.rounds = rt, session, rounds
        self.owner, self.fleet = rt.owner, rounds.fleet
        self.point = deepcopy(rounds.point)
        static = rt.bridge.static
        self.native, self.clock, self.post = deepcopy((static['native'], static['clock'], static['post']))
        self.jobs = {}
        self.batches = {}
        self.prior = None
        self.error = None
        self.ids = tuple(rt.peers)
        need(session.owner is self.owner and session.f is self.fleet and session.first == self.first and len(self.owner.plan['jobs']) == len(self.indices)
             and rt.bridge.owner is self.owner and not self.owner.bound and session.pair is None
             and static['plan'] == rt.approved_plan == self.owner.plan and rt.native == self.native
             and self.native['build']['sourceCommit'] == horizon.SOURCE == self.owner.candidate['sourceCommit']
             and self.native['genesis'] == self.owner.candidate['genesis'] == static['plan']['genesis']
             and len(self.ids) == len(set(self.ids)) == 8, 'foreign runtime, candidate or late attachment')
        self._profile()
        self._selected(self.point)

    def _selected(self, point):
        v = self.rounds.committee
        need(not self.error and not self.session.sealed and not self.owner.failed
             and self.session.owner is self.rt.owner is self.owner and self.rounds.fleet is self.session.f is self.fleet
             and tuple(self.fleet.ids) == self.ids and tuple(self.fleet.epochs) == (0,)*8
             and self.fleet.after == self.native and self.rounds.point == point
             and v['currentGeneration'] == self.rounds.generation
             and (v['selectedTip'], v['selectedTipBlueScore'], v['nowDaa']) == (point['sink'], point['blue'], point['daa'])
             and _digest(point['sink']) and _digest(point['parent']) and point['daa'] <= point['virtual'],
             'sealed or different selection, observer set, epoch or clock')

    def _live(self, index):
        need(slot(index) in self.indices and self.session.first == self.first, 'unassigned job or generation')
        g = self.first+index
        pair = self.session.pair
        need(self.owner.bound and pair is not None and not pair.failed
             and self.owner.rounds is self.rounds and pair.f is self.fleet, 'unbound paid observers')
        job = self.owner.observer.jobs[index]
        need(job is pair.jobs[g] and job.generation == g and job.index == index
             and job.session is self.owner.observer and not job.session.failed
             and job.session.supervisor is self.owner, 'different observer or job')
        return job, pair.cuts[g]

    def _registered(self, index):
        state = self.jobs[index]
        job, cut = self._live(index)
        accepted = {k:p['sink'] for k,p in state.history.items() if k in PAID}
        need(accepted == self.owner.accepted[index] == job.done and set(accepted) == cut.done
             and cut.exec_close == accepted['EXEC'] and sha256(job.context).hexdigest() == state.digest
             and state.assignment == job.assignment == cut.assignment and state.authority == job.authority,
             'lost or changed reconciled registration')
        return state

    def _schedule(self, index):
        cur = self.rounds.generation
        need(cur['generation'] == self.session.first+index and self.rounds.predecessor is None
             and _digest(cur['assignment']) and _digest(cur['authority'])
             and self.rounds.joint_assignment == cur['assignment'], 'unresolved assignment or joint Ready')
        return _Job(deepcopy(self.rounds.proposal['rounds']), cur['assignment'], cur['authority'])

    def _check(self, i, state, purpose, point, header, *, packet=None, fresh=False):
        limits = state.limits()
        if 'Original' in state.history:
            # winner_storage_policy only changes evidence_bytes in this profile.
            # qf1_hard_end is exclusive; the accepted Original is the block
            # itself, not the subsequent acceptance observation.
            limits['hard_end'] = state.history['Original']['daa'] + self.clock['hard'] + 1
        result = self._review(native=self.native, clock=self.clock, post=self.post, generation=self.session.first+i,
                                rounds=state.rounds, point=point, header=header, stage=purpose,
                                history=state.history, packet_deadline=packet, **limits)
        return Check(result.status, result.reason, fresh and result.status == 'pending',
                     result.last_final_daa, result.remaining_edges, state.digest)

    def admission(self, index, point, header):
        """Use before the prospective new EXEC. No signed output is consumed."""
        try:
            self._selected(point)
            job, cut = self._live(index)
            need(self.point == point and index not in self.jobs and not cut.attempted and not cut.done
                 and not job.done and job.pending is None and index not in self.owner.pending
                 and not self.owner.accepted[index] and not hasattr(job, 'context'),
                 'prior, pending or unobserved registration')
            for prior in self.indices:
                if prior in self.jobs or self.owner.accepted[prior]:
                    self._registered(prior)
            state = self._schedule(index)
            need(cut.assignment in (None, state.assignment) and job.assignment in (None, state.assignment)
                 and job.authority in (None, state.authority), 'different prospective job')
            return self._check(index, state, 'EXEC', point, header, fresh=True)
        except Exception as exc:
            return self._blocked(exc)

    def review(self, index, purpose, point, header, stage=None):
        """Existing reviewed packet or current publication candidate. No new work authority."""
        try:
            self._selected(point)
            job, cut = self._live(index)
            need(point == self.point and purpose in horizon.STAGES, 'wrong selected candidate')
            state = self._schedule(index) if purpose == 'EXEC' else self._registered(index)
            need(job.assignment == state.assignment == cut.assignment and job.authority == state.authority,
                 'different stage identity')
            packet = None
            if purpose == 'Certificate':
                # The candidate PCF identifies its own previously accepted
                # batch. No tentative release becomes part of durable history.
                ref = bytes.fromhex(stage['payload'])
                need(len(ref) == 136 and ref[:8] == b'TB1PCF01'
                     and ref[8:72].hex() == state.history['PANEL']['sink'], 'different PANEL certificate')
                state = deepcopy(state)
                self._add(state, 'Release', self.batches[ref[72:136].hex()])
            if purpose in PAID:
                from testnet12_tb1_trial_paid import packet_rows
                rows, ref = packet_rows(stage, purpose, point, self.native['genesis'], cut.exec_close, cut.job_ref)
                need(job.reviewed and job.pending == (purpose, point, rows, ref)
                     and self.owner.pending[index][:4] == job.pending, 'unreviewed packet')
                if purpose == 'EXEC':
                    need(index not in self.jobs, 'reused registration')
                    state.registration, state.expiry, state.digest = _terms(
                        stage['transactions'][0]['payload'], job, self.clock, self.post,
                        self.owner.roles[index], header['daaScore'])
                if purpose in ('G14', 'Final'):
                    packet = stage['g14_approval' if purpose == 'G14' else 'public_final']['deadlineExclusive']
                    limits = state.limits()
                    if purpose == 'G14':
                        draw = limits['draw_deadline']
                        hard = state.history['Original']['daa'] + self.clock['hard'] + 1
                        need(packet in (draw, min(draw, hard)), 'unmatched G14 deadline')
                    else:
                        need(packet == state.expiry, 'unmatched reservation expiry')
            return self._check(index, state, purpose, point, header, packet=packet)
        except Exception as exc:
            return self._blocked(exc)

    def _blocked(self, exc):
        # Keep raw exceptions, file names and worker material out of the log.
        return Check('blocked', self.error or ('missing or inconsistent evidence: '+type(exc).__name__))

    def status(self, index):
        try:
            self._selected(self.point)
            _, cut = self._live(index)
            if index not in self.jobs:
                need(not cut.done and not self.owner.accepted[index], 'lost accepted registration')
                return Check('unregistered', 'no reconciled EXEC')
            state = self._registered(index)
            if state.final is not None:
                return state.final
            last = state.registration['post_final']['last_final_daa']
            pending = index in self.owner.pending or self.point['sink'] in self.session.pair.pending
            exhausted = (self.point['daa'] > last or state.rounds['PANEL']['releaseFromDaa'] > last) and not pending
            return Check('parent-exhausted' if exhausted else 'pending',
                         'selected clock or PANEL release exceeds signed Final limit' if exhausted else 'awaiting selected evidence',
                         False, last, None, state.digest)
        except Exception as exc:
            return self._blocked(exc)

    def receipts_complete(self):
        """Additional terminal diagnostic, never a substitute for paired_parent.live_receipts."""
        return (all(self.status(i).status == 'receipt-clock-fits' for i in self.indices)
                and self.session.complete is True and not self.owner.pending
                and set(self.jobs)==set(self.indices)
                and len({job.digest for job in self.jobs.values()})==len(self.indices))

    def observe(self, old, row, result):
        """After RoundCapture.observe and (if present) PaidSession.accepted. Never stop an existing duty."""
        try:
            self._selected(row)
            need(self.point == old and row['parent'] == old['sink'] and row['parents'] == [old['sink']]
                 and row['blue'] == old['blue']+1 and row['daa'] == old['virtual']
                 and (old['transactions'] > 1) == (result is not None), 'gap in selected evidence')
            if self.owner.bound and result is not None:
                self._accepted(old, row, result)
            self.prior = self.point
            self.point = deepcopy(row)
            return True
        except Exception as exc:
            self.error = self._blocked(exc).reason
            return False

    def _accepted(self, block, child, result):
        need(self.prior is not None and self.prior['sink'] == block['parent'], 'missing selected predecessor')
        body = self.transition.document(self.rounds.directory / f"body-{block['blue']}.json")
        need(body['selected'] == block, 'different included parent')
        records = self.transition.accepted_records(body, result, child, self.fleet.transaction)
        wire = {item['txid']:(tag, item['payload']) for tag, item in records}
        need(len(wire) == len(records), 'duplicate selected transaction')
        signed = {v['transactionId']:v['signedHash'] for v in result['transactions'] if v['state'] == 'Accepted'}
        need(signed.keys() == wire.keys(), 'wrong set of accepted signed transactions')
        tracked = set()
        for i in self.indices:
            job, cut = self._live(i)
            sink = block['sink']
            if sink not in cut.edges:
                continue
            purpose, members, included, ref = cut.edges[sink]
            need(included == block and purpose in cut.done and self.owner.accepted[i][purpose] == job.done[purpose] == sink
                 and sink in self.session.pair.settled and sink not in self.session.pair.pending
                 and tracked.isdisjoint(members) and all(wire[k][0] == v['tag'] and signed[k] == v['signedHash']
                                                       and self.session.pair.archive[k] == v for k, v in members.items()),
                 'partial, unmatched or repeated worker receipt')
            tracked.update(members)
            payload, = [wire[k][1] for k in members if wire[k][0] == PAID[purpose]]
            if purpose == 'EXEC':
                need(i not in self.jobs and cut.exec_close == sink, 'reused EXEC')
                state = self._schedule(i)
                state.registration, state.expiry, state.digest = _terms(
                    payload, job, self.clock, self.post, self.owner.roles[i], block['daa'])
                self.jobs[i] = state
            state = self.jobs[i]
            need(job.assignment == cut.assignment == state.assignment and job.authority == state.authority,
                 'different reconciled job')
            if purpose in ('Original', 'G14', 'Final'):
                need(ref == job.job_ref == cut.job_ref == self.owner.refs[i] and len(ref) == 232
                     and ref[96:160].hex() == state.history['EXEC']['sink']
                     and int.from_bytes(ref[160:168], 'big') == i, 'different claim, slot or EXEC')
            if purpose == 'EXEC':
                # Historical open can precede actual inclusion. Do not use
                # the new unsigned quote rule to reinterpret that contract.
                table = state.rounds['EXEC']
                need(block['blue'] == table['vssAndFreezeBlue'][5]
                     and block['daa'] < table['releaseFromDaa'], 'different selected EXEC edge')
            self._add(state, purpose, block)
            if purpose == 'Final':
                state.final = self._check(i, state, 'FinalReceipt', child, None)
        for txid, (tag, payload) in wire.items():
            need(tag not in PAID.values() or txid in tracked, 'untracked selected paid stage')
            if tag == 'TB1REL03':
                self.batches[block['sink']] = _point(block)
            if tag in ('TB1CRT01', 'TB1PCF01', 'TB1SFR01'):
                self._service(tag, bytes.fromhex(payload), block)

    @staticmethod
    def _add(state, purpose, block):
        need(tuple(state.history) == horizon.STAGES[:horizon.STAGES.index(purpose)], 'incomplete or repeated stage')
        state.history[purpose] = _point(block)

    def _service(self, tag, payload, block):
        need(payload[:8].decode('ascii') == tag, 'different selected service')
        if tag == 'TB1SFR01':
            need(len(payload) == 14277, 'wrong short freeze')
            if payload[200] != 1:
                return
            close, name = payload[265:329].hex(), 'PANEL'
        else:
            need(len(payload) == 136, 'wrong certificate')
            close, name = payload[8:72].hex(), 'EXEC' if tag == 'TB1CRT01' else 'PANEL'
        matches = [s for s in self.jobs.values() if s.history.get(name, {}).get('sink') == close]
        if not matches:
            return
        state, = matches
        if tag == 'TB1SFR01':
            need(payload[136:200].hex() == state.assignment, 'foreign short freeze')
            self._add(state, 'ShortFreeze', block)
        else:
            batch = self.batches[payload[72:136].hex()]
            if name == 'EXEC':
                need(state.history['EXEC']['blue'] < batch['blue'] < block['blue'], 'wrong EXEC release')
                self._add(state, 'ExecCertificate', block)
            else:
                # Bind a public release only when the accepted PCF names that
                # exact batch. Never guess the purpose of a concurrent release.
                self._add(state, 'Release', batch)
                self._add(state, 'Certificate', block)


class ParentHorizon(_Horizon):
    first = 5
    indices = (0, 1)
    _review = staticmethod(horizon.review)

    def _profile(self):
        need('observation' not in self.owner.plan, 'wrong paired observation')


class FirstHorizon(_Horizon):
    first = 1
    indices = (0,)
    _review = staticmethod(horizon.review_first)

    def _profile(self):
        from .scope import ONE, layout, FIRST_TURNS
        from .first_window import active_at
        need(self.session.initial_window is True and self.session.shape == self.rt.shape == ONE
             and layout(self.owner.plan) == ONE and self.fleet.source_turns is FIRST_TURNS
             and active_at(self.native) == 142, 'wrong initial observation')
