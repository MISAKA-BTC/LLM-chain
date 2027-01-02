"""W10 initial resident publication and independent Minimal payment authority.

The pinned resident plan contains publication.{publisher,collector,payments}.
Each is a native settings/terms object minus the network, payer, lease and
fee-plan identities supplied by the actual installation. The publisher and
collector are mounted on seat 0. Ordinary fees and two-output review service
payments have separate mandates; a payment grant never creates a Job.
"""
from hashlib import blake2b
from ipaddress import ip_address
import os
from pathlib import Path
import re
import struct

from paid_direct_genesis import PAID_SIGNERS as JOB_SIGNERS
from tb1_paid_limits import CEILINGS
from protected_claim_observation import hash64, require, unsigned
from testnet12_mad2_payments import canonical, private_directory, retained
from . import direct_resident as resident

DIRECT = 'resident-court-direct-v1.json'
PUBLISHER = 'resident-mining-publication-v2.json'
COLLECTOR = 'minimal-review-collector-v2.json'
PAYMENTS = 'autonomous-minimal-review-payments-v2.json'
BACKUP = 'direct-original-backup'
PACKETS = ('minimal-review-resident-v2.packet','minimal-miner-resident-v2.packet','resident-mining-group-v2.packet')
MAX_APPROVAL = 4096+4627
PAYMENT_FIELDS = {'version','not_before_daa','expires_daa','drain_until_daa','maximum_actions',
                  'maximum_fee_per_action_sompi','maximum_total_fees_sompi','maximum_service_sompi',
                  'maximum_reserved_input_sompi','maximum_signed_bytes','maximum_retry_bytes'}


def archive(seat,doc):
    require(unsigned(seat)<4, 'unexpected direct Holder')
    # managed_gc canonicalizes both paths and prohibits all nested roots.
    # The Original producer writes directly below node-1/keys, so the cold
    # store must be its sibling and the old nested pair must not be retained.
    if seat == 0:
        return dict(doc,pairs=[dict(directory='.',backup='../'+BACKUP)])
    return dict(doc)


def _mailbox(publisher):
    name = publisher['packetName']
    require(type(name) is str and len(name)<=128 and re.fullmatch('[a-zA-Z0-9_-][a-zA-Z0-9_.-]*[.]json',name)
            and name not in {PUBLISHER,COLLECTOR,PAYMENTS,DIRECT,'ready-fees.json','common-fees.json',
                             'common-fees-next.json','successor-peers.json','managed-court-archives-v1.json',
                             'minimal-original-producer-v2.json','direct-holder-v1.json','resident-job-order-v1.json',
                             'resident-cycle-lease-policy-v1.json','fast-cycle-worker-policy-v1.json',
                             'fast-review-randomness-policy-v2.json','autonomous-operation-policy-v1.json'},
            'invalid or overlapping heartbeat packet')
    return name


def environment(root,plan):
    """For the one configured producer process only. Never change global env."""
    root = Path(root)
    require(root.is_absolute() and root.resolve(strict=True)==root,'noncanonical W10 network')
    keys = root/'node-1'/'keys'
    private_directory(keys)
    require(keys.resolve(strict=True)==keys,'noncanonical publication directory')
    return {'MISAKA_HEARTBEAT_PALW_PACKET':str(keys/_mailbox(plan['publication']['publisher']))}


