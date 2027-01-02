"""Three-party Original worker for a W10 resident Job template.

All allowed ordinal inputs, signer bonds and stock ceilings are fixed before
launch. Only a native template ID is filled in at Joint Ready. No guessed
offer, copied private key, new spending authority or additional Job slot.
"""
from hashlib import blake2b

from paid_direct_genesis import MAX_WIRE, direct_wire
from paid_direct_genesis import MANIFEST, PAID_SIGNERS, RESERVED_VERSION, base
from protected_claim_observation import hash64, require, unsigned
from testnet12_mad2_payments import canonical, retained
from . import direct_gateways, direct_job, direct_resident as r

SETTINGS = 'minimal-original-producer-v2.json'
POLICY = 'autonomous-minimal-original-policy-v2.json'
TEMPLATE = 'autonomous-minimal-original-template-v3.json'
CAPS = ('maximum_total_supplier_principal_sompi','maximum_total_supplier_fees_sompi',
        'maximum_total_response_fees_sompi')


def _terms(native,plan,service,job,review):
    production = plan['originalProduction']
    grant = plan['job']
    funding = service['models'][plan['model']]
    jobs = production['jobs']
    count = len(grant['original_fee_inputs'])
    require(set(production)=={'maximumSignedBytes','maximumRetainedBytes','jobs',*CAPS}
            and type(jobs) is list and len(jobs)==count==len(grant['review_fee_inputs'])
            and 2<=count<=512 and unsigned(production['maximumSignedBytes'])
            and 0<unsigned(production['maximumRetainedBytes'])<=1<<50,
            'different Original operations or retention budget')
    miner = int.from_bytes(review[258:262],'little')
    premine = hash64(native['premineTxid'])
    require(review[194:262]==r._point(dict(transactionId=premine,index=miner)) and miner<8,
            'expected registered Genesis producer')
    payer_stock = {r._point(p) for k in ('original_fee_inputs','review_fee_inputs') for p in grant[k]}
    approved = {r._point(p) for p in funding['inputs']}
    bonds = {r._point(dict(transactionId=premine,index=i)) for i in range(8)}
    require(payer_stock.isdisjoint(bonds) and payer_stock<=approved, 'invalid Job payer stock')
    seen = set()
    lots = set()
    total = [0,0,0]
    supplier = unsigned(jobs[0]['supplier']['bond']['index'],32)
    require(supplier<8 and supplier!=miner, 'different supplier and producer required')
    for n,item in enumerate(jobs):
        s = item['supplier']
        stock = [r._point(v) for v in s['responseInputs']]
        require(unsigned(item['ordinal'])==n and len(item['prompt'])<=1<<20
                and direct_job._prompt(item['prompt'])==job[448:512]
                and s['bond']==dict(transactionId=premine,index=supplier)
                and unsigned(s['lot']) not in lots and 0<unsigned(s['maxUntilExclusive'])<2**64-1
                and type(s['reuseResponseChange']) is bool and len(s['responseFees'])==2
                and len(stock)==len(set(stock))==2 and set(stock)<=approved
                and not set(stock).intersection(seen|payer_stock|bonds),
                'changed ordinal, prompt, Bond or overlapping supplier response inputs')
        lots.add(s['lot'])
        seen.update(stock)
        amounts = [unsigned(s['principal']),unsigned(s['maximumTotalFee']),sum(map(unsigned,s['responseFees']))]
        require(min(amounts)>0 and min(s['responseFees'])>0,'missing supplier authority')
        total = [unsigned(a+b) for a,b in zip(total,amounts)]
    costs = sum(unsigned(grant[k]) for k in ('maximum_total_reward_sompi','maximum_total_original_fees_sompi',
                                            'maximum_total_review_fees_sompi'))
    caps = [unsigned(production[k]) for k in CAPS]
    # The short W13 book reserves both supplier lots under twoClaims along
    # with Miner and Panel liabilities. Only fee and reward mandates use
    # the Job wallet. Recompute the independent ceiling on every read.
    if 'twoClaimReserveSompi' in funding:
        from tb1_paid_limits import CEILINGS
        post = native['v5Registration']['postFinalPolicy']
        long = 'longRunLimits' in service['launch']
        ceiling = unsigned(service['launch'].get('longRunLimits',service)['budgetSompi']['twoClaims'])
        liability = 2 * (unsigned(post['miner_liability_sompi']) + unsigned(post['panel_liability_sompi']))
        covered = caps[0]
        if long:
            require(native.get('splitGenesis') is True and count >= 3 and 'continuationSha256' in plan,
                    'pair cannot authorize a long session')
            covered = sum(unsigned(row['supplier']['principal']) for row in jobs[:2])
            require(0 < covered < caps[0], 'continuation requires separate supplier collateral')
        require(native.get('tb1CarriageVersion') == RESERVED_VERSION and (long or count == 2)
                and liability + covered == unsigned(funding['twoClaimReserveSompi'])
                and funding['twoClaimReserveSompi'] <= ceiling <= CEILINGS['twoClaims'],
                'supplier, Miner and Panel exceed the two-Claim liability ceiling')
        costs += sum(caps)-covered
    else:
        costs += sum(caps)
    require(all(v<=cap for v,cap in zip(total,caps)) and costs<=unsigned(funding['limitSompi']),
            'supplier or response reservations exceed pre-existing model funds')
    return miner,supplier


