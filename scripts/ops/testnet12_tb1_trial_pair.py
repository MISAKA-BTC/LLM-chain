"""One selected Job or a contracted pair on one guarded eight-peer trial.

A worker can be ready after its generation. Never infer later authority from
a submitted carrier or treat a permit, pool entry, or inclusion as acceptance.
"""
from copy import deepcopy
from pathlib import Path
import time

from testnet12_tb1_trial_paid import PAID, CLOSE, PaidCuts, cut_at, packet_rows
from testnet12_tb1_trial_fleet import _transaction, carrier
from testnet12_tb1_trial_pass import advance_pass, PROPAGATION_SECONDS
from testnet12_tb1_trial_limits import DRIVE_SECONDS
from testnet12_public_fence_preflight import require, digest64, uint

# common_role.rs::requires_singleton for tags admitted by trial_fleet.
SINGLETON = frozenset('TB1RCV03 TB1KEY02 TB1CHO01 TB1CRF01 TB1HCR01 TB1EBK01 TB1JRD03 TB1JRD02 TB1SFR01 TB1REL03 TB1CRA01'.split())


# Isolated one-Job clock only. Part of the original session, never extra time.
WORKER_SECONDS = 120.0


class _SelectedCuts:
    def __init__(self, fleet, jobs):
        self.f = fleet
        self.jobs = {j.generation:j for j in jobs}
        first = jobs[0]
        self.cuts = {g:PaidCuts(fleet, g, stage_at=j.stage_at, review=j.review, attach=False)
                     for g,j in self.jobs.items()}
        self.end = first.started + DRIVE_SECONDS
        self.live, self.archive, self.spent = {}, {}, set()
        self.reserved = set()
        self.pending, self.settled, self.failed = {}, set(), False
        self.last_generation = 0
        self.first_final_receipt = None
        self.source = None
        self.source_probes = {}
        self.awards = {}
        self.award_blocks = set()
        require('transaction' not in vars(fleet) and not hasattr(fleet,'refresh_paid'),
                'fleet already has a paid dispatcher')
        fleet.transaction, fleet.pool_transaction = self.transaction, self.pool_transaction

    @property
    def complete(self):
        return (not self.failed and not self.pending and self.source is None
                and all(c.complete for c in self.cuts.values())
                and (getattr(self.f,'source_turns',False) is not True or self.awards.keys()==self.jobs.keys()))

    def guard(self):
        require(not self.failed and time.monotonic() < self.end, 'paid session exhausted or sealed')
        for job in self.jobs.values():
            job.guard()

    def transaction(self, tx):
        if carrier.raw(tx['payload'])[:8].decode('ascii') not in PAID:
            return _transaction(tx)
        row = _transaction(tx, tags=PAID)
        require(self.archive.get(row['transactionId']) == row, 'unreviewed or changed paid original')
        return row

    def pool_transaction(self, tx):
        row = self.transaction(tx)
        require(row['tag'] in PAID or self.reserved.isdisjoint(row['inputs']), 'holder spends reserved paid input')
        require(row['tag'] not in PAID or self.live.get(row['transactionId']) == row,
                'paid group belongs to another parent')
        return row

    def _due(self, rounds, point):
        g = rounds.generation['generation']
        require(rounds.point == point and uint(g) and g >= self.last_generation, 'stale selected generation')
        self.last_generation = g
        if getattr(self,'initial_window',False):
            require(g==1 and rounds.predecessor is None and getattr(self.f,'edge_current',None) is None,
                    'initial observation cannot start a successor')
        active = self.cuts.get(g) if rounds.predecessor is None else None
        exact = self.expected_clock = None
        if active:
            current = rounds.generation['assignment']
            require(digest64(current) and active.assignment in (None,current)
                    and all(other.assignment != current for other in self.cuts.values() if other is not active),
                    'changed or repeated paid assignment')
            active.assignment = current
            selected = getattr(self.f, 'edge_current', None)
            if selected:
                require(selected == rounds.generation, 'changed selected committee')
                purpose = None
                if getattr(rounds,'joint_assignment',None) == current:
                    if 'EXEC' not in active.attempted:
                        clock = rounds.selected_exec_clock(point)
                        if clock['due']:
                            self.expected_clock = (clock['blue'], clock['daa'])
                            purpose = 'EXEC'
                    elif active.exec_close and 'PANEL' not in active.attempted:
                        clock = rounds.selected_panel_clock(point, active.exec_close)
                        if clock['due']:
                            self.expected_clock = (clock['blue'], clock['daa'])
                            purpose = 'PANEL'
            else:
                if getattr(self,'initial_window',False):
                    from testnet12_tb1_edge_worker.first_window import check_budget
                    from testnet12_paid_producer import _view
                    from testnet12_tb1_edge_model_gate import SMOL
                    require(g == 1 and rounds.joint_assignment == current
                            and rounds.joint_block == rounds.generation['execWindow']['jointReadyBlock']
                            and digest64(rounds.joint_block), 'lost initial joint')
                else:
                    require('edge_commitments' not in self.f.after.get('tb1Generation',{}).get('rules',{}),
                            'missing selected service calendar')
                purpose = cut_at(point,rounds.proposal['rounds'])
                if purpose and getattr(self,'initial_window',False):
                    self.expected_clock = (point['blue']+1,point['virtual'])
                if purpose=='EXEC' and getattr(self,'initial_window',False):
                    ids = tuple(self.f.ids)
                    require(len(set(ids))==8 and self.f.fleet(synced=True)==point,'wrong first EXEC parent')
                    views = self.f._all(lambda peer: _view(peer,'model-allocation',''))
                    check_budget(self.f.after,point,views,SMOL)
                    require(self.f.fleet(synced=True)==point and tuple(self.f.ids)==ids
                            and list(self.f.epochs)==[0]*8, 'parent changed before first EXEC')
            if purpose:
                require(getattr(rounds,"joint_assignment",None) == current, 'missing selected joint Ready')
                require(purpose not in active.attempted and
                        (purpose != 'PANEL' or (active.exec_close and 'Original' in active.done)),
                        'repeated close or missing current Original')
                exact = (g,purpose)
        options = [exact] if exact else []
        for n,c in self.cuts.items():
            if c.assignment is None:
                continue
            for prior, purpose in (('EXEC','Original'),('PANEL','G14'),('G14','Final')):
                if prior not in c.done or purpose in c.attempted:
                    continue
                if purpose == 'Original' and (c is not active or
                        ('PANEL' in c.attempted or exact == (n,'PANEL') if getattr(self.f,'edge_current',None)
                         else point['blue']+1 >= rounds.proposal['rounds']['PANEL']['vssAndFreezeBlue'][5])):
                    continue
                options.append((n,purpose))
        return exact, options

    def advance(self, directory, path, before, *, rounds, proposal, tick, guard):
        try:
            self.guard()
            return self._advance(directory, path, before, rounds, proposal, tick, guard)
        except Exception:
            self.failed = True
            raise
        finally:
            self.live = {}
            if hasattr(self.f,'refresh_paid'):
                del self.f.refresh_paid

    def worker_window(self, options, before, rounds):
        return None

    def _advance(self, directory, path, before, rounds, proposal, tick, guard):
        require(not self.pending or set(self.pending)=={before['sink']}, 'missing preceding paid receipt')
        exact, options = self._due(rounds,before)
        until = time.monotonic()+PROPAGATION_SECONDS
        candidates = {}
        role = getattr(self.f,'role_freeze_cut',None)
        role_edge = role is not None and before['blue']+1 == role[0]
        if getattr(self.f, 'edge_current', None):
            from testnet12_tb1_trial_edge import freeze_required
            role_edge = freeze_required(self.f,before)
            require(not (exact and role_edge), 'competing selected paid and ROLE closes')
        booking = getattr(self.f, 'edge_expected', None)
        reserved = exact or role_edge or (booking and booking['parent'] == before['sink'])
        if self.source is not None:
            require(not reserved and not self.pending and self.source.tip == before, 'source conflicts with a reserved edge')
            exact = (self.source.generation,'Award')
            options = [exact]
        elif (getattr(self.f,'source_turns',False) is True and not reserved and not options
              and not self.pending and before['transactions']==1):
            from testnet12_tb1_trial_source import SourceStep
            waiting = {n:job for n,job in self.jobs.items() if 'Final' in self.cuts[n].done
                       and 'Award' not in self.cuts[n].attempted and job.award
                       and before['virtual'] < job.reg['quote']['deadline']
                       # A third publication may already have consumed the final slot.
                       and (job.session.supervisor.count < 3 or
                            (Path(job.award['directory'])/(before['sink']+'.json')).is_file())}
            if waiting and self.f.pending(before) is None:
                step = SourceStep(directory,path,self.f,before,waiting)
                # Give each new Final a full publication poll. Probe again
                # after 30s of real time, without stopping intervening cuts.
                now = time.monotonic()
                initial = any(now>=self.source_probes.get(n,0) for n in waiting)
                if initial:
                    for n in waiting:
                        self.source_probes[n]=now+30
                child = step.run(lambda: (guard(),self.guard()),self.end,initial=initial)
                if child is not None:
                    self.source = step
                    return child,None
        window = None if reserved or self.source is not None else self.worker_window(options, before, rounds)

        def check():
            guard()
            self.guard()

        def refresh():
            nonlocal until
            # Called on the main thread before Fleet reads the pools, including
            # the late-arrival branch of an already revocable empty permit.
            for key in options:
                n,purpose = key
                c = self.cuts[n]
                stage = deepcopy(c.stage_at(purpose,deepcopy(before)))
                if key in candidates:
                    require(stage == candidates[key][0], 'paid stage changed or withdrawn')
                    continue
                if stage is None:
                    continue
                rows, ref = packet_rows(stage,purpose,before,self.f.after['genesis'],c.exec_close,c.job_ref,
                                         producer=self.f.ids[0] if purpose=='Award' else None)
                if purpose == 'Original':
                    require(all(x.job_ref is None or (ref[:64] != x.job_ref[:64] and ref[64:96] != x.job_ref[64:96]
                                and ref[-64:] != x.job_ref[-64:]) for x in self.cuts.values()),
                            'reused job claim, attempt or reservation')
                inputs = {k for row in rows.values() for k in row['inputs']}
                require(self.archive.keys().isdisjoint(rows) and self.reserved.isdisjoint(inputs)
                        and self.spent.isdisjoint(inputs), 'reused paid member or fee source')
                sponsor = getattr(self.f, 'sponsor_audit', None)
                require(sponsor is None or sponsor.protected.isdisjoint(inputs), 'paid group spends sponsor funds')
                require(c.review(purpose,deepcopy(before),deepcopy(stage)) is True, 'paid review failed')
                self.archive.update(rows)
                self.live.update(rows)
                self.reserved.update(inputs)
                if window and not candidates:
                    until = min(self.end, time.monotonic()+PROPAGATION_SECONDS)
                candidates[key] = stage,rows,ref

        self.f.refresh_paid = refresh

        def covered(rows, ids):
            # Validate full groups without changing native selection order.
            chosen = {}
            paid = {k for k in ids if rows[k]['tag'] in PAID}
            require(len(ids)==1 or not any(rows[k]['tag'] in SINGLETON for k in ids),
                    'singleton mixed with paid group')
            for key,(_,members,_) in candidates.items():
                if not members.keys().isdisjoint(paid):
                    require(members.keys() <= paid and all(rows[k]==r for k,r in members.items()),
                            'partial paid group or changed witness')
                    chosen[key] = members
                    paid.difference_update(members)
            require(not paid and len(chosen) <= 1, 'unbound selection or competing paid primaries')
            return chosen

        def checked(point):
            if point != before:
                require(not candidates and not exact, 'parent changed during paid pass')
                self.f.refresh_paid = lambda: None
                return proposal(point)
            while True:
                check()
                require(self.f.fleet(synced=True)==point, 'paid parent moved')
                refresh()
                if not exact or exact in candidates:
                    request, selected = proposal(point,paid=True)
                    if not request and not exact and not candidates:
                        if window is None:
                            return None
                        # No empty grant while the selected worker is computing.
                        # A real batch still uses native ordering and normal checks.
                        purpose, end = window
                        if time.monotonic() >= end:
                            raise TimeoutError('no selected '+purpose+' output before isolated wait limit')
                        time.sleep(.25)
                        continue
                    if request:
                        rows = {r['transactionId']:r for r in request['transactions']}
                        require(selected and all(k in rows and rows[k]['signedHash']==h for k,h in selected.items()),
                                'native template changed')
                        require(not (any(r['tag']=='TB1KEY02' for r in rows.values()) and
                                     any(r['tag'] in PAID for r in rows.values())),
                                'mixed ROLE key choice cannot be downgraded')
                        chosen = covered(rows,selected)
                        if role_edge and rows[request['transactionId']]['tag'] != 'TB1CRF01':
                            # The exact singleton keeps its original bounded wait, no paid override.
                            return None
                        if not exact or exact in chosen:
                            refresh()
                            if exact:
                                request['transactionId'] = next(k for k,r in chosen[exact].items() if r['tag']==('MOE3PAY1' if exact[1]=='Award' else CLOSE[exact[1]]))
                            require(request['transactionId'] in selected and self.f.fleet(synced=True)==point,
                                    'anchor not selected or parent moved')
                            return request
                if time.monotonic() >= until:
                    raise TimeoutError('missing required worker or complete native template on exact paid edge')
                time.sleep(.05)

        child, req = advance_pass(self.f,directory,path,before,proposal=checked,tick=tick,guard=check,
                                  **({'source':self.source} if self.source is not None else {}))
        if self.expected_clock is not None:
            require(req and child['parent'] == before['sink']
                    and (child['blue'], child['daa']) == self.expected_clock, 'different selected paid edge')
        if req:
            result = self.f.inclusion(before,child,req)
            rows = {r['transactionId']:r for r in req['transactions']}
            chosen = covered(rows,result['included'])
            require(not exact or exact in chosen, 'missing mandatory paid close')
            for k in result['included']:
                inputs = rows[k]['inputs']
                require(self.spent.isdisjoint(inputs), 'repeated selected input')
                self.spent.update(inputs)
            if chosen:
                self.pending[child['sink']] = (deepcopy(child),deepcopy(result),tuple(chosen))
                for key,members in chosen.items():
                    n,purpose = key
                    c = self.cuts[n]
                    if purpose=='Award':
                        require(self.source is not None and self.source.generation==n, 'unbound award')
                        c.funded = self.source
                        self.source = None
                    c.attempted.add(purpose)
                    edges = c.award_edges if purpose=='Award' else c.edges
                    edges[child['sink']] = purpose,members,deepcopy(child),candidates[key][2]
        else:
            require(not exact, 'empty mandatory paid edge')
        return child,req

    def accepted(self, block, child, result):
        try:
            self.guard()
            self._accepted(block,child,result)
        except Exception:
            self.failed = True
            raise

    def _accepted(self, block, child, result):
        sink = block['sink']
        require(sink == result['includedBlock'] == child['parent'] and sink not in self.settled and sink not in self.award_blocks,
                'different or repeated direct receipt')
        if sink not in self.pending:
            require(self.archive.keys().isdisjoint(result['included']), 'untracked paid receipt')
            return
        original, inclusion, keys = self.pending[sink]
        require(block==original and all(result[k]==v for k,v in inclusion.items())
                and child['blue']>block['blue'] and child['daa']>=block['daa'] and self.f.fleet(synced=True)==child,
                'changed paid inclusion, child or peer count')
        rows = {r['transactionId']:r for r in result['transactions']}
        require(len(rows)==len(result['transactions']) and set(result['included']) <= rows.keys(),
                'duplicate or missing receipt row')
        isolated = {}
        for key in keys:
            n,purpose = key
            edges = self.cuts[n].award_edges if purpose=='Award' else self.cuts[n].edges
            members = edges[sink][1]
            ids = [k for k in result['included'] if k in members]
            require(set(ids)==members.keys() and all(rows[k]['state']=='Accepted'
                    and rows[k]['signedHash']==members[k]['signedHash']==rows[k]['receipt']['signedHash']
                    and rows[k]['receipt']['transactionId']==k and rows[k]['receipt']['parent']==sink
                    and rows[k]['receipt']['sources']==[sink]
                    and rows[k]['receipt']['acceptingBlock']==child['sink']
                    and rows[k]['receipt']['acceptingDaa']==child['daa'] for k in ids), 'unconfirmed paid group')
            isolated[key] = dict(result,included=ids,notIncluded=[],transactions=[rows[k] for k in ids])
        # An ambiguous external reconciliation is terminal. Never retry a partial commit.
        target = self.award_blocks if any(purpose=='Award' for _,purpose in isolated) else self.settled
        target.add(sink)
        for (n,purpose),receipt in isolated.items():
            require(self.jobs[n].reconcile(deepcopy(block),deepcopy(child),deepcopy(receipt)) is True,
                    'unreconciled paid accounting')
            self.cuts[n].accepted(receipt,child)
            if purpose=='Award':
                require(n not in self.awards, 'repeated award')
                self.awards[n]=self.cuts[n].funded.reconcile(block,child,receipt)
        del self.pending[sink]
        # A reconciled receipt is historical evidence only. Keep running the
        # other workers and preserve all obligations and reorg checks.
        for n, purpose in isolated:
            cut = self.cuts[n]
            if purpose != 'Final' or self.first_final_receipt is not None:
                continue
            require(cut.complete and isinstance(cut.job_ref, bytes) and len(cut.job_ref) == 232,
                    'incomplete paid receipt or missing claim')
            self.first_final_receipt = dict(
                generation=n, claim=cut.job_ref[:64].hex(), assignment=cut.assignment,
                includedBlock=sink, acceptingBlock=child['sink'], acceptingDaa=child['daa'],
                matchingSyncedPeers=8, stages={v[0]: b for b,v in cut.edges.items()},
                scope='isolatedSelectedReceipt', publicFinalVerified=False)


