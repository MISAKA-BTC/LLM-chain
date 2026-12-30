"""Assemble four CLI setups from a pinned W10 plan and actual selected fee outputs.

The planner writes no keys or signed data. The caller must still validate the
live branch, provide the original spending authority and run the native CLI.
"""
from hashlib import sha256
import json
from pathlib import Path

from paid_direct_genesis import MANIFEST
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


def drive(network, native, fixed, view, grants, cli, guard):
    """Invoke the existing isolated node-local CLI with immutable per-seat grants.

    Caller supplies a freshly cross-checked selected view, the live session
    guard and the pinned loopback CLI. The CLI checks the native selected
    state before signing, on replay and again before submission.
    """
    from testnet12_selected_carrier import transaction_hash
    guard()
    decision = action(native,view)
    if decision['kind'] == 'resident':
        return decision
    require(unsigned(view['daa']) < fixed['startUntilDaa'],'direct start expired, preserve the session')
    if decision['kind'] == 'wait':
        return decision
    require(len(grants) == 4 and len(set(map(hash64,grants))) == 4, 'missing original seat grants')
    i,kind = decision['seat'],decision['kind']
    home = network/f'node-{i+1}'/'keys'
    private_directory(home)
    setup = home/'direct-setup.json'
    args = ['mining','tb1-direct','--pinned-block',view['block'],'--action',kind,'--setup',str(setup)]
    review = cli(i,*args)
    check_review(native,fixed,view,review,i,kind)
    require(review['approval'] == grants[i], 'changed original direct grant')
    # Retain the same authorization across selected-tip changes. An interrupted
    # signature is governed by the native journal, never a new enrollment.
    retained(home/'direct-grant.json',canonical(dict(grant=grants[i],assignment=view['assignment'])))
    dest = home/f"direct-{kind}-{view['block']}.packet"
    guard()
    tx_record = home/f'direct-{kind}-transaction.json'
    sent_record = home/f"direct-{kind}-{view['block']}.sent"
    if not dest.exists():
        signed = cli(i,*args,'--approved',grants[i],'--output-packet',str(dest))
        require(signed['signed'] is True and signed['packet'] == str(dest)
                and all(signed[k] == v for k,v in review.items() if k != 'signed'),
                'changed direct authorization after review')
    else:
        require(tx_record.is_file(), 'unconfirmed packet journal, preserve the pending native signature')
        signed = None
    require(dest.is_file() and not dest.is_symlink() and dest.stat().st_size <= 524288,
            'invalid direct packet path')
    packet = json.loads(dest.read_bytes(),object_pairs_hook=unique)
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
    retained(tx_record,canonical(dict(transactionId=txid,grant=grants[i])))
    pending = dict(kind='await-selection',seat=i,transactionId=txid,at=view['block'])
    if sent_record.exists():
        retained(sent_record,canonical(pending))
        return pending
    guard()
    sent = cli(i,'mining','submit-paid-hex64','--packet',str(dest))
    require(sent['transactionIds'] == [txid],'different direct submission')
    retained(sent_record,canonical(pending))
    return pending
