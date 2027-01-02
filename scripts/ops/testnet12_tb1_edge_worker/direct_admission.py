"""One W13 MAD2 opening under the predecessor's existing eight-node preparation lock."""
from types import SimpleNamespace
import os
import time

from paid_model_admission_fleet import admission_pin
from palw_fleet_pin import selected
from protected_claim_observation import require, unsigned, hash64
from testnet12_selected_carrier import batch_receipts
import testnet12_tb1_paired_model as model
import testnet12_tb1_paired_review as review
from . import direct_allocation as funds, direct_launch as launch

m, g, f = model.m, model.g, model.f


def _stages(meta):
    if "genesisReference" not in meta:
        return tuple(g.GROUPS)
    if meta.get("boundAtGenesis") is True:
        return ("enroll", "capital")
    return ("binding", "enroll", "capital")


def window(meta, activation, annex):
    """Only paid stages consume source/child pairs. Preserve the original enrollment cut."""
    stages = _stages(meta)
    start = max(unsigned(activation), unsigned(meta['serviceFromDaa']))
    binding = unsigned(meta['bindingFromDaa'])
    allocation = unsigned(meta['allocationFromDaa'])
    if "binding" in stages:
        start -= 2
        require(start >= binding >= allocation and binding+2 == meta['serviceFromDaa'], 'inactive Genesis binding')
    else:
        require(binding == 0 and allocation <= meta['serviceFromDaa'], 'expected a prebound Genesis model')
    last = start + 2*len(stages)
    require(last + 1 < min(unsigned(annex), unsigned(meta['deadlineExclusive']),
                          unsigned(meta['serviceUntilExclusive'])), 'insufficient pre-annex MAD2 positions')
    return start, last


def preparation(book, proposal, remaining):
    return _preparation(book, proposal, remaining)[0]


def _preparation(book, proposal, remaining):
    """Lower bound for this single-Heartbeat prefix, with no pre-mined selected blocks."""
    meta = book['admission']
    activation = unsigned(proposal['activation_daa'])
    start, last = window(meta,activation,proposal['exec_annex']['activation_daa'])
    # Genesis never enters the DAA window. The first HB is at DAA zero.
    # Each lane spends only confirmed change, never a mempool ancestor.
    lanes = book['lanes']
    rounds = funds.funding_rounds(lanes)
    funding = rounds[-1]["childDaa"]
    require(0 < funding <= start
            and funding < min(activation,unsigned(proposal['maturity']['from_daa'])), 'owner funding cannot precede Genesis binding or enrollment')
    interval = unsigned(meta['heartbeatIntervalMs'])
    require(interval == 120_000 and last*interval < remaining*1000,
            'insufficient preparation time for ordinary Heartbeats')
    binding = "binding" in _stages(meta)
    return dict(earliestFundingDaa=funding,bindingParentDaa=start if binding else None,
                enrollmentParentDaa=start+2 if binding else start,
                capitalChildDaa=last,heartbeatIntervalMs=interval,minimumElapsedMs=last*interval), rounds


def market_opening(calendar, activation, remaining):
    """Necessary wall time for this one-leader prefix, never a selected RateClock sample.

    The market query needs a selected block at or after the annex. The current
    predecessor has only Heartbeats until then. DAA 0 can be immediate. Neither
    a virtual score nor the capital receipt is a selected listing.
    """
    cut = unsigned(activation)
    interval = unsigned(calendar['heartbeatIntervalMs'])
    capital = unsigned(calendar['capitalChildDaa'])
    require(interval == 120_000 and capital+1 < cut
            and unsigned(calendar['minimumElapsedMs']) == capital*interval,
            'different single-leader market calendar')
    earliest = unsigned(cut*interval)
    require(earliest < remaining*1000,
            f'W13 selected market DAA {cut} requires at least {earliest} ms before operation'
            f' (capital child DAA {capital}, remaining {int(remaining*1000)} ms)')
    return earliest


def initial_calendar(book, proposal, role, fixed, remaining):
    """Necessary wall time with a single recovery producer and no earned work.

    No control edge advances DAA. Even if all four registrations fit at
    the opening DAA, one more DAA is required before Start. Do not credit
    either Blue progress or a Ready receipt from this lower bound.
    """
    from paid_direct_genesis import AUTH_DEPTH
    prefix, rounds = _preparation(book, proposal, remaining)
    market = unsigned(proposal['exec_annex']['activation_daa'])
    market_ms = market_opening(prefix, market, remaining)
    opening = unsigned(role['activation_daa'])
    start_parent = unsigned(opening + AUTH_DEPTH['daa'])
    require(fixed['registrationVersion'] == AUTH_DEPTH['version']
            and market < opening and start_parent < unsigned(fixed['startUntilDaa']),
            'no stable registration parent before initial Start expiry')
    floor = unsigned(start_parent * prefix['heartbeatIntervalMs'])
    split = fixed.get('splitGenesis') is True
    require(all(('secondRoot' in lane) == split for lane in book['lanes']),
            'funding differs from selected Genesis version')
    require(split or floor < remaining * 1000,
            f'initial Start parent DAA {start_parent} requires at least {floor} ms before operation')
    return dict(prefix=prefix, marketDaa=market, marketMinimumMs=market_ms, roleDaa=opening,
                earliestStartParentDaa=start_parent, minimumElapsedMs=market_ms if split else floor,
                earliestStartParentMs=floor, registrationInOperation=split,
                registrationDepth={k:AUTH_DEPTH[k] for k in ('selectedEdges','blue','daa')},
                fundingRounds=rounds,
                jointReadyObserved=False, launchAuthorized=False)


