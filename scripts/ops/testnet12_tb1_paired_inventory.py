"""G1/G2 or G5/G6 local payer custody and unsigned funding handoff. No signatures, RPC or submission."""
from hashlib import blake2b, sha256, sha3_512
import os
from pathlib import Path
import secrets
import struct
from types import SimpleNamespace

from testnet12_mad2_payments import private_directory, sync_directory
from testnet12_public_fence_preflight import require
from testnet12_tb1_edge_worker import job_plan as jobs
from testnet12_tb1_edge_worker.paid_observer import same
from testnet12_tb1_isolated_holders import BOND_START, KEY_WIDTH, PLAN_START, PLAN_LEN
from testnet12_tb1_trial_progress import canonical, document, issue_once, read
import testnet12_tb1_edge_model_packets as packets
import testnet12_tb1_edge_opening as opening
import testnet12_tb1_trial_local as local

PAYERS = (0,*jobs.OWNERS)
RECORD = 'paired-inventory.json'
FIRST_RECORD = 'first-inventory.json'
ORDERED_RECORD = 'ordered-inventory.json'


def identities(wire,native):
    """Reconstruct the full key assignment, including the predecessor and safety seats."""
    packets.gate.check_deferred_listing(native)
    require(type(wire) is bytes and len(wire)==BOND_START+28*KEY_WIDTH+14002
            and wire.startswith((b'MSKPDV09', b'MSKPDW09')) and wire[8:28] == struct.pack('<IQQ',1,16,40)
            and sha256(wire).hexdigest()==native['manifestSha256']
            and native['premineTxid']==blake2b(sha256(wire).digest(),key=b'misaka/paid-devnet-1/premine').hexdigest(),
            'different paired genesis')
    keys = [wire[i:i+KEY_WIDTH] for i in range(BOND_START-KEY_WIDTH,BOND_START+28*KEY_WIDTH,KEY_WIDTH)]
    prior = [wire[i:i+KEY_WIDTH] for i in range(PLAN_START+64,PLAN_START+64+4*KEY_WIDTH,KEY_WIDTH)]
    require(all(any(k) for k in keys+prior),'empty genesis identity')
    plan,terms = local.genesis.genesis_terms(wire[60:PLAN_START],prior,keys[0],keys[1:17],
                                              keys[17:21],keys[21:25],keys[25:29])
    require(plan==wire[PLAN_START:PLAN_START+PLAN_LEN] and terms==wire[28:BOND_START+28*KEY_WIDTH],
            'different committee or recovery assignment')
    return keys,prior


def payer_path(root,i):
    return root/f'paid-workers-{i}'/'fee-payer.seed'


def bond_path(root,i,kind):
    return root/f'node-{1+i%4}'/'keys'/f'bond-{i}-{kind}.seed'


def _seed_public(path,exe):
    """Never generate a missing key on readback."""
    fd = packets._directory(path.parent)
    try:
        raw = packets._read(fd,path.name)
    finally:
        os.close(fd)
    require(len(raw)==32,'wrong isolated seed width')
    return local.genesis._derive_public_key(exe,raw)


def _fresh(root,i):
    path = payer_path(root,i)
    path.parent.mkdir(mode=0o700)
    sync_directory(root)
    with os.fdopen(os.open(path,os.O_WRONLY|os.O_CREAT|os.O_EXCL|os.O_NOFOLLOW,0o600),'wb') as stream:
        stream.write(secrets.token_bytes(32))
        stream.flush()
        os.fsync(stream.fileno())
    sync_directory(path.parent)


def custody(root,wire,native,guard,*,create):
    """Verify 16 bond keys and three isolated fee payers. Return public bytes only."""
    guard()
    private_directory(root)
    keys,prior = identities(wire,native)
    require(type(create) is bool and read(root/'paid-genesis-v2.borsh',private=True)==wire,
            'different custody manifest')
    if create:
        require(not any(os.path.lexists(root/f) for f in ('connected.json','run',RECORD,FIRST_RECORD,'paid-input-plan.json'))
                and not any(os.path.lexists(payer_path(root,i).parent) for i in PAYERS),'prior paid custody')
    exe = local.genesis.check_genesis_openssl()
    public = {}
    for i in range(8):
        for j,kind in enumerate(('owner','operator')):
            guard()
            path = bond_path(root,i,kind)
            pub = _seed_public(path,exe)
            require(pub==keys[1+2*i+j],'different private bond key')
            public[str(path)] = pub
    for i in PAYERS:
        guard()
        if create:
            _fresh(root,i)
        path = payer_path(root,i)
        pub = _seed_public(path,exe)
        require(len(pub)==KEY_WIDTH and any(pub) and pub not in keys+prior and pub not in public.values(),
                'reused private fee identity')
        public[str(path)] = pub
    guard()
    return public