class PairCuts(_SelectedCuts):
    """Existing two-Job contract. A truncated pair must never become a single Job."""
    def __init__(self, fleet, jobs):
        first, second = jobs
        require(first is not second and uint(first.generation) and first.generation > 0
                and uint(second.generation) and second.generation == first.generation+1
                and first.started == second.started and 0 < first.started <= time.monotonic(),
                'expected two independent consecutive workers in one session')
        super().__init__(fleet, (first, second))


class SingleJobCuts(_SelectedCuts):
    """Receipt path for a separately reserved Job. No successor handle is accepted."""
    def __init__(self, fleet, job):
        require(uint(job.generation) and job.generation > 0 and 0 < job.started <= time.monotonic(),
                'missing original single-Job authority')
        super().__init__(fleet, (job,))
        self.waits = {}

    def observe_certificate(self, body, receipt, child):
        """Called after the selected history observer has checked the release batch."""
        from testnet12_tb1_trial_rounds import accepted_records
        cut, = self.cuts.values()
        for tag, record in accepted_records(body, receipt, child, self.f.transaction):
            if tag not in ('TB1CRT01', 'TB1PCF01'):
                continue
            prior, purpose = ('EXEC','Original') if tag == 'TB1CRT01' else ('PANEL','G14')
            raw = bytes.fromhex(record['payload'])
            require(len(raw)==136 and raw[:8]==tag.encode('ascii'), 'invalid worker certificate')
            edge = cut.edges.get(raw[8:72].hex())
            if edge is None or edge[0] != prior:
                continue
            require(prior in cut.done and purpose not in cut.attempted and purpose not in self.waits,
                    'unreconciled or repeated worker certificate')
            self.waits[purpose] = min(self.end, time.monotonic()+WORKER_SECONDS)

    def worker_window(self, options, before, rounds):
        for n, purpose in options:
            if purpose == 'Final' and 'G14' in self.cuts[n].done:
                self.waits.setdefault(purpose, min(self.end, time.monotonic()+WORKER_SECONDS))
            if purpose in self.waits:
                return purpose, self.waits[purpose]
            # The original first assignment has fixed, unsplit publication
            # windows. Never infer these clocks for a successor or another plan.
            if not getattr(self,'initial_window',False) or purpose not in ('Original','G14'):
                continue
            # An included service may still need its direct accepting child.
            # Never withhold that child, even on the last publication edge.
            if before['transactions'] != 1:
                continue
            prior = 'EXEC' if purpose == 'Original' else 'PANEL'
            cut = self.cuts[n]
            close, = [edge[2] for edge in cut.edges.values() if edge[0] == prior]
            table = rounds.proposal['rounds'][prior]
            require(n == 1 and rounds.predecessor is None and rounds.generation['assignment']==cut.assignment
                    and close['blue']==table['vssAndFreezeBlue'][5]
                    and prior in cut.done, 'different initial publication close')
            # short_freeze.rs::depth_reached and funding/publication_clock.rs.
            # Waiting only paces the private driver. The native holder and
            # validator still check ancestry, votes, fees and candidate clocks.
            require(before['virtual'] < table['deadlineExclusiveDaa'], 'initial publication expired')
            if (before['blue'] >= close['blue']+3 and before['daa'] >= close['daa']+1
                    and before['daa'] >= table['releaseFromDaa']):
                phase = prior+' publication'
                end = self.waits.setdefault(phase, min(self.end, time.monotonic()+WORKER_SECONDS))
                return phase, end
        return None


