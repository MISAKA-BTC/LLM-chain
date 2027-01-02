"""Edge private devnet only. Observe existing native decisions; no grant, signer, launcher or sender."""
from copy import deepcopy
from hashlib import sha256
import json
import re
import struct

from testnet12_tb1_edge_worker.paid_provider import COMMIT as PIN
# Immutable artifact identity only. No public-network payment, committee or bond constants.
SMOL = ('f7e457115a244e9f0cfa795817197e6c03198d823824c4e37b6d90253d1f3538'
        '6d71854af75523c6fa97660a999f8996451eb9bedc07de93e0467e7a27b74370')
INVENTORY = ('d1d5fad69a2b91fab49cbd95539a5a5e93134fc277e70dd6eefb7c7a6b67c685'
             'd0f9a51ec36cdaa19f39f8c455a268d69a7e6c060197490b1150b3fd8ad3ca81')
CONTAINER = ('2a8a0644ee4501c379637c06b335ea558a0e092b78d267f0c1af1d2c5e338405'
             'aecc3bf5d589a0ea484c4568ac7e2ab3329f73aa1588c14e367693b0bb30e7be')
FROM, WIDTH, CLOSE, PROMOTE, PREPARE = 12, 720, 732, 1452, 1454
GROUPS = {
    'binding': {'modelBinding': bytes.fromhex('0100af0100'+SMOL+CONTAINER)},
    'enroll': {'committeeEnrollment': b'MAD2AU01', 'committeeBondConsent': b'MAD2BD01'},
    'proposal': {'proposalCarrier1': b'MAD2PR02', 'proposalCarrier2': b'MAD2HX01'},
    'vote': {'quorumCarrier': b'MAD2QC03'},
    'capital': {'capitalAssignmentCarrier': bytes([1, 0, 140])},
}


def check(ok, why):
    if not ok:
        raise ValueError(why)


def prebound_fleet(native):
    rows = native.get("genesisModels", [])
    return len(rows) == 5 and rows[0].get("boundAtGenesis") is True


def first_listing(native):
    if "genesisModels" not in native:
        return native.get("deferredListing")
    items = native["genesisModels"]
    check(native.get("splitGenesis") is True and "deferredListing" not in native and len(items) in (1,5)
          and items[0]["container"] == CONTAINER and digest(items[0]["acceptedModel"]), "invalid W15 listing")
    return {k:items[0][k] for k in ("model","artifact")}


def check_deferred_listing(native):
    check(native['network'] == 'devnet-1' and native['shortCourtProfile'] is False
          and same(first_listing(native), dict(model=SMOL, artifact=INVENTORY)),
          'first listing requires an unopened MSKPDW09 or legacy MSKPDV09 market')


def number(value, low=0):
    check(type(value) is int and low <= value < 2**64, 'invalid unsigned number')
    return value


def digest(value):
    check(isinstance(value, str) and re.fullmatch('[0-9a-f]{128}', value) and int(value, 16), 'invalid identity')
    return value


def same(a, b):
    return json.dumps(a, sort_keys=True, allow_nan=False) == json.dumps(b, sort_keys=True, allow_nan=False)


def candidate(point):
    return max(number(point['virtual']), number(point['daa'])+1)


def funded_sources(report, report_pin, genesis, peers):
    """Consume the independently retained confirmed ledger. Never assign or allocate funds here."""
    encoded = json.dumps(report, ensure_ascii=False, sort_keys=True, separators=(',', ':'), allow_nan=False).encode()
    check(sha256(encoded).hexdigest() == report_pin and report['status'] == 'CONFIRMED', 'unconfirmed funding')
    confirmed = report['confirmed']
    outputs = confirmed['outputs']
    check(confirmed['genesis'] == genesis and confirmed['nodes'] == list(peers)[:4]
          and len(outputs) == len(report['receipts']) == 49
          and len({digest(r['transactionId']) for r in outputs}) == 49, 'wrong funding scope')
    roles = {role for group in GROUPS.values() for role in group}
    result = {}
    for out, receipt in zip(outputs, report['receipts'], strict=True):
        role = out['purpose']
        if role in roles:
            check(role not in result and out['transactionId'] == receipt['transactionId']
                  and out['label'] == out['sourceLabel'] == receipt['label']
                  and number(out['index']) == 0, 'reused or mismatched bootstrap output')
            result[role] = dict(transactionId=out['transactionId'], index=0)
    check(set(result) == roles, 'missing model grant')
    return result


