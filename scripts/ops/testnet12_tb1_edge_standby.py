"""Fresh private KEY change only. Caller owns Progress lock and heartbeat worker."""
from hashlib import file_digest, sha256
import os
from pathlib import Path
import subprocess

import testnet12_selected_carrier as carrier
import testnet12_tb1_continuous_setup as setup
import testnet12_tb1_edge_float as funding
import testnet12_tb1_isolated_holders as holders
import testnet12_tb1_trial_local as local
from testnet12_mad2_payments import canonical, retained, sync_directory
from testnet12_public_fence_preflight import require, uint
from testnet12_tb1_trial_progress import document, issue_once
from smol_admission_carriers import point


def review_packet(packet, source, prior, keys, installed, *, reserve=None):
    tx, tid = packet['transaction'],packet['transactionId']
    require(packet['feeSompi'] == funding.CAP and uint(packet['mass'])
            and 0 < tx['mass'] <= packet['mass'] <= 480000, 'unexpected split fee or mass')
    signed = carrier.transaction_hash(tx)
    body = dict(tx, verboseData=dict(transactionId=tid, hash=signed))
    funding.distribution(source,dict(transaction=body,bindingChange=prior,edgeSponsorKeys=keys,**(reserve or {})),
                         installed,funding.CAP,funding.ACTIONS)
    return signed


def observe(ctrl, row, points):
    require(len(ctrl.peers) == 4 and ctrl.epochs == [0]*4 and ctrl.fleet(synced=True) == row,
            'different standby fleet')
    result = []
    for peer in ctrl.peers:
        pool = peer.call('getMempoolEntries',dict(includeOrphanPool=True,filterTransactionPool=False))
        require(not pool['mempoolEntries'], 'pending transaction before standby approval')
        read = peer.call('getPalwAcceptanceReads',dict(reserveBlocks=[],outpoints=points))
        require(read['available'] is True and read['sink'] == row['sink'] and read['virtualDaa'] == row['virtual']
                and [c['outpoint'] for c in read['outpoints']] == points, 'changed standby observation')
        result.append(read)
    require(ctrl.fleet(synced=True) == row and ctrl.epochs == [0]*4
            and all(r['outpoints'] == result[0]['outpoints'] for r in result), 'different standby outputs')
    return result


def prior_change(ctrl, row, origin, terms, payment, old, plan_id):
    from testnet12_registrant_observation import index
    from paid_devnet_resume import read_view
    tid = payment['transactionId']
    key, dest = point(origin['outpoint']),tid+':0'
    require(old['transactionId'] == tid and payment['feeSompi'] == 652062
            and carrier.transaction_hash(payment['transactions'][0]) == carrier.transaction_hash(old['transaction']),
            'different accepted KEY')
    for peer in ctrl.peers:
        facts = read_view(peer,'tb1-committee',plan_id)
        gen = facts['currentGeneration']
        require(facts['network'] == 'devnet-1' and facts['selectedTip'] == row['sink']
                and facts['initialRecovery']['state'] == 'authorized' and gen['generation'] == 1
                and gen['keysRegistered'] == 4 and gen['assignment'] == terms['initial_assignment']
                and gen['authority'] == terms['initial_authority'], 'different initial generation')
        block = peer.call('getBlock',dict(hash=old['inclusionBlock'],includeTransactions=True))['block']
        require(block['verboseData']['isChainBlock'] and carrier.verify_body(
            block,old['inclusionBlock'],tid,carrier.transaction_hash(old['transaction'])), 'missing KEY body')
        listed,spent = index(peer,origin['address'],origin['utxoEntry']['scriptPublicKey'])
        locks = peer.call('getPalwProducerFacts',dict(classId='',bondTransactionId='',bondIndex=0,withBond=False))
        require(key not in listed and dest in listed and dest not in spent
                and locks['available'] and locks['chainPoint'] == row['sink'] and dest not in locks['lockedBondOutpoints']
                and not peer.call('getStakeBond',dict(bondOutpoint=dest))['available'], 'unavailable KEY change')
    result = dict(selected=row['sink'],virtualDaa=row['virtual'],payment=payment,reads=observe(ctrl,row,[key,dest]))
    change,amount = holders.binding_change_source(origin,terms,result,funding.CAP)
    require(point(change) == dest and amount == 9999347938, 'wrong KEY balance')
    return result


def helper_path(cfg, pin):
    path = Path(cfg['build']['directory'])/'bin/tb1-isolated-split'
    require(path.resolve(strict=True) == path and path.is_file() and os.access(path,os.X_OK), 'wrong split executable')
    with path.open('rb') as stream:
        require(file_digest(stream,'sha256').hexdigest() == pin, 'different private split executable')
    return path


