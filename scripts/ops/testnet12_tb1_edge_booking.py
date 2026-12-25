"""Build unsigned, isolated Holder inputs. Never writes a journal or signs.

The caller supplies already authenticated lane templates,
absolute or handover-relative obligations, packet bytes and independently checked, unencumbered coins from one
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


def packet_files(role, funding, paid, total_cap, slot_origin):
    """Serialize only the payloads. No fee mandate or authorization is produced."""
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
    check(slot_origin in ("absolute", "accepted_handover_v1"))
    if slot_origin != "absolute":
        check(modes == {True})
        desc["slot_origin"] = slot_origin
    raw = dumps(desc, sort_keys=True, separators=(',', ':')).encode()
    check(len(raw) <= 1 << 20)
    files = {(funding[0], 'edge-booking-' + digest(raw) + '.packet'): raw, **files}
    return files


def draft(installed, policy, coins, occupied, role, funding, *, paid=None, total_cap, edge_review=None, slot_origin="absolute"):
    """Each batch is (owner, [(file name, payload)], [(start,end,load)]).

    Default slots remain absolute for legacy plans. accepted_handover_v1
    fixes both endpoints relative to the authenticated accepting child.
    The current tip, DAA and Blue score are never used as an offset.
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
        from testnet12_tb1_isolated_rules import isolated_id, generation_bytes, sha256
        check(edge_review is not None)
        spec, preview = edge_review
        bound = verified_edge(spec, preview)
        check(all(rules.get(k) == v for k, v in bound.items()) and rules['restart'] == spec['restart']
              and rules['genesis'] == genesis and installed['tb1Generation']['id'] == isolated_id(rules)
              and installed['tb1Generation']['inputSha256'] == sha256(generation_bytes(installed['tb1Generation'])).hexdigest()
              and role == spec['services'][2]
              and (paid is None or list(paid[:2]) == spec['services'][:2]))
    files = packet_files(role, funding, paid, total_cap, slot_origin)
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


def sponsor_plan(seat, resident, **inputs):
    """Resolve a single independent payer for a v4 Holder, without signing."""
    files, plan, fee_id = draft(**inputs)
    policy = inputs['policy']
    check(type(seat) is int and 0 <= seat < 4 and resident['genesis'] == plan['genesis']
          and ident(resident['payer']) != ident(policy['payer'])
          and policy.get('confirmed_change') is None and policy.get('fee_plan', fee_id) == fee_id)
    roots = set(map(point, policy['authorized_sources']))
    check(roots == {row['outpoint'] for row in plan['entries']}
          and roots.isdisjoint(map(point, resident['authorized_sources'])))
    for (_, name), raw in list(files.items())[1:]:
        check(name.startswith('edge-consistent-') and raw[-1] == seat)
    return files, plan, dict(policy, fee_plan=fee_id)


def stage_sponsor(holder, authority, seat, signed, *, pending=False, **inputs):
    """Install reviewed public files in a pre-provisioned private payer directory.

    The seat's resident plan is never extended. Startup verifies the local
    seed against the signed policy before it opens an intent. No test key or
    signature is generated here. Repeat calls must supply identical bytes.
    """
    import stat
    import os
    from testnet12_tb1_continuous_setup import FILES, POLICY, decode, read
    from testnet12_mad2_payments import canonical, private_directory, retained
    private_directory(holder)
    check(inputs.get('edge_review') is not None)
    resident_raw = read(holder / FILES[POLICY], private=True)
    resident = decode(resident_raw)['terms']
    authority.call('inspect', POLICY, resident, resident_raw)
    files, plan, terms = sponsor_plan(seat, resident, **inputs)
    owner = plan['entries'][0]['assignment']
    root = holder / (('.pending-edge-sponsor-' if pending else 'edge-sponsor-') + owner)
    private_directory(root)
    key = (root / 'ready-fee.seed').lstat()
    check(stat.S_ISREG(key.st_mode) and key.st_uid == os.geteuid() and key.st_nlink == 1
          and not key.st_mode & 0o077 and key.st_size == 32 and not os.path.lexists(root/'common-fees-next.json'))
    check(canonical(decode(signed)['terms']) == canonical(terms))
    raw = canonical(plan)
    checked, _ = authority.call('inspect', 'common-fees', plan, raw)
    check(checked['authorityId'] == terms['fee_plan'])
    verified, _ = authority.call('inspect', POLICY, terms, signed)
    check(verified['signaturesVerified'] is True)
    for (scope, name), packet in files.items():
        target = root / ('approved-' + scope)
        target.mkdir(mode=0o700, exist_ok=True)
        private_directory(target)
        retained(target / name, packet)
    retained(root / FILES[POLICY], signed)
    retained(root / FILES['common-fees'], raw)
    return dict(assignment=owner, seat=seat, authority=verified['authorityId'],
                feePlan=terms['fee_plan'], outputs=len(files), nativeAdmissionConfirmed=False)


