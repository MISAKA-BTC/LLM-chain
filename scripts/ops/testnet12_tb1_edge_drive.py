"""One isolated, single-writer drive after the eight verified resident approvals.

The caller owns progress.lock, node lifetimes and the original wall/fee guard.
It supplies the existing guarded setup, heartbeat tick and paid follow-up observer.
No signing authority or new timer is created here.
"""
import os
import time
from copy import deepcopy
from testnet12_tb1_exchange_inventory import ExchangeObservation

from paid_devnet_resume import read_view
from testnet12_mad2_payments import canonical, retained
from testnet12_public_fence_preflight import require, uint
from testnet12_tb1_edge_booking import point as outpoint
from testnet12_tb1_edge_session import SuccessorSession
from testnet12_tb1_isolated_holders import PLAN_START, PLAN_LEN
from testnet12_tb1_trial_fleet import PendingPropagation, check_generation_clock, reviewed
from testnet12_tb1_trial_pair import PaidSession, SingleJobSession
from testnet12_tb1_trial_pass import advance_pass, PROPAGATION_SECONDS
from testnet12_tb1_trial_rounds import RoundCapture
import testnet12_tb1_trial_progress as progress

SETUP = {'WALLET01', 'MODEL001'}


def verify_template(template, point, requested, selected_clock=None):
    """Permit only an independently observed set of complete signed originals."""
    block = template['block']
    header = block['header']
    require(template['isSynced'] is True and header['parentsByLevel'][0] == [point['sink']]
            and uint(header['blueScore']) and header['blueScore'] > point['blue']
            and uint(header['daaScore']) and header['daaScore'] == point['virtual'],
            'wrong selected parent or candidate clock')
    if selected_clock is not None:
        require(selected_clock == (header['blueScore'], header['daaScore']), 'different paid candidate')
    body = block['transactions'][1:]
    selected = {progress.carrier.transaction_hash(tx,identifier=True):progress.carrier.transaction_hash(tx)
                for tx in body}
    expected = {r['transactionId']:r['signedHash'] for r in requested}
    require(len(expected)==len(requested) and len(selected)==len(body)
            and all(expected.get(k)==v for k,v in selected.items()), 'unreviewed template witness')
    return selected


def check_index(index, treasury, balances):
    """Only the eight residents and treasury use these nine addresses."""
    owners = balances.owners
    source = {balances.source_key} if balances.source_key else set()
    require(source.isdisjoint(owners) and source.isdisjoint(treasury),'source reused for payment')
    require(len(owners)==128 and owners.keys().isdisjoint(treasury)
            and index.keys()==owners.keys() | treasury.keys() | source, 'unexpected indexed coins')
    for key,coin in index.items():
        value = coin['utxoEntry']
        require(value['isCoinbase'] is False and uint(value['amount']) and value['amount']>0,
                'invalid indexed duty or treasury output')
        if key in owners or key in source:
            require((value['amount'],value['scriptPublicKey'])==balances.unspent[key],
                    'different confirmed resident change')
        else:
            expected = treasury[key]
            require(coin['address']==expected['address'] and all(value[k]==expected['utxoEntry'][k]
                    for k in ('amount','scriptPublicKey','isCoinbase')), 'different setup change')


def indexed(entries):
    coins = [c for c in entries if c['utxoEntry']['isCoinbase'] is False]
    result = {outpoint(c['outpoint']):c for c in coins}
    require(len(coins)==len(result),'duplicate indexed output')
    return result