class PaidSession:
    """Hold the original session budget while waiting for the actual first authority."""
    def __init__(self, fleet, supervisor):
        self.f = fleet
        self.owner = supervisor
        self.first = supervisor.generation
        from testnet12_tb1_edge_worker.first_window import enabled
        from testnet12_tb1_edge_worker.scope import layout
        self.shape = layout(getattr(supervisor,'plan',{}))
        self.initial_window = enabled(getattr(supervisor,'plan',{}))
        require(not self.initial_window or self.first==1, 'initial observation moved')
        self.started = supervisor.started
        require(uint(self.first) and self.first > 0 and 0 < self.started <= time.monotonic(), 'invalid paid start')
        self.pair = None
        self.sealed = False

    @property
    def complete(self):
        return not self.sealed and self.pair is not None and self.pair.complete

    def guard(self):
        require(not self.sealed and self.started == self.owner.started and self.first == self.owner.generation
                and time.monotonic() < self.started + DRIVE_SECONDS, 'expired or changed paid start')
        require(self.owner.guard() is True, 'shared supervisor refused')

    def _attach_jobs(self, observer):
        jobs = tuple(observer.jobs)
        require(len(jobs)==2 and jobs[0].generation == self.first and jobs[0].started == self.started,
                'changed view, session budget or worker binding')
        return PairCuts(self.f,jobs)

    def _bind(self, rounds, point):
        current = rounds.generation
        require(rounds.point == point and self.f.fleet(synced=True) == point
                and rounds.committee['currentGeneration'] == current and rounds.committee['selectedTip'] == point['sink']
                and rounds.committee['selectedTipBlueScore'] == point['blue'] and rounds.committee['nowDaa'] == point['daa']
                and current['keysRegistered']==4 and current['stage']=='AwaitingRoleFreeze'
                and current['signingAuthorized'] is False and digest64(current['assignment'])
                and digest64(current['authority']) and current['authority'] != current['assignment']
                and digest64(current['startBlock']), 'first paid generation lacks its direct accepting child')
        plan = rounds.proposal['rounds']['EXEC']
        window = current['execWindow']
        require((window['jointReadyBlock'] is None or (self.initial_window and
                 (window['jointReadyBlock']==point['sink'] or window['jointReadyBlock']==point['parent']==rounds.joint_block))) and window['freezeBlue'] == plan['vssAndFreezeBlue'][5]
                and (getattr(self.f,'edge_current',None) == current or point['blue'] < window['freezeBlue'])
                and point['virtual'] < window['releaseFromDaa'] == plan['releaseFromDaa'],
                'first paid EXEC cut already missed or changed')
        if not self.owner.at_cut(rounds,deepcopy(point)):
            return
        pinned = deepcopy(current)
        observer = self.owner.bind(rounds,deepcopy(point))
        self.guard()
        require(self.f.fleet(synced=True)==point and rounds.generation == pinned,
                'changed view, session budget or worker binding')
        self.pair = self._attach_jobs(observer)
        self.pair.cuts[self.first].assignment = pinned['assignment']
        if self.initial_window:
            self.pair.initial_window = True

    def advance(self, directory, path, before, *, rounds, proposal, tick, guard):
        try:
            self.guard()
            if self.pair is None:
                n = rounds.generation['generation']
                require(n <= self.first, 'missed initial authorized generation')
                if hasattr(self.owner,'first_child'):
                    require(n==self.first and rounds.predecessor is None, 'lost the accepted generation')
                if n == self.first and rounds.predecessor is None:
                    self._bind(rounds,before)
            def checked():
                guard()
                self.guard()
            if self.pair is None:
                return advance_pass(self.f,directory,path,before,proposal=proposal,tick=tick,guard=checked)
            return self.pair.advance(directory,path,before,rounds=rounds,proposal=proposal,tick=tick,guard=checked)
        except Exception:
            self.sealed = True
            raise

    def accepted(self, block, child, result):
        if self.pair is not None:
            self.pair.accepted(block,child,result)


class SingleJobSession(PaidSession):
    """Explicit one-Job observation. It cannot consume an existing pair mandate."""
    def __init__(self, fleet, supervisor):
        super().__init__(fleet, supervisor)
        require(len(supervisor.plan['jobs']) == 1 and supervisor.plan['jobs'][0]['slot'] == 0,
                'expected a separately authorized first Job')

    def _attach_jobs(self, observer):
        job, = observer.jobs
        require(job.generation == self.first and job.started == self.started,
                'changed single-Job generation or session budget')
        return SingleJobCuts(self.f, job)
