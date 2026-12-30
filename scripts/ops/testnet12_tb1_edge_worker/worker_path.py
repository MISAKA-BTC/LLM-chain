"""Prepare normal Individual paid-series inputs in memory. No secret, subprocess or RPC access."""
from .scope import layout, SETUP_PAYERS, PAIR, FIRST
from hashlib import blake2b, sha256, sha3_512
from ipaddress import ip_address
import json
from pathlib import Path
import re

import paid_autonomous_four as launch
import testnet12_lifecycle_preflight as life
from testnet12_public_fence_preflight import require, digest64
from testnet12_tb1_isolated_rules import isolated_id as generation_rule_id

STAGES = {**{name:len(roles) for name,roles in life.QUOTE_FEES.items()},
          **{name:3 for name in life.FOLLOWER_FEES.values()}, 'supplierResponse':2}
MINER = ('registrationAndProgram','original','supplierPublication')
integer, point = life.integer, life.point


def absolute(path):
    require(isinstance(path,str) and Path(path).is_absolute() and '..' not in Path(path).parts
            and str(Path(path)) == path and '\0' not in path, 'expected absolute local path')
    return path


def unique(rows,field):
    table={r[field]:r for r in rows}
    require(len(table)==len(rows),'duplicate '+field)
    return table


def labels(jobs):
    require(len(jobs) in (1,2) and [integer(j['slot'],'slot') for j in jobs]==list(range(len(jobs)))
            and len({integer(j['producer'],'producer') for j in jobs})==len(jobs), 'independent owners in slot order required')
    for job in jobs:
        owner=job['producer']
        require(owner<8 and integer(job['supplier'],'supplier')<8 and owner!=job['supplier'], 'invalid supplier pairing')
        for stage,n in STAGES.items():
            for i in range(n):
                yield job,stage,i,f'owner{owner}.{stage}.{i}'


def worker_requirements(plan,owner_wallets,worker_wallets,allocation_by_label,*,holders=()):
    """Match each active slot to its approved funding requirements."""
    shape = layout(plan)
    require(len(plan['jobs']) == shape.jobs, 'active assignment count differs from plan')
    require([integer(j['slot'],'slot') for j in plan['jobs']]==list(range(shape.jobs)), 'invalid slot order')
    payers = [(j['producer'], j['supplier']) for j in plan['jobs']]
    return _payment_rows(plan, payers, shape, owner_wallets, worker_wallets, allocation_by_label, holders)


def setup_requirements(plan, worker_wallets, allocation_by_label, *, holders):
    """Only validate the original treasury split. Never pass this to worker assembly."""
    if layout(plan) == PAIR:
        return worker_requirements(plan, [], worker_wallets, allocation_by_label, holders=holders)
    return _payment_rows(plan, SETUP_PAYERS, PAIR, [], worker_wallets, allocation_by_label, holders)


def _payment_rows(plan, payers, shape, owner_wallets, worker_wallets, allocation_by_label, holders):
    owners, workers = unique(owner_wallets,'owner'),unique(worker_wallets,'role')
    for r in holders:
        i=integer(r['bond']['index'],'bond')
        owner=owners.setdefault(i,dict(owner=i,ownerAddress=r['ownerAddress'],ownerKeyFile=r['ownerKey']))
        require((owner['ownerAddress'],owner['ownerKeyFile'])==(r['ownerAddress'],r['ownerKey']),
                'different supplier or owner identity')
    result=[]
    fees=plan['feeLimits']
    require(len(payers)==len(set(o for o,_ in payers))==shape.jobs, 'repeated payment owner')
    for owner, supplier, stage, i in ((o, s, stage, i) for o,s in payers
                                       for stage,n in STAGES.items() for i in range(n)):
        require(integer(owner,'owner')<8 and integer(supplier,'supplier')<8 and owner!=supplier,
                'invalid payment owner')
        label=f'owner{owner}.{stage}.{i}'
        if stage in MINER or stage=='supplierResponse':
            row=owners[supplier if stage=='supplierResponse' else owner]
            address,key=row['ownerAddress'], row['ownerKeyFile']
        else:
            row=workers[f'paid-workers-{owner}']
            address,key=row['payerAddress'],row['payerKeyFile']
        cap=fees[('serviceResponseFeePerTurn','serviceReferenceFeePerTurn')[i] if stage=='supplierResponse'
                 else 'job36NonResponseCarrierFeePerInput']
        value=integer(allocation_by_label[label],'allocation',1)
        require(isinstance(address,str) and address.strip() and integer(cap,'cap',1)<value, 'missing payer or inadequate allocation')
        result.append(dict(label=label,owner=owner,stage=stage,address=address,feeCapSompi=cap,
                           allocationTargetSompi=value,payerKeyFile=absolute(key)))
    require(set(allocation_by_label)=={r['label'] for r in result} and len(result)==shape.fees, 'unexpected worker purposes')
    total=integer(sum(r['allocationTargetSompi'] for r in result),'worker total',1)
    if 'job40' in plan.get('money',{}):
        require(total==integer(shape.amount(plan['money']),'job40',1),'worker total differs')
    if 'jobOrdinaryFeeMaximumFor36' in fees:
        require(integer(fees['jobOrdinaryFeeMaximumFor36'],'ordinary fees',1)==36*fees['job36NonResponseCarrierFeePerInput'],
                'worker aggregate differs')
    return result