class ReadyEvidence:
    """Diagnostic upper bound from child receipts. Never grants a permit or signs."""
    def __init__(self):
        self.groups = {}
        self.waited = set()
        self.reported = set()

    def accept(self, block, receipt):
        require(receipt['matchingSyncedPeers'] == 8 and
                receipt['includedBlock'] == block['header']['hash'], 'foreign Ready receipts')
        accepted = {(r['transactionId'],r['signedHash']) for r in receipt['transactions']
                    if r['state']=='Accepted' and r.get('receipt')}
        for tx in block['transactions'][1:]:
            data = progress.carrier.raw(tx['payload'])
            if data[:8] != b'TB1RDY03':
                continue
            require(progress.is_ready(tx), 'invalid Ready body')
            key = (progress.carrier.transaction_hash(tx,identifier=True),progress.carrier.transaction_hash(tx))
            if key not in accepted:
                continue
            dealer, holder = (int.from_bytes(data[i:i+4],'big') for i in (76,80))
            require(max(dealer,holder)<4,'invalid Ready slot')
            scope = data[12:76].hex(),data[148:212].hex()
            by_root = self.groups.setdefault(scope,[{} for _ in range(4)])[dealer]
            root = data[84:148].hex()
            by_root[root] = by_root.get(root,0) | (1<<holder)

    def counts(self, scope):
        return [max((mask.bit_count() for mask in row.values()),default=0)
                for row in self.groups.get(scope,[{} for _ in range(4)])]

    def inspect(self, point, observed, directory):
        if observed is None or observed[0]!=point['sink']:
            return False
        _,assignment,lane = observed
        end,cut = lane['phases'][3:5]
        if end is None:
            return False
        scope = lane['round'],end['block']
        counts = self.counts(scope)
        possible = sum(n>=3 for n in counts)
        if cut is not None:
            if scope not in self.reported:
                retained(directory/f"role-ready-{lane['round']}.json",canonical(dict(
                    assignment=assignment,round=lane['round'],end=end,cut=cut,
                    observedParent=point['sink'],holdersByDealer=counts,
                    possibleDealers=possible,signingAuthorized=False)))
                self.reported.add(scope)
            return False
        # Give lagging originals one bounded opportunity after a partial
        # receipt. Never delay a pending carrier, repeat a wait or move a cut.
        if not any(counts) or possible>=3 or scope in self.waited:
            return False
        self.waited.add(scope)
        return True


