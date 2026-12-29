"""Bounded split of accepted standby KEY change for one fresh private six-transition run.

Caller pins the selected body and loads edgeSponsorKeys from the public halves
of the six local seed files. Never reuse a key, root or a prior run's mandate.
"""
from hashlib import blake2b

from testnet12_public_fence_preflight import require, uint
from testnet12_selected_carrier import raw, transaction_hash

GROUPS = {4:(2, 4), 5:(3, 7), 6:(5,), 7:(6,)}
RESIDENT = 16
ACTIONS = 490
CAP = 1_000_000
FLOAT = 155_000_000


def producer_key(manifest, installed):
    from hashlib import sha256
    from testnet12_tb1_isolated_holders import BOND_START, KEY_WIDTH
    key = manifest[BOND_START:BOND_START+KEY_WIDTH]
    require(manifest.startswith((b'MSKPDV02', b'MSKPDV09', b'MSKPDW02', b'MSKPDW09')) and sha256(manifest).hexdigest() == installed['manifestSha256']
            and len(key) == KEY_WIDTH and any(key), 'wrong source owner manifest')
    return key.hex()


def producer_script(key):
    public = raw(key,2592)
    require(any(public), 'empty source owner')
    return '000076c440'+blake2b(public,key=b'kaspa-pq-v2/address/mldsa87').hexdigest()+'88a6'


def distribution(source, split, installed, fee_cap, actions):
    from testnet12_tb1_isolated_holders import tb
    rules = installed['tb1Generation']['rules']
    require(installed['genesis'] != tb.GENESIS and installed['build']['privateIntegrationConfig'] is True
            and installed['shortCourtProfile'] is False and installed['bondCount'] == 8
            and installed['network'] == 'devnet-1' and installed['build']['privateIntegrationClock'] is True
            and rules['genesis'] == installed['genesis'] and rules.get('edge_commitments') and rules.get('follow_plan')
            and uint(actions) and actions == ACTIONS and uint(fee_cap) and fee_cap == CAP, 'unexpected edge float profile')
    previous = split['bindingChange']['payment']
    funding = previous['fundingOutpoint']
    require(funding['transactionId'] == installed['premineTxid'] and uint(funding['index'])
            and 45 <= funding['index'] <= 48 and previous['feeSompi'] == 652062
            and previous['transactionId'] == transaction_hash(previous['transactions'][0], identifier=True)
            and source['outpoint'] == dict(transactionId=previous['transactionId'],index=0)
            and source['utxoEntry']['amount'] == 10**10-652062, 'wrong accepted standby origin')
    bond = funding['index'] - 41
    generations = GROUPS[bond]
    keys = split['edgeSponsorKeys']
    require(set(keys) == set(map(str, generations)), 'different reserved generations')
    tx = split['transaction']
    meta = tx['verboseData']
    txid = transaction_hash(tx, identifier=True)
    require(txid == meta['transactionId'] and transaction_hash(tx) == meta['hash']
            and tx['subnetworkId'] == '00'*20 and tx['payload'] == '' and tx['lockTime'] == tx['gas'] == 0
            and len(tx['inputs']) == 1 and tx['inputs'][0]['previousOutpoint'] == source['outpoint']
            and tx['version'] == 0 and tx['inputs'][0]['sequence'] == 2**64-1 and tx['inputs'][0]['sigOpCount'] == 1
            and len(raw(tx['inputs'][0]['signatureScript'])) == 7226, 'wrong selected standby transaction')
    width = 5 if bond < 6 else 13
    count = len(generations)*width
    reserve = 'sourceOwner' in split
    require(not reserve or bond == 4, 'unexpected source reserve')
    per, extra = divmod(source['utxoEntry']['amount'] - CAP - (count+int(reserve))*FLOAT, RESIDENT)
    require(per > actions*CAP and actions + count <= 535, 'standby fee envelope')
    script = source['utxoEntry']['scriptPublicKey']
    scripts = {script}
    expected = [dict(value=per + (extra if i == 0 else 0),scriptPublicKey=script) for i in range(RESIDENT)]
    sponsors = {}
    for gen in generations:
        key = raw(keys[str(gen)], 2592)
        payer = blake2b(key,key=b'kaspa-pq-v2/address/mldsa87').hexdigest()
        destination = '000076c440'+payer+'88a6'
        require(any(key) and destination not in scripts, 'shared edge sponsor')
        scripts.add(destination)
        start = len(expected)
        sponsors[gen] = dict(payer=payer, authorized_sources=[
            dict(transactionId=txid,index=i) for i in range(start,start+width)])
        expected.extend(dict(value=FLOAT,scriptPublicKey=destination) for _ in range(width))
    if reserve:
        destination = producer_script(split['sourceOwner'])
        require(destination not in scripts, 'shared source destination')
        expected.append(dict(value=FLOAT, scriptPublicKey=destination))
    actual = [dict(value=o['value'],scriptPublicKey=o['scriptPublicKey']) for o in tx['outputs']]
    require(actual == expected and all(uint(o['value']) for o in actual), 'different standby distribution')
    return per, sponsors