def funding(requirements,confirmed,views,protected,aux):
    """Use four pinned getUtxosByAddresses entries lists. aux is the selected auxiliary map."""
    jobs=[dict(slot=r['slot'],producer=r['owner'],supplier=r['supplierBond']) for r in requirements['roles']]
    require(digest64(requirements['genesis']) and confirmed['genesis']==requirements['genesis']
            and digest64(confirmed['block']) and len(confirmed['nodes'])==len(views)==4, 'four observer fee evidence required')
    terms=unique(requirements['requirements'],'label')
    receipts=unique(confirmed['outputs'],'label')
    require(len(terms)==20*len(jobs) and terms.keys()==receipts.keys(), 'wrong funded purpose set')
    reserved={point(p) for p in [*requirements['protectedOutpoints'],*protected]}
    cfg,bindings={},{}
    tables=[]
    for entries in views:
        table={point(row['outpoint']):row for row in entries}
        require(len(table)==len(entries),'duplicate selected outpoint')
        tables.append(table)
    for job,stage,i,label in labels(jobs):
        r,paid=terms[label],receipts[label]
        k=point(paid)
        require(k not in reserved and k not in bindings and digest64(k[0])
                and b'G14SOWN2'+bytes.fromhex(k[0])+k[1].to_bytes(4,'big') not in aux,
                'reserved, reused or protected fee input')
        entries=[table[k] for table in tables]
        entry=entries[0]
        coin=entry['utxoEntry']
        amount,cap=integer(coin['amount'],'amount',1),integer(r['feeCapSompi'],'fee cap',1)
        require(entries.count(entry)==4 and all(type(x['utxoEntry']['amount']) is int and
                type(x['utxoEntry']['blockDaaScore']) is int and x['utxoEntry']['isCoinbase'] is False for x in entries)
                and r['stage']==paid['purpose']==stage and integer(r['owner'],'owner')==job['producer']
                and paid['sourceLabel']==label and entry['address']==paid['address']==r['address']
                and cap<amount==integer(paid['amountSompi'],'confirmed')==integer(r['allocationTargetSompi'],'target')
                and re.fullmatch('000076c440[0-9a-f]{128}88a6',coin['scriptPublicKey']), 'worker funding evidence differs')
        payer=absolute(r['payerKeyFile'])
        fee=dict(point=entry['outpoint'],output=dict(value=amount,scriptPublicKey=coin['scriptPublicKey']),
                 accepting_daa=integer(coin['blockDaaScore'],'acceptance'),payer_seed=payer,fee_cap=cap)
        cfg.setdefault(str(job['producer']),{}).setdefault(stage,[]).append(entry if stage=='supplierResponse' else fee)
        bindings[k]=(job['slot'],stage,i,cap,amount,payer)
    return cfg,bindings