class EdgeDrive:
    def __init__(self, root, fleet, guard, *, funded_sha256, duties_sha256, observed):
        self.root,self.fleet,self.guard = root,fleet,guard
        self.path = root/'runtime'/'drive'
        self.permit = root/'run'/'heartbeat-permit.json'
        self.guard()
        self.path.mkdir(mode=0o700)
        self.session = SuccessorSession(root,fleet,guard,funded_sha256=funded_sha256,duties_sha256=duties_sha256)
        self.balances = self.session.balances
        self.cfg = progress.document(root/'start.json')
        self.key = self.session.manifest[PLAN_START:PLAN_START+PLAN_LEN].hex()
        self.pending = self.cuts = self.horizon = None
        self.failed = self.seventh = self.finished = False
        self.steps = 0
        self.ready_evidence = ReadyEvidence()
        self.exchange = ExchangeObservation(root,lambda name,row: retained(self.path/name,canonical(row)))
        self.exchange_until = 0
        plan = progress.document(root/'funded-plan.json')
        start = observed['row']
        require(start == progress.document(root/'standby/accepted-7.json')['child']
                and start['transactions']==1 and observed['peers']==list(fleet.ids)
                and fleet.fleet(synced=True)==start and observed['epochs']==list(fleet.epochs)==[0]*8,
                'changed handoff')
        view = self.committee(start)
        require(view==observed['view'] and view['currentGeneration']['generation']==1, 'different opening')
        coins = indexed(observed['coins'])
        self.treasury = {k:v for k,v in coins.items() if k not in self.balances.owners and k != self.balances.source_key}
        check_index(coins,self.treasury,self.balances)
        self.rounds = RoundCapture(fleet,self.path,self.session.manifest,plan['proposal'],start,view,
                                   successor_session=self.session)
        self.check_money(start)

    def committee(self, point):
        views = self.fleet._all(lambda p:read_view(p,'tb1-committee',self.key))
        require(len(views)==8 and all(canonical(v)==canonical(views[0]) for v in views)
                and self.fleet.fleet(synced=True)==point and views[0]['selectedTip']==point['sink']
                and views[0]['initialRecovery']['state']=='authorized', 'different isolated committee')
        return views[0]

    def check_money(self, point):
        require(point['transactions']==1 and self.pending is None, 'unresolved treasury receipt')
        def check(peer):
            entries = peer.call('getUtxosByAddresses',dict(addresses=self.cfg['addresses']))['entries']
            index = indexed(entries)
            check_index(index,self.treasury,self.balances)
            return canonical(index)
        rows = self.fleet._all(check)
        require(len(rows)==8 and rows.count(rows[0])==8 and self.fleet.fleet(synced=True)==point,
                'different eight-peer indexed balances')

    def proposal(self, point, *, paid=False):
        f = self.fleet
        wait_until = None
        observed = getattr(f,'role_observation',None)
        if observed and observed[0]==point['sink']:
            def pending():
                require(not os.path.lexists(self.permit) and f.fleet(synced=True)==point,
                        'changed parent during material exchange')
                try:
                    return f.pending(point) is not None
                except PendingPropagation:
                    return True
            until = self.exchange_until if self.pending is None and not paid else 0
            self.exchange.observe(observed,point,until,clock=time.monotonic,sleep=time.sleep,
                                  guard=self.guard,pending=pending)
        if observed and observed[2]['phases'][4] is not None:
            self.ready_evidence.inspect(point, observed, self.path)
        for _ in range(40):
            self.guard()
            try:
                batch = f.pending(point)
            except PendingPropagation:
                time.sleep(.25)
                continue
            lane = self.prep.lane if self.cuts is None else None
            if getattr(self, 'delivery_only', False):
                require(batch is None, 'new carrier during service delivery')
            if not batch:
                if not paid and self.pending is None and self.ready_evidence.inspect(point, observed, self.path):
                    wait_until = time.monotonic()+PROPAGATION_SECONDS
                if wait_until is not None and time.monotonic()<wait_until:
                    require(not os.path.lexists(self.permit) and f.fleet(synced=True)==point,
                            'changed parent during Ready observation')
                    time.sleep(.35)
                    continue
                if lane and lane.active and lane.active['block'] is None:
                    time.sleep(.25)
                    continue
                return (None,{}) if paid else None
            samples = []
            try:
                batch = collect(f,point,batch,self.guard,lambda:os.path.lexists(self.permit),samples=samples)
            finally:
                if samples:
                    retained(self.path/f"arrival-{point['blue']}-{time.monotonic_ns()}.json",
                             canonical(dict(parent=point['sink'],samples=samples,signingAuthorized=False)))
            pool = f.peers[0].call('getMempoolEntries',dict(includeOrphanPool=True,filterTransactionPool=False))
            txs = {x['transaction']['verboseData']['transactionId']:x['transaction']
                   for x in pool['mempoolEntries'] if progress.non_orphan(x)}
            rows = batch['transactions']
            if set(txs)!={x['transactionId'] for x in rows}:
                time.sleep(.25)
                continue
            for row in rows:
                tx = txs[row['transactionId']]
                require(reviewed(tx,f.transaction)==row, 'different pool original')
                self.balances.inspect(tx,row)
            template = f.peers[0].call('getBlockTemplate',dict(payAddress=self.cfg['heartbeatAddress'],extraData=[]))
            pair = self.cuts.pair if self.cuts else None
            selected = verify_template(template,point,rows,pair.expected_clock if pair else None)
            if not selected:
                time.sleep(.25)
                continue
            if lane:
                lane.template(point,batch,template['block']['transactions'][1:])
            self.balances.prepare([txs[tid] for tid in selected],f.transaction)
            require(f.fleet(synced=True)==point, 'changed candidate parent')
            batch['transactionId'] = next(iter(selected))
            return (batch,selected) if paid else batch
        raise TimeoutError('missing complete selected template')

    def record(self, before, child, request):
        got = self.fleet.inclusion(before,child,request)
        body = progress.block(self.fleet.peers[0],child['sink'],True)
        txs = body['transactions'][1:]
        details = [self.balances.inspect(tx,reviewed(tx,self.fleet.transaction)) for tx in txs]
        retained(self.path/f"body-{child['blue']}.json",
                 canonical(dict(selected=child,inclusion=got,details=details,block=body)))
        staged = None
        if any(r['tag'] in SETUP for r in details):
            require(self.cuts is None and self.pending is None and all(r['tag'] in SETUP for r in details),
                    'mixed setup and duty payments')
            staged = deepcopy(self.treasury)
            self.prep.carried(child,body,staged)
        elif self.cuts is None:
            for tx,item in zip(txs,details,strict=True):
                if 'sponsor' not in item:
                    self.prep.originals.confirm(tx,item,self.rounds.generation['assignment'])
        return before,child,request,staged

    def step(self, tick):
        """Advance one parent. A failed pass cannot issue another permit."""
        require(not self.failed and not self.finished,'closed drive')
        self.failed = True
        started_ns = time.monotonic_ns()
        self.guard()
        previous = self.pending
        old = self.rounds.point
        check_generation_clock(old,self.rounds.committee)
        require((previous is not None)==(old['transactions']>1)
                and (previous is None or previous[1]==old), 'pending carrier mismatch')
        args = dict(proposal=self.proposal,tick=tick,guard=self.guard)
        advance_ns = time.monotonic_ns()
        if self.cuts is None:
            child,request = advance_pass(self.fleet,self.path,self.permit,old,**args)
        else:
            child,request = self.cuts.advance(self.path,self.permit,old,rounds=self.rounds,**args)
        record_ns = time.monotonic_ns()
        require(child['parent']==old['sink'] and (child['transactions']>1)==bool(request),
                'untracked carrier')
        following = self.record(old,child,request) if request else None
        receipt_ns = time.monotonic_ns()
        receipt = None
        if previous:
            receipt = self.fleet.receipts(*previous[:3],child)
            if any(row['tag']=='TB1RDY03' for row in previous[2].get('transactions',())):
                body = progress.document(self.path/f"body-{old['blue']}.json")
                self.ready_evidence.accept(body['block'],receipt)
            retained(self.path/f"receipts-{old['blue']}.json",canonical(receipt))
        committee_ns = time.monotonic_ns()
        view = self.committee(child)
        number = self.rounds.generation['generation']
        self.rounds.observe(child,view,receipt)
        current = view['currentGeneration']['generation']
        require(current in (number,number+1) and current<=7,'unexpected successor')
        follow_ns = time.monotonic_ns()
        self.pending = following
        if self.cuts is not None:
            if previous:
                self.cuts.accepted(old,child,receipt)
                pair = self.cuts.pair
                if pair is not None and getattr(self.fleet,'source_turns',False) is True:
                    from testnet12_tb1_award_accounting import final_cut
                    for job in pair.jobs.values():
                        if job.done.get('Final') == old['sink']:
                            claim = job.job_ref[:64].hex()
                            baseline = final_cut(self.fleet, child, claim)
                            retained(self.path/f'pre-award-{claim}.json', canonical(baseline))
                            job.pre_award = baseline
                observed = pair.first_final_receipt if pair is not None else None
                if observed and observed['acceptingBlock'] == child['sink']:
                    retained(self.path/'first-final-receipt.json',canonical(
                        dict(observed, genesis=self.fleet.after['genesis'])))
                    from testnet12_tb1_producer_snapshot import observe
                    retained(self.path/'first-final-producers.json', canonical(observe(self.fleet,child)))
            if not self.horizon.observe(old,child,receipt):
                self.incomplete = True
            elif previous and isinstance(self.cuts, SingleJobSession) and not self.incomplete:
                from testnet12_tb1_edge_worker.receipts import capture
                capture(self.path,self.cuts,old,child,receipt)
                if pair is not None and any(r['tag'] in ('TB1CRT01','TB1PCF01')
                                             for r in previous[2].get('transactions',())):
                    body = progress.document(self.path/f"body-{old['blue']}.json")
                    require(body['selected']==old, 'changed service parent')
                    pair.observe_certificate(body,receipt,child)
        elif previous and previous[3] is not None:
            active = self.prep.lane.active
            require(active and active['block']==old and not following,'setup requires quiet acceptance')
            ready = self.prep.accept(child,receipt)
            self.treasury = previous[3]
            self.check_money(child)
            if ready:
                self.attach(child)
        if not following and (number!=current or current==7):
            self.check_money(child)
        # paid_transition.predecessor rechecks every selected child from
        # the first paid opening through bind, including empty carriers.
        waiting = self.cuts is not None and current == self.cuts.first and self.cuts.pair is None
        award_path = (isinstance(self.cuts,SingleJobSession) and getattr(self.fleet,'source_turns',False)
                      and getattr(self.cuts,'award_start',None) is not None)
        finish_ns = time.monotonic_ns()
        if waiting or previous or following or number!=current or self.steps%20==0 or award_path:
            retained(self.path/f"view-{child['blue']}.json",canonical(dict(row=child,view=view)))
        self.guard()
        report = getattr(self, 'pace_report', None)
        if report is not None:
            report.completed_step(bool(request), bool(previous), (
                started_ns, advance_ns, record_ns, receipt_ns, committee_ns,
                follow_ns, finish_ns, time.monotonic_ns()))
        self.steps += 1
        self.failed = False

    def run(self, *, prep, stack, tick, pace, room, deadline, outer_guard, horizon_factory):
        """Use a caller-owned ExitStack and the original monotonic session deadline."""
        require(not hasattr(self,'prep') and prep.role_owners is self.balances.owners,
                'drive reused or detached role sources')
        self.prep = prep
        self.incomplete = False
        def attach(point):
            if getattr(self.fleet,'source_turns',False) is True and not hasattr(self,'first_parent'):
                context = self.paired_parent.attach(point,prep)
            else:
                context = prep.attach(point)
            runtime,self.finish,self.result = stack.enter_context(context)
            owner = runtime.owner
            owner.install_guard(outer_guard)
            owner.protect_role(self.balances.owners)
            # Single-Job inspection is explicit. Never infer authority by
            # shortening a pair plan or dropping an unavailable second worker.
            session_type = SingleJobSession if getattr(owner, 'single_job', False) is True else PaidSession
            self.cuts = session_type(self.fleet,owner)
            self.horizon = horizon_factory(rt=runtime,session=self.cuts,rounds=self.rounds)
        self.attach = attach
        while True:
            self.guard()
            require(time.monotonic()<deadline,'expired session')
            point = self.rounds.point
            generation = self.rounds.generation['generation']
            report = getattr(self, 'pace_report', None)
            if report is not None:
                report.sample(point, generation, self.steps, time.monotonic(),
                              terminal=generation==7 and self.pending is None and not self.seventh)
            single = isinstance(self.cuts, SingleJobSession)
            if self.cuts and (single or self.cuts.initial_window is True):
                from testnet12_tb1_edge_worker.scope import ONE, FIRST_TURNS
                pair = self.cuts.pair
                after_final = single and FIRST_TURNS and pair and pair.first_final_receipt
                if after_final:
                    from testnet12_tb1_first_award import check_turn
                    check_turn(self.cuts,point,generation)
                elif self.cuts.initial_window:
                    last = self.cuts.owner.plan['jobs'][0]['watchWindow']['latestPossibleFinalDaa'] if (
                        single and self.cuts.shape == ONE) else 292
                    require(generation==1 and point['daa']<=last+1,'initial cycle exhausted')
                if (pair and pair.first_final_receipt and self.pending is None
                        and (not after_final or self.cuts.complete)):
                    require(not self.incomplete and self.horizon.status(0).status=='receipt-clock-fits'
                            and pair.first_final_receipt['generation']==(self.cuts.first if single else generation),
                            'unverified first cycle')
                    if single:
                        require(self.cuts.complete, 'incomplete single-Job receipts')
                    else:
                        require(self.horizon.status(1).status=='unregistered','unexpected paired obligation')
                    if after_final:
                        self.delivery_clock = tick, pace, deadline
                    self.finish(self.cuts,point,self.rounds.committee)
                    self.finished = True
                    return self.result
            if generation==7 and self.pending is None:
                if not self.seventh:
                    retained(self.path/'seventh.json',canonical(self.rounds.committee))
                    self.seventh = True
                if self.cuts and self.cuts.complete:
                    require(not self.incomplete and self.horizon.receipts_complete(),
                            'incomplete paid receipt evidence')
                    if getattr(self.fleet,'source_turns',False) is True:
                        from testnet12_tb1_trial_source import finish_pair
                        finish_pair(self.cuts,self.path,point)
                    self.finish(self.cuts,point,self.rounds.committee)
                    self.finished = True
                    return self.result
            check_generation_clock(point,self.rounds.committee)
            if generation<=6:
                pace.before(self.rounds,point,self.pending[:3] if self.pending else None,self.guard,deadline)
            if self.cuts is None:
                require(generation==1,'missed first setup generation')
                if prep.lane.active is None and self.pending is None and prep.lane.review_ready(point) and room(point,self.rounds):
                    try:
                        empty = self.fleet.pending(point) is None
                    except PendingPropagation:
                        empty = False
                    if empty:
                        prep.issue(point)
            self.exchange_until = pace.opening_limit(generation) if generation<=6 else 0
            self.step(tick)


