"""Original parent authorization for a single initial-window observation."""
import os
from pathlib import Path

import testnet12_tb1_first_inventory as inventory
from testnet12_tb1_paired_inventory import FIRST_RECORD, RECORD
from testnet12_tb1_paired_inputs import FIRST_REPORT, REPORT
from testnet12_public_fence_preflight import require
from . import paired_authority as shared
from .paired_authority import digest, encode, parse, same, runtime
from .paired_parent import lifetime
from .scope import FIRST_MODE, FIRST_TURNS, ONE, SINGLE
from .paired_watch import _Watch


def require_first_profile():
    require(__debug__ and os.getenv('RETRY_SCOPE') == FIRST_MODE
            and (runtime.SETUP_SECONDS, runtime.DRIVE_SECONDS, runtime.TOTAL_SECONDS) == (3000,7155,7200),
            'first driver needs original scope and limits')


def review_paths():
    ops = Path(__file__).resolve().parent.parent
    return shared.review_paths() | set(ops.glob('testnet12_tb1_first_*.py')) | {
        ops/'testnet12_tb1_claim_fleet.py', ops/'testnet12_tb1_post_final.py',
        ops/'testnet12_tb1_edge_drive.py', ops/'testnet12_tb1_service_payments.py'}


def _scope(root, started, artifacts, bridge, owner):
    return shared._project(root, started, artifacts, bridge, owner, ONE)


