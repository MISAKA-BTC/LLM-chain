"""Selected fee checks for the isolated paid worker handoff.

No startup, authorization, RPC client or key access. The caller retains the
existing supervisor, FeeViews, RequestCount and the independent session limits.
"""
from collections import Counter
from copy import deepcopy
from hashlib import sha256

from testnet12_tb1_edge_worker import worker_connection as c
from testnet12_tb1_edge_worker.paid_supervisor import STAGES
from testnet12_tb1_trial_fleet import verify_selected_body

f, same, require = c.funding, c.same, c.require
RESPONSE = 'supplierResponse'
SOURCE = c.provider.COMMIT


def _token(key):
    tid, index = key
    require(f.point(f.out(tid, index)) == key, 'bad funding point')
    return f'{tid}:{index}'


def _lineage(owners, protected):
    """drive_paid.owners moves exactly one token on each accepted holder spend."""
    require(type(owners) is dict and len(owners) == 128
            and all(type(i) is int for i in owners.values())
            and Counter(owners.values()) == Counter({i:16 for i in range(8)}),
            'missing or reassigned ROLE lineage')
    for name in owners:
        tid, sep, n = name.partition(':')
        require(sep and 1 <= len(n) <= 10 and name == _token((tid,int(n))), 'invalid ROLE token')
    require(protected.isdisjoint(owners), 'ROLLING_ROLE_CONFLICT')


def _owner_key(k):
    return b'G14SOWN2'+bytes.fromhex(k[0])+k[1].to_bytes(4,'big')


def _tip_inputs(body):
    for tx in body['transactions'][1:]:
        for entry in tx['inputs']:
            yield f.point(entry['previousOutpoint'])
        # This delegation is in the payload, not in the transaction inputs.
        if tx['payload'][:16].lower() == b'G14SUP02'.hex():
            raw = bytes.fromhex(tx['payload'])
            require(len(raw) == 4920, 'unknown supplier funding layout')
            for n in (140,208):
                yield f.point(f.out(raw[n:n+64].hex(), int.from_bytes(raw[n+64:n+68],'little')))


