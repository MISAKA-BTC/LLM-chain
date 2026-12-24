"""Price private sponsor packet retention, additional to native service reservations.

The native book already prices VSS, freeze, Original, reply and Final and charges
its own replay storage. Only the extra approved packet bodies retained by the
local sponsor are counted here. This is not a quote for inference or Court.
"""
from struct import unpack

import testnet12_tb1_edge_booking as booking
from testnet12_tb1_isolated_rules import follow_bytes, isolated_id
from testnet12_public_fence_preflight import require
from testnet12_mad2_payments import canonical
from testnet12_tb1_edge_float import CAP


def measured(files, role_owner, paid_owner, role_end, paid_end):
    """The booking must immediately follow the accepting child (offset 1)."""
    def stock(owner, end, count):
        size = [len(data) for (scope,_),data in files.items() if scope==owner]
        require(len(size)==count and min(size)>0 and 1<end<2**64,'wrong retained packet inventory')
        return [[1,end,[0]*8+[sum(size)]]]
    require(len(files)==(13 if paid_owner else 5),'wrong batch size')
    return dict(role=stock(role_owner,role_end,5),
                paid=stock(paid_owner,paid_end,8) if paid_owner else [])


def terms(spec, paid, *, seat=0):
    # Each owner and packet hash has fixed hex width. These labels measure
    # serialization only. No trial identity is ever written to the duty file.
    exec_lane,panel,role = spec['services']
    role_end = role['max_edges']+1
    _,_,*words = unpack('<8s37Q',follow_bytes(spec['follow_plan']))
    # Include the child observing a last-edge Final. hi bounds every shift.
    paid_end = max(exec_lane['max_edges']+1,panel['max_edges']+1,
                   *(words[i+1]+words[i+2]+1 for i in range(0,36,12)))
    owner = '11'*64
    other = '22'*64 if paid else None
    role_packets = [booking.consistency(2,d,seat) for d in range(4)]
    paid_packets = [booking.consistency(p,d,seat) for p in range(2) for d in range(4)] if paid else []
    # The descriptor includes the decimal size of its own stock reservation.
    # Iterate the *unsigned* serialization until that width stops changing.
    sizes = dict(role=[[1,role_end,[0]*8+[sum(len(x) for _,x in role_packets)]]],
                 paid=[[1,paid_end,[0]*8+[sum(len(x) for _,x in paid_packets)]]] if paid else [])
    for _ in range(10):
        funding = (owner,role_packets,sizes['role'])
        extra = (exec_lane,panel,(other,paid_packets,sizes['paid'])) if paid else None
        files = booking.packet_files(role,funding,extra,(len(role_packets)+len(paid_packets))*CAP,
                                     'accepted_handover_v1')
        new = measured(files,owner,other,role_end,paid_end)
        if sizes==new:
            return sizes
        sizes = new
    raise ValueError('unstable sponsor reservation width')


def derive(installed, review):
    spec,preview = review
    generation = installed['tb1Generation']
    rules = generation['rules']
    bound = booking.verified_edge(spec,preview)
    require(installed['network']=='devnet-1' and installed['build']['privateIntegrationConfig'] is True
            and installed['genesis']==rules['genesis'] and generation['id']==isolated_id(rules)
            and all(rules[k]==v for k,v in bound.items()) and rules['restart']==spec['restart'],
            'different isolated service commitments')
    return dict(genesis=installed['genesis'],rulesId=generation['id'],
                generations={str(n):terms(spec,n in (5,6)) for n in range(2,8)})


def check_actual(inputs, generation):
    require(type(generation) is int and 2<=generation<=7 and inputs['slot_origin']=='accepted_handover_v1',
            'unexpected booking origin')
    spec,_ = inputs['edge_review']
    expected = terms(spec,generation in (5,6))
    role,_,slots = inputs['funding']
    paid = inputs.get('paid')
    other,_,extra = paid[2] if paid else (None,None,[])
    files,_,_ = booking.draft(**inputs)
    actual = measured(files,role,other,slots[0][1],extra[0][1] if extra else None)
    require(canonical(actual)==canonical(expected)==canonical(dict(role=slots,paid=extra)),
            'live packet stock differs from booked duties')