def split_one(ctrl, row, i, manifest, origin, old, pin, guard):
    root, cfg, installed = ctrl.root,ctrl.cfg,ctrl.after
    directory = root/'standby'
    stage = f'bond-{i-4}'
    payment = document(root/'initial'/f'{stage}-funded.json')
    terms = document(root/f'holder-{i}'/setup.FILES[setup.DUTY])['terms']
    plan_id = manifest[holders.PLAN_START:holders.PLAN_START+holders.PLAN_LEN].hex()
    tid = payment['transactionId']
    target = root/f'tb1-split-{tid}-0.json'
    seeds = {str(n):root/f'tb1-edge-generation-{n}.seed' for n in funding.GROUPS[i]}
    require(origin['outpoint'] == dict(transactionId=installed['premineTxid'],index=41+i)
            and not any(os.path.lexists(p) for p in [target,*seeds.values()])
            and not list((root/f'holder-{i}').glob('autonomous-*')), 'used standby source')
    owner = root/f'node-{1+i%4}/keys/bond-{i}-owner.seed'
    start = holders.BOND_START+2*i*holders.KEY_WIDTH
    require(funding.sponsor_public(owner) == manifest[start:start+holders.KEY_WIDTH], 'wrong standby owner')
    guard()
    before = prior_change(ctrl,row,origin,terms,payment,old,plan_id)
    source = holders.before_split(origin,terms,dict(bindingChange=before,virtualDaa=row['virtual']),funding.CAP)
    saved = directory/f'binding-{i}.json'
    retained(saved,canonical(payment['transactions'][0]))
    reserve = {}
    flag = '--edge-binding-change'
    if i == 4:
        owner0 = funding.producer_key(manifest,installed)
        require(funding.sponsor_public(root/'node-1/keys/bond-0-owner.seed').hex() == owner0,
                'source key differs from genesis')
        reserve = dict(sourceOwner=owner0)
        flag = '--edge-source-binding-change'
    helper = helper_path(cfg,pin)
    issue_once(directory/f'intent-{i}.json',dict(point=row,prior=before,fee=funding.CAP,
               generations=list(seeds),genesis=installed['genesis'],helper=pin))
    with owner.open('rb') as stream:
        subprocess.run([helper,cfg['profile'][1],installed['manifestSha256'],installed['genesis'],str(i),
                        flag,saved,tid,str(before['reads'][0]['outpoints'][1]['blockDaaScore'])],
                       cwd=root,env=local.environment(root),stdin=stream,check=True,timeout=35)
    keys = {n:funding.sponsor_public(path).hex() for n,path in seeds.items()}
    packet = document(target)
    signed = review_packet(packet,source,before,keys,installed,reserve=reserve)
    txid = packet['transactionId']
    guard()
    require(prior_change(ctrl,row,origin,terms,payment,old,plan_id) == before and document(target) == packet,
            'changed standby before submission')
    issue_once(directory/f'send-{i}.json',dict(txid=txid,signedHash=signed,selected=row['sink'],edgeSponsorKeys=keys))
    require(ctrl.peers[0].call('submitTransaction',dict(transaction=packet['transaction'],allowOrphan=False))[
        'transactionId'] == txid, 'different submitted split')
    args = dict(parent=row['sink'],virtual=row['virtual'],txid=txid,steps=60,signed_hash=signed)
    inc = ctrl.transaction(**args)
    require(inc['state'] == 'IncludedAcceptanceUnconfirmed', 'unexpected split inclusion')
    child = ctrl.beat(inc['selected'],60)
    proof = ctrl.transaction(**args,receipt=True)
    require(proof['state'] == 'Accepted' and proof['receipt']['acceptingBlock'] == child['sink'],
            'missing split acceptance')
    block = ctrl.peers[0].call('getBlock',dict(hash=inc['includedBlock'],includeTransactions=True))['block']
    require(carrier.verify_body(block,inc['includedBlock'],txid,signed), 'changed split body')
    tx, = [t for t in block['transactions'] if t['verboseData']['transactionId'] == txid]
    points = [tid+':0']+[f'{txid}:{k}' for k in range(len(tx['outputs']))]
    split = dict(bindingChange=before,transaction=tx,edgeSponsorKeys=keys,reads=observe(ctrl,child,points),
                 selected=child['sink'],virtualDaa=child['virtual'],**reserve)
    funding.partition(source,split,installed,funding.CAP,funding.ACTIONS)
    retained(directory/f'accepted-{i}.json',canonical(dict(split=split,proof=proof,child=child,inclusion=inc['selected'])))
    return child,split