def partition(source, split, installed, fee_cap, actions):
    from testnet12_tb1_isolated_holders import _split_reads
    per, sponsors = distribution(source, split, installed, fee_cap, actions)
    roots = _split_reads(source, split)
    require(all(0 < coin['blockDaaScore'] <= split['virtualDaa'] for coin in split['reads'][0]['outpoints'][1:]),
            'standby split cannot be a genesis output')
    return roots[:RESIDENT], per, sponsors


def mandate(installed, standby, split, generation, public_key):
    """Derive only the named successor's grant from verified standby policy and local public key."""
    from testnet12_tb1_isolated_holders import before_split
    from testnet12_tb1_trial_local import dev_address
    prior = split['bindingChange']['payment']
    cap = standby['maximum_fee_per_action_sompi']
    require(standby['version'] == 1 and standby['genesis'] == installed['genesis']
            and standby['consensus_params'] == installed['consensusParamsId']
            and standby['consensus_schedule'] == installed['consensusScheduleId']
            and standby['payer'] == standby['change_recipient'] and standby['service_income'] is None
            and standby['maximum_total_fees_sompi'] == ACTIONS * CAP
            and standby['maximum_signed_bytes'] == ACTIONS*(1<<20), 'unexpected resident envelope')
    origin = dict(outpoint=prior['fundingOutpoint'],utxoEntry=dict(
        amount=10**10,scriptPublicKey='000076c440'+standby['payer']+'88a6'))
    source = before_split(origin,dict(initial_assignment=prior['assignment'],not_before_daa=standby['not_before_daa']),split,cap)
    roots, _, grants = partition(source,split,installed,cap,standby['maximum_actions'])
    require(roots == standby['authorized_sources'] and uint(generation) and generation in grants
            and public_key.hex() == split['edgeSponsorKeys'][str(generation)], 'unrelated standby mandate')
    grant = grants[generation]
    count = len(grant['authorized_sources'])
    terms = {k:standby[k] for k in ('version','network','genesis','consensus_params','consensus_schedule',
                                    'not_before_daa','expires_daa','drain_until_daa')}
    terms.update(grant, change_recipient=grant['payer'], maximum_actions=count, maximum_fee_per_action_sompi=cap,
                 maximum_total_fees_sompi=count*cap, maximum_reserved_input_sompi=count*FLOAT,
                 maximum_signed_bytes=count*(1<<20), maximum_retry_bytes=5*count*(1<<20),
                 gc2_profile=None, fast_final_profile=None, service_income=None, confirmed_change=None)
    return dev_address(public_key), terms


def session_inventory(rows, installed, payer, successors):
    """Validate the whole isolated partition before creating any new resident requests."""
    from testnet12_tb1_isolated_holders import before_split
    require(set(rows) == set(range(8)) and successors == 6 and payer['fee_cap'] == CAP
            and payer['bytes_per_action'] == 1<<20 and payer['actions'] == ACTIONS, 'different edge session envelope')
    scripts = {row['source']['utxoEntry']['scriptPublicKey'] for row in rows.values()}
    require(len(scripts) == 8, 'overlapping duty payers')
    if 'sourceOwner' in rows[4]['split']:
        script = producer_script(rows[4]['split']['sourceOwner'])
        require(script == rows[0]['source']['utxoEntry']['scriptPublicKey'], 'source must pay genesis bond 0')
        scripts.add(script)
    inventory = {}
    for i, row in rows.items():
        split = row['split']
        require(i == 4 or 'sourceOwner' not in split, 'wrong source split')
        require(('edgeSponsorKeys' in split) == (i in GROUPS), 'missing or unplanned edge funding')
        if i not in GROUPS:
            continue
        prior = split['bindingChange']['payment']
        require(prior['fundingOutpoint'] == dict(transactionId=installed['premineTxid'],index=41+i),
                'wrong standby holder')
        source = before_split(row['source'],dict(initial_assignment=prior['assignment'],not_before_daa=0),split,CAP)
        _, _, grants = partition(source,split,installed,CAP,ACTIONS)
        for generation, grant in grants.items():
            script = '000076c440'+grant['payer']+'88a6'
            require(script not in scripts and generation not in inventory, 'shared standby key or generation')
            scripts.add(script)
            inventory[generation] = grant
    require(set(inventory) == set(range(2,8)), 'incomplete successor funding')
    return inventory


def prepare_successor(peers, manifest, installed, authority, resident, standby, split, public_key, **plan):
    """Bind the fresh generation and lane set before asking the CLI for an unsigned request."""
    from testnet12_tb1_edge_booking import prepare_generation
    generation = plan['predecessor']['currentGeneration']['generation'] + 1
    address, policy = mandate(installed,standby,split,generation,public_key)
    paid = plan.get('paid')
    require(list(plan['role_dealers']) == list(range(4)) and (paid is not None) == (generation in (5,6))
            and (paid is None or list(map(tuple,paid[0])) == [(p,d) for p in range(2) for d in range(4)]),
            'incomplete or misplaced successor duties')
    from testnet12_tb1_edge_duties import check_actual
    result = prepare_generation(peers,manifest,installed,address,authority,resident,policy=policy,**plan)
    check_actual(result[0],generation)
    return result


