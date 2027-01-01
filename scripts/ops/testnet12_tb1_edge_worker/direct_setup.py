"""Assemble four CLI setups from a pinned W10 plan and actual selected fee outputs.

The planner writes no keys or signed data. The caller must still validate the
live branch, provide the original spending authority and run the native CLI.
"""
from concurrent.futures import ThreadPoolExecutor
from hashlib import sha256
import os
import json
from pathlib import Path

from paid_direct_genesis import MANIFEST, EDGE_VERSIONS, RESERVED_VERSION
from protected_claim_observation import hash64, require, unsigned
from testnet12_mad2_payments import canonical, private_directory, retained
from devnet_verification import unique
from .direct_readback import readback, match
from .direct_preflight import compare


def funding(payer, key, proposal, coin):
    point = dict(transactionId=hash64(proposal['transactionId']),index=unsigned(proposal['index'],32))
    amount, fee = unsigned(proposal['availableSompi']), unsigned(proposal['capSompi'])
    output = dict(value=amount, scriptPublicKey='000076c440'+hash64(payer)+'88a6')
    require(0 < fee < amount and canonical(coin['point']) == canonical(point)
            and canonical(coin['output']) == canonical(output)
            and coin['unspent'] is True and coin['mature'] is True
            and unsigned(coin['acceptingDaa']) <= unsigned(proposal['matureDaa']),
            'direct payer, maturity, fee cap or confirmed output changed')
    return dict(point=point,output=output,accepting_daa=coin['acceptingDaa'],
                payer_seed=str(key),fee_cap=fee)


def records(network, native, fixed, candidate, selected):
    """Use one selected state for all eight inputs. Never top up or substitute."""
    service = native['tb1DirectService']
    for field in ('genesis','consensusParamsId','consensusScheduleId','manifestSha256'):
        require(selected[field] == native[field], 'different selected W10 profile')
    require(selected['sourceCommit'] == native['build']['sourceCommit']
            and selected['network'] == native['network'] == 'devnet-1'
            and hash64(selected['block']) and hash64(selected['stateRoot'])
            and fixed['openDaa'] <= unsigned(selected['daa']) < fixed['startUntilDaa']
            and len(selected['seats']) == len(candidate['registrations']) == 4,
            'missing selected direct inputs or closed registration')
    from . import direct_fees
    direct_fees.check(native, fixed, candidate['registrations'])
    result, points = [], set()
    for i,(observed, seat, binding) in enumerate(zip(selected['seats'],candidate['registrations'],
                                                     fixed['registrations'],strict=True)):
        index = binding['bond']['index']
        require(index == i and unsigned(observed['seat']) == i
                and all(canonical(seat[k]) == canonical(v) for k,v in binding.items()),
                'wrong W10 key custody or seat')
        home = network/f'node-{index+1}'/'keys'
        payer = home/'direct-payer.seed'
        paths = {}
        total = 0
        for field,label in [('join','joinFunding'),('registration','startFunding')]:
            grant = funding(binding['payer'],payer,seat[field],observed[field])
            point = canonical(grant['point'])
            require(point not in points and seat[field]['matureDaa'] <= selected['daa'],
                    'reused or immature direct fee input')
            points.add(point)
            total += grant['fee_cap']
            path = home/f'direct-{field}-funding.json'
            paths[label] = str(path)
            result.append((path,grant))
        require(total <= unsigned(binding['feeCapSompi']), 'direct fees exceed seat commitment')
        result.append((home/'direct-setup.json',dict(version=1,genesis=native['genesis'],
            configuration=service['configuration'],seat=i,custody=str(home),
            ownerSeed=str(home/f'bond-{index}-owner.seed'),operatorSeed=str(home/f'bond-{index}-operator.seed'),
            payerSeed=str(payer),**paths)))
    return result


def install(network: Path, *, selected, plan_sha256, candidate_index):
    """Call during guarded initial setup. Stop on changed originals even at restart."""
    private_directory(network)
    raw = (network/'direct-service-plan.json').read_bytes()
    require(sha256(raw).hexdigest() == plan_sha256,'different initial setup plan')
    plan = json.loads(raw,object_pairs_hook=unique)
    native = json.loads((network/'after.json').read_bytes(),object_pairs_hook=unique)
    fixed = readback(native,(network/MANIFEST).read_bytes())
    candidate = plan['candidates'][unsigned(candidate_index)]
    match(native,fixed,plan,candidate)
    if native.get('tb1CarriageVersion') == RESERVED_VERSION:
        from .direct_preflight import unsigned_preparation
        unsigned_preparation(native,plan,fixed,candidate_index)
    else:
        projection = compare(native,plan,fixed=fixed)
        require(projection['candidates'][candidate_index]['projected']
                and ('longRunLimits' not in plan['launch'] or projection['longScenarioFits']),
                'direct service opportunities do not fit the original run')
    require(plan['activationDaa'] <= unsigned(selected['daa']), 'direct generation not yet active')
    files = records(network,native,fixed,candidate,selected)
    for home in {path.parent for path,_ in files}:
        private_directory(home)
    for path,record in files:
        retained(path,canonical(record))
    return [str(path) for path,_ in files if path.name == 'direct-setup.json']


