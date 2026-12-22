"""Build unsigned, isolated Holder inputs. Never writes a journal or signs.

The caller supplies already authenticated lane templates, absolute slots,
ordinary packet bytes and independently checked, unencumbered coins from one
selected view. Use a dedicated payer. Keep the split ROLE mandate separate.
Both the signed policy and the actual native ledger remain mandatory.
"""
from hashlib import blake2b, sha3_512
from json import dumps
from struct import pack

DOMAIN = b'MISAKA/autonomous-fee-plan/v1'


def check(ok):
    if not ok:
        raise ValueError('invalid isolated edge booking input')


def digest(raw):
    return blake2b(DOMAIN + raw).hexdigest()


def ident(value):
    check(type(value) is str and len(value) == 128)
    raw = bytes.fromhex(value)
    check(raw.hex() == value and any(raw))
    return raw


def positive(n):
    check(type(n) is int and 0 < n < 2**64)
    return n


def point(value):
    ident(value['transactionId'])
    i = value['index']
    check(type(i) is int and 0 <= i < 2**32)
    return f"{value['transactionId']}:{i}"


def template(s):
    check(set(s) == {'start_edges', 'phase_edges', 'first_freeze', 'max_edges', 'freeze_lead_daa', 'rates'})
    check(len(s['phase_edges']) == len(s['rates']) == 4)
    for n in (s['start_edges'], *s['phase_edges'], s['first_freeze'], s['max_edges'], s['freeze_lead_daa'], *s['rates']):
        positive(n)
    check(all(n*r >= load for n,r,load in zip(s["phase_edges"], s["rates"], (48,16,16,16))))
    check(s['start_edges'] + sum(s['phase_edges']) < s['first_freeze'] <= s['max_edges'] <= 1000000)
    return s


def service_commitment(index, lane, demand):
    """Service::edge_commitment with dates removed and DAA lead retained."""
    template(lane)
    check(type(index) is int and 0 <= index < 3 and len(demand) == 5)
    for phase, row in enumerate(demand):
        check(len(row) == 9 and any(row) and row[0] == int(phase == 4)
              and all(type(n) is int and 0 <= n < 2**64 for n in row))
    words = [lane['start_edges'], lane['first_freeze'], lane['freeze_lead_daa'],
             0, 0, lane['max_edges'], *lane['phase_edges'], *([0]*6), *lane['rates'], *(n for row in demand for n in row)]
    return sha3_512(b'MISAKA/TB1/selected-edge-service/v1' + pack('<66Q', index, *words)).hexdigest()


def verified_edge(spec, preview):
    """Check a private node quotation against the exact Holder templates."""
    from testnet12_tb1_isolated_rules import follow_bytes
    check(set(spec) == {'services', 'follow_plan', 'restart'}
          and set(preview) == {'demand', 'edge_commitments', 'follow_plan'}
          and preview['follow_plan'] == spec['follow_plan'])
    follow_bytes(spec['follow_plan'])
    ids = [service_commitment(i, lane, demand)
           for i, (lane, demand) in enumerate(zip(spec['services'], preview['demand'], strict=True))]
    check(len(ids) == 3 and len(set(ids)) == 3 and ids == preview['edge_commitments'])
    return dict(edge_commitments=ids, follow_plan=spec['follow_plan'])


def consistency(purpose, dealer, sender):
    """Non-executable isolated fee mandate. No future cut or signature."""
    check(type(purpose) is int and 0 <= purpose < 3
          and all(type(n) is int and 0 <= n < 4 for n in (dealer, sender)))
    return (f'edge-consistent-{purpose}-{dealer}-{sender}.packet',
            b'TB1CFQ01' + bytes([purpose, dealer, sender]))