def collect(fleet, point, batch, guard, permit_present, clock=time.monotonic, sleep=time.sleep, *, samples=None):
    initial=batch["transactions"]
    if not any(r["tag"]=="TB1RDY03" for r in initial) or permit_present():
        return batch
    # Stop admitting new originals at 9s. A complete snapshot observed
    # before that boundary may finish its quiet check on the same parent.
    first=changed=clock()
    cutoff=first+9
    quiet=3.5
    complete=False
    known={r["transactionId"]:deepcopy(r) for r in initial}
    if len(known)!=len(initial):
        raise ValueError("duplicate Ready original")
    while True:
        guard()
        if permit_present() or fleet.fleet(synced=True)!=point:
            raise ValueError("changed parent or outstanding permit")
        start=clock()
        seen,_,hub=fleet._observed()
        now=clock()
        if samples is not None:
            samples.append(dict(elapsedMs=int((now-first)*1000),readMs=int((now-start)*1000),
                                seen=len(seen),hub=len(hub),growth=len(seen)-len(known)))
        if now>=cutoff+quiet or (now>=cutoff and (not complete or known!=seen or set(known)!=hub)):
            raise TimeoutError("unstable Ready arrivals before permit")
        if any(seen.get(k)!=v for k,v in known.items()):
            raise ValueError("missing or changed Ready original")
        if len(seen)>len(known):
            changed=now
            known=deepcopy(seen)
        # A quiet period is pacing only. Do not assume 16 signatures or count
        # the batch as eligible. Re-run the full ordinary proposal checks.
        complete=set(known)==hub
        if complete and now-changed>=quiet:
            current=fleet.pending(point,anchor=batch["transactionId"])
            if current is None or current!=dict(batch,transactions=[known[k] for k in sorted(known)]):
                raise ValueError("changed final Ready snapshot")
            guard()
            if permit_present() or fleet.fleet(synced=True)!=point:
                raise ValueError("lost original Ready parent")
            return current
        sleep(.2)