def action(native, view):
    """One step on a fresh selected snapshot, never advance on a send result."""
    direct = native['tb1DirectService']
    require(native['network'] == view['network'] == 'devnet-1'
            and view['sourceCommit'] == native['build']['sourceCommit']
            and all(native[k] == view[k] for k in ('genesis','consensusParamsId','consensusScheduleId','manifestSha256'))
            and hash64(view['assignment']) == direct['assignment']
            and view['legacyRecoveryUsed'] is False and hash64(view['block']) != hash64(view['parent'])
            and hash64(view['stateRoot']), 'foreign or ambiguous first service')
    require(view.get('historicalOnly', False) is False, 'historical direct start cannot authorize a resident grant')
    seats = view['registrations']
    require(type(seats) is list and len(seats) == 4, 'four direct slots required')
    ids = [hash64(s['id']) for s in seats if s is not None]
    require(len(ids) == len(set(ids)) and all(unsigned(row['seat']) == i
            for i, row in enumerate(seats) if row is not None), 'changed registration order')
    if view['start'] is not None:
        start = view['start']
        require(len(ids) == 4 and start['registrations'] == ids and start['assignment'] == direct['assignment']
                and hash64(start['authority']) and hash64(start['transactionId']) and hash64(start['block'])
                and hash64(start['acceptedChild']) != start['block'], 'missing selected acceptance of start')
        return dict(kind='resident',assignment=direct['assignment'],initialAuthority=start['authority'],
                    initialSourceAnchor=start['block'],acceptedChild=start['acceptedChild'])
    rules = native['tb1Generation']['rules']
    if unsigned(view['daa']) < unsigned(rules['activation_daa']):
        return dict(kind='wait',reason='generation')
    if len(ids) < 4:
        return dict(kind='register',seat=seats.index(None))
    if not all(s['stable'] is True for s in seats):
        return dict(kind='wait',reason='stable-registrations')
    return dict(kind='start',seat=0)


def check_review(native,fixed,view,review,i,kind):
    ids = [r['id'] if r else '0'*128 for r in view['registrations']]
    require(review['signed'] is False and review['submitted'] is False and hash64(review['approval'])
            and review['action'] == kind and review['seat'] == i and review['genesis'] == native['genesis']
            and review['configuration'] == native['tb1DirectService']['configuration']
            and review['assignment'] == view['assignment'] and review['registrations'] == ids
            and review['pinnedBlock'] == view['block'] and review['committedParent'] == view['parent']
            and unsigned(review['candidateDaa']) < review['startUntilExclusive'] == fixed['startUntilDaa']
            and review['serviceUntilExclusive'] == fixed['serviceUntilDaa']
            and review['evidenceUntilExclusive'] == fixed['evidenceUntilDaa']
            and review['exposureSompi'] == fixed['exposureSompi'], 'direct review differs from selected setup')
    if per_edge(native):
        quote = view['initialPosition']
        require(canonical(review['initialPosition'])==canonical(quote)
                and unsigned(review['candidateBlue'])==quote['blue'] and review['candidateDaa']==quote['daa']
                and (kind!='start' or canonical(review['startInput'])==canonical(quote['startPayer'])),
                'different W12 initial quote or candidate clock')


class RelayPending(RuntimeError):
    """The node could still admit the exact packet after its reply was lost."""


def per_edge(native):
    return unsigned(native.get('tb1CarriageVersion',1)) in EDGE_VERSIONS


def _packet(path):
    require(path.is_file() and not path.is_symlink() and path.stat().st_size <= 524288,
            'invalid direct packet path')
    return json.loads(path.read_bytes(),object_pairs_hook=unique)