def rows(root,wire,native,plan,payers):
    """Public reconstruction only. A historical first Job also funded all 49 purposes."""
    keys,prior = identities(wire,native)
    require(root.is_absolute() and '..' not in root.parts and same(list(payers),list(PAYERS))
            and all(plan[k]==native[k] for k in ('genesis','manifestSha256','premineTxid')),
            'different session or payer order')
    treasury = local.dev_address(keys[0])
    holders = []
    for i in range(8):
        row = dict(bond=dict(transactionId=native['premineTxid'],index=i))
        for j,kind in enumerate(('owner','operator')):
            row[kind+'Key'] = str(bond_path(root,i,kind))
            row[kind+'Address'] = local.dev_address(keys[1+2*i+j])
        holders.append(row)
    addresses = [local.dev_address(k) for k in keys+prior]
    wallets = []
    for i in PAYERS:
        jobs.funding.script(payers[i])
        addresses.append(payers[i])
        wallets.append(dict(role=f'paid-workers-{i}',payerKeyFile=str(payer_path(root,i)),payerAddress=payers[i]))
    require(len(set(addresses))==36,'shared address in paid inventory')
    models,workers = jobs.rows(plan,holders,wallets,treasury)
    require(len(models)==8 and len(workers)==40 and len({r['label'] for r in models+workers})==48
            and sum(r['allocationTargetSompi'] for r in models)==plan['money']['genesisModelFundingAndClose8']
            and sum(r['allocationTargetSompi'] for r in workers)==plan['money']['job40'],
            'different paid allocation')
    return holders,wallets,models,workers


def derive(root,wire,native,source,economics,listing,public):
    plan,clock,post = jobs.derive(native,source,economics)
    require(same([[j['slot'],j['producer'],j['supplier']] for j in plan['jobs']],[[0,6,4],[1,7,5]])
            and 'observation' not in plan and same(plan['maximumRequestsTotal'],3),'different paired assignments')
    return _assemble(root,wire,native,source,listing,public,plan,clock,post)


def derive_ordered(root,wire,native,source,economics,listing,public):
    """The original split pays for two independent Jobs, including in G1/G2."""
    from testnet12_tb1_edge_worker.scope import FIRST
    plan,clock,post = jobs.derive(native,source,economics,first_window=True)
    require(plan['observation'] == FIRST and same(plan['maximumRequestsTotal'],3)
            and same([[j['slot'],j['producer'],j['supplier']] for j in plan['jobs']],[[0,6,4],[1,7,5]]),
            'wrong initial pair')
    return _assemble(root,wire,native,source,listing,public,plan,clock,post)


def _assemble(root,wire,native,source,listing,public,plan,clock,post):
    # Shared setup costs and custody only. The caller must derive the exact Job contract.
    keys,_ = identities(wire,native)
    expected = {str(bond_path(root,i,k)):keys[1+2*i+j] for i in range(8) for j,k in enumerate(('owner','operator'))}
    require(set(public)==set(expected)|{str(payer_path(root,i)) for i in PAYERS}
            and all(type(public[p]) is bytes and public[p]==v for p,v in expected.items()),'wrong custody map')
    payers = {i:local.dev_address(public[str(payer_path(root,i))]) for i in PAYERS}
    holders,wallets,models,workers = rows(root,wire,native,plan,payers)
    candidate = local.first_candidate()
    registration = sha3_512(b'MISAKA/MAD2/registered-hex64/v1'+bytes.fromhex(''.join(
        candidate[k] for k in ('classId','inventoryRoot','container','programDisclosureHex')))).hexdigest()
    require(same(listing,dict(generation=1,artifactRoot=candidate['inventoryRoot'],descriptor=candidate['descriptor'],
                             kernelContract=packets.digest(listing['kernelContract']),registrationRef=registration)),
            'different registered opening')
    proposal = sha3_512(b'MISAKA/private/isolated/admission/v1'+bytes.fromhex(native['genesis']+registration))
    admission = dict(version=1,genesis=native['genesis'],manifestSha256=native['manifestSha256'],
                     opening=listing,amountSompi=plan['model']['capitalSompi'],proposalId=proposal.hexdigest(),
                     deadlineExclusive=packets.gate.CLOSE,voteSlots=packets.private_vote_slots(),
                     ballotDirectories=[str(root/f'node-{i+1}/ballot-journal') for i in range(4)],
                     payerAddress=wallets[0]['payerAddress'],payerKeyFile=wallets[0]['payerKeyFile'])
    return SimpleNamespace(plan=plan,clock=clock,post=post,owners=list(jobs.OWNERS),model_rows=models,
                           worker_rows=workers,wallets=wallets,keys=dict(genesis=native['genesis'],holders=holders),
                           public=public,opening=listing,admission=admission,admission_pin=jobs.funding.pin(admission),
                           source=source)


