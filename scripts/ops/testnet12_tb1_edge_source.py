"""Only the verified private bond-0 owner may publish source requests. No fee debit."""
from hashlib import sha256
import os
import stat

import testnet12_tb1_continuous_setup as setup
import testnet12_tb1_edge_float as funding
import testnet12_tb1_trial_local as local
from testnet12_mad2_payments import canonical, private_directory, retained, sync_directory
from testnet12_public_fence_preflight import require, uint
from testnet12_selected_carrier import transaction_hash


SOURCE_ONLY = '--palw-moe3-source-only'


def retention_room(volume, quote):
    """Mirror the unbudgeted native check, never replace the per-attempt quote."""
    total = volume.f_blocks * volume.f_frsize
    free = volume.f_bavail * volume.f_frsize
    require(type(quote) is int and 0 < quote < 2**64 and 0 <= free <= total and total > 0,
            'invalid retention observation')
    reserve = max(8 << 30, (total // 1000) * 50)
    return dict(freeBytes=free, reserveBytes=reserve, attemptBytes=quote,
                missingBytes=max(0, reserve + quote - free), signingAuthorized=False)


def check_retention(path, *, record=None):
    # Actual attempted SmolLM2 quote on the isolated 5d04 build. Different
    # Jobs and concurrent holds are checked afresh by the producer itself.
    room = retention_room(os.statvfs(path), 9_770_922)
    if record is not None:
        retained(record, canonical(room))
    require(not room['missingBytes'], f'isolated source would hold before inference: {room}')
    return room


def policy(plan, manifest, terms):
    n = plan['installed']
    rows = {row['bond']: row for row in plan['candidates']}
    require(len(plan['candidates']) == 8 and plan['successors'] == 6, 'expected eight bond origins')
    grants = funding.session_inventory(rows,n,plan['payer'],6)
    split = rows[4]['split']
    owner = funding.producer_key(manifest,n)
    require(split['sourceOwner'] == owner and terms['genesis'] == n['genesis']
            and terms['payer'] == funding.producer_script(owner)[10:-4], 'wrong producer owner')
    tx = split['transaction']
    point = dict(transactionId=transaction_hash(tx,identifier=True),index=26)
    require(len(tx['outputs']) == 27 and all(point not in g['authorized_sources'] for g in grants.values())
            and point not in terms['authorized_sources'], 'source overlaps duty')
    start, stop = terms['not_before_daa'], terms['expires_daa']
    require(uint(start) and uint(stop) and start <= plan['virtualDaa'] < stop < 2**64-1,
            'inactive source window')
    return dict(purpose='source_requests_only',genesis=n['genesis'],original=point,
                not_before_daa=start,expires_daa=stop,maximum_transactions=0,
                maximum_fee_sompi=0,maximum_total_fee_sompi=0)


def source(root, pin, *, create=False):
    require(not os.path.lexists(root/'run/diagnostic.json'),'diagnostic session cannot produce')
    _, manifest, n = local.load_session(root,launch=True)
    raw = setup.read(root/'funded-plan.json',private=True)
    plan = setup.decode(raw)
    require(sha256(raw).hexdigest()==pin and plan['installed']==n, 'different funded plan')
    terms = setup.decode(setup.read(root/'holder-0'/setup.FILES[setup.POLICY],private=True))['terms']
    strict = policy(plan,manifest,terms)
    owner = root/'node-1/keys/bond-0-owner.seed'
    public = funding.sponsor_public(owner)
    require(public.hex()==funding.producer_key(manifest,n),'producer seed differs from registry')
    with os.fdopen(os.open(owner,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK),'rb') as stream:
        st = os.fstat(stream.fileno())
        require(stat.S_ISREG(st.st_mode) and st.st_uid==os.geteuid() and st.st_nlink==1
                and st.st_size==32 and not st.st_mode & 0o077,'unsafe producer seed')
        seed = stream.read(33)
        from mac_paid_devnet_genesis import check_genesis_openssl, _derive_public_key
        require(len(seed)==32 and _derive_public_key(check_genesis_openssl(),seed)==public,'changed producer key')
    home = root/'claim-worker-launch'
    queue = home/'producer-requests'
    path = home/'strict-source.json'
    key = home/'producer.hex'
    if create:
        home.mkdir(mode=0o700)
        queue.mkdir(mode=0o700)
        retained(path,canonical(strict))
        retained(key,seed.hex().encode())
        sync_directory(home)
        sync_directory(root)
    private_directory(home)
    private_directory(queue)
    require(setup.read(path,private=True)==canonical(strict) and setup.read(key,private=True)==seed.hex().encode(),
            'changed source configuration')
    tid = strict['original']['transactionId']
    args = ['--palw-produce','--palw-producer-key='+str(key),'--palw-producer-bond='+n['premineTxid']+':0',
            '--palw-producer-pay-address='+local.dev_address(public),'--palw-fee-outpoint='+tid+':26',
            '--palw-strict-carrier-policy='+str(path)]
    return dict(sourceProducer=0,sourceDirectory=str(queue),argv=args)


def private_award_turn(initial_scope):
    """Only the pinned first paid Devnet uses a gated private source carrier."""
    from testnet12_tb1_edge_worker.scope import FIRST_TURNS, AWARD
    if initial_scope is None:
        require(not FIRST_TURNS, 'missing first source scope')
        return False
    require(FIRST_TURNS and initial_scope == AWARD == os.getenv('RETRY_SCOPE'),
            'unexpected private source scope')
    return True


def settings(root,cfg,i,origin,launch):
    args,env = local.launch_settings(root,cfg,i,origin)
    args.append('--palw-tb1-custody-dir='+str(root/f'holder-{i}'))
    if i==0:
        require('initialScope' not in launch or 'floorParent' in launch, 'missing private turn gate')
        require(not any(a.partition('=')[0] == SOURCE_ONLY for a in launch['argv'])
                and 'MISAKA_PRIVATE_SOURCE_ONLY' not in env and 'MISAKA_PRIVATE_FLOOR_PARENT' not in env,
                'conflicting source settings')
        args.extend(launch['argv'])
        env['MISAKA_MOE3_SOURCE_REQUEST'] = launch['sourceDirectory']
        if 'floorParent' in launch:
            # The shared flag requires FastFinal600. The fixed private build
            # has a separate queue reader for the original G1 contract.
            if private_award_turn(launch.get('initialScope')):
                env['MISAKA_PRIVATE_SOURCE_ONLY'] = '1'
            else:
                args.append(SOURCE_ONLY)
            require(launch['floorParent']==str(root/'run/floor-parent'), 'foreign private turn path')
            env['MISAKA_PRIVATE_FLOOR_PARENT'] = launch['floorParent']
        else:
            env['MISAKA_PRIVATE_SOURCE_ONLY'] = '1'
    return args,env