def read_model_views(peer, point, bond):
    from testnet12_public_fence_preflight import unique_object
    result = {}
    for name, view, key in (('model', 'mad2-admission', SMOL), ('capital', 'capital-assignment', bond),
                            ('market', 'moe3-market', SMOL)):
        reply = peer.call('getPalwFenceSchedule', dict(view=view, key=key))
        check(reply['available'] is True and reply['found'] is True and reply['nowDaa'] == candidate(point),
              'unavailable or stale native view')
        result[name] = json.loads(reply['viewJson'], object_pairs_hook=unique_object)
    return result


def observe_views(fleet, point, bond):
    """Use only the parent's already connected private Fleet, bracketed on the same selection."""
    def read(peer):
        result = read_model_views(peer,point,bond)
        if 'firstExecV4Daa' in fleet.after.get('tb1Generation', {}):
            from testnet12_paid_producer import _view
            result['allocation'] = _view(peer, 'model-allocation', '')
        return result

    def pin():
        check(same(fleet.fleet(synced=True), point) and same(list(fleet.epochs), [0]*8), 'fleet changed')

    check(fleet.after['network'] == 'devnet-1' and fleet.after['build']['sourceCommit'] == PIN
          and fleet.after['build']['privateIntegrationClock'] is True, 'not private edge')
    pin()
    ids = list(fleet.ids)
    rows = fleet._all(read)
    pin()
    check(list(fleet.ids) == ids and len(set(ids)) == len(ids) == len(rows) == 8, 'changed observers')
    return dict(zip(ids, rows, strict=True))


def initial_capital(native, amount):
    """The first execution grant is independent of the Genesis catalog size."""
    total = number(amount, 1)
    ids = [SMOL]
    if "genesisModels" in native:
        first_listing(native)
        ids = [digest(r["model"]) for r in native["genesisModels"]]
        check(ids[0] == SMOL and len(set(ids)) == len(ids) and ids[1:] == sorted(ids[1:]),
              "wrong Genesis capital recipients")
    return [[SMOL, total]]


def continuity_targets(native, amount):
    return [dict(model=model, splitSompi=0 if model == SMOL else value, rewardSompi=0,
                 blockUnits=1000000, userEscrow=False) for model, value in initial_capital(native, amount)]


def check_packet(stage, payloads, premine, amount, anchor, deadline, *, native=None):
    """Public carrier framing only. The native selected-chain checks remain mandatory."""
    check(payloads.keys() == GROUPS[stage].keys() and all(payloads[k].startswith(tag)
          for k, tag in GROUPS[stage].items()), 'wrong or missing model carrier')
    if stage == 'enroll':
        consent = payloads['committeeBondConsent'][8:]
        width = 68 + 2*2592 + 4627
        check(len(consent) == width*4 and {consent[i:i+68] for i in range(0, len(consent), width)}
              == {bytes.fromhex(premine)+struct.pack('<I', k) for k in range(4, 8)}, 'wrong service bonds')
    elif stage == 'proposal':
        data = payloads['proposalCarrier1']
        check(data[72:200].hex() == SMOL+INVENTORY and data[-8:] == struct.pack('<Q', deadline),
              'different proposal class, artifact or deadline')
    elif stage == 'vote':
        data = payloads['quorumCarrier']
        ballot = data[8 + 8 + 4 + 4*2592:]
        row = 4 + 4627
        slots = [int.from_bytes(ballot[i:i+4], 'big') for i in range(65, len(ballot), row)]
        check(data[16:20] == bytes([0, 0, 0, 1]) and ballot[:65] == bytes.fromhex(anchor)+bytes([1])
              and len(ballot) == 65+row*len(slots) and 3 <= len(slots) <= 4
              and slots == sorted(set(slots)) and slots[-1] < 4, 'wrong YES anchor or quorum')
    elif stage == 'capital':
        vector = initial_capital(native if native is not None else {}, amount)
        first = (bytes([1, 0, 140])+bytes.fromhex(premine)+struct.pack('<II', 0, len(vector))
                 + b''.join(bytes.fromhex(model)+struct.pack('<Q', value) for model, value in vector)
                 + struct.pack('<QI', 1, 4627))
        data = payloads['capitalAssignmentCarrier']
        check(data.startswith(first) and len(data) == len(first)+4627, 'different first assignment')