def generation_inputs(installed, edge_review, predecessor, current, seat, policy, coins, occupied,
                      *, role_dealers, role_slots, total_cap, paid=None):
    """Build the unsigned Holder request after a selected successor starts.

    predecessor/current are consecutive native tb1-committee views. A caller
    retains the predecessor after certificate acceptance. The live Holder
    checks ancestry, seat authority, input ownership, capacity and exact
    admission again. No local observation authorizes a signature.
    """
    check(type(seat) is int and 0 <= seat < 4 and installed['network'] == 'devnet-1')
    for view in (predecessor, current):
        check(view['network'] == installed['network'] and view['timingInput'] == 'verified_plan'
              and view['tb1BootstrapPlanId'] == installed['predecessorPlan']
              and view['commonAdmissionActiveNow'] is True)
        ident(view['selectedTip'])
    old, live = (view['currentGeneration'] for view in (predecessor, current))
    chosen = old['successor']
    check(isinstance(chosen, dict) and old['stage'] in ('WaitingForService', 'RecheckSuccessorStart')
          and chosen['keysRegistered'] == 4 and 'refusal' not in chosen
          and positive(old['generation']) + 1 == positive(live['generation'])
          and live['keysRegistered'] == 4 and live['stage'] == 'AwaitingRoleFreeze'
          and live['successor'] is None and live['signingAuthorized'] is False
          and live['execWindow']['jointReadyBlock'] is None)
    for field in ('assignment', 'authority'):
        check(ident(chosen[field]) == ident(live[field]) != ident(old[field]))
    check(ident(chosen['certificateBlock']) != ident(live['startBlock'])
          and ident(current['selectedTip']) != ident(live['startBlock'])
          and positive(predecessor['nowDaa']) <= positive(current['nowDaa'])
          and positive(predecessor['selectedTipBlueScore']) < positive(current['selectedTipBlueScore']))
    daa = current['nowDaa']
    check(chosen['serviceFromDaa'] <= daa < chosen['serviceUntilExclusive']
          and policy['not_before_daa'] <= daa < policy['expires_daa'] <= policy['drain_until_daa']
          and daa < live['roleDeadlineExclusiveDaa'])
    spec, preview = edge_review
    verified_edge(spec, preview)
    exec_lane, panel, role = spec['services']
    owner = live['assignment']
    role_packets = [consistency(2, dealer, seat) for dealer in role_dealers]
    extra = None
    if paid is not None:
        check(daa < live['execWindow']['releaseFromDaa'])
        duties, paid_slots = paid
        packets = [consistency(purpose, dealer, seat) for purpose, dealer in duties]
        check(packets and all(raw[-3] < 2 for _, raw in packets))
        paid_owner = blake2b(b'MISAKA/TB1/isolated-paid-owner/v1' + ident(installed['genesis'])
                             + ident(owner) + ident(live['authority'])).hexdigest()
        extra = exec_lane, panel, (paid_owner, packets, paid_slots)
    inputs = dict(installed=installed, policy=policy, coins=coins, occupied=occupied,
                  funding=(owner, role_packets, role_slots), role=role, paid=extra,
                  total_cap=total_cap, edge_review=edge_review, slot_origin='accepted_handover_v1')
    # Fail before returning a signing request on stale service pins, source
    # reuse or invalid cost bounds. The caller still verifies resident scope.
    draft(**inputs)
    return inputs


def observe_sponsor(peers, manifest, installed, address, policy):
    """Read exactly the authorized sponsor coins in policy order, without signing."""
    import testnet12_tb1_isolated_holders as holders
    roots = list(map(point, policy['authorized_sources']))
    check(address.startswith('misakadev:') and 2 <= len(roots) <= 32 and len(set(roots)) == len(roots)
          and installed['genesis'] == policy['genesis'] and installed['consensusParamsId'] == policy['consensus_params']
          and installed['consensusScheduleId'] == policy['consensus_schedule'])
    ident(policy['payer'])
    script = '000076c440' + policy['payer'] + '88a6'

    def inspect(peer, cut):
        entries = peer.call('getUtxosByAddresses', dict(addresses=[address]))['entries']
        selected = {}
        for entry in entries:
            name = point(entry['outpoint'])
            if name not in roots:
                continue
            coin = entry['utxoEntry']
            check(name not in selected and entry['address'] == address and coin['isCoinbase'] is False
                  and coin['scriptPublicKey'] == script)
            selected[name] = entry
        check(len(selected) == len(roots))
        rows = [selected[name] for name in roots]
        check(holders._check_inputs(peer, cut, rows, False) == len(roots))
        return rows

    cut, view, coins = holders._observe_cut(peers, manifest, installed, inspect)
    check(policy['not_before_daa'] <= view['nowDaa'] <= cut['virtualDaa'] < policy['expires_daa'])
    return cut, view, coins


def prepare_generation(peers, manifest, installed, address, authority, resident, **plan):
    """Prepare a native request from the current isolated generation. No payment."""
    from testnet12_tb1_continuous_setup import POLICY
    from testnet12_mad2_payments import canonical
    cut, current, coins = observe_sponsor(peers, manifest, installed, address, plan['policy'])
    inputs = generation_inputs(installed=installed, current=current, coins=coins, **plan)
    _, fees, terms = sponsor_plan(plan['seat'], resident, **inputs)
    inspected, _ = authority.call('inspect', 'common-fees', fees, canonical(fees))
    check(inspected['authorityId'] == terms['fee_plan'])
    reviewed, request = authority.call('prepare', POLICY, terms)
    check(observe_sponsor(peers, manifest, installed, address, plan['policy']) == (cut, current, coins))
    return inputs, request, dict(cut, assignment=current['currentGeneration']['assignment'],
                                authority=reviewed['authorityId'], signingAuthorized=False, submitted=False)
