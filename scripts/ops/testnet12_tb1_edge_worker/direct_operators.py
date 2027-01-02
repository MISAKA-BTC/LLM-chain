"""W10 initial Panel enrollment, one original per native acceptance edge.

resident.operators is a list ordered by zero-based Bond seat. Each entry
declares seat, controlGroup and one fee input. Short sessions retain the
single abilityCommitment. In long sessions each operator explicitly supplies
abilities keyed by paid model ID, each with executionRule and abilityCommitment.
Groups must be disclosed by the operators. This module
never manufactures independent identities, capabilities or extra funds.
"""
from hashlib import blake2b, sha256, sha3_512
import os
from struct import pack

from paid_direct_genesis import MAX_WIRE, direct_wire
from paid_direct_genesis import MANIFEST, base, operator_id
from paid_model_admission_fleet import BASE, expected_ids
from protected_claim_observation import hash64, require, unsigned
from tb1_paid_limits import CEILINGS
from testnet12_exec_carriers import network_domain
from testnet12_mad2_payments import canonical, private_directory, retained, sync_directory
from . import direct_gateways, direct_job, direct_launch as launch, direct_resident as r
from .direct_fleet import Pending, same

SEATS = (5, 6, 7)
DOMAIN = b'MISAKA/PALW/MinimalGC2/operator-registration/v2'


def _point(coin):
    return hash64(coin['transactionId']), unsigned(coin['index'],32)


def _text(coin):
    return '%s:%d' % _point(coin)


def _funding(root,native,plan,service):
    from .direct_allocation import f
    allocation = r._document(launch.document(root/'direct-allocation.json',4<<20))
    confirmed = r._document(launch.document(root/'direct-allocation-confirmed.json',4<<20))
    cfg = service['launch']
    budget = cfg.get('longRunLimits',service)['budgetSompi']
    require(allocation['version']==1 and allocation['session']==cfg['session']
            and confirmed['kind']=='confirmed' and confirmed['planSha256']==f.pin(allocation)
            and allocation['identity']['genesis']==native['genesis']
            and allocation['identity']['manifestSha256']==native['manifestSha256']
            and canonical(budget)==canonical(allocation['budgetSompi']) and set(budget)==set(CEILINGS)
            and all(unsigned(budget[k])<=cap for k,cap in CEILINGS.items()),
            'different W10 allocation or fee ceilings')
    topology = launch._json(root,cfg['topology'],1<<20)
    holders = launch._json(root,cfg['directHolder'],4<<20)
    taken = {_point(coin) for model in service['models'].values() for coin in model['inputs']}
    taken.update(_point(entry['outpoint']) for entry in topology['producerFeeCandidates'])
    taken.update(_point(coin) for seat in holders['seats'] for coin in seat['inputs'])
    for lane in allocation['lanes']:
        taken.add(_point(lane['root']['outpoint']))
        if 'secondRoot' in lane:
            taken.add(_point(lane['secondRoot']['outpoint']))
        taken.update((row['transactionId'],i) for row in lane['rows'] for i in (0,1))
    premine = hash64(native['premineTxid'])
    fees = [row['fee'] for row in plan['operators']]
    points = set(map(_point,fees))
    require(len(points)==3 and points.isdisjoint(taken)
            and points <= set(map(_point,allocation['protected'])), 'operator fee missing, shared or unreserved')
    for i,coin in zip(SEATS,fees,strict=True):
        require(set(coin)=={'transactionId','index','availableSompi','matureDaa','capSompi'}
                and 0<unsigned(coin['capSompi'])<unsigned(coin['availableSompi'])
                and unsigned(coin['matureDaa'])<unsigned(plan['job']['expires_daa'])
                and (coin['transactionId']!=premine or coin['index']==41+i),
                'wrong operator owner, maturity or finite fee cap')
    # Ready inputs already include the Holder authority. Do not draw on
    # unused portions of a different lane or treat returned change as income.
    held = unsigned(allocation['heldSompi']['roles'])
    remaining = unsigned(allocation['remainingSompi']['roles'])
    setup = unsigned(service['candidates'][unsigned(plan['candidateIndex'])]['cumulativeCapSompi'])
    ordinary = sum(unsigned(row['limits']['maximum_total_fees_sompi']) for row in holders['seats'])
    require(held+remaining+unsigned(allocation['otherReservationsSompi']['roles'])==budget['roles']
            and setup+ordinary<=held and sum(coin['capSompi'] for coin in fees)<=remaining,
            'operator fees exceed uncommitted ROLE stock')