def validate(network,native,plan,service):
    job,_,review = r._materials(r._pin(network/direct_job.MATERIALS, plan['materialsSha256']),plan)
    miner,supplier = _terms(native,plan,service,job,review)
    keys = network/'node-1'/'keys'
    paths = [keys/PAID_SIGNERS[0]]+[network/f'node-{i+1}'/'keys'/f'bond-{i}-owner.seed' for i in (miner,supplier)]
    executable = base.check_genesis_openssl()
    public = [direct_gateways._public(path,executable) for path in paths]
    wire = r._pin(network/MANIFEST,native['manifestSha256'])
    require(len(set(public))==3 and public[0]==job[704:3296] and direct_wire(wire)
            and all(key==wire[13236+i*5184:15828+i*5184] for key,i in zip(public[1:],(miner,supplier))),
            'Original key differs from Job or registered Bond')
    for name,kind in ((SETTINGS,'settings'),(POLICY,'original-policy.signed'),(TEMPLATE,'original-template.signed')):
        if (keys/name).exists():
            require(r._read(keys/name)==r._read(keys/'direct-resident'/kind), 'changed Original signing record')
    return paths,public


def response_stock(network, native, plan, service):
    """Bind each pending response to its registered owner before Job signing."""
    from . import direct_allocation
    _, public = validate(network, native, plan, service)
    payer = blake2b(public[2],key=b'kaspa-pq-v2/address/mldsa87').hexdigest()
    turns = 1
    if 'twoClaimReserveSompi' in service['models'][plan['model']]:
        evidence = direct_allocation._duty(network)['local_evidence']
        turns = unsigned(evidence['concurrent_cases']) * unsigned(evidence['openings_per_case'])
        require(turns > 0, 'missing W13 response count')
    stock = []
    for order in plan['originalProduction']['jobs']:
        grant = order['supplier']
        multiplier = turns if grant['reuseResponseChange'] else 1
        require(multiplier == turns, 'paired responses require confirmed change')
        for coin, fee in zip(grant['responseInputs'], grant['responseFees'], strict=True):
            token = f"{hash64(coin['transactionId'])}:{unsigned(coin['index'],32)}"
            stock.append((token, unsigned(unsigned(fee)*multiplier), payer))
    return stock


def install(network,native,plan,service,template,cli,guard):
    paths,public = validate(network,native,plan,service)
    keys = paths[0].parent
    stage = r._directory(keys)
    grant,production = plan['job'],plan['originalProduction']
    common = dict(genesis=native['genesis'],profile=plan['profile'])
    settings = dict(**common,version=3,jobs=[],model=plan['gateways']['model']['path'],
                    ownerSeed=str(paths[0]),producerSeed=str(paths[1]),supplierSeed=str(paths[2]))
    raw = canonical(settings)
    retained(stage/'settings',raw)
    doc = r._call(cli,0,'inspect','--kind','original-settings','--input',stage/'settings')
    ident = r._receipt(doc,'original-settings',False)
    require(ident==blake2b(raw).hexdigest() and doc['terms']==settings,'Original worker bytes changed')
    pubs = []
    for role,key in zip(('owner','producer','supplier'),public,strict=True):
        common[role] = blake2b(key,key=b'kaspa-pq-v2/address/mldsa87').hexdigest()
        path = stage/f'original-{role}.pub'
        retained(path,key.hex().encode('ascii'))
        pubs.append(path)
    terms = dict(**common,version=2,configuration=ident,params=native['consensusParamsId'],
                 schedule=native['consensusScheduleId'],notBeforeDaa=grant['not_before_daa'],
                 expiresExclusiveDaa=grant['expires_daa'],maximumJobs=len(production['jobs']),
                 maximumSignedBytes=production['maximumSignedBytes'],maximumRetainedBytes=production['maximumRetainedBytes'])
    authority,policy = r._grant(cli,guard,0,stage,'original-policy',terms,paths,public=pubs)
    consent = dict(**common,version=3,base_authority=authority,job_template=hash64(template),
                   jobs=production['jobs'],**{k:production[k] for k in CAPS})
    _,extension = r._grant(cli,guard,0,stage,'original-template',consent,paths,public=pubs)
    guard()
    retained(keys/POLICY,policy)
    retained(keys/TEMPLATE,extension)
    retained(keys/SETTINGS,raw)