def selectors(committee,cut,proposal,aux):
    """Use current selected cohort, never the earliest recovery or a predicted successor ID."""
    cur=committee['currentGeneration']
    duty,authority=cur['assignment'],cur['authority']
    window=cur['execWindow']
    rounds=proposal['rounds']
    require(digest64(duty) and digest64(authority) and digest64(cur['startBlock']) and duty!=authority
            and integer(cur['generation'],'current generation',1) and cur['keysRegistered']==4
            and cur['stage']=='AwaitingRoleFreeze' and cur['signingAuthorized'] is False
            and committee['selectedTip']==cut['sink'] and committee['selectedTipBlueScore']==cut['blue']
            and committee['nowDaa']==cut['daa'] and digest64(cut['sink'])
            and aux[b'TB1COA01'+bytes.fromhex(duty)].hex()==authority, 'wrong selected generation or authority')
    require(integer(cut['blue'],'selected Blue',1)<integer(window['freezeBlue'],'EXEC Blue',1)
            ==rounds['EXEC']['vssAndFreezeBlue'][5]
            and integer(cut['daa'],'selected DAA',1)<=integer(cut['virtual'],'virtual DAA',1)
            <integer(window['releaseFromDaa'],'release',1)==rounds['EXEC']['releaseFromDaa']
            and cur['roleDeadlineExclusiveDaa']==rounds['ROLE']['deadlineExclusiveDaa'],
            'current EXEC window elapsed or foreign calendar')
    return duty,dict(successor_of=authority)


def arg_prefix(candidate,native,topology,node):
    """Same prefix as paid_autonomous_four.prepare for the non-Falcon 316 profile."""
    profile=candidate['profile']
    genesis=candidate['genesis']
    gen=candidate['tb1Generation']
    meta=native['tb1Generation']
    rules=meta['rules']
    require(native['network']==profile[0]=='devnet-1' and len(profile)==4 and topology['profile']==profile
            and digest64(genesis) and native['genesis']==rules['genesis']==genesis
            and native['manifestSha256']==profile[2] and native['consensusParamsId']==candidate['params']
            and native['consensusScheduleId']==candidate['schedule']
            and native['build']['sourceCommit']==candidate['sourceCommit'] and native['build']['privateIntegrationConfig'] is True
            and native['shortCourtProfile'] is False and native['deferredAwardProfile'] is False
            and 'v5Registration' not in native and native['bondCount']==8
            and topology['tb1Generation']==gen and meta['inputSha256']==gen['sha256']
            and rules.get('receipt_calendar') is True and 'restart' in rules and generation_rule_id(rules)==meta['id']
            and all(d.get(k) is None for d in (topology,candidate) for k in ('roleReleaseV2','paidFalcon')),
            'expected one matching non-deferred isolated 316 profile')
    args=[launch.GENERATION_FLAG,absolute(gen['path']),gen['sha256']]
    nodes=topology['node']
    require(len(nodes)==8 and integer(node,'worker node')<8,'wrong fleet or node')
    port=integer(nodes[node]['ports']['borsh'],'worker port',1)
    argv=nodes[node]['argv']
    launch.check_generation_argv(argv,args)
    require(port<=65535 and argv[:5]==['--paid-devnet-node',*profile] and
            [x for x in argv if x.startswith('--rpclisten-borsh=')]==[f'--rpclisten-borsh=127.0.0.1:{port}'],
            'worker topology mismatch')
    return [absolute(candidate['cliBinary']['path']),'--network',profile[0],'--rpc',f'127.0.0.1:{port}',
            '--paid-devnet-profile',*profile[1:],*args,'mining']


def encode(row):
    return (json.dumps(row,sort_keys=True,separators=(',',':'),allow_nan=False)+'\n').encode()


def check_registration_amount(amount,post):
    # Only the pinned ordinary paid devnet. Mirror budget_ask_at_state
    # and the CLI post-Final guard before assembling either registration.
    rate=250  # palw_values_p4_v1::PALW_BOND_BUDGET_EXPORT_CAP_PROVISIONAL_PERMILLE_V1
    reward=integer(amount,'reward',1)
    cap=integer(post['max_reward_sompi'],'reward cap',1)
    floor=integer(post.get('miner_liability_sompi'),'Miner liability',1)
    require(reward<=cap<2**64 and floor<2**64,'invalid post-Final reward bounds')
    liability=(reward*1000+rate-1)//rate
    require(liability>=floor,'insufficient post-Final Miner liability')
    return liability


