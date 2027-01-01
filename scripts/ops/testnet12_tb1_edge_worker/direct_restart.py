"""Recover a supervisor index after the native direct signer has finished.

Only the unsent, complete packet is eligible. This does not repair the
native journal, authorize any signature, or count a transaction as selected.
"""
import os

from protected_claim_observation import hash64, require, unsigned
from testnet12_mad2_payments import canonical, private_directory, retained
from testnet12_selected_carrier import transaction_hash
from testnet12_tb1_edge_paid_inputs import jd

CONSENTS = ('owner','operator','duty','exec','panel','role','payer')


def _completed(read, journal, grant, name, request, payload):
    # Rust serializes Intent in declaration order and the completed payload
    # as serde_json::Value. Keep the same distinction as wallet_packet.
    intent = dict(version=1,binding=grant,request=request)
    done = dict(version=1,binding=grant,request=jd(intent,False),
                payload=payload,payload_digest=jd(payload))
    require(canonical(read(journal/f'{name}.intent.json'))==canonical(intent)
            and canonical(read(journal/f'{name}.completed.json'))==canonical(done),
            'incomplete or changed W12 signing journal')


def _payment(read, home, journal, grant, name, tx):
    fee = read(home/('direct-join-funding.json' if name=='registration' else 'direct-registration-funding.json'))
    point = fee['point']
    debit = dict(transactionId=hash64(point['transactionId']),index=unsigned(point['index'],32))
    body = bytes.fromhex(tx['payload'])
    cap = unsigned(fee['fee_cap'])
    require(len(tx['inputs'])==len(tx['outputs'])==1 and tx['subnetworkId']=='4b'+'00'*19
            and tx['inputs'][0]['previousOutpoint']==debit and tx['inputs'][0]['signatureScript']
            and tx['outputs'][0]['scriptPublicKey']==fee['output']['scriptPublicKey']
            and 0 < unsigned(tx['outputs'][0]['value']) < unsigned(fee['output']['value'])
            <= tx['outputs'][0]['value']+cap, 'changed W12 direct fee payment')
    request = jd([grant,jd(list(body)),debit,cap],False)
    _completed(read,journal,grant,name+'-carrier',request,tx)
    return body


def recover(home, native, seat, kind, grant, view, guard, read):
    """Only bridge the two outer writes between CLI publication and dispatch."""
    from .direct_setup import original
    private_directory(home)
    record = home/f'direct-{kind}-original.json'
    index = home/f'direct-{kind}-transaction.json'
    if os.path.lexists(index):
        return
    require(not any(home.glob(f'direct-{kind}-*.dispatch')) and not any(home.glob(f'direct-{kind}-*.sent')),
            'missing transaction index after W12 dispatch')
    packets = home.glob(f'direct-{kind}-*.packet')
    path = next(packets,None)
    if path is None:
        require(not os.path.lexists(record),'missing W12 native direct packet')
        return
    require(next(packets,None) is None, 'ambiguous W12 direct packet')
    guard()
    packet = read(path)
    pinned,parent = hash64(packet['pinned_block']),hash64(packet['source_parent'])
    require(set(packet)=={'pinned_block','source_parent','genesis','transactions'}
            and packet['genesis']==native['genesis'] and pinned!=parent
            and path.name==f'direct-{kind}-{pinned}.packet'
            and (pinned!=view['block'] or parent==view['parent'])
            and canonical(read(home/'direct-grant.json'))==canonical(dict(grant=grant,assignment=view['assignment'])),
            'foreign W12 direct packet or grant')
    tx, = packet['transactions']
    journal = home/f"tb1-direct-{native['genesis']}-{seat}"
    private_directory(journal)
    require(canonical(read(journal/'scope.json'))==canonical(dict(version=1,binding=grant)),
            'wrong W12 native signing scope')
    if kind=='start':
        saved = original(home,native,seat,'register',grant)
        require(seat==0 and saved is not None and view['registrations'][0]['transactionId']==saved['transactionId'],
                'unrecognized W12 start payer')
        registration, = read(home/f"direct-register-{saved['pinned']}.packet")['transactions']
        start = _payment(read,home,journal,grant,'start',tx)
        require(start==b'TB1G1S01'+bytes.fromhex(view['assignment'])+
                b''.join(bytes.fromhex(hash64(r['id'])) for r in view['registrations']),
                'changed W12 start terms')
    else:
        require(kind=='register','unexpected W12 packet kind')
        registration = tx
    body = _payment(read,home,journal,grant,'registration',registration)
    size = 8+64+132+4*64+64+2*(68+8)+2*8
    require(body.startswith(b'TB1G1R01') and len(body)==size+4627+6*(2592+4627),
            'incomplete W12 registration consent')
    request = jd(list(body[:size]))
    offset = size
    for i,name in enumerate(CONSENTS):
        if i:
            offset += 2592
        _completed(read,journal,grant,name,request,list(body[offset:offset+4627]))
        offset += 4627
    binding = dict(genesis=native['genesis'],rules=hash64(native['tb1CarriageRulesId']),
                   grant=grant,seat=seat,action=kind,pinned=pinned,parent=parent,
                   transactionId=transaction_hash(tx,identifier=True),transactionHash=transaction_hash(tx),
                   input=tx['inputs'][0]['previousOutpoint'])
    guard()
    retained(record,canonical(binding))
    retained(index,canonical(dict(transactionId=binding['transactionId'],grant=grant)))