def original(home, native, seat, kind, grant):
    """The transaction ID alone omits the fee witness and storage mass."""
    from testnet12_selected_carrier import transaction_hash
    private_directory(home)
    record = home/f'direct-{kind}-original.json'
    tx_record = home/f'direct-{kind}-transaction.json'
    if not os.path.lexists(record):
        require(not os.path.lexists(tx_record), 'missing W12 signed original')
        return None
    saved = _packet(record)
    retained(record,canonical(saved))
    require(saved['genesis']==native['genesis'] and saved['grant']==grant and saved['seat']==seat
            and saved['action']==kind and saved['rules']==hash64(native['tb1CarriageRulesId'])
            and hash64(saved['pinned'])!=hash64(saved['parent']), 'different W12 signed origin')
    packet = _packet(home/f"direct-{kind}-{saved['pinned']}.packet")
    tx, = packet['transactions']
    require(packet['genesis']==saved['genesis'] and packet['pinned_block']==saved['pinned']
            and packet['source_parent']==saved['parent'] and tx_record.is_file()
            and transaction_hash(tx,identifier=True)==saved['transactionId']
            and transaction_hash(tx)==saved['transactionHash']
            and tx['inputs'][0]['previousOutpoint']==saved['input'], 'changed W12 signed transaction')
    retained(tx_record,canonical(dict(transactionId=saved['transactionId'],grant=grant)))
    return saved


def _dispatch(row,cli):
    i,dest,sent_record,pending = row
    sent = cli(i,'mining','submit-paid-hex64','--packet',str(dest))
    require(sent['transactionIds'] == [pending['transactionId']],'different direct submission')
    retained(sent_record,canonical(pending))
    return pending


def _batch(network,native,fixed,view,grants,cli,guard,decision,queued,confirm):
    # The initial consent grant is distinct from who may carry a block.
    # Stage every independent transaction before the first relay. One
    # occupied seat or an earlier pending JOIN cannot consume this turn.
    kind = decision['kind']
    seats = [i for i,row in enumerate(view['registrations']) if row is None] if kind=='register' else [0]
    homes = {i:network/f'node-{i+1}'/'keys' for i in seats}
    from .direct_restart import recover
    for i,home in homes.items():
        recover(home,native,i,kind,grants[i],view,guard,_packet)
    saved = {i:r for i,home in homes.items() if (r:=original(home,native,i,kind,grants[i])) is not None}
    known = queued(saved) if saved else set()
    guard()
    # Re-read every unsent mandate on this tip before allowing even
    # the first signer to act. A queued original still owns its debit.
    reviews = {}
    used = {canonical(saved[i]['input']) for i in known}
    for i in seats:
        if i in known:
            continue
        args,review = _preview(network,native,fixed,view,grants,cli,i,kind)
        for name in ('joinInput','startInput'):
            point = canonical(review[name])
            require(point not in used, 'reused W12 payment before signing')
            used.add(point)
        if i in saved:
            require(saved[i]['input']==review['joinInput' if kind=='register' else 'startInput'],
                    'changed W12 payment before replay')
        reviews[i] = (args,review)
    if reviews:
        confirm()
    staged = []
    for i,preview in reviews.items():
        row = _prepare(network,native,fixed,view,grants,cli,guard,i,kind,saved.get(i),preview)
        saved[i] = original(homes[i],native,i,kind,grants[i])
        staged.append(row)
    require(len({canonical(row['input']) for row in saved.values()})==
            len({row['transactionId'] for row in saved.values()})==len(seats),
            'reused W12 direct registration input or transaction')
    # Lookup includes orphan and relay pools across the fleet. An unknown
    # outcome remains held on this tip; across tips the native CLI must
    # re-review the retained transaction and observe a free input again.
    known = queued(saved)
    guard()
    ready = []
    for row in staged:
        i,dest,sent,pending = row
        attempt = sent.with_suffix('.dispatch')
        if os.path.lexists(attempt):
            retained(attempt,canonical(pending))
            if os.path.lexists(sent):
                retained(sent,canonical(pending))
            continue
        require(not os.path.lexists(sent), 'missing W12 dispatch reservation')
        if i not in known:
            ready.append(row)
    awaiting = []
    if ready:
        confirm()
        def send(row):
            retained(row[2].with_suffix('.dispatch'),canonical(row[3]))
            return _dispatch(row,cli)
        # All previews, a complete independent custody check and the common
        # selected guard precede concurrent, node-local submissions.
        with ThreadPoolExecutor(max_workers=len(ready)) as pool:
            calls = [pool.submit(send,row) for row in ready]
        guard()
        for (i,*_),call in zip(ready,calls,strict=True):
            try:
                call.result()
            except RelayPending:
                # The immutable dispatch names the hold. Its peers still own
                # their valid packets. Only a selected child resolves it.
                awaiting.append(i)
    return dict(kind='await-selection',at=view['block'],unconfirmed=awaiting,
                candidates=[dict(seat=i,transactionId=saved[i]['transactionId']) for i in seats])


