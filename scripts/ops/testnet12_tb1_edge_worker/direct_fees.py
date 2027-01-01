"""Unsigned cost screen for the direct W12 first service.

Use the actual one-input, one-change Holder shapes. In particular the
reserved Start envelope is larger than the Start payment itself. The CLI
still prices the selected input and checks the native signed packet.
"""
from paid_direct_genesis import EDGE_VERSIONS
from protected_claim_observation import require, unsigned
from testnet12_mad2_room import mass

REGISTER_BYTES = 692 + 4627 + 6*(2592+4627)
START_BYTES = 8 + 5*64


def prices(native):
    policy = native['tb1CarriageCapacity']
    require(unsigned(native['tb1CarriageVersion']) == unsigned(policy['version']) in EDGE_VERSIONS,
            'missing W12 fee profile')
    result = {}
    for name,size in (('join',REGISTER_BYTES),('start',START_BYTES)):
        shape = dict(payload='00'*size,mass=0,inputs=[dict(signatureScript='00'*7226,sigOpCount=1)],
                     outputs=[dict(scriptPublicKey='000076c440'+'00'*64+'88a6')])
        compute,transient,_ = mass(shape)
        for axis,value in [('compute',compute),('transient',transient)]:
            reserved = unsigned(policy[axis][name])
            require(value <= reserved and (name!='join' or value==reserved),
                    'W12 signed payment differs from reserved envelope')
        # validator-core::relay_fee_for_compute_mass, no rent or replacement.
        floor = compute*10
        result[name] = dict(compute=compute,transient=transient,feeSompi=max(250000,floor+floor//4))
    return result


def check(native, fixed, seats=None):
    if native.get('tb1CarriageVersion',1) not in EDGE_VERSIONS:
        return
    costs = prices(native)
    join,start = (costs[k]['feeSompi'] for k in ('join','start'))
    # direct::funding::pending_payer selects seat zero. All other seats
    # still need a distinct positive mandate, but do not pay another Start.
    minimum = [join+start]+[join+1]*3
    require(len(fixed['registrations'])==4 and (seats is None or len(seats)==4),
            'four direct fee mandates required')
    for i,seat in enumerate(fixed['registrations']):
        cap = unsigned(seat['feeCapSompi'])
        require(cap >= minimum[i],
                f'W12 seat {i} needs at least {minimum[i]} sompi, Genesis cap {cap}')
        if seats is None:
            continue
        total = 0
        for field,need in [('join',join),('registration',start if i==0 else 1)]:
            grant = seats[i][field]
            fee = unsigned(grant['capSompi'])
            require(need <= fee < unsigned(grant['availableSompi']),
                    f'W12 seat {i} {field} needs {need} sompi and positive change')
            total += fee
        require(total <= cap, 'W12 seat exceeds its Genesis authority')
    require(sum(minimum) <= unsigned(fixed['cumulativeCapSompi']), 'insufficient W12 aggregate fee cap')
    return dict(payments=costs,minimumCapsSompi=minimum,estimatedSpendSompi=4*join+start)
