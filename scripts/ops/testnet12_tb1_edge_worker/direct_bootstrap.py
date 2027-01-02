"""W13 owner checkpoint to the two ordinary, read-only native P2 inspections.

Keep the four owner journals in place. Neither the RPC observation nor a
successful inspection is an activation grant.
"""
from contextlib import ExitStack, closing
from hashlib import sha256
import json
import os
import time

from devnet_verification import unique
from paid_devnet_checkpoint_four import independent_stores
from protected_claim_observation import hash64, require, unsigned
from testnet12_mad2_payments import canonical, private_directory, retained
from testnet12_migration_copy import file_inventory
from . import direct_launch as launch
from .direct_allocation import pay, f


def _save(path, raw):
    retained(path,raw)
    return dict(path=str(path),sha256=sha256(raw).hexdigest())


def journal_rows(root, book, receipts):
    """Take the baseline at the selected funding barrier, before stopping the fleet."""
    require(len(book['lanes'])==4, 'expected four signing owners')
    genesis = hash64(book['identity']['genesis'])
    rows, checked = {}, []
    for i,lane in enumerate(book['lanes']):
        directory = root/f'node-{i+1}'/'journal'
        private_directory(directory)
        require(lane['seat']==i and pay._same(pay._read(directory/'allocation.json'),
                dict(planSha256=f.pin(book), seat=i, root=lane['root'])), 'different signing owner')
        labels = set()
        for row in lane['rows']:
            term = f.terms(dict(identity=book['identity'],payer=lane['payer']),row,dict(outpoint=row['source']))
            folder = directory/term['journalId']
            require(folder.parent==directory/genesis and folder.name not in labels, 'reused allocation journal')
            labels.add(folder.name)
            entry = pay._read(folder/'receipt.json')
            native = folder/'native'
            names = pay._names(native)
            require(names in (pay.DELIVERED.keys(),pay.DELIVERED.keys()-{'ack.json'}),
                    'missing original dispatch or native signing record')
            signed = {k:pay._read(native/k,pay.DELIVERED[k]) for k in names}
            require(entry['label']==row['label'] and entry['journalSha256']==f.pin(signed),
                    'different selected signing journal')
            checked.append(entry)
        require(labels and pay._names(directory)=={genesis,'allocation.json'}
                and pay._names(directory/genesis)==labels, 'different owner journal inventory')
        files = file_inventory(directory)
        inventory = []
        for name in sorted(files):
            raw = pay._bytes(directory/name)
            inventory.append(dict(path=name,bytes=len(raw),sha256=sha256(raw).hexdigest()))
        after = file_inventory(directory)
        require(after.keys()==files.keys() and all(os.path.samestat(meta,after[k])
                and after[k].st_mtime_ns==meta.st_mtime_ns and after[k].st_size==meta.st_size
                for k,meta in files.items()), 'journal changed during inventory')
        rows[str(i+1)] = inventory
    require(pay._same(checked,receipts), 'different selected owner receipts')
    return rows


