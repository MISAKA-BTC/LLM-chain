"""Run the isolated four-peer prefix with coinbase-only permits before funding."""
from hashlib import sha256
from contextlib import ExitStack, contextmanager
from pathlib import Path
import os
import signal
import subprocess
import sys
import time

from testnet12_public_fence_preflight import require
from testnet12_tb1_trial_progress import binding, canonical, document, issue_once
from testnet12_tb1_trial_startup import Startup
import testnet12_tb1_trial_local as local
import testnet12_tb1_paired_opening as projection


@contextmanager
def nodes(watch, cfg, native, guard):
    root = watch.root
    guard()
    for name in ('run', 'connected.json', 'stopped.json', 'opening.json', 'plan.json'):
        require(not os.path.lexists(root/name), 'stale startup state')
    deadline = watch.started + 3000
    remaining = int(deadline - time.monotonic())
    require(0 < remaining <= 3000 and local.HOST == '127.0.0.1', 'outside private setup')
    argv = [sys.executable, '-B', Path(local.__file__).resolve(), 'run', '--root', root,
            '--heartbeat', '--timeout', str(remaining)]
    with (root/'four.log').open('xb') as out:
        proc = subprocess.Popen(argv, stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT,
                                start_new_session=True)
        try:
            while not (root/'connected.json').is_file():
                guard()
                require(proc.poll() is None and time.monotonic() < deadline, 'lost four-peer startup')
                time.sleep(.3)
            guard()
            binding(local,root,cfg,native)
            yield
        finally:
            if proc.poll() is None:
                proc.send_signal(signal.SIGINT)
            require(proc.wait(timeout=40) == 0 and canonical(document(root/'stopped.json'))
                    == canonical(dict(connected=True,exits=[0]*4)), 'unclean initial node stop')


def advance(ctrl, root, cfg, wire, native, guard):
    guard()
    row = ctrl.advance(41,100,60)['selected']
    initial = local.observe(root)
    require(initial['selected'] == row['sink'] == ctrl.fleet(synced=True)['sink'], 'moving premine')
    while row['blue'] < projection.BLUE:
        guard()
        require(row['virtual'] <= projection.ACTIVATION and row['transactions'] == 1, 'unexpected funding')
        child = ctrl.beat(row,60)
        require(child['blue'] == row['blue']+1, 'nonconsecutive opening')
        ctrl.record(child=child)
        row = child
    guard()
    verified = local.verify_funds(ctrl.peers,cfg,wire,native)
    require(ctrl.fleet(synced=True) == row, 'moving selection at opening')
    return row, verified


def confirm(watch, cfg, wire, native, release, expected, miner, guard, *, source_turns):
    """Only the parent may hand this checkpoint to the isolated funding adapter."""
    root = watch.root

    def check():
        guard()
        require(miner.poll() is None, 'lost private heartbeat')

    check()
    remaining = int(watch.started + 3000 - time.monotonic())
    require(0 < remaining <= 3000, 'late private opening')
    with ExitStack() as stack:
        ctrl = Startup(local,root,stack,min(1800,remaining))
        require(canonical(ctrl.cfg) == canonical(cfg) and canonical(ctrl.after) == canonical(native),
                'changed four-peer input')
        row, verified = advance(ctrl,root,cfg,wire,native,check)
        plan, cap = projection.reconcile(root,release,expected,row,verified,ctrl.epochs)
        require(type(source_turns) is bool, 'missing award mode')
        opening = dict(point=row, observations=verified, capacity=cap, signatures=0, sent=0)
        if source_turns:
            from testnet12_tb1_service_payments import paid_opening_policy
            check()
            opening['coinbaseSpendPolicy'] = paid_opening_policy(ctrl.peers, row, native['genesis'], 4)
        check()
        require(ctrl.fleet(synced=True) == row
                and canonical(local.verify_funds(ctrl.peers,cfg,wire,native)) == canonical(verified),
                'changed opening after review')
        check()
        partition = reservations(wire,native,plan,row,verified)
        check()
        issue_once(root/'reserved-inputs.json',partition)
        issue_once(root/'opening.json',opening)
        issue_once(root/'plan.json',plan)
        return sha256(canonical(partition)).hexdigest()


def reservations(wire,native,plan,row,verified):
    """Partition the nine live fee sources. No new outpoint exists before split acceptance."""
    holders = local.holders
    rows = verified['rows']
    seats = plan['proposal']['seats']
    cut = verified['cut']
    require(verified['signingAuthorized'] is verified['submitted'] is False
            and cut['signingAuthorized'] is cut['submitted'] is False
            and canonical([cut['selected'],cut['blue'],cut['virtualDaa'],cut['matchingPeers']])
            == canonical([row['sink'],projection.BLUE,projection.ACTIVATION,4])
            and cut['preparation'] == cut['recovery'] == 'absent'
            and canonical(cut['allocation']) == canonical(holders.intact_premine(wire,native,rows))
            and canonical(plan['installed']) == canonical(native) and plan['successors'] == 6
            and canonical([plan['proposal']['validFromDaa'],row['virtual'],row['blue']])
            == canonical([projection.ACTIVATION,projection.ACTIVATION,projection.BLUE]), 'wrong pre-funding checkpoint')
    # The native roster is sorted by protocol identity, not by owner index.
    materials = {c['bond']: c['material'] for c in plan['candidates'] if c['bond'] in range(4)}
    roster,_ = holders.roster(wire,native,materials)
    require(canonical(roster) == canonical(seats) and sorted(s['index'] for s in seats) == list(range(4)),
            'different opening seats')
    points = {r['outpoint']['index']: r for r in rows}
    reserved = [points[i]['outpoint'] for i in range(41,45)]
    cap = holders.tb.uint(plan['payer']['fee_cap'])
    require(cap == 10**6, 'unexpected private fee cap')
    payments = holders.initial_payments(wire,native,rows,seats,reserved,recovery_cap=cap,binding_cap=cap)
    indices = [v['point']['index'] for v in payments.values()] + [p['index'] for p in reserved]
    require(sorted(indices) == list(range(40,49)), 'overlapping initial inputs')
    splits = []
    for i, point in enumerate(reserved):
        amount = points[point['index']]['utxoEntry']['amount']
        per, extra = divmod(amount-cap,16)
        values = [per+extra] + [per]*15
        require(min(values)>0 and sum(values)+cap == amount, 'unfunded duty split')
        splits.append(dict(owner=i,source=point,inputSompi=amount,feeSompi=cap,expectedOutputsSompi=values))
    return dict(genesis=native['genesis'],selected=row['sink'],allocation=cut['allocation'],
                planSha256=sha256(canonical(plan)).hexdigest(),payments=payments,splits=splits,
                liveQuoteConfirmed=False,signingAuthorized=False,submitted=False)