def _abilities(plan,service,job,rule):
    # Hash64::cmp uses the raw 64 bytes. Canonical lowercase hexadecimal IDs
    # have the same ordering, independently of any JSON object insertion order.
    first = plan['model']
    gateway = plan.get('gateways',{})
    require(type(gateway) is dict, 'invalid gateway approval')
    if 'longRunLimits' not in service['launch']:
        require(unsigned(gateway.get('version',1))==1, 'full-fleet gateways require a long session')
        return [{first:dict(executionRule=rule.hex(),abilityCommitment=hash64(seat['abilityCommitment']))}
                for seat in plan['operators']]
    roots = service.get('pin',{}).get('fleetRoots')
    require(type(roots) is dict and all(hash64(v) for v in roots.values())
            and unsigned(gateway.get('version'))==2, 'expected the full-fleet gateway inventory')
    paid = set(expected_ids(roots, initial=service["pin"].get("genesisModels")))-{BASE}
    require(type(service['models']) is dict and paid==set(service['models']) and first in paid and roots[first]==job[256:320].hex(),
            'different model set or initial TIR inventory')
    grants = []
    for seat in plan['operators']:
        rows = seat['abilities']
        require(type(rows) is dict and set(rows)==paid
                and all(type(v) is dict and set(v)=={'executionRule','abilityCommitment'}
                        and hash64(v['executionRule']) and hash64(v['abilityCommitment']) for v in rows.values()),
                'each Panel operator needs explicit rules and abilities for all paid models')
        require(rows[first]['executionRule']==rule.hex()
                and (not grants or all(rows[m]['executionRule']==grants[0][m]['executionRule'] for m in paid)),
                'operator execution rule differs from the first Job or another seat')
        grants.append(rows)
    return grants


def validate(root,native,plan,service):
    """Check the installed public profile, existing Genesis custody and the finite payment plan."""
    seats = plan['operators']
    ability_key = 'abilities' if 'longRunLimits' in service['launch'] else 'abilityCommitment'
    require(native['network']=='devnet-1' and native['directRegistration']['version']==2
            and plan['model']==service['firstModel'] and type(seats) is list and len(seats)==3
            and all(type(s) is dict and set(s)=={'seat','controlGroup',ability_key,'fee'}
                    and unsigned(s['seat'])==i for i,s in zip(SEATS,seats))
            and len({hash64(s['controlGroup']) for s in seats})==3, 'expected three distinct disclosed Panel controls')
    _funding(root,native,plan,service)
    profile = direct_job.active_profile(root,native,service,plan)
    policy = profile['review']
    review_id = direct_job._review_policy(policy)
    network = network_domain('devnet-1',native['genesis'])
    job,_,review = r._materials(r._pin(root/direct_job.MATERIALS,plan['materialsSha256']),plan)
    # StaticJobV1 ends with the 642-byte GC2 terms, including the numerical
    # rule after the version and profile, economics and descriptor hashes.
    rule = job[-448:-384]
    excluded = {r._point(dict(transactionId=native['premineTxid'],index=i)) for i in SEATS}
    require(network.hex()==profile['network'] and review[2:66]==review_id and review[194:262] not in excluded
            and hash64(rule.hex()) and job[320:384].hex()==hash64(plan['model'])
            and all(unsigned(policy[k])>=3 for k in ('max_registered_operators','max_operator_registrations')),
            'different review policy, model, producer or operator capacity')
    grants = _abilities(plan,service,job,rule)
    liability = policy['role_liability_sompi']
    caps = list(map(max,policy['role_fee_cap_sompi'],policy['replacement_fee_cap_sompi']))
    require(min(liability+caps)>0, 'unfunded review role')
    wire = r._pin(root/MANIFEST,native['manifestSha256'])
    require(direct_wire(wire),'different W10 manifest')
    executable = base.check_genesis_openssl()
    result = []
    for seat,abilities in zip(seats,grants,strict=True):
        i = seat['seat']
        key = direct_gateways._seed(root,i)
        owner = key.parent/f'bond-{i}-owner.seed'
        signer,worker = (direct_gateways._public(p,executable) for p in (owner,key))
        offset = 13236+i*5184
        require(len(signer)==len(worker)==2592 and wire[offset:offset+5184]==signer+worker,
                'operator or owner differs from Genesis registration')
        result.append(dict(seat,abilities=abilities,bond=dict(transactionId=native['premineTxid'],index=i),
            owner=owner,key=key,operator=operator_id(worker).hex(),worker=worker,signer=signer,
            payout=blake2b(signer,key=b'kaspa-pq-v2/address/mldsa87').hexdigest(),network=network,
            profile=hash64(plan['profile']),policy=review_id,rule=rule,model=plan['model'],caps=caps,liability=liability))
    require(len({row[k] for row in result for k in ('worker','signer')})==6, 'shared Panel or owner key')
    return result


