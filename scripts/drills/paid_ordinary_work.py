"""Open the registered T12 8K artifact on the paid peers and measure an ordinary non-base lead."""
import json
import os
from pathlib import Path
import tempfile
import time

from paid_mature_checkpoint import digest
from palw_devnet_live import native_view
from palw_devnet_reorg import agreed
from protected_claim_observation import block_read, require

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
            model = detail['models'][0] if detail else None
        epoch = allocation['epoch']
        bootstrap = epoch is None or int(epoch['sumA']) == 0
        units = model['availableBlockUnits'] if model else None
        enough = bootstrap or (model is not None and (units is None or int(units) >= allocation['blockUnitsPerBlock']))
        fresh = sorted(f"{r['bondTxid']}:{r['bondIndex']}" for r in registry['readiness']
                       if r['classId'] == CLASS and r['fresh'] and not r['notReadyReason'])
        admitted = (cl['held'] and fresh and not facts['notReadyReason']
                    and facts['epochBudgetBlocks'] > facts['epochProducedBlocks'] and enough)
        return dict(tip=tip, daa=facts['daaScore'], classId=CLASS, artifactRoot=ROOT, artifactSha256=SHA256,
                    heldClass=cl['held'], lifecycle=row['state'], readySeats=row['readySeatsNow'],
                    reason=facts['notReadyReason'], registryReason=row['reason'], requiredSeats=row['requiredReadySeats'],
                    freshSeats=fresh, epochUsed=facts['epochProducedBlocks'], epochBudget=facts['epochBudgetBlocks'],
                    bond=self.seat['bond'], collateral=facts['bondCollateral'], committed=facts['bondCommitted'],
                    floorShortfall=facts['bondProducerFloorShortfall'], capital=assignment, allocation=model,
                    bootstrapAllocation=bootstrap, opportunity=enough, blockUnitsPerBlock=allocation['blockUnitsPerBlock'],
                    admitted=bool(admitted))

    def claims(self, client):
        rows = client.call('getPalwClaims', dict(bond=self.seat['bond'], role='executor', includeTerminal=True, limit=500))
        require(rows['available'] and rows['bondKnown'], 'cannot read ordinary producer claims')
        require(not rows['truncated'], 'ordinary producer claim list exceeds the RPC limit')
        return {r['claimId']:r for r in rows['claims'] if r['classId'] == CLASS and r['executorBond'] == self.seat['bond']
                and not r['isFreePrompt']}

    def turn(self, clock, clients, expected, view, step):
        if self.initial is None:
            self.initial = block_read(clients[0], view['sink'])['header']['blueScore']
            if self.paid.checkpoint:
                retained = [self.claims(c) for c in clients]
                require(retained[1:] == retained[:-1], 'retained 8K claims differ across reopened peers')
                if retained[0]:
                    ordered = sorted(retained[0], key=lambda key: (retained[0][key]['acceptedDaa'], key))
                    self.first_claim = ordered[0]
                    self.claim_phases.update(dict.fromkeys(ordered))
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
        for claim in list(self.claim_phases):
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
        before = self.claims(clients[1])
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
        claims = [self.claims(c) for c in clients]
        ids = set(claims[0]).difference(before)
        ids = [k for k in ids if claims[0][k]['acceptedBlock'] == moved['sink']]
        require(len(ids) == 1 and all(r.get(ids[0]) == claims[0][ids[0]] for r in claims[1:]),
                'selected lead lacks the matching non-base claim on three peers')
        r = claims[0][ids[0]]
        self.record('selectedClaim', tip=accepted['sink'], claim=r['claimId'], block=r['acceptedBlock'],
                    classId=CLASS, phase=r['phase'], execStage=r['execStage'], daa=r['acceptedDaa'], workLeaves=r['workLeaves'])
        self.claim_phases.setdefault(r['claimId'], None)
        if not self.first_claim:
            self.first_claim = r['claimId']
        return accepted