def drive(network, native, fixed, view, grants, cli, guard, *, queued=None, confirm=None):
    """Invoke the existing isolated node-local CLI with immutable per-seat grants.

    Caller supplies a freshly cross-checked selected view, the live session
    guard and the pinned loopback CLI. The CLI checks the native selected
    state before signing, on replay and again before submission.
    """
    guard()
    decision = action(native,view)
    if decision['kind'] == 'resident':
        return decision
    require(unsigned(view['daa']) < fixed['startUntilDaa'],'direct start expired, preserve the session')
    if decision['kind'] == 'wait':
        return decision
    require(len(grants) == 4 and len(set(map(hash64,grants))) == 4, 'missing original seat grants')
    if per_edge(native):
        require(callable(queued) and callable(confirm),'W12 needs live relay and position observations')
        return _batch(network,native,fixed,view,grants,cli,guard,decision,queued,confirm)
    row = _prepare(network,native,fixed,view,grants,cli,guard,decision['seat'],decision['kind'],None)
    if row[2].exists():
        retained(row[2],canonical(row[3]))
        return row[3]
    guard()
    return _dispatch(row,cli)


def _preview(network,native,fixed,view,grants,cli,i,kind):
    home = network/f'node-{i+1}'/'keys'
    private_directory(home)
    setup = home/'direct-setup.json'
    args = ['mining','tb1-direct','--pinned-block',view['block'],'--action',kind,'--setup',str(setup)]
    review = cli(i,*args)
    check_review(native,fixed,view,review,i,kind)
    require(review['approval'] == grants[i], 'changed original direct grant')
    return args,review


def _prepare(network,native,fixed,view,grants,cli,guard,i,kind,old,preview=None):
    from testnet12_selected_carrier import transaction_hash
    args,review = preview or _preview(network,native,fixed,view,grants,cli,i,kind)
    home = network/f'node-{i+1}'/'keys'
    private_directory(home)
    # Retain the same authorization across selected-tip changes. An interrupted
    # signature is governed by the native journal, never a new enrollment.
    retained(home/'direct-grant.json',canonical(dict(grant=grants[i],assignment=view['assignment'])))
    dest = home/f"direct-{kind}-{view['block']}.packet"
    guard()
    tx_record = home/f'direct-{kind}-transaction.json'
    sent_record = home/f"direct-{kind}-{view['block']}.sent"
    if not os.path.lexists(dest):
        if old is not None:
            # Journal::begin must return Saved on every step. Do not allow a
            # missing reservation/result to become a fresh signing opportunity.
            journal = home/f"tb1-direct-{native['genesis']}-{i}"
            private_directory(journal)
            names = ['owner','operator','duty','exec','panel','role','payer','registration-carrier']
            if kind=='start':
                names.append('start-carrier')
            for name in ['scope']+[f'{n}.{k}' for n in names for k in ('intent','completed')]:
                require(_packet(journal/f'{name}.json')['binding']==grants[i], 'lost W12 signing journal')
        signed = cli(i,*args,'--approved',grants[i],'--output-packet',str(dest))
        require(signed['signed'] is True and signed['packet'] == str(dest)
                and all(signed[k] == v for k,v in review.items() if k != 'signed'),
                'changed direct authorization after review')
    else:
        require(tx_record.is_file(), 'unconfirmed packet journal, preserve the pending native signature')
        signed = None
    packet = _packet(dest)
    tx, = packet['transactions']
    txid = transaction_hash(tx,identifier=True)
    tag = b'TB1G1R01' if kind == 'register' else b'TB1G1S01'
    payload = bytes.fromhex(tx['payload'])
    require((signed is None or signed['transactionId'] == txid) and packet['genesis'] == native['genesis']
            and packet['pinned_block'] == view['block'] and packet['source_parent'] == view['parent']
            and payload.startswith(tag) and tx['subnetworkId'] == '4b'+'00'*19
            and len(tx['inputs']) == len(tx['outputs']) == 1
            and tx['inputs'][0]['previousOutpoint'] == review['joinInput' if kind == 'register' else 'startInput'],
            'wrong selected direct carrier')
    if per_edge(native):
        signed_hash = transaction_hash(tx)
        if old is not None:
            require(old['transactionId']==txid and old['transactionHash']==signed_hash, 'changed W12 replay witness')
        else:
            binding = dict(genesis=native['genesis'],rules=hash64(native['tb1CarriageRulesId']),
                grant=grants[i],seat=i,action=kind,pinned=view['block'],parent=view['parent'],
                transactionId=txid,transactionHash=signed_hash,input=tx['inputs'][0]['previousOutpoint'])
            retained(home/f'direct-{kind}-original.json',canonical(binding))
    retained(tx_record,canonical(dict(transactionId=txid,grant=grants[i])))
    pending = dict(kind='await-selection',seat=i,transactionId=txid,at=view['block'])
    return i,dest,sent_record,pending