def profile_quote(quote,job):
    limits,prices=quote['limits'],quote['price_limits']
    require(set(limits)==set('max_reward max_purchase_sompi min_out max_purchase_units max_lp_sompi max_lp_units'.split())
            and all(integer(limits[k],k)>=0 for k in limits) and limits['max_reward']>=20
            and limits['min_out']<=limits['max_purchase_units']
            and set(prices)=={'max_output_slippage_bps','max_purchase_impact_bps'}
            and integer(prices['max_output_slippage_bps'],'slippage')<=10000
            and integer(prices['max_purchase_impact_bps'],'impact')<2**32
            and integer(job['earliestServiceDaa'],'earliest service',1)<=integer(job['window']['latestExecCloseDaa'],'close')
            <integer(job['window']['panelReleaseDaa'],'release')<=integer(job['window']['latestPossibleFinalDaa'],'Final')
            <integer(job['deadlineExclusive'],'deadline')<=integer(job['quoteDeadline'],'quote')<2**64-1,
            'missing or invalid approved non-deferred quote and windows')
    return dict(quote_anchor=None,valid_from=job['earliestServiceDaa'],deadline=job['quoteDeadline'],
                limits=limits,price_limits=prices)


def ordinary_windows(close_daa,clock,post):
    # Non-P2 open == close. Match Policy::deadlines, PostFinalPolicy::terms, PostFinalTerms::fits.
    close=integer(close_daa,'last EXEC close',1)
    require(post.get('deferred_award') is None and close>=max(integer(post['from_daa'],'post activation'),
            integer(clock['from_daa'],'court activation')), 'expected active ordinary non-deferred policy')
    notice=integer(clock['notice'],'notice',1)
    width=integer(post['notice_width_daa'],'notice width',1)
    hard=integer(clock['hard'],'hard',1)
    require(hard>=notice>width and integer(clock['material'],'material',1)>=hard
            and integer(clock['liability'],'liability',1)>=hard, 'no funded Final window')
    last=integer(close+notice-width,'last Final')
    end=integer(last+hard+1,'registration end')
    funded=integer(max(end,last+integer(clock['material'],'material',1),last+integer(clock['liability'],'liability',1)),
                   'funded end')
    require(funded<2**64-1,'supplier horizon overflow')
    return last,end,funded


def ordered_selector(plan,source,authority,accepted):
    # Only G2 fits the original second EXEC, PANEL and supplier deadlines.
    require(plan.get('observation') == FIRST and source.get('selectedSeries') is True
            and digest64(authority) and digest64(accepted)
            and len(plan['jobs']) == len(source['jobs']) == 2 and plan['maximumRequestsTotal'] == 3,
            'missing ordered initial pair, approval or predecessor')
    return dict(eligible_after=authority,accepted=accepted,max_hops=1)


def miner_command(prefix,miner,ordered):
    manifest = miner['manifest']
    argv=prefix+['mine-paid-series','--manifest',manifest['path'],'--outbox',miner['outbox']]
    if ordered:
        argv += ['--manifest-sha256',manifest['sha256'],'--after-selected-final']
    return argv


def ordinary_roles(plan,source,predecessor,committee,cut,proposal,aux,native,clock,post,*,model=None):
    # The G2+ start packet has only seats/rounds. Service clocks are on the prior certificate.
    current=committee['currentGeneration']
    from .first_window import enabled, initial
    first=enabled(plan)
    ass=selectors(committee,cut,proposal,aux)
    if plan.get('observation') == FIRST:
        require(model is not None and model['selectedBlock'] == cut['sink']
                and model['model']['model'] == plan['model']['classId']
                and model['model']['effectiveAdmissionYes'] is True and model['model']['miningAuthorized'] is True,
                'ordered Jobs require an effective YES on this selection')
        ass=(ass[0],ordered_selector(plan,source,current['authority'],model['model']['effectiveAdmissionBlock']))
    else:
        require('selectedSeries' not in source,'ordered inputs outside the initial pair')
    meta=native['tb1Generation']
    if first:
        require(predecessor is None and digest64(initial(native,committee,proposal,cut)),
                'initial Joint Ready required')
        start,end=157,457
    else:
        entry=predecessor['successor']
        start=integer(entry['serviceFromDaa'],'service start',1)
        end=integer(entry['serviceUntilExclusive'],'service end',1)
        require(predecessor['generation']+1==current['generation'] and predecessor['stage']=='WaitingForService'
            and entry['assignment']==ass[0] and entry['authority']==ass[1]['successor_of']
            and digest64(entry['certificateBlock']) and entry['keysRegistered']==4 and 'refusal' not in entry
            and entry['commitment']==meta['id'] and end==start+316==current['roleDeadlineExclusiveDaa']
            and start<=cut['daa']<end and entry['evidenceUntilExclusive']==end+144,
            'current duty differs from accepted predecessor')
    windows=meta['rules']['daa_after_start']
    original=((120,127),(128,136),(268,300)) if first else windows
    for name,(lo,hi) in zip(('EXEC','PANEL','ROLE'),original,strict=True):
        r=proposal['rounds'][name]
        require((r['releaseFromDaa'],r['deadlineExclusiveDaa'])==(start+lo,start+hi),
                'selected schedule differs from generation manifest')
    roles=[]
    for i,(job,item,sel) in enumerate(zip(plan['jobs'],source['jobs'],ass[:layout(plan).jobs],strict=True)):
        g=item['geometry']
        origin=end if i else start
        limits=windows if i else original
        window=plan['roles']['originalWindowBounds'][f'generation{i}']
        close=integer(window['latestExecCloseDaa'],'latest EXEC',1)
        last,expiry,quote=ordinary_windows(close,clock,post)
        require(origin<=close<origin+limits[0][0] and window['panelReleaseDaa']==origin+limits[1][0]
                and window['panelReleaseDaa']<=window['latestPossibleFinalDaa']==last
                and job['supplierMaxUntilExclusive']==quote+1,'wrong Job horizon for selected generation')
        roles.append(dict(owner=job['producer'],slot=i,supplierBond=job['supplier'],selector=sel,job=item['job'],
             jobSha256=item['sha256'],tokenIds=g['jobTokenIds'],winnerReservedBytes=g['winnerReservedBytes'],
             resourceGeometry=g,window=window,deadlineExclusive=expiry,quoteDeadline=quote,earliestServiceDaa=origin))
    return roles