def _body(row,parent,daa):
    worker = row['worker']
    abilities = row['abilities']
    encoded = b''.join(direct_job._hash(model)+direct_job._hash(terms['executionRule'])
                       +direct_job._hash(terms['abilityCommitment']) for model,terms in sorted(abilities.items()))
    return (pack('<H',2)+row['network']+direct_job._hash(row['profile'])+row['policy']
            +direct_job._hash(parent)+bytes(64)+pack('<QQ',1,unsigned(daa))
            +worker+direct_job._hash(row['operator'])+r._point(row['bond'])+worker
            +direct_job._hash(row['controlGroup'])+pack('<I',len(abilities))+encoded+bytes([3])
            +direct_job._pair(row['liability'])+direct_job._pair(row['caps'])+bytes([1]))


def _selected_inputs(cli,view,rows):
    points = [_text(row['fee']) for row in rows]
    reads = []
    for node in cli.nodes:
        data = cli.rpc(node,'getPalwAcceptanceReads',dict(reserveBlocks=[],outpoints=points))
        if data['sink']!=view['block'] or unsigned(data['virtualDaa'])!=view['virtualDaa']:
            raise Pending('operator payment selection moved')
        require(data['available'] is True and data['reserveBalances']==[]
                and [v['outpoint'] for v in data['outpoints']]==points,'missing operator inputs')
        reads.append(data['outpoints'])
    for row,coin in zip(rows,same(reads),strict=True):
        fee = row['fee']
        require(coin['present'] is True and unsigned(coin['scriptVersion'])==0
                and coin['scriptHex']=='76c440'+row['payout']+'88a6'
                and unsigned(coin['amount'])==fee['availableSompi'] and type(coin['isCoinbase']) is bool
                and unsigned(coin['blockDaaScore'])+(view['coinbaseSpendMaturity'] if coin['isCoinbase'] else 0)
                <=fee['matureDaa'], 'spent, different or late operator fee')
        if view['daa']<fee['matureDaa']:
            raise Pending('operator input not yet mature')


def _preflight(cli,view,row):
    tip = hash64(view['block'])
    raw = _body(row,tip,view['daa'])
    bond = _text(row['bond'])
    details = same([cli.rpc(node,'getPalwBondDetail',dict(bond=bond)) for node in cli.nodes])
    require(details['available'] is True and details['found'] is True,'missing selected review Bond')
    detail = r._document(details['viewJson'])
    capable = detail['capableClasses']
    require(detail['kind']=='palwBondDetail' and detail['bond']==bond and detail['status']=='active'
            and detail['operatorId']==row['operator'] and type(capable) is list
            and all(hash64(model) for model in capable) and len(set(capable))==len(capable)
            and set(row['abilities']).issubset(capable),
            'review Bond lacks a selected model capability')
    doc = same([cli.observe(i,'minimal-operator-preflight-v2',tip+'/'+raw.hex()) for i in range(8)])
    expected = dict(version=2,selectedBlock=tip,registration=sha3_512(DOMAIN+raw).hexdigest(),
        network=row['network'].hex(),profile=row['profile'],reviewPolicy=row['policy'].hex(),operator=row['operator'],
        bond=bond,generation=1,previous='0'*128,effectiveFromDaa=view['daa'],controlGroup=row['controlGroup'],
        workerKeyHex=row['worker'].hex(),bondKeyHex=row['signer'].hex(),payout=row['payout'],
        roleLiabilitySompi=list(map(str,row['liability'])),roleFeeCapSompi=list(map(str,row['caps'])),
        canonicalBodyHex=raw.hex(),signed=False,admissionProven=False,fundsReserved=False)
    require(canonical({k:doc[k] for k in expected})==canonical(expected)
            and unsigned(doc['candidateDaa'])>=view['daa'],'native preflight changed operator body or authority')
    return raw,doc,detail


