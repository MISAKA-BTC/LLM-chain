"""Open the registered T12 8K artifact on the paid peers and measure an ordinary non-base lead."""
import json
import os
from pathlib import Path
import tempfile
import time

from paid_mature_checkpoint import digest
from palw_devnet_live import native_view
from palw_devnet_reorg import agreed
from protected_claim_observation import block_read, hash64, require

CLASS = 'ebf44d0aa09ff7d1310a7855ab4005c275cdce557e32c269b0f3a984ea80ca73ad1ea0c9b1c0539c8ae04abb5fe24399e67e05bb0895a3dee82253e772246d01'
ROOT = '88096dc177826d880c1c5fca4ec93cffe5ab51af108ed169a8e03cd4726308f91263f79f81904b043327bfa277e3558b1656f14259f6dd33603a9f91871aae20'
SHA256 = 'b73600cfeef3f54fd6e9f6a831c504588aa3b20ea2506ae824799206201e8ac8'


class OrdinaryWork:
    def __init__(self, paid, seats):
        self.paid = paid
        self.path = Path(paid.job['ordinary_8k_artifact']).resolve(strict=True)
        require(self.path.stat().st_size == 1_799_359_436 and digest(self.path) == SHA256,
                '8K artifact differs from registered fleet image')
        self.seat = seats[6]
        self.preparation = paid.job.get('ordinary_8k_prepare_blocks', 32)
        self.seconds = paid.job.get('ordinary_8k_turn_seconds', 120)
        require(type(self.preparation) is int and 0 <= self.preparation <= paid.job['max_blocks']
                and type(self.seconds) is int and 0 < self.seconds <= paid.job['timeout'], 'invalid 8K preparation budget')
        self.report = paid.work / 'ordinary-8k.jsonl'
        self.initial = None
        self.first_claim = None
        self.last_sample = None
        self.claim_phases = {}
        self.producer_checked = False

    def record(self, kind, **fields):
        with self.report.open('a') as out:
            print(json.dumps(dict(event=kind, **fields), separators=(',', ':')), file=out)

    def observe(self, client, tip):
        cl, = [r for r in client.call('getPalwClasses')['classes'] if r['classId'] == CLASS]
        registry = client.call('getPalwModelRegistry')
        row, = [r for r in registry['classes'] if r['classId'] == CLASS]
        bond, index = self.seat['bond'].split(':')
        facts = client.call('getPalwProducerFacts', dict(classId=CLASS, bondTransactionId=bond, bondIndex=int(index), withBond=True))
        require(cl['artifactRoot'] == row['artifactRoot'] == facts['artifactRoot'] == ROOT and cl['registeredDaa'] == 0
                and not cl['isBaseClass'] and facts['available'] and facts['bondKnown'] and facts['chainPoint'] == tip,
                '8K producer facts do not open the requested source, genesis class and bond')
        assignment = native_view(client, 'capital-assignment', self.seat['bond'])
        allocation = native_view(client, 'model-allocation')
        require(allocation['tipBlock'] == tip, 'capital view moved')
        model = next((r for r in allocation['models'] if r['model'] == CLASS), None)
        if allocation['truncated'] and not model:
            detail = native_view(client, 'model-allocation', CLASS, optional=True)
            if detail:
                require(detail['tipBlock'] == tip, 'allocation detail moved')
                model = next((r for r in detail['models'] if r['model'] == CLASS), None)
        epoch = allocation['epoch']
        bootstrap = epoch is None or int(epoch['sumA']) == 0
        units = model['availableBlockUnits'] if model else None
        next_epoch = allocation['nextAllocationEpochDaa']
        rolling = next_epoch is not None and facts['daaScore'] >= next_epoch
        enough = bootstrap or rolling or (model is not None and (units is None or int(units) >= allocation['blockUnitsPerBlock']))
        fresh = sorted(f"{r['bondTxid']}:{r['bondIndex']}" for r in registry['readiness']
                       if r['classId'] == CLASS and r['fresh'] and not r['notReadyReason'])
        # This permits a bounded producer turn. The native verdict applies the active
        # epoch policy; registry seats and historical budget counters are diagnostics.
        admitted = not facts['notReadyReason'] and enough
        return dict(tip=tip, daa=facts['daaScore'], classId=CLASS, artifactRoot=ROOT, artifactSha256=SHA256,
                    heldClass=cl['held'], lifecycle=row['state'], readySeats=row['readySeatsNow'],
                    reason=facts['notReadyReason'], registryReason=row['reason'], requiredSeats=row['requiredReadySeats'],
                    freshSeats=fresh, epochUsed=facts['epochProducedBlocks'], epochBudget=facts['epochBudgetBlocks'],
                    bond=self.seat['bond'], collateral=facts['bondCollateral'], committed=facts['bondCommitted'],
                    floorShortfall=facts['bondProducerFloorShortfall'], capital=assignment, allocation=model,
                    bootstrapAllocation=bootstrap, allocationRollDue=rolling, opportunity=enough, blockUnitsPerBlock=allocation['blockUnitsPerBlock'],
                    admitted=bool(admitted))

    def claims(self, clients, tip):
        """Scan bounded pages at one agreed cut, including retained terminal claims."""
        cursor = None
        claims = {}
        while True:
            key = self.seat['bond'] + ('/' + cursor if cursor else '')
            pages = [native_view(c, 'executor-claims-page', key) for c in clients]
            page = pages[0]
            require(pages[1:] == pages[:-1] and page['tipBlock'] == tip and page['bond'] == self.seat['bond'],
                    'ordinary producer claim page differs at the selected tip')
            after = page['nextAfter']
            if after is not None:
                require(hash64(after) == after and (cursor is None or cursor < after), 'ordinary claim page did not advance')
            last = cursor
            for row in page['claims']:
                claim = hash64(row['claimId'])
                require((last is None or last < claim) and (after is None or claim <= after),
                        'ordinary claim page is out of order')
                last = claim
                if row['classId'] == CLASS and not row['freePrompt']:
                    claims[claim] = row
            if after is None:
                return claims
            cursor = after

    def turn(self, clock, clients, expected, view, step):
        if self.initial is None:
            self.initial = block_read(clients[0], view['sink'])['header']['blueScore']
            if self.paid.checkpoint:
                retained = self.claims(clients, view['sink'])
                if retained:
                    self.first_claim = min(retained, key=lambda key: (retained[key]['acceptedDaa'], key))
                    self.claim_phases.update(dict.fromkeys(retained))
        if not self.producer_checked:
            status = clients[1].call('getPalwNodeStatus')
            self.record('producer', bond=status['producerBond'], classId=status['producerClass'],
                        state=status['producerState'], reason=status['producerReason'], panel=status['panelRunning'])
            require(status['producerClass'] == CLASS and status['producerBond'] == self.seat['bond']
                    and status['producerState'] not in ('off', 'disabled', 'stopped') and status['panelRunning'],
                    'ordinary producer or panel failed to start; see ordinary-8k.jsonl')
            self.producer_checked = True
        states = [self.observe(c, view['sink']) for c in clients]
        require(states[1:] == states[:-1], 'ordinary 8K readiness differs across the three peers')
        state = states[0]
        sample = (state['daa'] // 64, state['lifecycle'], state['reason'], state['freshSeats'],
                  state['epochBudget'], state['epochUsed'], state['opportunity'], state['admitted'])
        if self.last_sample != sample:
            self.record('productionReadiness', **state)
            self.last_sample = sample
        # When many claims have ended, compare their terminal fields in pages.
        # Re-read detail on every change, including a return to a previous phase.
        def decided(phase, certification):
            return phase == 'voided' or (phase == 'final' and certification != 'pending')

        terminals = sum(previous is not None and decided(previous[0]['phase'], previous[0]['certification'])
                        for previous in self.claim_phases.values())
        inventory = self.claims(clients, view['sink']) if terminals >= 16 else None
        if inventory is not None:
            for claim in inventory:
                self.claim_phases.setdefault(claim, None)
        for claim in list(self.claim_phases):
            row = inventory.get(claim) if inventory is not None else None
            if row and decided(row['phase'], row['certification']):
                previous = self.claim_phases[claim]
                phase = dict(phase=row['phase'], certification=row['certification'], voidReason=row['voidReason'],
                             reboundDaa=row['reboundDaa'], phaseDeadlineDaa=row['terminalDeadlineDaa'], bindBackstopDaa=None)
                if previous is not None and previous[0] == phase:
                    continue
            replies = [c.call('getPalwClaimDetail', {'claimHex': claim}) for c in clients]
            require(all(r['available'] and r['found'] == replies[0]['found'] for r in replies),
                    'ordinary claim availability differs across peers')
            if replies[0]['found']:
                docs = [json.loads(r['viewJson']) for r in replies]
                backstop = docs[0]['bindBackstopDaa']
                row = docs[0]['claim']
                require(row['claimId'] == claim and all(
                    d['tipBlock'] == view['sink'] and d['claim'] == row and d['bindBackstopDaa'] == backstop for d in docs),
                        'ordinary claim lifecycle differs at the selected parent')
                phase = dict(phase=row['phase'], certification=row['securityCertification'], voidReason=row['voidReason'],
                             reboundDaa=row['reboundDaa'], phaseDeadlineDaa=row['phaseDeadlineDaa'], bindBackstopDaa=backstop)
            else:
                phase = dict(phase='absent', certification=None, voidReason=None, reboundDaa=None,
                             phaseDeadlineDaa=None, bindBackstopDaa=None)
            previous = self.claim_phases[claim]
            phase_changed = previous is None or previous[0] != phase
            if phase_changed or (phase['phase'] == 'final' and phase['certification'] == 'pending'):
                evidence = {}
                progress = None
                if phase['phase'] == 'final':
                    lifecycles = [native_view(c, 'claim-lifecycle', claim) for c in clients]
                    lifecycle = lifecycles[0]
                    require(lifecycles[1:] == lifecycles[:-1] and lifecycle['tipBlock'] == view['sink']
                            and lifecycle['route'] == 'chain' and lifecycle['claimId'] == claim
                            and lifecycle['phase'] == 'final' and lifecycle['certificationCode'] == phase['certification'],
                            'ordinary Final certification differs at the selected parent')
                    gate = lifecycle['certification']
                    evidence['gateC'] = gate
                    if gate is not None:
                        # Re-read pending rows every turn. The live clock alone is not a certification transition.
                        progress = {key: value for key, value in gate.items() if key not in ('currentAnchorSpan', 'nowDaa')}
                if phase_changed or previous[1] != progress:
                    self.record('claimStatus', claim=claim, tip=view['sink'], candidateDaa=state['daa'], **phase, **evidence)
                    self.claim_phases[claim] = (phase, progress)
            if not replies[0]['found']:
                del self.claim_phases[claim]
        if not self.first_claim:
            height = block_read(clients[0], view['sink'])['header']['blueScore']
            require(height - self.initial <= self.preparation,
                    'ordinary 8K preparation budget exhausted; see ordinary-8k.jsonl')
        if not state['admitted']:
            return None
        starting_draws = clients[1].call('getPalwNodeStatus')['draws']
        permit = clock.directory / 'ordinary-8k-parent'
        with tempfile.NamedTemporaryFile(dir=clock.directory) as tmp:
            tmp.write(view['sink'].encode('ascii'))
            tmp.flush()
            os.link(tmp.name, permit)
            try:
                deadline = min(self.paid.deadline, time.monotonic()+self.seconds)
                while time.monotonic() < deadline:
                    self.paid.check()
                    moved = agreed(clients, expected)
                    if moved and moved['sink'] != view['sink']:
                        break
                    time.sleep(.25)
                else:
                    producer = clients[1].call('getPalwNodeStatus')
                    self.record('noSelectedLead', parent=view['sink'], daa=state['daa'], seconds=self.seconds,
                                startingDraws=starting_draws, endingDraws=producer['draws'],
                                producerState=producer['producerState'], producerReason=producer['producerReason'])
                    require(producer['draws'] > starting_draws,
                            '8K turn ended before any complete draw; preserving the selected parent')
                    return None
            finally:
                permit.unlink()
        body = block_read(clients[1], moved['sink'])
        require(body['verboseData']['selectedParentHash'] == view['sink'] and body['header']['powAlgoId'] == 6,
                'another lane advanced the parent reserved for 8K')
        # Its direct child accepts the carrier. Re-read the actual claim on all peers.
        accepted = step(moved)
        claims = self.claims(clients, accepted['sink'])
        matches = [r for r in claims.values() if r['acceptedBlock'] == moved['sink']]
        require(len(matches) == 1, 'selected lead lacks the matching non-base claim on three peers')
        r, = matches
        details = [c.call('getPalwClaimDetail', {'claimHex': r['claimId']}) for c in clients]
        require(all(d['available'] and d['found'] for d in details), 'accepted ordinary claim detail unavailable')
        views = [json.loads(d['viewJson']) for d in details]
        opened = views[0]['claim']
        require(all(v['tipBlock'] == accepted['sink'] and v['claim'] == opened for v in views)
                and opened['acceptedBlock'] == moved['sink'] and opened['claimId'] == r['claimId'],
                'ordinary lead or execution stage differs at selected acceptance')
        self.record('selectedClaim', tip=accepted['sink'], claim=r['claimId'], block=r['acceptedBlock'],
                    classId=CLASS, phase=r['phase'], execStage=(opened['execLane'] or {}).get('stage', ''), daa=r['acceptedDaa'], workLeaves=r['workLeaves'])
        self.claim_phases.setdefault(r['claimId'], None)
        if not self.first_claim:
            self.first_claim = r['claimId']
        return accepted