def owner_sources(root, prepared, report, book, confirmation, guard):
    """Match eight distinct archives to the eight stopped processes; only seats 1..4 signed."""
    guard()
    logs = root/'direct-predecessor-run'
    cfg = prepared['launch']
    point = report['checkpoint']
    approved = f.pin(book)
    require(book['launchSha256']==f.pin(prepared) and book['session']==cfg['session']
            and book['identity']['genesis']==point['genesis']==cfg['genesis']
            and point['params']==cfg['consensusParamsId'] and point['schedule']==cfg['consensusScheduleId']
            and point['block']!=point['genesis'] and report['confirmationSha256']==f.pin(confirmation)
            and confirmation['kind']=='confirmed' and confirmation['planSha256']==approved,
            'different original checkpoint or funding confirmation')
    peers = [row['peer'] for row in report['nodes']]
    require(len(set(peers))==len(peers)==len(prepared['specs'])==8
            and all(n['sink']==point['block'] and n['selectedDaa']==point['daa'] for n in report['nodes'])
            and pay._same(pay._read(logs/'connected.json'),dict(peers=peers,genesis=cfg['genesis'],
                                                             predecessorSha256=f.pin(prepared))),
            'different connected owners or selected sink')
    pids = []
    for i,spec in enumerate(prepared['specs'],1):
        proc = pay._read(logs/f'node-{i}.json')
        require(proc['specSha256']==f.pin(spec) and type(proc['pid']) is int and proc['pid']>0,
                'different predecessor process')
        pids.append(proc['pid'])
    require(len(set(pids))==8 and pay._same(pay._read(logs/'stopped.json'),
            dict(exits=[0]*8,issues=[],pids=pids)), 'predecessor shutdown not confirmed')
    homes = [root/f'node-{i}' for i in range(1,9)]
    stores = independent_stores(homes)
    records = journal_rows(root,book,confirmation['receipts'])
    require(f.pin(records)==report['journalsSha256'], 'journal changed after selection')
    sources = []
    for home,store in zip(homes[:4],stores[:4],strict=True):
        archive = home/'predecessor-openings'
        private_directory(archive)
        sources.append(dict(consensusDb=store['consensusDb'],journal=str(home/'journal'),archive=str(archive)))
    guard()
    baseline = _save(root/'direct-journal-baseline.json',
                     canonical(dict(verifiedPeers=4,checkpoint=point,journals=records)))
    pin = _save(root/'direct-bootstrap-sources.json',canonical(dict(version=1,journalBaseline=baseline['path'],
                journalBaselineSha256=baseline['sha256'],sources=sources)))
    require(pay._same(launch._sources(root,cfg,pin),point), 'changed bootstrap checkpoint')
    _save(root/'direct-predecessor-stores.json',canonical(dict(stores=stores,sources=pin,
          checkpointSha256=f.pin(report),preparationSha256=report['preparationSha256'])))
    guard()
    return pin


def _observed_terms(root, cfg, point, sources, spec, clock, check):
    """Discover the seven commitments before constructing any profile. Never install this read."""
    from paid_autonomous_four import _preflight_output
    target = spec['bootstrap']
    require(set(target) == {'block', 'daa_score', 'blue_score', 'legacy_identity', 'legacy_schedule'}
            and cfg['manifestSha256'] == launch.profile(root)[0][2]
            and pay._same(point, launch._sources(root, cfg, sources))
            and target['block'] == point['block'] and target['daa_score'] == point['daa']
            and target['blue_score'] == point['blue'] and point['daa'] < spec['activation_daa'],
            'different funding selection or proposed commitments')
    selection = dict(block=point['block'], activation_daa=spec['activation_daa'], history=spec['history'])
    pin = _save(root/'direct-funding-point.json', canonical(selection))
    argv = launch.inspection(root, cfg['nodeBinary'], cfg['sourceCommit'])
    argv += launch._flags('--observe-w13-funding', pin) + launch._flags('--gc2-bootstrap-sources', sources)
    check()
    raw = _preflight_output(argv, clock.prep['preparationSeconds'], clock.until,
                            env=launch.local.environment(root), cwd=root)
    check()
    require(0 < len(raw) <= 8 << 20, 'invalid funding observation length')
    result = json.loads(raw, object_pairs_hook=unique)
    rows = result.pop('fourDbBootstrapInventory')
    require(pay._same(result, dict(activationAuthorized=False, sourceCommit=cfg['sourceCommit'],
            genesis=cfg['genesis'], manifestSha256=cfg['manifestSha256'], selectionSha256=pin['sha256'],
            sourcesSha256=sources['sha256'])) and type(rows) is list and len(rows) == 4
            and all(pay._same(row, rows[0]) for row in rows), 'incomplete or conflicting funding observation')
    row = rows[0]
    require(row['point'] == point['block'] and unsigned(row['daa']) == point['daa']
            and unsigned(row['blue']) == point['blue'] and row['utxo'] == point['utxoCommitment'],
            'funding inventory differs from the eight-node checkpoint')
    roots = dict(palw_state=hash64(row['palw']), utxo_state=hash64(row['utxo']),
                 evm_state=row['evm'] if row['evm'] == '0'*128 else hash64(row['evm']),
                 effective_order=hash64(row['effectiveOrder']), certified_index=hash64(row['certifiedIndex']),
                 pending_liabilities=hash64(row['pendingLiabilities']), retained_material=hash64(row['retainedMaterial']))
    _save(root/'direct-funding-inventory.json', raw)
    return _save(root/'direct-observed-p2-terms.json', canonical(dict(spec, bootstrap=dict(target, **roots)))), rows