def selected(history, point):
    from testnet12_tb1_continuous_audit import Selected, check_selected_ledger
    check_selected_ledger(history)
    chain = Selected(history)
    tip = point['sink']
    check(next(reversed(chain.blocks)) == tip and chain.daa(tip) == point['daa']
          and chain.blue(tip) == point['blue'] and chain.blocks[tip]['verboseData']['selectedParentHash'] == point['parent'],
          'history does not end at selected point')
    return chain


class EarlyModel:
    """One new private session. Restore by replay of retained public observations, never by resubmission."""
    def __init__(self, *, native, plan, peers, opening, minimum, report, report_pin, funded_point):
        check(native['network'] == 'devnet-1' and native['build']['sourceCommit'] == PIN
              and native['build']['privateIntegrationClock'] is True and native['shortCourtProfile'] is False
              and native['tb1Generation']['rules']['receipt_calendar'] is True
              and digest(native['genesis']) == plan['genesis'] == native['tb1Generation']['rules']['genesis']
              and native['manifestSha256'] == plan['manifestSha256']
              and native['consensusParamsId'] == plan['consensusParams']
              and native['consensusScheduleId'] == plan['consensusSchedule']
              and plan['model']['classId'] == SMOL and len(set(peers)) == len(peers) == 8, 'wrong paid profile')
        if 'firstExecV4Daa' in native['tb1Generation']:
            check_deferred_listing(native)
        rules = native['tb1Generation']['rules']
        check(rules['activation_daa'] == 141 and rules['daa_after_start'] == [[156,162],[162,170],[284,316]],
              'wrong paid generation calendar')
        from testnet12_tb1_edge_worker.first_window import enabled
        self.first_window = enabled(plan)
        self.release = 277 if self.first_window else rules['activation_daa'] + 4 * rules['daa_after_start'][2][1] + rules['daa_after_start'][0][0]
        check(plan['jobs'][0]['watchWindow']['latestExecCloseDaa'] == self.release - 1, 'different paid close')
        self.sources = funded_sources(report, report_pin, native['genesis'], peers)
        self.funded_at = digest(report['confirmed']['block'])
        self.funded_blue = number(funded_point['blue'],1)
        check(funded_point['sink']==self.funded_at and FROM <= number(funded_point['daa']) <= funded_point['virtual'] < CLOSE,
              'wrong selected funding point')
        self.amount = number(plan['model']['capitalSompi'], 1)
        self.native, self.peers = deepcopy(native), list(peers)
        self.premine = digest(native['premineTxid'])
        self.bond = self.premine + ':0'
        check(set(opening) == {'artifactRoot','registrationRef','descriptor','kernelContract','generation'}
              and opening['artifactRoot'] == INVENTORY and number(opening['generation'], 1)
              and all(digest(opening[k]) for k in ('registrationRef','descriptor','kernelContract')), 'wrong opening')
        self.opening = deepcopy(opening)
        self.minimum = {k: number(minimum[k], 1) for k in ('weight','availableSompi','availableBlockUnits')}
        self.records = {}
        self.active = None
        self.deadline = self.authority = self.marker = None
        self.failed = False

    @property
    def next_stage(self):
        return next((s for s in GROUPS if s not in self.records), None)

    def _views(self, point, views, count, *, allocation_from=FROM, width=WIDTH):
        promote = allocation_from + 2*width
        check(set(views) == set(self.peers) and all(same(v, views[self.peers[0]]) for v in views.values()),
              'eight different or absent observations')
        docs = views[self.peers[0]]
        a, c, m = (docs[k] for k in ('model', 'capital', 'market'))
        row = a['model']
        now = candidate(point)
        tip = digest(point['sink'])
        for doc, kind in ((a, 'palwMad2Admission'), (c, 'palwCapitalAssignment'), (m, 'palwMoe3Market')):
            check(doc['kind'] == kind and number(doc['version']) == 1 and number(doc['nowDaa']) == now, 'stale candidate view')
        check(a['selectedBlock'] == c['tipBlock'] == m['selectedBlock'] == tip and a['selectedDaa'] == point['daa']
              and a['commonAdmissionActive'] is True and row['model'] == m['model'] == SMOL
              and row['registeredTirInventoryRoot'] == INVENTORY and row['stopped'] is m['stopped'] is False
              and row['burnPaused'] is False and c['bondActive'] is True and c['bond'] == self.bond
              and c['fence']['status'] == 'active' and c['fence']['allocationFromDaa'] == allocation_from
              and number(c['fence']['allocationEpoch']) == (now-allocation_from)//width, 'wrong clock, model or bond')
        binding = row['containerBinding']
        if prebound_fleet(self.native):
            check(isinstance(binding, dict) and binding.get("containerRoot") == CONTAINER
                  and number(binding.get("boundDaa")) == 0, "missing selected Genesis container")
            # The legacy counters start after a paid binding. No receipt is
            # generated or counted for the manifest itself.
            count += 1
        elif count == 0:
            check(binding is None, 'already bound')
        else:
            check(binding['containerRoot'] == CONTAINER and number(binding['boundDaa']) <= point['daa'], 'wrong binding')
        if count < 2:
            check(a['authorityEnrolled'] is False and a['authority'] is None, 'unexpected prior authority')
        else:
            check(a['authorityEnrolled'] is True and same(a['authority'], self.authority), 'wrong enrollment')
        initial = "genesisModels" in self.native
        if initial:
            check(row["effectiveAdmissionYes"] is row["effectiveAdmissionBlock"] is row["latestProposal"] is None,
                  "unexpected model ballot for W15")
            if len(self.native["genesisModels"]) == 5 or count >= 2:
                check(row["genesisMarket"] is row["authorized"] is row["miningAuthorized"] is row["marketExists"] is True
                      and m["authorized"] is True and m["market"] is not None
                      and row["marketMigrationPending"] is m["wholeMarketMigrationPending"] is False, "missing W15 market")
            else:
                check(row["marketExists"] is False and m["market"] is None, "premature W15 market")
        elif count < 4:
            check(row['effectiveAdmissionYes'] is None, 'unexpected previous decision')
            first_pool = 'firstExecV4Daa' in self.native.get('tb1Generation', {})
            if first_pool or self.native.get('tb1CarriageVersion') == 6:
                check(row['marketExists'] is row['marketMigrationPending'] is False
                      and m['market'] is None and m['wholeMarketMigrated'] is m['wholeMarketMigrationPending'] is False,
                      'market already opened or migrating before the first YES')
                if first_pool and count == 3:
                    from testnet12_tb1_first_exec import observe_proposal
                    observe_proposal(self.native, point, [views[p]['allocation'] for p in self.peers],
                                     model=SMOL, anchor=self.records['proposal']['block'], deadline=self.deadline)
        if not initial and count == 3:
            prop = row['latestProposal']
            check(prop['state'] == 'VOTING' and prop['deadlineExclusive'] == self.deadline > now
                  and prop['anchor'] == self.records['proposal']['block']
                  and prop['generation'] == self.opening['generation']
                  and same(row['pendingAdmissionOpening'], self.opening)
                  and same(row['pendingAdmissionAuthority'], self.authority), 'wrong or expired proposal')
        if not initial and count >= 4:
            check(row['effectiveAdmissionYes'] is row['miningAuthorized'] is row['authorized'] is True
                  and row['effectiveAdmissionAnchor'] == self.records['proposal']['block']
                  and row['effectiveAdmissionBlock'] == self.records['vote']['block']
                  and row['effectiveAdmissionMarker'] == self.marker
                  and same(row['effectiveAdmissionOpening'], self.opening)
                  and same(row['effectiveAdmissionAuthority'], self.authority)
                  and row['marketExists'] is m['authorized'] is True and m['market'] is not None
                  and row['marketMigrationPending'] is m['wholeMarketMigrationPending'] is False,
                  'no matching selected YES, authorized mining or active market')
        if count < (3 if initial else 5):
            check(c['assigned'] is False and c['pending'] is c['effective'] is c['sequence'] is None,
                  'bond already assigned')
        else:
            target = [dict(model=model, amountSompi=value) for model,value in initial_capital(self.native, self.amount)]
            check(c['assigned'] is True and number(c['sequence']) == 1 and number(c['pendingSinceEpoch']) == 0,
                  'wrong capital sequence or epoch')
            if count == (3 if initial else 5):
                check(same(c['pending'], target) and c['effective'] == [] and c['pendingPromotionEpoch'] == 2
                      and c['pendingPromotionDaa'] == promote, 'wrong pending capital')
            else:
                check(same(c['effective'], target) and c['pending'] is c['pendingPromotionEpoch'] is
                      c['pendingPromotionDaa'] is None, 'capital not effective')
                alloc = row['selectedEpochAllocation']
                check(row['selectedAllocationEpoch'] == alloc['epoch'] == 2 and alloc['epochStartDaa'] == promote
                      and row['nextAllocationBoundaryDaa'] == promote+width and isinstance(alloc['weight'], str)
                      and re.fullmatch('[1-9][0-9]*', alloc['weight']) and int(alloc['weight']) >= self.minimum['weight']
                      and all(number(alloc[k]) >= self.minimum[k] for k in ('availableSompi','availableBlockUnits')),
                      'missing or insufficient selected allocation')
        return deepcopy(dict(model=a, capital=c))

    def pin(self, point, views, *, stage, originals, terms):
        """Record the independently reviewed original IDs before the parent carries them."""
        check(not self.failed and self.active is None and stage is not None and stage == self.next_stage,
              'unexpected or repeated setup stage')
        self.failed = True
        check(number(point['blue']) >= self.funded_blue and (point['blue']>self.funded_blue or point['sink']==self.funded_at)
              and FROM <= number(point['daa']) <= point['virtual'] < CLOSE
              and candidate(point) < CLOSE, 'too early or missed epoch zero')
        self._views(point, views, len(self.records))
        check(set(originals) == set(GROUPS[stage]) and all(set(r) == {'transactionId','signedHash'}
              for r in originals.values()), 'wrong original set')
        for key in ('transactionId','signedHash'):
            values = [digest(r[key]) for r in originals.values()]
            check(len(set(values)) == len(values) and all(r[key] not in values for saved in self.records.values()
                  for r in saved['originals'].values()), 'repeated original')
        if stage == 'enroll':
            self.authority = dict(policy=digest(terms['policy']), rosterMarker=digest(terms['rosterMarker']),
                                  version=number(terms['version']))
        if stage == 'proposal':
            self.deadline = number(terms['deadlineExclusive'])
            check(candidate(point) < self.deadline <= 4136, 'proposal deadline outside committee term')
        if stage == 'vote':
            check(terms['yes'] is True and terms['anchor'] == self.records['proposal']['block']
                  and terms['deadlineExclusive'] == self.deadline, 'changed ballot')
            self.marker = digest(terms['decisionMarker'])
        self.active = deepcopy((point, originals))
        self.failed = False

    def _ancestry(self, chain):
        check(self.funded_at in chain.blocks and chain.blue(self.funded_at)==self.funded_blue, 'lost selected funding checkpoint')
        for saved in self.records.values():
            block, child = saved['block'], saved['child']
            check(chain.cuts[saved['blue']] == block and chain.blocks[child]['verboseData']['selectedParentHash'] == block
                  and chain.header(block)['hashMerkleRoot'] == saved['bodyRoot']
                  and chain.header(child)['acceptedIdMerkleRoot'] == saved['acceptedRoot']
                  and all(chain.accepted[r['transactionId']] == child and chain.transactions[r['transactionId']][0] == block
                          for r in saved['originals'].values()), 'changed selected receipt')

    def accepted(self, point, history, views):
        check(not self.failed and self.active is not None, 'no pending original')
        self.failed = True
        stage = self.next_stage
        before, originals = self.active
        chain = selected(history, point)
        self._ancestry(chain)
        block = point['parent']
        head = chain.header(block)
        check(chain.blue(self.funded_at) <= before['blue']
              and chain.blocks[block]['verboseData']['selectedParentHash'] == before['sink']
              and chain.cuts[before['blue']] == before['sink'] and chain.daa(before['sink']) == before['daa']
              and chain.daa(block) == before['virtual'] and before['blue'] < chain.blue(block) < point['blue']
              and point['daa'] < CLOSE, 'wrong parent, clock or late acceptance')
        if self.records:
            check(before['blue'] >= list(self.records.values())[-1]['blue']+1, 'reversed setup sequence')
        payloads = {}
        for role, row in originals.items():
            tid = row['transactionId']
            source, payload = chain.carrier(tid, block, through=point['sink'])
            tx = chain.transactions[tid][1]
            check(source == block and chain.accepted[tid] == point['sink']
                  and len(tx['inputs']) == len(tx['outputs']) == 1 and tx['inputs'][0]['signatureScript']
                  and same(tx['inputs'][0]['previousOutpoint'], self.sources[role])
                  and tx['verboseData']['hash'] == row['signedHash'], 'different original, fee purpose or acceptance')
            payloads[role] = payload
        check_packet(stage, payloads, self.premine, self.amount, self.records.get('proposal', {}).get('block'), self.deadline, native=self.native)
        if stage in ('proposal', 'vote'):
            check(chain.daa(block) < self.deadline, 'original vote deadline reached')
        if stage == 'enroll':
            self.authority['block'] = block
        self.records[stage] = dict(originals=originals, block=block, blue=chain.blue(block), child=point['sink'],
                                   daa=point['daa'], bodyRoot=head['hashMerkleRoot'],
                                   acceptedRoot=chain.header(point['sink'])['acceptedIdMerkleRoot'])
        self._views(point, views, len(self.records))
        if stage == 'vote' and 'firstExecV4Daa' in self.native.get('tb1Generation', {}):
            from testnet12_tb1_first_exec import observe
            self.records[stage]['firstExec'] = observe(
                self.native, point, [views[p]['allocation'] for p in self.peers], model=SMOL)
        self.active = None
        self.failed = False
        return deepcopy(self.records[stage])

    def effective(self, point, history, views):
        if getattr(self,'first_window',False):
            from testnet12_tb1_edge_worker.first_window import check_budget
            check(not self.failed and self.active is None and self.next_stage is None
                  and 157 <= number(point['daa']) <= number(point['virtual']) < self.release-1,
                  'outside original first EXEC preparation')
            self._ancestry(selected(history,point))
            result = self._views(point,views,5)
            replies = [views[p]['allocation'] for p in self.peers]
            check_budget(self.native,point,replies,SMOL)
            result['first_allocations'] = deepcopy(replies)
            return result
        check(not self.failed and self.active is None and self.next_stage is None
              and PREPARE <= number(point['daa']) and number(point['virtual']) < self.release, 'outside G5 preparation')
        chain = selected(history, point)
        self._ancestry(chain)
        return self._views(point, views, 6)

    def observer(self, fleet, base_observe):
        """Wrap paid_transition.Prepare.observe. base_observe returns only non-model live fields."""
        def observe(point):
            check(same(fleet.after, self.native) and list(fleet.ids) == self.peers, 'foreign model fleet')
            live = base_observe(deepcopy(point))
            check(set(live) == {'history','peers','aux','quotes'}, 'do not preload model or capital')
            result = self.effective(point, live['history'], observe_views(fleet, point, self.bond))
            check(same(fleet.fleet(synced=True), point), 'selection moved during preparation')
            return dict(live, **result)
        return observe


class ParentHook:
    """Supply observe before drive_paid.main constructs its Fleet. Never sign or broadcast here."""
    def __init__(self, gate, *, base_observe, guard):
        self.gate = gate
        self.guard = guard
        self.base_observe = base_observe
        self.fleet = None

    def attach(self, fleet):
        check(self.fleet is None and list(fleet.ids) == self.gate.peers and same(fleet.after, self.gate.native)
              and same(list(fleet.epochs), [0]*8), 'unexpected or repeated driver attachment')
        self.fleet = fleet

    def _read(self, point):
        check(self.fleet is not None and self.guard() is True and same(self.fleet.after, self.gate.native)
              and list(self.fleet.ids) == self.gate.peers, 'expired or foreign session')
        return observe_views(self.fleet, point, self.gate.bond)

    def before_carry(self, point, *, stage, originals, terms):
        self.gate.pin(point, self._read(point), stage=stage, originals=originals, terms=terms)

    def after_carry(self, point, history):
        receipt = self.gate.accepted(point, history, self._read(point))
        check(self.guard() is True and same(self.fleet.fleet(synced=True), point), 'selection changed after acceptance')
        return receipt

    def observe(self, point):
        check(self.fleet is not None and self.guard() is True, 'no active parent')
        result = self.gate.observer(self.fleet, self.base_observe)(point)
        check(self.guard() is True, 'expired during live observation')
        return result