def draft(installed, policy, coins, occupied, role, funding, *, paid=None, total_cap, edge_review=None):
    """Each batch is (owner, [(file name, payload)], [(start,end,load)]).

    Sources are ordered booking, ROLE, then paid. Return the exact approved
    files, common-fees and policy digest. The caller must not reserialize
    approved files. No existing signed terms are modified.
    """
    genesis = installed['genesis']
    network = blake2b(pack('<Q', 8) + b'devnet-1' + ident(genesis),
                      key=b'misaka-palw/attempt-v2/network-domain/v1').hexdigest()
    check(installed['network'] == 'devnet-1' and installed['build']['privateIntegrationConfig'] is True
          and installed['bondCount'] == 8 and installed['shortCourtProfile'] is False
          and policy['network'] == network and policy['genesis'] == genesis
          and policy['consensus_params'] == installed['consensusParamsId']
          and policy['consensus_schedule'] == installed['consensusScheduleId']
          and policy['payer'] == policy['change_recipient'] and policy.get('service_income') is None)
    ident(policy['payer'])
    rules = installed.get('tb1Generation', {}).get('rules', {})
    if 'edge_commitments' in rules or 'follow_plan' in rules or edge_review is not None:
        from testnet12_tb1_isolated_rules import isolated_id, canonical, sha256
        check(edge_review is not None)
        spec, preview = edge_review
        bound = verified_edge(spec, preview)
        check(all(rules.get(k) == v for k, v in bound.items()) and rules['restart'] == spec['restart']
              and rules['genesis'] == genesis and installed['tb1Generation']['id'] == isolated_id(rules)
              and installed['tb1Generation']['inputSha256'] == sha256(canonical(rules)).hexdigest()
              and role == spec['services'][2]
              and (paid is None or list(paid[:2]) == spec['services'][:2]))
    files = {}
    owners = set()
    modes = set()

    def batch(owner, packets, slots):
        ident(owner)
        check(owner not in owners and packets and 0 < len(slots) <= 16384)
        owners.add(owner)
        for start, end, load in slots:
            check(positive(start) < positive(end) and len(load) == 9 and any(load)
                  and all(type(x) is int and 0 <= x < 2**64 for x in load))
        rows = []
        for name, raw in packets:
            check(name.isascii() and len(name) <= 255 and name.endswith('.packet')
                  and all(c.isalnum() or c in '.-' for c in name) and not name.startswith('edge-booking-')
                  and type(raw) is bytes and raw and (owner, name) not in files and len(files) < 31)
            scoped = name.startswith('edge-consistent-')
            modes.add(scoped)
            check(len(modes) == 1)
            if scoped:
                check(len(raw) == 11 and (name, raw) == consistency(*raw[-3:])
                      and (raw[-3] == 2) == (owner == funding[0]))
            files[owner, name] = raw
            rows.append([name, blake2b(raw).hexdigest()])
        return dict(owner=owner, packets=rows, slots=slots)

    desc = dict(role=template(role), funding=batch(*funding), total_cap=positive(total_cap))
    if paid is not None:
        exec_lane, panel, paid_batch = paid
        desc['paid'] = [template(exec_lane), template(panel), batch(*paid_batch)]
    raw = dumps(desc, sort_keys=True, separators=(',', ':')).encode()
    check(len(raw) <= 1 << 20)
    files = {(funding[0], 'edge-booking-' + digest(raw) + '.packet'): raw, **files}
    cap = positive(policy['maximum_fee_per_action_sompi'])
    check(len(coins) == len(files) <= policy['maximum_actions']
          and total_cap <= cap * (len(files)-1) and cap + total_cap <= policy['maximum_total_fees_sompi'])
    seen = set(map(point, occupied))
    roots = set(map(point, policy['authorized_sources']))
    check(len(roots) == len(policy['authorized_sources']))
    body = ident(genesis) + pack('<QI', cap, len(files))
    entries, amount = [], 0
    for (owner, name), coin in zip(files, coins, strict=True):
        src = point(coin['outpoint'])
        entry = coin['utxoEntry']
        check(src in roots and src not in seen and positive(entry['amount']) > cap
              and entry['scriptPublicKey'] == '000076c440' + policy['payer'] + '88a6')
        seen.add(src)
        amount += entry['amount']
        entries.append(dict(assignment=owner, packet=name, outpoint=src))
        body += ident(owner)
        for field in (name, src):
            body += pack('<I', len(field)) + field.encode('ascii')
    check(amount <= policy['maximum_reserved_input_sompi'])
    return files, dict(genesis=genesis, maximum_fee_sompi=cap, entries=entries), digest(body)