def _intent(plan,row,doc):
    return dict(version=1,service=plan['servicePlanSha256'],terms=sha256(canonical(plan)).hexdigest(),
                fee=row['fee'],registration=doc['registration'],seat=row['seat'],operator=row['operator'],
                source=doc['selectedBlock'],effectiveFromDaa=doc['effectiveFromDaa'])


def _submitted(data,row,intent,packet):
    require(data['kind']=='minimal-operator-registration' and unsigned(data['version'])==2
            and data['selectedBlock']==intent['source'] and data['registration']==intent['registration']
            and data['operator']==row['operator'] and unsigned(data['generation'])==1
            and data['submitted'] is True and data['acceptanceConfirmed'] is False
            and data['savedTransaction']==str(packet)
            and 0<r.source.decimal(data['feeSompi'])<=row['fee']['capSompi'],
            'different operator transaction or fee')
    return hash64(data['transaction'])


def _send(stage,row,plan,preview,cli,check):
    raw,doc,detail = preview
    source,packet = stage/'registration.borsh',stage/'packet.borsh'
    intent = _intent(plan,row,doc)
    check()
    # An existing directory is never permission to sign or dispatch again.
    stage.mkdir(mode=0o700)
    sync_directory(stage.parent)
    retained(source,raw)
    retained(stage/'preflight.json',canonical(dict(body=doc,bond=detail)))
    retained(stage/'intent.json',canonical(intent))
    check()
    reply = cli(row['seat'],'palw','minimal-operator','--pinned-block',intent['source'],
                '--registration',str(source),'--operator-key-file',str(row['key']),
                '--bond-key-file',str(row['owner']),'--payer-key-file',str(row['owner']),
                '--fee-input',_text(row['fee']),'--max-fee',str(row['fee']['capSompi']),
                '--out',str(packet),'--submit','--json')
    _submitted(reply,row,intent,packet)
    retained(stage/'submitted.json',canonical(reply))
    check()


def _receipt(item,i,row,view,intent,txid):
    observed = item['observed']
    if observed['tip']!=view['block'] or r.source.decimal(item['inputObservation']['virtualDaa'])!=view['virtualDaa']:
        raise Pending('operator receipt selection moved')
    require(item['kind']=='service-packet-receipt' and unsigned(item['version'])==1
            and item['readOnly'] is True and item['comparisonMode']=='read-only'
            and item['purpose']=='operator-enrollment-v2' and item['subject']==intent['registration']
            and item['originalParent']==intent['source'] and hash64(item['originalHeaderCommitment'])
            and item['originalEndpointMatches'] is (i==row['seat'])
            and item['resendAuthorized'] is False and item['network']=='devnet-1'
            and item['genesis']==view['genesis'] and observed['originalParentRemoved'] is False
            and hash64(item['transaction']) and (txid is None or item['transaction']==txid)
            and hash64(item['signedHash']) and item['submission'] in ('rpc-acknowledged','dispatch-outcome-unknown'),
            'wrong, unconfirmed or withdrawn operator submission')
    selected = item['selectedAcceptance']
    if selected is None:
        require(item['purposeAccepted'] is None, 'operator receipt without acceptance')
        return None
    block = hash64(selected['accepting'])
    unsigned(selected['sourceIndex'],32)
    require(hash64(selected['source']) and block!=intent['source']
            and canonical(item['inputObservation']['outpoints'])==canonical([dict(point=_text(row['fee']),present=False)]),
            'different selected enrollment input or block')
    if item['purposeAccepted'] is None:
        require(item['purposeStatus']=='awaiting-committing-child' and block==view['block'],
                'missing original enrollment at selected acceptance')
    else:
        result = item['purposeObservation']
        body = dict(registration=intent['registration'],operator=row['operator'],generation='1',active=True,
                    effectiveFromDaa=str(intent['effectiveFromDaa']))
        require(item['purposeAccepted'] is True and item['purposeStatus']=='selected-original'
                and canonical(item['purposeReceipt'])==canonical(body) and result['acceptedBlock']==block
                and hash64(result['committingBlock'])!=block and hash64(result['stateRoot']) and hash64(result['committedRoot']),
                'missing selected original operator')
    return {k:item.get(k) for k in ('transaction','signedHash','originalHeaderCommitment','selectedAcceptance',
                                     'purposeStatus','purposeObservation','purposeReceipt')}