def _settings(plan):
    spec = plan['publication']
    require({'publisher','collector','payments'} <= set(spec) <= {'publisher','collector','payments','direct'},
            'unexpected W10 publication authority')
    p,c,m = (spec[k] for k in ('publisher','collector','payments'))
    require(set(p)=={'version','packetName','maximumGroups','maximumRetainedBytes','maximumGroupFeeSompi',
                     'purposes','maximumTrackedClaims'} and set(c)=={'version','maximumPackets','maximumBytes'}
            and set(m)==PAYMENT_FIELDS and all(unsigned(row['version'])==2 for row in (p,c,m)),
            'expected native v2 limits without preselected authority')
    _mailbox(p)
    purposes = p['purposes']
    require(type(purposes) is list and 4<=len(purposes)<=6 and all(type(v) in (dict,str) for v in purposes),
            'missing resident publication purposes')
    lanes = [v for v in purposes if type(v) is str]
    awards = [v for v in purposes if type(v) is dict]
    require({'exec','original','final','supply'} <= set(lanes) <= {'exec','original','final','supply','work_fault'}
            and len(lanes)==len(set(lanes)) and len(awards)<=1,'missing or duplicate publication lane')
    if 'direct' in spec:
        options = spec['direct']
        require('work_fault' in lanes and type(options) is dict and
                set(options)=={'providers','timeout_ms','max_bytes','public_reserve_ms'}
                and all(0<unsigned(options[key]) for key in ('timeout_ms','max_bytes','public_reserve_ms')),
                'unfunded or unbounded direct Court read')
        endpoints = options['providers']
        require(type(endpoints) is list and 1<=len(endpoints)<=8, 'invalid direct Court providers')
        seen = set()
        for endpoint in endpoints:
            if type(endpoint) is dict:
                require(set(endpoint)=={'miner'}, 'unknown direct Court provider role')
                endpoint = endpoint['miner']
            require(type(endpoint) is str and endpoint not in seen, 'invalid or repeated direct Court endpoint')
            seen.add(endpoint)
            host,_,port = endpoint.rpartition(':')
            addr = ip_address(host.removeprefix('[').removesuffix(']'))
            expected = str(addr) if addr.version==4 else f'[{addr}]'
            require(host==expected and '%' not in host and addr.is_loopback and re.fullmatch('[1-9][0-9]{0,4}',port)
                    and int(port)<=65535,'direct Court endpoint must be a canonical loopback address')
    if awards:
        require(set(awards[0])=={'award'} and set(awards[0]['award'])=={'max_requests','session_max_requests'},
                'invalid resident Award limits')
        a = awards[0]['award']
        require(0 < unsigned(a['max_requests'],16) <= unsigned(a['session_max_requests'],16),
                'invalid Award request ceiling')
    require(8<=unsigned(p['maximumGroups'])<=4096 and 0<unsigned(p['maximumRetainedBytes'])<=1<<30
            and 0<unsigned(p['maximumGroupFeeSompi']) and 0<unsigned(p['maximumTrackedClaims'])<=256
            and 6<=unsigned(c['maximumPackets'])<=4096 and MAX_APPROVAL<=unsigned(c['maximumBytes'])<=64<<20,
            'insufficient or excessive publisher or collector capacity')
    for k in PAYMENT_FIELDS:
        unsigned(m[k])
    job = plan['job']
    require(4<=m['maximum_actions']<=4096 and 0<m['maximum_signed_bytes']*5<=m['maximum_retry_bytes']
            and m['not_before_daa'] <= unsigned(job['not_before_daa']) < unsigned(job['expires_daa'])
            <= m['expires_daa'] <= m['drain_until_daa'] < 2**64-1
            and 0<m['maximum_fee_per_action_sompi']<=m['maximum_total_fees_sompi']
            and 0<m['maximum_service_sompi']
            and m['maximum_service_sompi']+m['maximum_total_fees_sompi']<m['maximum_reserved_input_sompi']
            and m['maximum_service_sompi']+m['maximum_total_fees_sompi']<=unsigned(job['maximum_total_review_fees_sompi']),
            'payment exceeds approved review stock, bytes or deadlines')
    return p,c,m