def _snapshot(inv):
    return dict(**({'clockReview':inv.clock_review} if hasattr(inv,'clock_review') else {}),
                version=1,genesis=inv.plan['genesis'],source=jobs.funding.pin(inv.source),
                plan=jobs.funding.pin(inv.plan),admission=inv.admission_pin,
                wallets=inv.wallets,models=inv.model_rows,workers=inv.worker_rows,
                public={p:sha256(key).hexdigest() for p,key in inv.public.items()})


def _inventory(watch,cfg,wire,native,source,*,create,ordered=False):
    root = watch.root
    def guard():
        require(watch.guard() is True and watch.authority.check_setup()
                and not os.path.lexists(root/'run/diagnostic.json'),'inactive private inventory')
    guard()
    from testnet12_tb1_paired_inputs import ORDERED_REPORT, REPORT, FIRST_REPORT, generation_bytes
    report,other,foreign = (ORDERED_REPORT, REPORT, RECORD) if ordered else (REPORT, ORDERED_REPORT, ORDERED_RECORD)
    require(cfg['build']['commit']==native['build']['sourceCommit']==jobs.provider.COMMIT
            and cfg['profile'][1]==str(root/'paid-genesis-v2.borsh')
            and canonical(source)==read(root/'job-inputs'/report,private=True),
            'foreign paired session')
    require(not any(os.path.lexists(p) for p in (root/FIRST_RECORD,root/foreign,
                root/'job-inputs'/FIRST_REPORT,root/'job-inputs'/other)), 'conflicting paid inventory')
    economics = read(root/'economics.json',private=True)
    if ordered:
        require(cfg.get('clock') == {'mode':'wall'}
                and read(root/'generation.json',private=True) == generation_bytes(native['tb1Generation']),
                'ordered initial pair needs original generation and ordinary clock')
        from testnet12_tb1_edge_worker.ordered_preflight import estimate
        review = estimate(native)
    jobs.derive(native,source,economics,first_window=ordered)
    listing = document(root/'first-listing.json')
    public = custody(root,wire,native,guard,create=create)
    build = derive_ordered if ordered else derive
    inv = build(root,wire,native,source,economics,listing,public)
    if ordered:
        inv.clock_review = review
    return inv


def stage(watch,cfg,wire,native,source,*,ordered=False):
    require(type(ordered) is bool,'invalid initial pair scope')
    inv = _inventory(watch,cfg,wire,native,source,create=True,ordered=ordered)
    data = _snapshot(inv)
    issue_once(watch.root/(ORDERED_RECORD if ordered else RECORD),data)
    return canonical(data)


def prepare(watch,cfg,wire,native,funded,peers,*,source,staged,ordered=False):
    root = watch.root
    require(same(document(root/'runtime/active.json')['peers'],peers)
            and same(document(root/'runtime/observer-report.json')['peers'],peers)
            and not os.path.lexists(root/'paid-input-plan.json'),'different or reused paid restart')
    require(type(ordered) is bool,'invalid initial pair scope')
    record = ORDERED_RECORD if ordered else RECORD
    inv = _inventory(watch,cfg,wire,native,source,create=False,ordered=ordered)
    require(canonical(_snapshot(inv))==staged==read(root/record,private=True)
            and same(local.job_listing(root,root/'job-inputs'),inv.opening),'changed paired inventory')
    require(watch.guard() is True and watch.authority.check_setup(),'lost funding supervision')
    request,inv.plan_pin = opening.prepare_paid(root,funded,peers,inv.model_rows,inv.worker_rows,inv.owners)
    require(same(request,document(root/'paid-input-plan.json')) and inv.plan_pin==jobs.funding.pin(request)
            and watch.guard() is True and watch.authority.check_setup(),'lost paid handoff')
    return inv