def inspect_twice(root, clock, *, terms, guard):
    """Require the same four native DB observations for JSON proposal and exact Borsh reinspection."""
    from paid_autonomous_four import _preflight_output
    prepared = pay._read(root/'direct-predecessor-launch.json')
    book = pay._read(root/'direct-allocation.json')
    confirmation = pay._read(root/'direct-allocation-confirmed.json',4<<20)
    report = pay._read(root/'direct-predecessor-checkpoint.json')
    cfg = prepared['launch']
    point = report['checkpoint']
    require(report['preparationSha256']==f.pin(clock.prep), 'different owner preparation')

    def check():
        guard()
        clock.check_allocation(f.pin(prepared),f.pin(book))
        launch.space(root)
        require(not os.path.lexists(root/'STOP'), 'stopped before P2 adoption')

    def read(name, **selector):
        check()
        argv = launch.audit_argv(root,cfg,sources=sources,**selector)
        data = _preflight_output(argv,clock.prep['preparationSeconds'],clock.until,
                                 env=launch.local.environment(root),cwd=root)
        check()
        require(0<len(data)<=8<<20, 'invalid inspection length')
        native = json.loads(data,object_pairs_hook=unique)
        _save(root/name,data)
        wire = launch.candidate_bytes(cfg,native,checkpoint=point)
        require(native['fourDbBootstrapInventory'][0]['utxo']==point['utxoCommitment'],
                'different selected UTXO commitment')
        return native,wire

    check()
    original = pay._read(root/'direct-predecessor-stores.json')
    require(original['checkpointSha256']==f.pin(report) and original['preparationSha256']==f.pin(clock.prep),
            'different stopped predecessor checkpoint')
    launch._sources(root,cfg,original['sources'])
    sources = owner_sources(root,prepared,report,book,confirmation,check)
    require(pay._same(original['sources'],sources), 'changed original source pin')
    spec = launch._json(root, terms, 32768)
    observations = None
    if 'history' in spec and 'palw_state' not in spec['bootstrap']:
        terms, observations = _observed_terms(root, cfg, point, sources, spec, clock, check)
    first,wire = read('direct-p2-proposal.json',terms=terms)
    if observations is not None:
        candidate = first['initialP2Candidate']
        require(candidate['matchesPinnedBootstrap'] is True and candidate['inputProfileId'] == candidate['profileId']
                and pay._same(observations, first['fourDbBootstrapInventory']), 'changed observed P2 inventory')
    p2 = _save(root/'direct-p2.borsh',wire)
    second,checked = read('direct-p2-reinspection.json',p2=p2)
    require(wire==checked and first['initialP2Candidate']['profileId']==second['initialP2Candidate']['profileId']
            and pay._same(first['fourDbBootstrapInventory'],second['fourDbBootstrapInventory']),
            'different native P2 observations')
    launch._audited(root,cfg,sources,p2,second)
    check()
    return dict(sources=sources,p2=p2,native=second)


def _parents(body, block):
    head,meta = body['header'],body['verboseData']
    require(meta['hash']==head['hash']==block and body['transactions'], 'missing predecessor body')
    parents = [hash64(p) for p in head['parentsByLevel'][0]]
    require(parents and len(set(parents))==len(parents) and meta['selectedParentHash'] in parents,
            'invalid predecessor parents')
    return parents