def validate(plan,service,grant):
    """Bound all pre-authorized lanes before the first selected lease exists."""
    p,c,m = _settings(plan)
    require(JOB_SIGNERS[2]=='ready-fee.seed' and len(set(JOB_SIGNERS))==3,
            'native review fee payer must be the Original payer')
    limits = grant['seats'][0]['limits']
    require(hash64(plan['profile'])==grant['profile'] and len(grant['seats'])==4
            and plan['model']==service['firstModel'] and plan['decision']==service['models'][plan['model']]['decision']
            and 0<p['maximumGroupFeeSompi']<=limits['maximum_total_fees_sompi']
            and limits['not_before_daa']<=m['not_before_daa'] and m['expires_daa']<=limits['expires_daa']
            and m['drain_until_daa']<=limits['drain_until_daa']
            and m['maximum_fee_per_action_sompi']<=limits['maximum_fee_per_action_sompi'],
            'different model, original payer or fee window')
    require(all(0<unsigned(s['limits']['maximum_total_fees_sompi']) for s in grant['seats'])
            and len({hash64(s['payer']) for s in grant['seats']})==4, 'shared or unbounded Holder payer')
    def key(row):
        return hash64(row['transactionId']),unsigned(row['index'],32)
    job = plan['job']
    budget = service['launch'].get('longRunLimits',service)['budgetSompi']
    funding = service['models'][plan['model']]
    job_cap = sum(unsigned(job[k]) for k in ('maximum_total_reward_sompi','maximum_total_original_fees_sompi',
                                             'maximum_total_review_fees_sompi'))
    # These payments are a subset of the already authorized review amount.
    # Holder service packets use the independent ordinary-fee budget.
    roles = unsigned(service['candidates'][unsigned(plan['candidateIndex'])]['cumulativeCapSompi'])
    roles += sum(unsigned(row['limits']['maximum_total_fees_sompi']) for row in grant['seats'])
    require(set(budget)==set(CEILINGS) and all(unsigned(budget[k])<=v for k,v in CEILINGS.items())
            and roles<=budget['roles'] and job_cap<=unsigned(funding['limitSompi'])<=unsigned(funding['availableSompi'])
            and sum(unsigned(row['limitSompi']) for row in service['models'].values())+budget['splitFees']
            <=budget['allocationsIncludingSplit'], 'publication or payments exceed the original session budget')
    original,review = ([key(r) for r in job[k]] for k in ('original_fee_inputs','review_fee_inputs'))
    allocated = {key(v) for v in service['models'][plan['model']]['inputs']}
    ordinary = {key(v) for seat in grant['seats'] for v in seat['inputs']}
    require(len(original)==len(review)>=2 and len(set(original+review))==2*len(original)
            and set(original+review)<=allocated and ordinary.isdisjoint(allocated),
            'ordinary Holder fees overlap or replace the reserved Job inputs')
    for purpose in p['purposes']:
        if isinstance(purpose,dict):
            a = purpose['award']
            source = service['pin']['awardSource']
            require(source['node']==0 and a['session_max_requests']==unsigned(source['sessionMaxRequests'])
                    and source['maxRequests'] and a['max_requests']<=min(map(unsigned,source['maxRequests']))
                    and ('longRunLimits' in service['launch'] or a['session_max_requests']<=3),
                    'Award publication exceeds the shared session authority')
    return True


def validate_materials(network,plan):
    """Compare the actual unsigned Borsh payer and both review prices to the grant."""
    from . import direct_job
    _,_,terms = _settings(plan)
    service = resident._document(resident._pin(network/'direct-service-plan.json',plan['servicePlanSha256']))
    native = resident._document(resident._read(network/'after.json'))
    profile = direct_job.active_profile(network,native,service,plan)
    _,fee,review = resident._materials(resident._pin(network/direct_job.MATERIALS,plan['materialsSha256']),plan)
    expected = blake2b(fee[:2592],key=b'kaspa-pq-v2/address/mldsa87').hexdigest()
    # Native MinimalReviewJobTermsV1: 48-byte envelope, transaction maximum,
    # two regular and two replacement prices, then the fee cutoff DAA.
    tx,a,b,ra,rb,cutoff = struct.unpack_from('<6Q',review,434)
    replace = unsigned(profile['review']['max_replacements'],16)
    jobs = len(plan['job']['review_fee_inputs']) if 'continuationSha256' in plan else 2
    actions = 2*(1+replace)*jobs
    require(0<tx<=terms['maximum_fee_per_action_sompi'] and 0<cutoff<=terms['drain_until_daa']
            and actions<=terms['maximum_actions'] and tx*actions<=terms['maximum_total_fees_sompi']
            and min(a,b)>0 and jobs*(a+b+replace*(ra+rb))<=terms['maximum_service_sompi'],
            'review payment limits do not cover the exact approved prices and replacement stock')
    return expected


