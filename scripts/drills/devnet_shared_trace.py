"""Read shared Devnet observations without delaying a worker or issuing a transaction."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
from hashlib import sha256
import json
import os
import time

from devnet_verification import require, unique
from misaka_wrpc_json import WsRpc
from palw_fleet_pin import identity
from protected_claim_observation import hash64, unsigned
from tb1_paid_limits import _json

# A shared sample can explain progress. Only a complete suite receipt can pass.
ROWS = {
    'A06': ('tip', '通常時計で選択点を観測', '通常入力と受付時契約、署名記録を照合'),
    'A09': ('committee', '選択中の世代と本人登録数を観測', '6交代の選択履歴と第7世代準備を照合'),
    'B02': ('allocation', '選択台帳の配賦合計と予算を観測', '初回・通常の予約消費と拒否時の解放を照合'),
    'C01': ('award', '初回Claimの受賞照会結果を記録', '自然当選、選択受理と権利の一回消費を照合'),
    'C03': ('vesting', '初回Claimの成熟時計を観測', '受賞時点からの確認深度と実際のUTXO決済を照合'),
    'C07': ('liability', '初回Claimの予算と残責任を観測', '資料保持、責任終端と未決債務を照合'),
    'D05': ('listing', '市場の合意時計を観測', '連続360周期と成熟Burn、予約、実発行、失効、旧発行表と上限を照合'),
    'D01': ('market', '選択点の市場状態を観測', '40回の板寄せと連続売買への切替を照合'),
}


def view(peer, name, key=''):
    reply = peer.call('getPalwFenceSchedule', dict(view=name, key=key))
    require(reply['available'] is True and reply['found'] is True, 'view not available')
    doc = json.loads(reply['viewJson'], object_pairs_hook=unique)
    require(unsigned(reply['nowDaa']) == unsigned(doc['daa' if name == 'moe3-listing-v1' else 'nowDaa']),
            'changed view clock')
    return doc


def read_local(port, pin, model, claim):
    with closing(WsRpc(port=port, timeout=2)) as peer:
        before = identity(peer)
        require(before['genesis'] == pin['genesis'] and before['params'] == pin['consensusParamsId']
                and before['schedule'] == pin['consensusScheduleId'], 'changed observer')
        dag = peer.call('getBlockDagInfo')
        tip = hash64(dag['sink'])
        require(dag['network'] == 'devnet-1', 'isolated observers only')
        result = dict(tip=tip, virtualDaa=unsigned(dag['virtualDaaScore']))

        def committee():
            doc = view(peer, 'tb1-committee')
            row = doc['currentGeneration']
            require(doc['kind'] == 'palwTb1Committee' and doc['selectedTip'] == tip
                    and doc['network'] == 'devnet-1' and row['signingAuthorized'] is False
                    and int(doc['importEpoch']) == before['importEpoch'], 'different committee')
            return dict(blue=unsigned(doc['selectedTipBlueScore']), daa=doc['nowDaa'],
                        generation=unsigned(row['generation']), assignment=hash64(row['assignment']),
                        authority=hash64(row['authority']), keys=unsigned(row['keysRegistered']),
                        roleDeadline=unsigned(row['roleDeadlineExclusiveDaa']), stage=row['stage'])

        def allocation():
            doc = view(peer, 'model-allocation')
            epoch = doc['epoch']
            total = epoch['sumA']
            require(doc['kind'] == 'palwModelAllocation' and doc['tipBlock'] == tip and doc['engine'] is True
                    and doc['truncated'] is False and type(total) is str and total.isascii()
                    and total.isdecimal() and str(int(total)) == total, 'different allocation point')
            if 'committee' in result:
                require(doc['nowDaa'] == max(result['virtualDaa'], min(2**64-1, result['committee']['daa']+1)),
                        'different allocation clock')
            return dict(daa=doc['nowDaa'], epoch=epoch, pending=doc['allocationRollPending'],
                        nextDaa=doc['nextAllocationEpochDaa'], models=doc['models'],
                        firstExecPool=doc.get('firstExecPool'))

        def market_status():
            doc = view(peer, 'moe3-market', model)
            require(doc['kind'] == 'palwMoe3Market' and doc['selectedBlock'] == tip and doc['model'] == model,
                    'different selected market')
            return {k: doc[k] for k in ('model', 'nowDaa', 'authorized', 'tradingAuthorized', 'market')}

        def listing():
            doc = view(peer, 'moe3-listing-v1', tip+'/'+model)
            market = doc['market']
            require(doc['selected'] == tip and doc['paramsId'] == before['params']
                    and market['model'] == model, 'different listing')
            return dict(model=model, root=hash64(doc['root']), daa=doc['daa'],
                        openedMs=unsigned(market['openedMs']), elapsedMs=unsigned(market['elapsedMs']),
                        settledRounds=unsigned(market['settledRounds']))

        def liability():
            doc = view(peer, 'claim-budget', hash64(claim))
            require(doc['kind'] == 'palwClaimBudget' and doc['claimId'] == claim
                    and type(doc['row']) is dict and 'liabilitySompi' in doc['row']
                    and doc['nowDaa'] == result['allocation']['daa'], 'different Claim budget')
            return doc

        def award():
            reply = peer.call('getPalwFenceSchedule', dict(view='moe3-award', key=hash64(claim)))
            require(reply['available'] is True and reply['found'] is True, 'no award view')
            doc = json.loads(reply['viewJson'], object_pairs_hook=unique)
            require(doc['kind'] == 'palwMoe3Award' and doc['claim'] == claim and doc['selectedBlock'] == tip
                    and unsigned(reply['nowDaa']) == result['allocation']['daa'], 'different selected award')
            return dict(claim=claim, root=hash64(doc['root']), receipt=doc['receipt'], funding=doc['fundingOutput'])

        def vesting():
            doc = peer.call('getPalwVesting', dict(claimId=hash64(claim), bond='', payoutAddress='', limit=1, after=''))
            require(doc['available'] is True and doc['tipDaa'] == result['committee']['daa'], 'different vesting tip')
            return dict(claim=claim, **{k: doc[k] for k in ('settledAnchors', 'secondClockDepth',
                                                          'secondClockEscapedDepth', 'nextDaa', 'halted')})

        queries = dict(committee=committee, allocation=allocation, market=market_status, listing=listing)
        if claim is not None:
            queries.update(liability=liability, award=award, vesting=vesting)
        for name, query in queries.items():
            try:
                result[name] = query()
            except (ValueError, KeyError, TypeError, RuntimeError, IndexError) as exc:
                # Optional views can be absent or can move independently.
                result[name+'Error'] = type(exc).__name__
        after = peer.call('getBlockDagInfo')
        require(after['sink'] == tip and after['virtualDaaScore'] == result['virtualDaa']
                and before == identity(peer), 'selected point or import moved')
        return before, result


def common(records, peers):
    require(len(records) == len(set(peers)) == 8 and {node['peer'] for node, _ in records} == set(peers),
            'different live fleet')
    rows = [r for _, r in records]
    require(len({r['tip'] for r in rows}) == 1, 'no common selected point')
    values = {}
    missing = {}
    for field in ('tip', 'virtualDaa', 'allocation', 'committee', 'market', 'listing', 'liability', 'award', 'vesting'):
        if all(field in r and _json(r[field]) == _json(rows[0][field]) for r in rows):
            values[field] = rows[0][field]
        else:
            missing[field] = [r.get(field+'Error', 'different' if field in r else 'absent') for r in rows]
    return dict(values=values, missing=missing, observers=[node for node, _ in records])


class Trace:
    """One outstanding batch at most. A new file per supervision attempt."""
    def __init__(self, observer, pin, nodes):
        self.observer, self.pin = observer, pin
        self.ports = [n['ports']['json'] for n in nodes]
        require(pin['network'] == 'devnet-1' and pin['chainClockMode'] == 'wall'
                and len(set(self.ports)) == len(nodes) == 8, 'expected eight local observers')
        self.models = sorted(map(hash64, pin['modelDecisions']))
        self.path = observer.ledger.with_name(observer.output.name+'-shared.jsonl')
        self.file = self.path.open('xb')
        self.pool = ThreadPoolExecutor(max_workers=8)
        self.digest = sha256()
        self.batch = []
        self.due = self.turn = 0
        self.counts = {case: 0 for case in ROWS}
        self.write(dict(session=observer.plan['session'], genesis=pin['genesis'], launchSha256=observer.digest,
                        ledgerSha256=sha256(observer.ledger.read_bytes()).hexdigest(), peers=observer.live_peers,
                        models=self.models, qualification=False))

    def write(self, row):
        raw = _json(row) + b'\n'
        self.file.write(raw)
        self.file.flush()
        self.digest.update(raw)

    def tick(self):
        if self.batch:
            if not all(f.done() for f in self.batch):
                return
            try:
                sample = common([f.result() for f in self.batch], self.observer.live_peers)
            except (ValueError, KeyError, TypeError, OSError, RuntimeError, IndexError) as exc:
                sample = dict(unavailable=type(exc).__name__)
            self.write(dict(sample, startedNs=self.started, observedNs=time.monotonic_ns()))
            for case, (field, _, _) in ROWS.items():
                self.counts[case] += int(field in sample.get('values', {}))
            self.batch = []
        now = time.monotonic()
        if now >= self.due and now < self.observer.stop:
            self.started = time.monotonic_ns()
            self.due = now+30
            model = self.models[self.turn % len(self.models)]
            self.turn += 1
            self.batch = [self.pool.submit(read_local, p, self.pin, model, self.observer.live_claim)
                          for p in self.ports]

    def close(self):
        # The supervisor has already stopped the children. Discard in-flight
        # reads spanning shutdown, never hold the workers open for an RPC.
        self.pool.shutdown(wait=True, cancel_futures=True)
        with self.file:
            self.write(dict(stoppedNs=self.observer.stopped_ns, counts=self.counts,
                            discardedBatch=bool(self.batch), nodeExits=self.observer.node_exits,
                            workerExits=self.observer.worker_exits))
            os.fsync(self.file.fileno())
        return dict(path=self.path.name, sha256=self.digest.hexdigest(), counts=self.counts)