def capture(root, peer, point, receipts, guard):
    """Keep original blocks in parent-first order for the fresh prefix, without copying a DB."""
    import smol_admission_carriers
    from testnet12_selected_carrier import _verified_body, _matches
    directory = root/'direct-predecessor-run'/'blocks'
    directory.mkdir(mode=0o700,exist_ok=True)
    private_directory(directory)
    required = {}
    for entry in receipts:
        receipt = entry['receipt']
        require(receipt['sources'], 'no signed funding source')
        for source in receipt['sources']:
            required.setdefault(source,[]).append((receipt['transactionId'],receipt['signedHash']))
    genesis,sink = hash64(point['genesis']),hash64(point['block'])
    seen, visiting, rows = {genesis},set(),[]
    stack = [(sink,None)]
    while stack:
        guard()
        block,pin = stack.pop()
        if block in seen:
            continue
        if pin is not None:
            rows.append(dict(block=block,**pin))
            visiting.remove(block)
            seen.add(block)
            continue
        require(block not in visiting, 'cyclic predecessor')
        visiting.add(block)
        body = smol_admission_carriers.block(peer,block,True)
        parents = _parents(body,block)
        if block==sink:
            header = body['header']
            require(body['verboseData']['isChainBlock'] is True and header['daaScore']==point['daa']
                    and header['blueScore']==point['blue'] and header['utxoCommitment']==point['utxoCommitment']
                    and body['verboseData']['selectedParentHash']==point['parent'], 'different observed funding tip')
        signed = _verified_body(body,block)
        require(all(_matches(signed,txid,digest) for txid,digest in required.pop(block,[])),
                'missing signed funding body')
        raw = canonical(body)
        pin = _save(directory/sha256(raw).hexdigest(),raw)
        stack.append((block,pin))
        stack.extend((p,None) for p in reversed(parents))
    require(rows and not required and rows[-1]['block']==sink, 'incomplete funding history')
    raw = canonical(dict(genesis=genesis,sink=sink,blocks=rows))
    return _save(directory/sha256(raw).hexdigest(),raw)


def wait_replay(layout, native, check, on_ready):
    """Wait for independent, unlinked archives. Never retry a failed observation or worker."""
    block = hash64(native['isolatedGc2']['bootstrapBlock'])
    require(len(layout['ports'])==8, 'incomplete archive fleet')
    identities = {}
    while True:
        check()
        with ExitStack() as stack:
            peers = []
            try:
                for i in range(8):
                    check()
                    peer = stack.enter_context(closing(launch.local.peer(layout,i)))
                    peer_id = launch.local.identity(peer,native)
                    require(identities.setdefault(i,peer_id)==peer_id and len(set(identities.values()))==len(identities),
                            'duplicate or replaced prefix identity')
                    require(peer.call('getConnectedPeerInfo',{})['peerInfo']==[], 'unexpected prefix connection')
                    if peer.call('getBlockDagInfo',{})['sink']!=block or peer.call('getInfo',{})['isSynced'] is not True:
                        break
                    peers.append(peer)
            except (ConnectionError,TimeoutError):
                pass
            if len(peers)==8:
                check()
                return on_ready(check,peers,[identities[i] for i in range(8)])
        time.sleep(.5)


def verify_replay(peers, ids, native, report, confirmation, check):
    """Recompute every signed funding receipt from each node across a stable read barrier."""
    from palw_fleet_pin import observe_eight_local
    from testnet12_selected_carrier import batch_receipts
    point = dict(report['checkpoint'],params=native['consensusParamsId'],schedule=native['consensusScheduleId'])
    sink = point['block']
    require(point['genesis']==native['genesis'] and sink==native['isolatedGc2']['bootstrapBlock']
            and confirmation['kind']=='confirmed' and f.pin(confirmation)==report['confirmationSha256'],
            'different funding checkpoint')
    rows = confirmation['receipts']
    wanted = {hash64(r['receipt']['transactionId']):r['receipt'] for r in rows}
    require(len(wanted)==len(rows)>0, 'missing or duplicate original transaction')
    requested = {key:hash64(value['signedHash']) for key,value in wanted.items()}

    def observe():
        check()
        result = observe_eight_local(peers,sink)
        require(pay._same(result['checkpoint'],point) and [n['peer'] for n in result['nodes']]==ids
                and all(n['sink']==sink and n['selectedDaa']==point['daa'] for n in result['nodes']),
                'different replayed checkpoint')
        return result

    first = observe()
    proofs = []
    for peer in peers:
        check()
        require(peer.call('getConnectedPeerInfo',{})['peerInfo']==[], 'linked prefix archive')
        receipts = batch_receipts(peer,point['genesis'],sink,requested)
        require(pay._same(receipts,wanted), 'replayed owner receipts differ')
        proofs.append(f.pin(receipts))
    last = observe()
    require(pay._same(first['nodes'],last['nodes']) and len(proofs)==len(ids)==8, 'changed replay generation')
    return dict(**last,receiptsSha256=proofs,originalCheckpointSha256=f.pin(report))