def _observe(stage,row,plan,view,cli,check):
    private_directory(stage)
    intent = r._document(r._read(stage/'intent.json'))
    preview = r._document(r._read(stage/'preflight.json'))
    raw = _body(row,intent['source'],intent['effectiveFromDaa'])
    require(canonical(intent)==canonical(_intent(plan,row,preview['body']))
            and preview['body']['canonicalBodyHex']==raw.hex() and sha3_512(DOMAIN+raw).hexdigest()==intent['registration']
            and r._read(stage/'registration.borsh')==raw, 'operator authorization changed since signing')
    packet = stage/'packet.borsh'
    require(launch.regular(packet).st_size>0, 'missing original operator packet, cannot reissue')
    submitted = stage/'submitted.json'
    # A lost CLI reply may still leave a native dispatch journal. Charge the
    # full authorized cap and allow only read-only recovery of that packet.
    txid = _submitted(r._document(r._read(submitted)),row,intent,packet) if os.path.lexists(submitted) else None
    reads = [cli(i,'palw','service-receipt','--packet',str(packet)) for i in range(8)]
    check()
    receipt = same([_receipt(item,i,row,view,intent,txid) for i,item in enumerate(reads)])
    if receipt is None:
        return None
    if receipt['purposeStatus']=='selected-original':
        path = stage/('selected-'+receipt['purposeObservation']['committingBlock']+'.json')
        # Keep the first complete set. Import epochs and tips change on
        # later checks, while the original acceptance must remain identical.
        if os.path.lexists(path):
            first = r._document(r._read(path))
            require(canonical(first['intent'])==canonical(intent)
                    and canonical(first['receipt'])==canonical(receipt)
                    and len(first['observations'])==8, 'changed original operator observations')
        else:
            retained(path,canonical(dict(intent=intent,receipt=receipt,observations=reads)))
    return receipt


def advance(root,native,resident,service,view,cli,check,*,before_start=False):
    """Submit at most one new generation-one enrollment per selected parent.

    A previously submitted packet must be selected before the next signature.
    The last receipt needs its own committing child before the Job may open.
    """
    if before_start:
        from paid_direct_genesis import RESERVED_VERSION
        require(native.get('tb1CarriageVersion')==RESERVED_VERSION and view.get('start') is None,
                'wrong initial enrollment phase')
    rows = validate(root,native,resident,service)
    check()
    require(view['genesis']==native['genesis'] and len(cli.nodes)==8
            and unsigned(view['daa'])<resident['job']['expires_daa'], 'wrong or expired enrollment view')
    stages = [root/f'node-{i+1}'/'direct-operator' for i in SEATS]
    count = sum(os.path.lexists(p) for p in stages)
    require(all(os.path.lexists(p)==(n<count) for n,p in enumerate(stages)), 'non-contiguous operator journal')
    blocks,confirmed = set(),set()
    for n in range(count):
        private_directory(stages[n].parent)
        receipt = _observe(stages[n],rows[n],resident,view,cli,check)
        if receipt is None:
            return False
        block = receipt['selectedAcceptance']['accepting']
        require(block not in blocks,'two operator registrations accepted on the same edge')
        blocks.add(block)
        if receipt['purposeStatus']=='selected-original':
            confirmed.add(block)
    if count==len(rows):
        check()
        if before_start:
            # Genesis-only paid enrollment cannot be carried after Start.
            # The selected tip may still need a committing child. This is
            # sufficient only for Start, never for opening a Job.
            return len(blocks)==len(SEATS) and blocks-confirmed <= {view['block']}
        return confirmed==blocks and view['block'] not in blocks
    private_directory(stages[count].parent)
    _selected_inputs(cli,view,rows[count:])
    # Check all remaining seats before committing the next one. Each later
    # signature is independently preflighted again on its own selected parent.
    previews = [_preflight(cli,view,row) for row in rows[count:]]
    _send(stages[count],rows[count],resident,previews[0],cli,check)
    return False