def _ordered_ids(stage, originals):
    roles = g.GROUPS[stage]
    require(originals.keys() == roles.keys(), 'different MAD2 original roles')
    ids = {hash64(originals[k]['transactionId']):hash64(originals[k]['signedHash']) for k in roles}
    require(len(ids) == len(roles) == len(set(ids.values())), 'duplicated MAD2 original')
    return ids


class _Review(review.Review):
    """Use the same command allowlist, one-shot owner input and packet review as the earlier CLI."""
    def __init__(self, worker, cli, wire):
        self.original = worker
        self.p = worker
        self.w = SimpleNamespace(root=worker.root, cli=cli)
        owner = str(worker.root/'node-1/keys/bond-0-owner.seed')
        self.inv = SimpleNamespace(admission=worker.plan, admission_pin=worker.plan_pin,
                                   public={owner:wire[model.BOND_START:model.BOND_START+model.KEY_WIDTH]})
        self.last = self.supplier = None

    def guard(self):
        self.original.guard(self.stage,self.point)


class _Packets(m.Batches):
    def __init__(self, session, directory, report_pin, coins):
        self.session, self.directory, self.report_pin = session, directory, report_pin
        self.coins, self.pins = coins, {}


def _point(peers, native, ids, block, epochs):
    before = admission_pin(peers,block,native,map)
    cp = before['checkpoint']
    nodes = before['nodes']
    head = selected(peers[0],block)
    require([r['peer'] for r in nodes] == ids and [r['importEpoch'] for r in nodes] == epochs
            and head['block'] == cp['block'] == block and head['blue'] == cp['blue'] and head['daa'] == cp['daa']
            and all(r['sink'] == block for r in nodes), 'different W13 MAD2 selection or import')
    return dict(sink=block, daa=cp['daa'], blue=cp['blue'], parent=head['parent'], virtual=nodes[0]['virtualDaa'])


def _acceptance(peers, before, child, market, stage, check):
    originals = market.originals(stage)
    wanted = _ordered_ids(stage, originals)
    require(child['blue'] == before['blue']+2 and child['daa'] == before['virtual']+1,
            'unexpected MAD2 acceptance position')
    agreed = None
    for peer in peers:
        check()
        receipts = batch_receipts(peer,before['sink'],child['sink'],wanted)
        source = child['parent']
        require(receipts.keys() == wanted.keys() and all(r is not None and r['parent'] == source
                and r['sources'] == [source] and r['transactionId'] == tid and r['signedHash'] == wanted[tid]
                and r['acceptingBlock'] == child['sink'] and r['acceptingDaa'] == child['daa']
                for tid,r in receipts.items()), 'missing or split MAD2 selection')
        require(agreed is None or g.same(agreed,receipts), 'MAD2 acceptance differs across the fleet')
        agreed = receipts
        body = peer.call('getBlock',dict(hash=source,includeTransactions=True))['block']
        require(body['verboseData']['selectedParentHash'] == before['sink']
                and market.check_body(stage,body) == source, 'different MAD2 source')
    require(len(peers)==8 and agreed is not None, 'eight MAD2 confirmations required')
    return agreed