def sponsor_public(path):
    """Read a pre-existing custody file only. Missing keys must never be regenerated."""
    import os
    import stat
    from mac_paid_devnet_genesis import check_genesis_openssl, _derive_public_key
    from testnet12_mad2_payments import private_directory
    private_directory(path.parent)
    executable = check_genesis_openssl()
    with os.fdopen(os.open(path,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK),'rb') as f:
        meta = os.fstat(f.fileno())
        require(stat.S_ISREG(meta.st_mode) and meta.st_nlink == 1 and meta.st_uid == os.geteuid()
                and not meta.st_mode & 0o077 and meta.st_size == 32, 'invalid sponsor custody')
        seed = f.read(33)
        require(len(seed) == 32, 'changed sponsor seed')
        public = _derive_public_key(executable,seed)
        require(os.path.samestat(meta,path.lstat()) and meta.st_ctime_ns == path.lstat().st_ctime_ns,
                'changed sponsor custody')
        return public


def publish(session, holder, generation, authority, seat, signed, inputs, recheck):
    """Under the session lock, expose the complete approved directory in one rename.

    recheck must repeat the native selected-view and fee review, including
    the current assignment and the inspected signing request. No seed copies.
    A changed assignment or failed check leaves custody in the hidden stage.
    """
    import os
    from testnet12_tb1_duty_relay import rename_new
    from testnet12_mad2_payments import private_directory, sync_directory, retained, canonical
    from testnet12_tb1_edge_booking import stage_sponsor
    from testnet12_tb1_continuous_setup import FILES, POLICY, decode, read
    from testnet12_public_fence_preflight import digest64

    private_directory(session)
    private_directory(holder)
    owner = inputs['funding'][0]
    require(digest64(owner) and uint(generation) and 2 <= generation <= 7 and holder.parent == session
            and inputs['installed']['network'] == 'devnet-1'
            and inputs['installed']['build']['privateIntegrationClock'] is True, 'invalid publication scope')
    final = holder/('edge-sponsor-'+owner)
    pending = holder/('.pending-edge-sponsor-'+owner)
    original = session/f'tb1-edge-generation-{generation}.seed'
    marker = session/f'tb1-edge-generation-{generation}.placement.json'
    pin = canonical(dict(genesis=inputs['installed']['genesis'],assignment=owner,seat=seat,
                         holder=holder.name,approval=blake2b(signed).hexdigest()))
    require(not os.path.lexists(original) or not os.path.lexists(pending/'ready-fee.seed'), 'duplicate sponsor seed')
    source = original if os.path.lexists(original) else (final if os.path.lexists(final) else pending)/'ready-fee.seed'
    meta = source.lstat()
    payer = blake2b(sponsor_public(source),key=b'kaspa-pq-v2/address/mldsa87').hexdigest()
    require(payer == inputs['policy']['payer'], 'different sponsor key')
    if os.path.lexists(final):
        private_directory(final)
        require(not os.path.lexists(original) and not os.path.lexists(pending) and read(marker,private=True) == pin,
                'different or ambiguous sponsor placement')
        # Do not rewrite a previously published plan on restart.
        from testnet12_tb1_edge_booking import sponsor_plan
        resident = decode(read(holder/FILES[POLICY], private=True))['terms']
        files, plan, terms = sponsor_plan(seat,resident,**inputs)
        require(read(final/FILES[POLICY],private=True) == signed and canonical(terms) == canonical(decode(signed)['terms'])
                and read(final/FILES['common-fees'],private=True) == canonical(plan)
                and all(read(final/('approved-'+scope)/name,private=True) == data for (scope,name),data in files.items()),
                'changed published sponsor')
        result, _ = authority.call('inspect',POLICY,terms,signed)
        require(result['signaturesVerified'] is True,'invalid published signature')
        root = final
    else:
        retained(marker,pin)
        pending.mkdir(mode=0o700,exist_ok=True)
        private_directory(pending)
        root = pending
    key = root/'ready-fee.seed'
    if root == final:
        return dict(assignment=owner, seat=seat, authority=result['authorityId'], feePlan=terms['fee_plan'],
                    outputs=len(files), nativeAdmissionConfirmed=False)
    fd = os.open(holder,os.O_DIRECTORY|os.O_RDONLY|os.O_NOFOLLOW)
    try:
        if source == original:
            rename_new(fd,original,key)
            sync_directory(pending)
            sync_directory(session)
        report = stage_sponsor(holder,authority,seat,signed,pending=True,**inputs)
        sync_directory(pending)
        require(recheck() is True and os.path.samestat(meta,key.lstat()) and read(marker,private=True) == pin
                and blake2b(sponsor_public(key),key=b'kaspa-pq-v2/address/mldsa87').hexdigest() == payer,
                'changed selected sponsor review')
        rename_new(fd,pending.name,final.name)
        os.fsync(fd)
        return report
    finally:
        os.close(fd)