def assemble(*,root,candidate,native,topology,plan,requirements,source,confirmed,views,protected,aux,
             committee,cut,proposal,model,capital,keys,public_owners,panel_actors,nonces,quotes,panel_archive,
             worker_wallets,predecessor,clock,post,first_allocations=None):
    """Return (path->bytes, miner worker, argv, bindings); no IO, key access or launching.

    Caller supplies authenticated objects from one selected cut and approved plan.
    The schedule bounds and public actor IDs are inputs, not derived from old runs.
    """
    root=Path(absolute(str(root)))
    folder=root/'miner-worker-preparation'
    genesis=candidate['genesis']
    prefix=arg_prefix(candidate,native,topology,0)
    expected_roles=ordinary_roles(plan,source,predecessor,committee,cut,proposal,aux,native,clock,post,model=model)
    require(encode(requirements['roles'])==encode(expected_roles),'wrong or stale approved Job roles')
    selections=[r['selector'] for r in expected_roles]
    count=layout(plan).jobs
    require(genesis==plan['genesis']==keys['genesis']==source['genesis']==requirements['genesis']
            and plan['manifestSha256']==candidate['profile'][2] and plan['consensusParams']==candidate['params']
            and plan['consensusSchedule']==candidate['schedule'] and digest64(native['premineTxid'])
            and len(source['jobs'])==len(plan['jobs'])==len(requirements['roles'])==len(nonces)==len(quotes)==count
            and len({x['sha256'] for x in source['jobs']})==count, 'different Job, plan or network')
    host,port=panel_archive.rsplit(':',1)
    require(ip_address(host.strip('[]')).is_loopback and port.isascii() and port.isdecimal() and 0<int(port)<=65535
            and ((':' in host)==(host.startswith('[') and host.endswith(']'))), 'expected loopback archive provider')
    entry=model['model']
    model_id=entry['model']
    require(digest64(model_id) and digest64(entry['effectiveAdmissionBlock']) and entry['miningAuthorized'] is True
            and entry['effectiveAdmissionYes'] is True and entry['containerBinding']
            and model['selectedBlock']==capital['tipBlock']==cut['sink'] and capital['bondActive'] is True
            and capital['bond']==native['premineTxid']+':0','different approved model or funding cut')
    from .first_window import enabled, check_budget
    target=[dict(model=model_id,amountSompi=integer(plan['model']['capitalSompi'],'capital',1))]
    if enabled(plan):
        require(model_id==plan['model']['classId'] and capital['pending']==target and capital['effective']==[]
                and capital['pendingPromotionDaa']==1452 and capital['pendingPromotionEpoch']==2
                and capital['pendingSinceEpoch']==0 and capital['sequence']==1 and capital['assigned'] is True,
                'changed first assignment')
        check_budget(native,cut,first_allocations,model_id)
    else:
        require(first_allocations is None and entry['selectedEpochAllocation'] is not None
                and capital['effective']==target,'funding requires effective capital on the same cut')
    holders={row['bond']['index']:row for row in keys['holders']}
    require(set(holders)==set(range(8)) and len(keys['holders'])==8
            and all(point(h['bond'])==(native['premineTxid'],i) for i,h in holders.items()),'wrong eight genesis bonds')
    req=unique(requirements['requirements'],'label')
    generated=worker_requirements(plan,[],worker_wallets,{k:v['allocationTargetSompi'] for k,v in req.items()},
                                  holders=keys['holders'])
    require(encode(unique(generated,'label'))==encode(req), 'wrong worker fees, ownership or purposes')
    cfg,bindings=funding(requirements,confirmed,views,[*protected,*(h['bond'] for h in holders.values())],aux)
    require(len({f['output']['scriptPublicKey'] for grants in cfg.values() for stage in ('registrationAndProgram',)
                 for f in grants[stage]})==count, 'different producer funding scripts required')
    files={}
    def put(p,obj):
        require(p not in files,'duplicate worker output')
        files[p]=encode(obj)
        require(len(files[p])<=65536,'worker request too large')
        return str(p)
    jobs=[]
    require(len(set(public_owners[o['owner']] for o in expected_roles))==count,
            'public registration owners must be distinct')
    require(len(set(nonces))==count and all(type(n) is bytes and len(n)==32 for n in nonces),'repeated or malformed retained nonce')
    require(len(panel_actors)==len(set(panel_actors.values()))==3 and all(digest64(a) for a in panel_actors.values()),
            'three distinct public PANEL actors required')
    for slot,(selection,role,auth,item) in enumerate(zip(selections,requirements['roles'],plan['jobs'],source['jobs'],strict=True)):
        owner,supplier=role['owner'],role['supplierBond']
        geometry=item['geometry']
        require(integer(role['slot'],'slot')==slot==auth['slot'] and owner==auth['producer'] and supplier==auth['supplier']
                and geometry==role['resourceGeometry'] and geometry['genesis']==genesis and geometry['class']==model_id
                and geometry['jobTokenIds']==auth['inputTokens']==role['tokenIds'] and geometry['decodeLimit']==auth['decodeLimit']
                and item['job']==role['job'] and item['sha256']==role['jobSha256']
                and role['selector']==selection and auth['selectedPanelSeats']==1 and auth['maximumSourceParentRequests']==3
                and all(integer(i,'panel')<8 for i in auth['eligiblePanel']) and set(auth['eligiblePanel'])==set(panel_actors) and len(auth['eligiblePanel'])==3
                and owner not in panel_actors and auth['supplierMaxUntilExclusive']==role['quoteDeadline']+1,
                'approved Job differs from the active cohort, model or input')
        if slot==0:
            require(role['window']['panelReleaseDaa']==proposal['rounds']['PANEL']['releaseFromDaa']
                    and cut['virtual']<role['window']['latestExecCloseDaa']<proposal['rounds']['EXEC']['releaseFromDaa'],
                    'first job window differs from selected generation')
        else:
            require(role['earliestServiceDaa']==committee['currentGeneration']['roleDeadlineExclusiveDaa'],'second job must follow selected service')
        terms=profile_quote(quotes[slot],role)
        check_registration_amount(terms['limits']['max_reward'],post)
        p=folder/f'owner{owner}'
        base=dict(slot=slot,artifact=absolute(source['artifact']),tokenizer=absolute(source['tokenizer']),job=absolute(item['job']))
        grants=cfg[str(owner)]
        bond=holders[owner]['bond']
        key=absolute(holders[owner]['ownerKey'])
        public=bytes.fromhex(public_owners[owner])
        require(len(public)==2592 and any(public) and public.hex()==public_owners[owner],
                'missing public owner verification key')
        pay=blake2b(public,key=b'kaspa-pq-v2/address/mldsa87').digest()
        require(all(f['output']['scriptPublicKey']=='000076c440'+pay.hex()+'88a6'
                    for stage in MINER for f in grants[stage]), 'fee script differs from approved producer public key')
        bond_id=blake2b(bytes.fromhex(native['premineTxid'])+owner.to_bytes(4,'little'),
                        key=b'misaka-palw/kernel-route/bond-id/v1').digest()
        nonce=nonces[slot]
        reg=dict(base,hex64=dict(base=str(root/'smol-base.borsh'),frame=str(root/'smol-frame.borsh'),panel_directions=[]),
            quote=dict(terms,funding_bond=bond),owner_seed=key,funder_seed=key,owner_verification_key=public.hex(),
            accepted=entry['effectiveAdmissionBlock'],parent=None,nonce=list(nonce),
            beneficiary=sha3_512(b'MISAKA/private/FOW1/bonded-beneficiary/v1'+bond_id+pay).hexdigest(),
            accounting=sha3_512(b'MISAKA/paid-devnet/accounting/v1'+bytes.fromhex(genesis+committee['currentGeneration']['authority'])
                                +slot.to_bytes(8,'little')+nonce).hexdigest(),
            decode_limit=integer(geometry['decodeLimit'],'decode',1),max_leaves=integer(geometry['maxLeaves'],'leaves',1),
            deadline_exclusive=role['deadlineExclusive'],close_funding=grants['registrationAndProgram'][0],
            program_funding=grants['registrationAndProgram'][1])
        responses=[e['outpoint'] for e in grants['supplierResponse']]
        liability=plan['liability']
        offer=dict(signer_seed=absolute(holders[supplier]['ownerKey']),bond=holders[supplier]['bond'],lot='next_selected',
            principal=integer(liability['supplierPerJob'],'principal',1),
            maximum_total_fee=integer(liability['supplierResponseFeesMaxEach'],'maximum supplier fees',1),
            max_until_exclusive=auth['supplierMaxUntilExclusive'],response_inputs=responses,
            response_fees=[bindings[point(pt)][3] for pt in responses],reuse_response_change=True,
            publication_fee=grants['supplierPublication'][0])
        require(sum(offer['response_fees'])<=offer['maximum_total_fee'],'insufficient supplier response allowance')
        mine=dict(base,operation=dict(stage='mine',owner_seed=key,producer_seed=key,producer_bond=bond,
                                     fees=grants['original'],supplier=offer))
        signers=[]
        for idx,fee in zip(auth['eligiblePanel'],grants['panelPayeeDirections'],strict=True):
            h=holders[idx]
            authority=put(p/f'panel-{idx}-authority.json',dict(genesis=genesis,assignment=selection,
                actor_seed=absolute(h['operatorKey']),bond_seed=absolute(h['ownerKey']),bond=h['bond']))
            args=arg_prefix(candidate,native,topology,idx)[1:]+['sign-paid-panel-direction','--authority',authority]
            signers.append(dict(program=prefix[0],args=args,actor=panel_actors[idx],bond=h['bond'],
                                funding=put(p/f'panel-{idx}-fee.json',fee)))
        jobs.append(dict(assignment=selection,request=put(p/'registration-authority.json',reg),
            mine_request=put(p/'miner-authority.json',mine),panel_signers=put(p/'panel-signers.json',signers),
            shared_exec=False,panel_archive_provider=panel_archive))
    series=folder/'paid-series.json'
    put(series,dict(genesis=genesis,assignments=jobs))
    worker=dict(node=0,command='mine-paid-series',modelIds=[model_id]*count,
                manifest=dict(path=str(series),sha256=sha256(files[series]).hexdigest()),outbox=str(folder/'outbox'))
    argv=miner_command(prefix,worker,plan.get('observation') == FIRST)
    put(folder/'miner-worker.json',worker)
    put(folder/'launch-argv.json',argv)
    put(folder/'selected-job-funding.json',cfg)
    return files,worker,argv,bindings