def _seat(i,keys):
    require(unsigned(i)<4 and keys.name=='keys' and keys.parent.name==f'node-{i+1}', 'unexpected W10 publication seat')
    private_directory(keys)
    if i:
        require(not any(os.path.lexists(keys/name) for name in (COLLECTOR,PUBLISHER,PAYMENTS,DIRECT)),
                'unapproved second collector or publisher')


def entries(cli,i,keys,plan,policy,lease_id,guard):
    """Install exact settings and derive ordinary packet IDs via native CLI."""
    _seat(i,keys)
    if i:
        return []
    p,c,_ = _settings(plan)
    guard()
    require(policy['payer']==validate_materials(keys.parent.parent,plan)
            and policy['fast_final_profile']==plan['profile'], 'resident Job payer differs from Holder')
    private_directory(keys.parent/BACKUP)
    stage = resident._directory(keys)
    base = dict(genesis=hash64(policy['genesis']),profile=hash64(plan['profile']))
    ids = []
    for kind,name,settings in (('minimal-collector',COLLECTOR,dict(c,**base)),
                               ('resident-publication',PUBLISHER,dict(p,**base,leases=[hash64(lease_id)]))):
        raw = canonical(settings)
        require(len(raw)<=(4096 if name==COLLECTOR else 16384),'oversized native publication settings')
        path = stage/name
        retained(path,raw)
        info = resident._call(cli,i,'inspect','--kind',kind,'--input',path,
                              '--consensus-params',policy['consensus_params'],
                              '--consensus-schedule',policy['consensus_schedule'])
        ids.append(resident._receipt(info,kind,False))
        require(canonical(info['terms'])==raw and resident._read(path)==raw,'different native publication settings')
        guard()
        if (keys/'direct-holder-ready-v1').exists():
            require((keys/name).is_file(),'missing installed publication settings')
        retained(keys/name,raw)
    require(ids[0]!=ids[1],'mixed collector and publisher authority')
    if 'direct' in plan['publication']:
        doc = canonical(dict(version=1,genesis=base['genesis'],authority=ids[1],options=plan['publication']['direct']))
        require(len(doc)<=4096 and (not (keys/'direct-holder-ready-v1').exists() or (keys/DIRECT).is_file()),
                'missing or oversized direct Court reader settings')
        retained(keys/DIRECT,doc)
    else:
        require(not os.path.lexists(keys/DIRECT),'unexpected direct Court reader settings')
    return [dict(assignment=ident,packet=name,outpoint='ordinary-policy')
            for ident,name in zip((ids[0],ids[0],ids[1]),PACKETS,strict=True)]


def payments(cli,i,keys,plan,policy,lease_id,identity,guard):
    """Use the ordinary signer; only mount after this exact fee plan is bound."""
    _seat(i,keys)
    if i:
        return None
    _,_,limits = _settings(plan)
    stage = resident._directory(keys)
    guard()
    entries_now = entries(cli,i,keys,plan,policy,lease_id,guard)
    path = stage/'common-fees.json'
    info = resident._call(cli,i,'inspect','--kind','common-fees','--input',path)
    common = resident._document(resident._read(path))
    require(resident._receipt(info,'common-fees',False)==hash64(identity) and info['terms']==common
            and common['genesis']==policy['genesis'] and common['entries'][-3:]==entries_now
            and len(common['entries'])==7 and common['maximum_fee_sompi']==policy['maximum_fee_per_action_sompi'],
            'common fee policy differs from the selected collector or publisher')
    terms = dict(limits,genesis=policy['genesis'],network=policy['network'],profile=plan['profile'],
                 consensus_params=policy['consensus_params'],consensus_schedule=policy['consensus_schedule'],
                 payer=policy['payer'],leases=[hash64(lease_id)],fee_plan=identity)
    if (keys/'direct-holder-ready-v1').exists():
        require((keys/PAYMENTS).is_file() and (stage/'minimal-payments.signed').is_file(),
                'missing original payment authority after Holder mount')
    ident,signed = resident._grant(cli,guard,i,stage,'minimal-payments',terms,[keys/'ready-fee.seed'])
    guard()
    retained(keys/PAYMENTS,signed)
    return ident