class FirstAuthority(shared._SessionAuthority):
    _name = 'first'
    _shape = ONE
    _profile = staticmethod(require_first_profile)
    _project = staticmethod(_scope)

    def _review_extra(self, plan):
        return review_paths()

    def _check_opening(self, plan):
        require(not any(os.path.lexists(plan.parent/name) for name in (
                'paired-start.json', 'paired-authority', 'paired-closed.json', 'verification.json', 'first-closed.json'))
                and inventory.fresh(plan, self.root)['planSha256'] == shared.job_plan.funding.pin(self.original),
                'foreign or reused first opening')
        self._pins.guard()

    @staticmethod
    def _binding(path, root, genesis, commit):
        require(commit == shared.job_plan.provider.COMMIT, 'wrong first revision')
        return inventory.restart_binding(path, root, dict(genesis=genesis))

    def ledger(self, genesis):
        """Before staging, also pin all 46 rows to the reviewed pre-genesis plan."""
        self.check_setup()
        binding = inventory.binding(self.target, self.root, dict(genesis=genesis))
        profile = dict(shared.decode(self.original['profile']), genesis=genesis)
        expected = dict(self.original, profile=shared.canonical(profile).decode())
        require(binding['planSha256'] == shared.job_plan.funding.pin(expected), 'changed first ledger')
        return binding

    def _active(self, active, binding):
        record = parse(self._read(self.root/FIRST_RECORD))
        require(same(binding, inventory.restart_binding(self.target, self.root, record)), 'unbound first inventory')
        inventory.check_active(self.root, active, binding)

    @staticmethod
    def _derive(b, o, coins, economics):
        s, report = b['static'], b['report']
        plan, _, _ = shared.job_plan.derive(s['native'], s['source'], economics,
                                           first_window=True, single_final=True)
        # Verify the original allocation only. Runtime still has to reserve at the selected child.
        inventory.check_worker(s, b['funding_plan'], report, report['receipts'][-1]['acceptingDaa'],
                               coins, o['bindings'], o['panel'])
        return plan, FIRST_REPORT

    def approve_first(self, *, bridge, owner):
        return self._approve(bridge=bridge, owner=owner)

    def _guard(self, seconds):
        super()._guard(seconds)
        require(not any(os.path.lexists(path) for path in (
                self.control.parent/'paired-authority', self.control.parent/'paired-start.json',
                self.root/RECORD, self.root/'job-inputs'/REPORT,
                self.root/'run/diagnostic.json')), 'foreign first session material')

    def _startup(self):
        observed = self._ready
        super()._startup()
        if observed or not self._ready:
            return
        def load(name):
            return parse(self._read(self.worker/(name+'.json')))
        claim, boot = load('claim'), load('started')
        scope = parse(self.scope)
        last = claim['monotonicNs']
        require(type(last) is int and self.consumed <= last and claim['plan'] == scope['approvedPlanSha256']
                and all(claim[k] == self.header[k] for k in ('scope','genesis','source')), 'foreign first claim')
        point = None
        for i in ONE.order:
            intent, launch = load(f'intent-{i}'), load(f'launch-{i}')
            require(all(type(t) is int for t in (intent['monotonicNs'],launch['monotonicNs']))
                    and last < intent['monotonicNs'] < launch['monotonicNs'] < boot['monotonicNs']
                    and same([intent['index'],launch['index'],launch['pid']], [i,i,boot['pids'][i]])
                    and intent['commandSha256'] == digest(encode(launch['argv']))
                    and launch['scope'] == claim['scope'] and shared.digest64(launch['point'])
                    and (point is None or launch['point'] == point), 'different first worker order or command')
            point, last = launch['point'], launch['monotonicNs']

    def _check_stop(self, result):
        heartbeat = parse(self._read(self.logs/'drive/heartbeat-exit.json'))
        stopped = parse(self._read(self.worker/'stopped.json'))
        require(heartbeat['pid'] == self._reserved[1] and same(heartbeat,result['heartbeat'])
                and same(result['lifetime'], lifetime(self.root, self.header, heartbeat, ONE))
                and type(stopped['monotonicNs']) is int and stopped['monotonicNs']/1e9 <= result['finished']
                <= shared.time.monotonic() < self.started+7200
                and result['sessionComplete'] is False and result['firstObservationComplete'] is True
                and result['qualification'] is False
                and result['settlementVerified'] is False and result['publicReproduction'] is False
                and self._read(self.logs/'paid-parent-result.json') == encode(result), 'unconfirmed first stop')
        self._check_final(result['observation'])
        self._pins.guard()
        require(shared.time.monotonic() < self.started+7200, 'late first receipt audit')

    def _check_final(self, observation):
        from testnet12_tb1_first_receipt import review
        from testnet12_tb1_first_court import audit as court_audit
        from .receipts import verify, STAGES

        drive = self.logs/'drive'
        def load(path):
            return parse(self._read(path))
        # Derive accepting children from the retained selected branch before
        # comparing with the worker checkpoint. Neither can substitute for the other.
        report = review(self.root, read=load)
        proof = load(drive/'first-final-receipt.json')
        genesis = self.header['genesis']
        checkpoint = self._read(drive/'first-job-Final.json')
        row = parse(checkpoint)
        require(report['stagesChecked'] == len(STAGES) and report['genesis'] == genesis
                and same(dict(observation['firstReceipt'],genesis=genesis),proof)
                and row['assignment'] == report['assignment'] and row['claim'] == report['claim']
                and observation['checkpointSha256'] == digest(checkpoint)
                and type(observation['requests']) is int and 0 <= observation['requests'] <= 3
                and same([observation[k] for k in ('selected','blue','daa')],
                         [report[k] for k in ('acceptingBlock','blue','daa')])
                and same([step['included'] for step in row['steps']], [proof['stages'][k] for k in STAGES]),
                'different first Final observation')
        selected = {proof['stages'][k]: report['accepted'][k]['acceptingBlock'] for k in STAGES}
        verify(row, lambda n: load(drive/f'receipts-{n}.json'), body=lambda n: load(drive/f'body-{n}.json'),
               genesis=genesis, plan_sha=parse(self.scope)['approvedPlanSha256'], selected=selected)
        court_audit(self.root, report, row['steps'], observation.get('courtPins'), read_raw=self._read)
        if FIRST_TURNS:
            from testnet12_tb1_first_award import audit
            audit(drive, report, observation, read_raw=self._read)
            from testnet12_tb1_first_delivery import audit_delivery
            audit_delivery(drive, report, observation, read_raw=self._read)
        else:
            require('award' not in observation and 'serviceDelivery' not in observation,
                    'award outside Final-only approval')


class FirstWatch(_Watch):
    _shape = ONE
    _profile = staticmethod(require_first_profile)

    def __init__(self, root, authority, paths):
        require(type(authority) is FirstAuthority and authority.root == root, 'wrong first authority')
        super().__init__(root, authority, paths)

    def _active(self, active):
        record = parse(self.pins.read(self.root/FIRST_RECORD))
        binding = inventory.restart_binding(self.authority.target, self.root, record)
        inventory.check_active(self.root, active, binding)
        require(same(active, parse(self.pins.read(self.root/'runtime/active.json'))), 'different first peers')