class FeeGuard:
    """Wrap owner['funds'] once after worker_connection.connection and before attach.

    observe(point) supplies the same selected history/peers/aux as resources.observe.
    Use the underlying read-only observer, not the G5-only capital admission hook.
    owners is the driver's mutable token->bond mapping. Keep the original reference.
    """

    def __init__(self, bridge, owner, *, observe, rounds, owners):
        from .scope import layout, ONE, source_plan

        self.failed = True
        self.base = owner['funds']
        self.requests = owner['requests']
        self.observe, self.rounds, self.owners = observe, rounds, owners
        plan = bridge['static']['plan']
        from testnet12_tb1_edge_worker.first_window import enabled
        self.first = 1 if enabled(plan) else 5
        p = bridge['funding_plan']
        require(type(self.base) is c.FeeViews and self.base.fleet is rounds.fleet
                and tuple(p['peers']) == self.base.ids and p['identity'] == self.base.identity
                and p['identity']['network'] == 'devnet-1' and p['identity']['sourceCommit'] == SOURCE
                and p['identity']['genesis'] == plan['genesis'] == owner['candidate']['genesis']
                and callable(observe) and callable(self.requests)
                and sha256(owner['plan_bytes']).hexdigest() == owner['candidate']['approvedPlanSha256']
                and same(c.parse(owner['plan_bytes']), plan), 'foreign payment handoff')
        shape = layout(plan)
        require(same(plan['maximumRequestsTotal'],3) and len(plan['jobs']) == shape.jobs
                and all(same([job[k] for k in ('slot','producer','supplier','maximumSourceParentRequests')],
                             [i,6+i,4+i,3]) for i,job in enumerate(plan['jobs'])), 'shared request scope')
        self.peer_ids = tuple(p['peers'])
        self.identity = deepcopy(p['identity'])
        self.original = deepcopy(self.base.expected)
        active = owner['bindings'].keys() | owner['panel'].keys()
        require(len(self.original)==42 and len(active)==shape.inputs and active <= self.original.keys(),
                'wrong treasury or repeated assignment')
        if shape == ONE:
            reserved = {f.point(x) for x in bridge['static']['requirements']['protectedOutpoints']}
            require(self.original.keys() - active == reserved & self.original.keys(), 'unprotected spare funds')
        self.coins = {k:self.original[k] for k in active}
        self.paid = frozenset(_token(k) for k in self.original)
        _lineage(self.owners,self.paid)
        bindings, panel = owner['bindings'],owner['panel']
        require(len(bindings) == shape.fees and len(panel) == shape.jobs
                and bindings.keys() | panel.keys() == self.coins.keys()
                and self.paid.isdisjoint(_token(f.point(x)) for x in owner['protected']),
                'overlapping paid and ROLE inventory')
        inventory = {**bindings, **panel}
        groups = {}
        for key,(slot,stage,index,cap,value,_) in inventory.items():
            require(type(slot) is type(index) is int and 0 <= slot < shape.jobs and index >= 0
                    and (slot,stage,index) not in groups, 'duplicate fee purpose')
            groups[slot,stage,index] = key
        expected = {**c.w.STAGES,'providerClose':1}
        require(set(groups) == {(i,stage,n) for i in range(shape.jobs)
                                for stage,size in expected.items() for n in range(size)}, 'missing fee purpose')
        self.pairs = [frozenset(groups[i,RESPONSE,j] for j in range(2)) for i in range(shape.jobs)]
        self.phases = {}
        self.continuous = getattr(rounds.fleet,'source_turns',False) is True
        require(not self.continuous or source_plan(plan),
                'source payments cannot extend an inspection')
        phases = dict(STAGES, Award=('award',)) if self.continuous else STAGES
        for i in range(shape.jobs):
            for stage, names in phases.items():
                group = frozenset(k for (s,name,_),k in groups.items() if i == s and name in names)
                require(group and group not in self.phases, 'ambiguous phase')
                self.phases[group] = (i,stage)
        self.opening = None
        self.bound = False
        self.claimed = set()
        self.count = 0
        self.failed = False

    def _same_cut(self, point):
        r = self.rounds
        require(r.fleet is self.base.fleet and r.point == point and r.committee['selectedTip'] == point['sink']
                and r.committee['nowDaa'] == point['daa'] and r.committee['selectedTipBlueScore'] == point['blue']
                and same(sorted(self.base.expected.items()), sorted(self.original.items())), 'stale fee observation')
        _lineage(self.owners,self.paid)
        n = self.requests()
        require(type(n) is int and self.count <= n <= 3 and (self.bound or n == 0), 'shared request count')
        self.count = n

    def _check(self, point, group, delegated, slot):
        live = self.observe(deepcopy(point))
        peers, aux, history = live['peers'], live['aux'], live['history']
        require(type(aux) is dict, 'missing selected reservation state')
        # The supplier authority must be current for initial admission and
        # delegation. Later payments follow the original contract across rotations.
        if not self.bound or delegated:
            committee = self.rounds.committee['currentGeneration']
            require(committee['generation'] == self.first+slot and c.digest64(committee['assignment'])
                    and c.digest64(committee['authority'])
                    and aux.get(b'TB1COA01'+bytes.fromhex(committee['assignment'])) == bytes.fromhex(committee['authority']),
                    'wrong selected supplier authority')
        check = group | delegated
        require(all(_owner_key(k) not in aux for k in check), 'SUPPLIER_ALREADY_ASSIGNED')
        tip = verify_selected_body(history['blocks'][-1], point)
        require(tip['verboseData']['selectedParentHash'] == point['parent']
                and check.isdisjoint(_tip_inputs(tip)), 'UNACCEPTED_TIP_CONFLICT')
        require(tuple(peer['peer'] for peer in peers) == self.peer_ids, 'incomplete selected reservation views')
        pin = f.pin(history)
        for peer in peers:
            require(peer['synced'] is True and peer['stable'] is True and same(peer['identity'],self.identity)
                    and peer['sink'] == point['sink'] and same(peer['virtual'],point['virtual'])
                    and peer['epochBefore'] == peer['epochAfter'] == '0'
                    and peer['prefixSha256'] == pin, 'mixed or stale reservation views')
            for field in ('locked','reserved','pendingInputs'):
                # PairCuts authenticates signed carriers already in the pool.
                # A supplier response coin may never be spent by that carrier.
                critical = delegated if self.bound and field == 'pendingInputs' else check
                require(type(peer[field]) is list and critical.isdisjoint(map(f.point,peer[field])),
                        'COMPETING_'+field)
        self._same_cut(point)

    def __call__(self, point, keys):
        require(not self.failed, 'fee guard sealed')
        self.failed = True
        self._same_cut(point)
        group = frozenset(keys)
        require(len(group) == len(keys) and group.isdisjoint(self.claimed), 'repeated payment')
        delegated = frozenset()
        if not self.bound:
            # Supervisor.bind reads the complete inventory before handing
            # inputs to the CLI. Runtime._review must read it again *after*
            # native inspection and before starting any worker. Both reads
            # must apply all pre-launch conflict checks, including pending
            # inputs. Neither read is a spend or a reservation release.
            require(group == self.coins.keys() and not self.claimed and self.count == 0,
                    'missing initial funding review')
            require(self.opening is None or same(point, self.opening), 'different review selection')
            self._check(point,group,delegated,0)
        else:
            require(group in self.phases, 'wrong transaction group')
            slot, stage = self.phases[group]
            if stage == 'Award':
                prior = set().union(*(keys for keys,(i,name) in self.phases.items() if i==slot and name!='Award'))
                require(self.continuous and self.count>0 and prior <= self.claimed
                        and self.pairs[slot] <= self.claimed, 'premature award payment')
            if stage in ('EXEC','Original'):
                delegated = self.pairs[slot]
                require(delegated.isdisjoint(self.claimed), 'supplier response reuse')
            if delegated or self.continuous:
                self._check(point,group,delegated,slot)
        # Preserve the existing eight-peer read and exact four-observer return
        # shape. Delegation is checked alongside the stage but is not a spend.
        expanded = group | delegated
        result = self.base(deepcopy(point), tuple(sorted(expanded)))
        self._same_cut(point)
        require(tuple(result) == self.peer_ids[:4], 'changed fee observers')
        filtered = {}
        for peer, rows in result.items():
            table = {f.point(x['outpoint']):x for x in rows}
            require(len(rows) == len(table) and table.keys() == expanded
                    and all(same(table[k],self.coins[k]) for k in expanded), 'unconfirmed delegated funds')
            filtered[peer] = [table[k] for k in keys]
        if self.bound:
            self.claimed.update(group)
            if stage == 'Original':
                self.claimed.update(delegated)
        elif self.opening is None:
            self.opening = deepcopy(point)
        else:
            require(same(self.opening, point), 'changed funding review selection')
            self.bound = True
        self.failed = False
        return filtered


def selected_views(capture, *, read, get_aux, other_reservations):
    """Adapt trial_start.observe(capture, point, protected) after setup.

    Neither checkpoint.current (requires all 42 unspent) nor Wallet.competing
    (setup-only) is valid for a G6 spend. The caller supplies the selected aux
    reader and other-reservations book, without the paid book's own grants.
    """
    require(callable(read) and callable(get_aux) and callable(other_reservations),
            'missing independent reservation reader')
    pin = capture.expected
    require(f.pin(capture.plan) == pin, 'wrong funding source')

    def observe(point):
        def reserved():
            rows = other_reservations(deepcopy(point))
            require(type(rows) is list, 'other reservations unavailable')
            return sorted(set(map(f.point,rows)))

        before = reserved()
        protected = [f.out(*k) for k in sorted(set(map(tuple,capture.plan['protected'])) | set(before))]
        views = read(capture,deepcopy(point),deepcopy(protected))
        aux = get_aux(deepcopy(point))
        require(before == reserved() and not capture.failed and pin == capture.expected == f.pin(capture.plan)
                and all(same(v['reserved'],protected) for v in views['peers']),
                'changed reservation snapshot')
        return dict(history=views['history'],peers=views['peers'],aux=aux)

    return observe