def final_inventory(ctrl, row, rows, installed, payer, successors):
    grants = funding.session_inventory(rows,installed,payer,successors)
    reserved = {point(p) for grant in grants.values() for p in grant['authorized_sources']}
    reserve = 'sourceOwner' in rows[4]['split']
    expected = {}
    for i, item in rows.items():
        split,source = item['split'],item['source']
        tx = split['transaction']
        tid = carrier.transaction_hash(tx,identifier=True)
        require(source['outpoint'] == dict(transactionId=installed['premineTxid'],index=41+i)
                and tx['verboseData']['transactionId'] == tid
                and tx['verboseData']['hash'] == carrier.transaction_hash(tx), 'different resident source')
        if i < 4:
            roots,minimum = holders.split_sources(source,split,funding.CAP)
            require(len(roots) == 16 and minimum > funding.CAP*funding.ACTIONS, 'short resident inventory')
        for j, output in enumerate(tx['outputs']):
            key = f'{tid}:{j}'
            require(key not in expected and (key in reserved) == (j>=16 and not (reserve and i==4 and j==26)), 'overlapping funding')
            expected[key] = output
    require(len(expected) == 174+int(reserve) and len(reserved) == 46 and
            sum(o['value'] for o in expected.values()) == 8*10**10-8*funding.CAP-4*652062,
            'incorrect isolated balance')
    observations = []
    for offset in range(0,len(expected),64):
        points = list(expected)[offset:offset+64]
        reads = observe(ctrl,row,points)
        for coin in reads[0]['outpoints']:
            out = expected[coin['outpoint']]
            require(coin['present'] is True and coin['isCoinbase'] is False and coin['amount'] == out['value']
                    and 0 < coin['blockDaaScore'] <= row['virtual']
                    and format(coin['scriptVersion'],'04x')+coin['scriptHex'] == out['scriptPublicKey'],
                    'missing or changed final funding output')
        observations.append(reads)
    return observations


def fund_standby(ctrl, *, helper_sha256, plan_sha256, guard):
    """Only after all initial KEY payments. No automatic replay after interruption."""
    root = ctrl.root
    guard()
    ctrl.barrier()
    cfg,manifest,installed = local.load_session(root,launch=True)
    require(ctrl.cfg == cfg and ctrl.after == installed and installed['network'] == 'devnet-1'
            and installed['genesis'] != holders.tb.GENESIS and installed['build']['privateIntegrationConfig'] is True
            and installed['build']['privateIntegrationClock'] is True and installed['shortCourtProfile'] is False
            and installed['bondCount'] == 8 and installed['tb1Generation']['rules']['edge_commitments']
            and installed['tb1Generation']['rules']['follow_plan'], 'unexpected standby profile')
    helper_path(cfg,helper_sha256)
    raw = setup.read(root/'plan.json',private=True)
    require(sha256(raw).hexdigest() == plan_sha256 and not os.path.lexists(root/'funded-plan.json'),
            'different or already funded plan')
    plan = setup.decode(raw)
    first = document(root/'initial/submitted-and-confirmed.json')
    base,receipts,_,seats,_ = first['history']
    row = ctrl.fleet(synced=True)
    rows = {c['bond']:c for c in plan['candidates']}
    require(row == first['row'] and plan['installed'] == installed and seats == plan['proposal']['seats']
            and plan['payer'] == dict(actions=funding.ACTIONS,fee_cap=funding.CAP,bytes_per_action=1<<20)
            and len(receipts) == 9 and len(plan['candidates']) == 8 and set(rows) == set(range(8))
            and plan['successors'] == 6 and plan['manifest'] == cfg['profile'][1]
            and plan['economics'] == cfg['profile'][3], 'unexpected standby plan')
    splits = document(root/'split-verified.json')['splits']
    for i,item in rows.items():
        origin = base[i+9]
        require(origin['outpoint'] == dict(transactionId=installed['premineTxid'],index=41+i)
                and item['root'] == str(root/f'holder-{i}'), 'wrong holder or origin')
        item['source'] = origin
        if i < 4:
            item['split'] = splits[str(i)]
            roots,minimum = holders.split_sources(origin,item['split'],funding.CAP)
            require(len(roots) == 16 and minimum > funding.ACTIONS*funding.CAP, 'wrong initial split')
    directory = root/'standby'
    directory.mkdir(mode=0o700)
    sync_directory(root)
    authority = setup.Authority(Path(cfg['build']['directory'])/'bin/misaka',plan,directory)
    pins = {root/f'holder-{i}'/setup.FILES[setup.DUTY] for i in rows}
    pins.update({root/'plan.json',root/'paid-genesis-v2.borsh',root/'economics.json',root/'generation.json'})
    snapshots = {path:setup.read(path,private=True) for path in pins}
    require(snapshots[root/'plan.json'] == raw and snapshots[root/'paid-genesis-v2.borsh'] == manifest,
            'different standby documents')
    _,report = setup.review(setup.VERIFY_DUTY,plan,manifest,authority)
    require(len(report['authorities']) == 8 and report['successors'] == 6 and 'isolated316' in report,
            'unverified standby duty set')
    retained(directory/'duties.json',canonical(report))

    def check():
        ctrl.check()
        guard()
        require(all(setup.read(path,private=True) == data for path,data in snapshots.items()),
                'changed signed duty or standby plan')

    for i in funding.GROUPS:
        row,rows[i]['split'] = split_one(ctrl,row,i,manifest,base[i+9],receipts[f'bond-{i-4}'],helper_sha256,check)
    check()
    reads = final_inventory(ctrl,row,rows,installed,plan['payer'],plan['successors'])
    check()
    plan['virtualDaa'] = row['virtual']
    data = canonical(plan)
    pin = sha256(data).hexdigest()
    retained(directory/'inventory.json',canonical(dict(row=row,reads=reads,planSha256=pin)))
    retained(root/'funded-plan.json',data)
    return row,pin