def followers(prepared,inspection,launch_base,candidate,native,topology,producer_peer,*,final_node):
    """Bind existing --inspect-authority result to normal paid_autonomous_four workers."""
    files,miner,argv,bindings=prepared
    files=dict(files)
    def data(p):
        return json.loads(files[Path(p)])
    series=data(miner['manifest']['path'])
    folder=Path(miner['outbox']).parent
    cfg=data(folder/'selected-job-funding.json')
    require(launch_base['sourceProducer']==0 and '--palw-produce' in topology['node'][0]['argv']
            and not launch_base.get('workers') and isinstance(producer_peer,str) and producer_peer.strip()
            and candidate['genesis']==series['genesis']==inspection['genesis']==launch_base['genesis']
            and launch_base['workerBinary']==candidate['cliBinary'] and launch_base['nodeBinary']==candidate['nodeBinary']
            and launch_base['tb1Generation']==candidate['tb1Generation']
            and launch_base['sourceCommit']==candidate['sourceCommit']
            and sha256(files[Path(miner['manifest']['path'])]).hexdigest()==miner['manifest']['sha256']
            and integer(inspection['authorizedJobs'],'jobs')==len(inspection['jobs'])==len(series['assignments']) in (1,2),
            'wrong target or native miner inspection')
    require(integer(final_node,'Final node')<8, 'wrong Final node')
    source=dict(directory=absolute(launch_base['sourceDirectory']),max_requests=3,
                expected_producer_peer=producer_peer,session_max_requests=3)
    ordered = launch_base.get('clock') == {'mode':'wall'}
    if ordered:
        jobs=series['assignments']
        require(len(jobs)==2 and digest64(jobs[0]['assignment']) and all(j['shared_exec'] is False for j in jobs),
                'expected ordered individual pair')
        _,accepted,hops = launch.eligible_after(jobs[1]['assignment'])
        require(hops == 1 and all(data(j['request'])['accepted'] == accepted for j in jobs),
                'wrong admission or handover scope for original windows')
    require(argv == miner_command(arg_prefix(candidate,native,topology,0),miner,ordered),
            'wrong miner ordering or manifest pin')
    workers,commands=[miner],[argv]
    for slot,(job,row) in enumerate(zip(series['assignments'],inspection['jobs'],strict=True)):
        reg=data(job['request'])
        owner=reg['quote']['funding_bond']['index']
        grants=cfg[str(owner)]
        expected={key for key,(i,stage,*_) in bindings.items() if i==slot and stage not in life.FOLLOWER_FEES.values()}
        agents=data(job['panel_signers'])
        eligible={a['actor'] for a in agents}
        require(row['assignment']==job['assignment'] and slot==integer(row['slot'],'inspected slot')==reg['slot']
                and len(row['fundingInputs'])==len(expected)==11 and {point(o) for o in row['fundingInputs']}==expected
                and len(eligible)==len(row['eligibleReplayActors'])==3 and set(row['eligibleReplayActors'])==eligible
                and not eligible.intersection([row['producerActor'],row['executorActor']]),
                'unbound native miner input, actor or slot')
        path=folder.parent/'panel-worker-preparation'/f'job-{slot}'
        def follow(node,op,deadline,label):
            request=path/f'{label}-request.json'
            output=path/f'{label}-paid.json'
            require(request not in files,'duplicate follower output')
            body={k:reg[k] for k in ('job','artifact','tokenizer','slot')}
            files[request]=encode(dict(body,operation=op))
            selector=launch.job_selector(job['assignment'])
            worker=dict(command='follow-paid-claim',node=node,assignment=selector,outputPacket=str(output),
                        watchUntilDaa=deadline,request=dict(path=str(request),sha256=sha256(files[request]).hexdigest()))
            command=arg_prefix(candidate,native,topology,node)+['follow-paid-claim','--assignment',selector,
                '--request',str(request),'--output-packet',str(output),'--watch-until-daa',str(deadline)]
            if ordered and slot == 1:
                worker['seriesManifestSha256']=miner['manifest']['sha256']
                command += ['--series-manifest',miner['manifest']['path'],'--series-sha256',miner['manifest']['sha256'],
                            '--series-outbox',miner['outbox']]
            workers.append(worker)
            commands.append(command)
        for a in agents:
            auth=data(a['args'][-1])
            require(auth['assignment']==job['assignment'] and auth['bond']==a['bond']
                    and auth['genesis']==candidate['genesis'],'wrong PANEL authority')
            fees=grants['selectedReplayAndResponsibility']
            label='replay-'+a['actor']
            replay=path/label
            follow(a['bond']['index'],dict(stage='replay',panel_seed=auth['actor_seed'],
                replay_directory=str(replay),history_filing_directory=str(replay/'court'),fees=fees[:2],
                responsibility=dict(owner_seed=auth['bond_seed'],bond=auth['bond'],fee=fees[2])),reg['deadline_exclusive'],label)
        until=integer(reg['quote']['deadline']+1,'source deadline',1)
        follow(final_node,dict(stage='final',fees=grants['final']),until,'final')
        follow(0,dict(stage='award',fees=grants['award'],source_authority=source),until,'award')
    return files,dict(launch_base,workers=workers),commands