class _Admission:
    def __init__(self, root, cfg, prefix, inspected, replay, peers, ids, book, stock, check):
        from testnet12_tb1_paired_resources import install_ballots
        self.root, self.check = root, check
        native = inspected['native']
        self.native, self.peers, self.ids = native, peers, ids
        self.epochs = [n['importEpoch'] for n in replay['nodes']]
        self.report_pin = f.pin(book)
        self.meta = meta = book['admission']
        base = native['isolatedGc2']
        self.start, self.last = window(meta,base['activationDaa'],base['execAnnex']['activationDaa'])
        self.stop = min(unsigned(native['isolatedGc2']['execAnnex']['activationDaa']),meta['deadlineExclusive'])
        self.plan = dict(version=1,genesis=native['genesis'],manifestSha256=native['manifestSha256'],
                         opening=meta['opening'],amountSompi=meta['assignmentSompi'],proposalId=meta['proposalId'],
                         deadlineExclusive=meta['deadlineExclusive'],voteSlots=meta['voteSlots'],
                         serviceUntilExclusive=meta['serviceUntilExclusive'],
                         ballotDirectories=[str(root/f'node-{i+1}/ballot-journal') for i in range(4)],
                         payerAddress=stock['payerAddress'],payerKeyFile=stock['payerKeyFile'])
        self.plan_pin = f.pin(self.plan)
        self.manifest,self.terms,self.grants = stock['manifest'],meta['authority'],stock['grants']
        self.binding,self.candidate = model.materials(meta['opening'])
        self.session = SimpleNamespace(native=native,peers=ids,bond=hash64(native['premineTxid'])+':0',
            amount=meta['assignmentSompi'],premine=native['premineTxid'],opening=meta['opening'],
            deadline=meta['deadlineExclusive'],service_until=meta['serviceUntilExclusive'],authority=None,records={},marker=None)
        self.model_dir = root/'direct-prefix-run'/'model'
        model.reserve(self.model_dir)
        self.market = _Packets(self.session,self.model_dir,self.report_pin,stock['coins'])
        self.cli = launch.executable(cfg['workerBinary'], cfg['sourceCommit'])
        self.binary = cfg['workerBinary']
        self.p2 = inspected['p2']
        profile,wire = launch.profile(root)
        topology = prefix['topology']
        require(profile == topology['profile'] and native['manifestSha256']==profile[2]
                and cfg['sourceCommit']==native['build']['sourceCommit']==book['identity']['sourceCommit']
                and native['network']=='devnet-1' and native['tb1CarriageVersion']==6
                and len(peers)==len(set(ids))==8 and cfg['clock']=={'mode':'wall'}
                and meta['planId']==self.manifest['planId'] and meta['serviceFromDaa']<self.stop
                and str(launch.pinned(self.p2))==self.p2['path'], 'unbound MAD2 custody or activation')
        self.prefix = funds.wallet_command(self.cli,topology,0)[1:] + ['--gc2-isolated-profile',self.p2['path'],self.p2['sha256']]
        self.readback = _Review(self,self.cli,wire)
        self.approve,self.key_stdin,self.invoke,self.review = (self.readback.approve,self.readback.key,
                                                            self.readback.invoke,self.readback.review)
        self.profile = profile
        self.identity = dict(identity={k:native[k] for k in ('network','genesis','consensusParamsId','consensusScheduleId')},
                             peers=ids)
        model.save(self.model_dir/'plan.json',f.encoded(self.plan))
        if "genesisModels" in native:
            require(meta.get("genesisReference") == native["genesisModels"][0]["acceptedModel"]
                    and (meta.get("boundAtGenesis") is True) == g.prebound_fleet(native)
                    and not meta["voteSlots"] and meta["proposalId"] is None, "unexpected W15 ballot authority")
        else:
            require("genesisReference" not in meta, "legacy model needs a decision")
            install_ballots(root,wire,self.plan,check)

    def guard(self,stage,point):
        self.check()
        require(stage == self.stage and self.point == point and stage not in self.session.records
                and f.pin(self.plan)==self.plan_pin and f.pin(funds.pay._read(self.root/'direct-allocation.json'))==self.report_pin
                and launch.profile(self.root)[0] == self.profile and not os.path.lexists(self.root/'STOP'),
                'expired or replaced MAD2 operation')
        dag = self.peers[0].call('getBlockDagInfo',{})
        require(dag['sink']==point['sink'] and dag['virtualDaaScore']==point['virtual']
                and g.candidate(point)<self.stop, 'changed MAD2 parent or deadline')

    def observe(self, point):
        s = self.session
        self.check()
        earliest = self.meta['serviceFromDaa'] if s.records or g.prebound_fleet(self.native) else self.meta['bindingFromDaa']
        require(earliest <= point['daa'] <= point['virtual'] and g.candidate(point)<self.stop,
                'no current MAD2 service before the annex')
        for record in s.records.values():
            for peer in self.peers:
                require(selected(peer,record['child'])['parent']==record['block'], 'lost accepted MAD2 ancestry')
        views = {i:g.read_model_views(p,point,s.bond) for i,p in zip(self.ids,self.peers,strict=True)}
        result = g.EarlyModel._views(s,point,views,len(s.records),
                                     allocation_from=self.meta['allocationFromDaa'],width=self.meta['epochDaa'])
        require(g.same(point,_point(self.peers,self.native,self.ids,point['sink'],self.epochs)), 'changed MAD2 view')
        self.check()
        return result

    def inputs(self):
        self.guard(self.stage,self.point)
        require(launch.executable(self.binary,self.native['build']['sourceCommit'])==self.cli
                and str(launch.pinned(self.p2))==self.p2['path'], 'changed MAD2 binary or P2 manifest')
        coins = [self.market.coins[k] for k in g.GROUPS[self.stage]]
        cuts = funds._alive(self.peers,self.identity)
        require(all(row[:2]==(self.point['sink'],self.point['virtual']) for row in cuts), 'stale MAD2 payment read')
        funds._free(self.peers,cuts,[f.coin(c['transactionId'],0,c['amountSompi'],c['address'],c['accepted']) for c in coins])
        self.observe(self.point)

    def carry(self, stage, point):
        self.stage,self.point = stage,point
        r,s = self.readback,self.session
        r.stage,r.point,r.directory = stage,point,self.model_dir/(stage+'.cli')
        self.inputs()
        model.reserve(r.directory)
        commitment = None
        if stage=='vote':
            _,commitment = m.proposal_wire(s.opening,s.authority,self.plan,b'MAD2HX01'+m.raw(self.candidate['programDisclosureHex']))
        raw = model.Stage(self,stage,point,r.directory,commitment).prepare()
        self.inputs()
        bundle = self.market._checked(point,stage,raw['packet'],raw['receipt'],raw['review'],raw['review_pin'],commitment)
        ids = _ordered_ids(stage,self.market.originals(stage))
        require(len(ids)==len(bundle['packets']) and all(m.transaction_hash(tx,identifier=True)==tid
                and m.transaction_hash(tx)==ids[tid] for tid,tx in zip(ids,bundle['packets'],strict=True)),
                'changed or split MAD2 dispatch')
        doc = dict(version=1,genesis=self.native['genesis'],block=point['sink'],stage=stage,
                   review=raw['review_pin'],funding=self.report_pin,ids=ids)
        self.guard(stage,point)
        model.save(self.model_dir/(stage+'.dispatch.json'),f.encoded(doc))
        require(r.consume(doc) is True, 'unreviewed MAD2 dispatch')
        for tid,tx in zip(ids,bundle['packets'],strict=True):
            self.guard(stage,point)
            reply = self.peers[0].call('submitTransaction',dict(transaction=tx,allowOrphan=False))
            require(reply['transactionId']==tid, 'MAD2 submission reply mismatch')
        model.save(self.model_dir/(stage+'.submitted.json'),f.encoded(dict(intent=f.pin(doc),submitted=list(ids),accepted=False)))
        return raw['review']['terms']

    def follow(self, block):
        point = _point(self.peers,self.native,self.ids,block,self.epochs)
        require(point['daa'] == self.start, 'missed first MAD2 position')
        stages = _stages(self.meta)
        for stage in stages:
            require(point['virtual'] == point['daa']+1 and point['daa']+2 <= self.last,
                    'no consecutive MAD2 positions')
            terms = self.carry(stage,point)
            while True:
                self.check()
                sinks = {hash64(p.call('getBlockDagInfo',{})['sink']) for p in self.peers}
                if len(sinks)==1 and point['sink'] not in sinks:
                    tip = sinks.pop()
                    head = selected(self.peers[0],tip)
                    require(head['daa']<self.stop, 'reached annex before MAD2 acceptance')
                    if head['parent']!=point['sink']:
                        child = _point(self.peers,self.native,self.ids,tip,self.epochs)
                        break
                time.sleep(.25)
            proof = _acceptance(self.peers,point,child,self.market,stage,self.check)
            s = self.session
            s.records[stage] = dict(block=child['parent'],child=child['sink'],receipts=proof)
            if stage=='enroll':
                s.authority = dict(terms,block=child['parent'])
            if stage=='vote':
                s.marker = hash64(terms['decisionMarker'])
            state = self.observe(child)
            model.save(self.model_dir/(stage+'.selected.json'),f.encoded(dict(point=child,proof=proof,state=state)))
            point = child
        require(point['daa'] == self.last, 'incomplete MAD2 sequence')
        return point['sink']

    def confirm(self, admission):
        s = self.session
        row = admission['models'][g.SMOL][1]['model']
        if "genesisModels" in self.native:
            from paid_model_admission_fleet import selected_reference
            require(admission["point"]["block"] == s.records["capital"]["child"]
                    and tuple(s.records) == _stages(self.meta)
                    and selected_reference(row) == self.meta["genesisReference"], "different selected W15 model")
            return
        require(admission['point']['block'] == s.records['capital']['child']
                and row['effectiveAdmissionYes'] is True
                and row['effectiveAdmissionBlock'] == s.records['vote']['block']
                and row['effectiveAdmissionAnchor'] == s.records['proposal']['block']
                and row['effectiveAdmissionMarker'] == s.marker
                and g.same(row['effectiveAdmissionAuthority'],s.authority)
                and g.same(row['effectiveAdmissionOpening'],s.opening), 'different W13 admission at handoff')