def _links(peer, ids, i, *, required):
    entries = peer.call('getConnectedPeerInfo',{})['peerInfo']
    expected = set(ids[1:] if i==0 else ids[:1])
    seen = {entry['id'] for entry in entries}
    require(len(seen)==len(entries) and seen<=expected
            and all(e['is_outbound'] is (i==0) for e in entries), 'foreign or reversed P2 link')
    if required:
        require(seen==expected, 'lost P2 peer')
    return seen==expected


def advance_clock(root, prepared, native, peers, ids, clock, channel, check, *, admission=None):
    """A single bounded cutover after independent receipt checks. No RPC mining or peer override."""
    from palw_fleet_pin import selected
    from paid_direct_genesis import RESERVED_VERSION
    check()
    base = native['isolatedGc2']
    profile,wire = launch.profile(root)
    treasury = launch.local.dev_address(wire[10644:10644+2592])
    require(native['tb1CarriageVersion']==RESERVED_VERSION and len(peers)==len(set(ids))==len(ids)==8
            and prepared['topology']['profile']==profile and profile[2]==native['manifestSha256']
            and [arg for spec in prepared['specs'] for arg in spec['argv'] if arg.startswith('--palw-heartbeat-miner-address=')]
            ==['--palw-heartbeat-miner-address='+treasury], 'changed predecessor clock owner')
    activation = unsigned(base['activationDaa'])
    end = unsigned(base['execAnnex']['activationDaa'])
    require(unsigned(base['bootstrapDaa'])<activation<end, 'invalid P2 recovery window')
    for i,peer in enumerate(peers):
        check()
        require(launch.local.identity(peer,native)==ids[i]
                and peer.call('getConnectedPeerInfo',{})['peerInfo']==[]
                and peer.call('getBlockDagInfo',{})['sink']==base['bootstrapBlock'],
                'changed fleet before P2 recovery')
    order = dict(genesis=hash64(native['genesis']),profile=hash64(base['profileId']),
                 sink=hash64(base['bootstrapBlock']),peers=ids,portBase=prepared['portBase'],
                 payAddress=treasury,untilMs=clock.wall_stop//1_000_000)
    if admission is not None:
        from .direct_admission import window
        activation, _ = window(admission,activation,end)
        require(base['bootstrapDaa'] <= activation, 'missed Genesis binding during funding')
        order['firstListing'] = True
    raw = canonical(order)
    require(0<len(raw)<=4096 and 0<order['untilMs']-time.time_ns()//1_000_000<=3_000_000,
            'expired or invalid preparation order')
    _save(root/'direct-prefix-run'/'follow.json',raw)
    check()
    with channel:
        require(channel.write(raw)==len(raw), 'incomplete prefix order')
    connected = False
    while True:
        check()
        sinks = set()
        linked = True
        for i,peer in enumerate(peers):
            check()
            require(launch.local.identity(peer,native)==ids[i], 'replaced P2 peer')
            linked &= _links(peer,ids,i,required=connected)
            sinks.add(hash64(peer.call('getBlockDagInfo',{})['sink']))
        connected |= linked
        if connected and len(sinks)==1:
            block = sinks.pop()
            # Only the independent binding can use the replay point. The
            # eventual adoption anchor must still be a post-P2 child.
            if block!=base['bootstrapBlock'] or (admission is not None and activation==base['bootstrapDaa']):
                point = selected(peers[0],block)
                require(point['daa']<end, 'P2 crossed the annex')
                if point['daa']>=activation:
                    check()
                    return block
        time.sleep(.25)


def run_prefix(root, clock, *, terms, guard):
    """Parent retains its preparation lock. Only a checked replay can enter ordinary production."""
    from .direct_wallet import _run_nodes
    prepared = pay._read(root/'direct-predecessor-launch.json')
    book = pay._read(root/'direct-allocation.json')
    report = pay._read(root/'direct-predecessor-checkpoint.json')
    confirmation = pay._read(root/'direct-allocation-confirmed.json',4<<20)
    predecessor,allocation = f.pin(prepared),f.pin(book)

    def active():
        guard()
        clock.check_allocation(predecessor,allocation)
        require(not os.path.lexists(root/'STOP'), 'stopped before prefix')

    active()
    inspected = inspect_twice(root,clock,terms=terms,guard=active)
    require(pay._same(report,pay._read(root/'direct-predecessor-checkpoint.json'))
            and pay._same(prepared,pay._read(root/'direct-predecessor-launch.json')),
            'changed predecessor during inspection')
    prefix = launch.prefix(root,prepared['launch'],port_base=prepared['portBase'],history=report['bodies'],follow=True,**inspected)
    native = inspected['native']
    _save(root/'direct-prefix-launch.json',canonical(prefix))

    def ready(check,peers,ids,channel):
        evidence = verify_replay(peers,ids,native,report,confirmation,check)
        if "paidPair" in book:
            from .direct_allocation import selected_admission
            check()
            selected = selected_admission(root,native,book,confirmation,report)
            # Retain public sources only. A payment review cannot supply a YES.
            proof = dict(planSha256=allocation, confirmationSha256=f.pin(confirmation),
                         committeeSha256=f.pin(selected["manifest"]), coins=selected["coins"])
            _save(root/'direct-prefix-run'/'admission-sources.json', canonical(proof))
            check()
        _save(root/'direct-prefix-run'/'replayed.json',canonical(dict(**evidence,prefixSha256=f.pin(prefix))))
        check()
        # A worker may identify the new block. Never accept roots or scores from it.
        worker = None
        if "paidPair" in book:
            from .direct_admission import _Admission
            worker = _Admission(root,prepared['launch'],prefix,inspected,evidence,peers,ids,book,selected,check)
        block = advance_clock(root,prepared,native,peers,ids,clock,channel,check,
                              admission=worker.meta if worker else None)
        if worker:
            block = worker.follow(block)
        parent = observe_anchor(peers,native,evidence,block,check)
        if "paidPair" in book:
            parent["admission"] = pair_admission(peers, native, parent, check)
            worker.confirm(parent["admission"])
        return parent

    observation = _run_nodes(root,prefix,native,active,ready)
    active()
    stopped = pay._read(root/'direct-prefix-run'/'stopped.json')
    require(stopped['exits']==[0]*8 and stopped['issues']==[] and len(set(stopped['pids']))==8,
            'prefix shutdown not confirmed')
    parents = [dict(peer=n['peer'],stopped=True,genesis=n['genesis'],params=n['params'],
                    schedule=n['schedule'],anchor=observation['anchor']) for n in observation['nodes'][:4]]
    _save(root/'direct-prefix-checkpoint.json',canonical(dict(observation,parents=parents,
            shutdownSha256=f.pin(stopped),prefixSha256=f.pin(prefix),preparationSha256=f.pin(clock.prep))))
    active()
    return dict(inspected,parents=parents)


def observe_anchor(peers, native, replayed, block, check):
    """Only the selected post-state inside the P2 window may be proposed for Minimal."""
    from palw_fleet_pin import observe_eight_local, selected
    from .direct_resident import source, STATE
    base = native['isolatedGc2']
    check()
    cut = observe_eight_local(peers,block)
    point = cut['checkpoint']
    require(point['block']==block!=base['bootstrapBlock'] and point['genesis']==native['genesis']
            and point['params']==native['consensusParamsId'] and point['schedule']==native['consensusScheduleId']
            and unsigned(point['blue'])>unsigned(base['bootstrapBlue'])
            and unsigned(base['activationDaa'])<=unsigned(point['daa'])<unsigned(base['execAnnex']['activationDaa']),
            'no eligible pre-annex P2 parent')
    roots = set()
    ids = [n['peer'] for n in replayed['nodes']]
    for i,(peer,node,original) in enumerate(zip(peers,cut['nodes'],replayed['nodes'],strict=True)):
        check()
        require(node['sink']==block and node['selectedDaa']==point['daa']
                and all(node[k]==original[k] for k in ('peer','importEpoch','genesis','params','schedule'))
                and _links(peer,ids,i,required=True)
                and selected(peer,base['bootstrapBlock'])['block']==base['bootstrapBlock'],
                'different prefix generation or ancestry')
        raw = peer.call('getPalwFenceSchedule',dict(view=STATE,key=block))
        require(raw['available'] is True and raw['found'] is True, 'missing native P2 post-state')
        view = json.loads(raw['viewJson'],object_pairs_hook=unique)
        require(view['kind']==STATE and unsigned(view['version'])==1 and view['readOnly'] is True
                and view['found'] is True and view['selectedBlock']==block
                and view['configuredMinimalActivation'] is None and view['nativeMinimalActivation'] is None
                and all(view[k]==native[k] for k in ('genesis','consensusParamsId','consensusScheduleId'))
                and source.decimal(view['selectedDaa'])==point['daa']
                and source.decimal(view['selectedBlue'])==point['blue']
                and source.decimal(view['importEpoch'])==unsigned(node['importEpoch']), 'different P2 post-state')
        roots.add(hash64(view['nativePostStateRoot']))
    check()
    last = observe_eight_local(peers,block)
    for i,peer in enumerate(peers):
        _links(peer,ids,i,required=True)
    require(len(roots)==1 and len(peers)==8 and all(pay._same(last[k],cut[k]) for k in ('nodes','checkpoint')),
            'changed P2 post-state or selection')
    return dict(last,anchor=dict(block=block,daa_score=point['daa'],blue_score=point['blue'],palw_state=roots.pop()),
                replaySha256=f.pin(replayed))


def pair_admission(peers, native, parent, check):
    """Discover the accepted decision at the P2 anchor. Never accept a caller-supplied YES."""
    from paid_autonomous_four import confirm_decisions
    from paid_model_admission_fleet import admission_pin, read_admission
    from .job_plan import SMOL
    check()
    block = parent['anchor']['block']
    require(len(peers) == 8 and native['network'] == 'devnet-1', 'expected isolated pair observers')
    first = admission_pin(peers, block, native, map)
    cp = first['checkpoint']
    virtual = first['nodes'][0]['virtualDaa']
    require(pay._same(first['nodes'], parent['nodes']) and cp['block'] == block
            and cp['daa'] == parent['anchor']['daa_score'], 'different P2 admission anchor')
    point = dict(block=block, daa=cp['daa'], virtualDaa=virtual, nowDaa=max(virtual, min(cp['daa']+1, (1<<64)-1)))
    seed = read_admission(peers[0], SMOL, point)
    from paid_model_admission_fleet import bind_initial, selected_reference
    require(seed['status'] == 'observed', 'missing selected SmolLM2 admission at the P2 anchor')
    bind_initial(native, SMOL, seed['model'])
    decision = selected_reference(seed['model'])
    decisions = {SMOL: decision}
    if "genesisModels" in native:
        from paid_genesis_models import job_catalog
        decisions = job_catalog(native["genesisModels"], fleet=False)
        require(decisions.get(SMOL) == decision,
                "missing or ambiguous Genesis market at the P2 anchor")
    pin = dict(native, modelDecisions=decisions, requireSelectedEconomics=True)
    halves = []
    for group in (peers[:4], peers[4:]):
        check()
        halves.append(confirm_decisions(group, block, pin))
    left, right = halves
    check()
    last = admission_pin(peers, block, native, map)
    require(pay._same(first['nodes'], last['nodes']) and pay._same(cp, last['checkpoint'])
            and pay._same(left['nodes'] + right['nodes'], first['nodes'])
            and pay._same(left['models'], right['models']) and pay._same(left['models'][SMOL][1], seed)
            and pay._same(left['point'], right['point']) and left['point']['block'] == block,
            'changed eight-node admission or selection')
    check()
    return dict(left, nodes=first['nodes'])
