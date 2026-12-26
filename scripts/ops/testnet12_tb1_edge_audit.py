"""Read-only checks of native sponsor groups in the isolated eight-peer run.

The holder reserves every Consistent payment at booking. Only selected child
receipts are expenses. Unused reservations never become resident change.
"""
from hashlib import blake2b, sha256
from struct import pack, unpack_from

import testnet12_tb1_continuous_setup as setup
import testnet12_tb1_edge_booking as booking
import testnet12_tb1_trial_edge as edge
from testnet12_mad2_payments import canonical, private_directory, retained
from testnet12_public_fence_preflight import require, digest64
from testnet12_tb1_edge_float import FLOAT, CAP
from testnet12_tb1_ledger_capture import signed_record


def action_id(genesis, entry):
    def vec(data):
        return pack('<I',len(data))+data
    return blake2b(vec(b'MISAKA/autonomous/funded-action/v1') + booking.ident(genesis)
                   + booking.ident(entry['assignment']) + vec(entry['packet'].encode('ascii'))).hexdigest()


def decode_group(raw, authority, terms, entries, point, epoch):
    """autonomy_policy/group.rs TB1FEE02 at index zero, one named input per action."""
    n = len(entries)
    policy = booking.ident(authority)
    require(n in (5,13) and len(raw)==141+305*n and raw[:64]==policy
            and raw[128:141]==bytes(4)+b'TB1FEE02'+bytes([n])
            and raw[64:128]==blake2b(policy+bytes(8)+raw[128:]).digest(), 'invalid sponsor group header')
    sources = list(map(booking.point,terms['authorized_sources']))
    require(sources==[entry['outpoint'] for entry in entries] and len(set(sources))==n
            and terms['maximum_actions']==n and terms['confirmed_change'] is None,
            'different sponsor source order')
    actions = {}
    for i,entry in enumerate(entries):
        record = raw[141+i*305:141+(i+1)*305]
        action = action_id(terms['genesis'],entry)
        fee,amount,width = unpack_from('<QQQ',record,201)
        session,daa = unpack_from('<QQ',record,289)
        require(record[:64].hex()==action and any(record[64:128]) and action not in actions
                and record[128:132]==pack('<I',1) and record[200]==(5 if i else 0)
                and f"{record[132:196].hex()}:{unpack_from('<I',record,196)[0]}"==sources[i]
                and amount==FLOAT and 0<fee<=terms['maximum_fee_per_action_sompi']==CAP
                and 0<width<=1<<20 and session==epoch and record[225:289].hex()==point['sink']
                and terms['not_before_daa']<=daa==point['virtual']<terms['expires_daa'],
                'different sponsor reservation or fee')
        actions[action] = dict(source=sources[i],binding=record[64:128].hex(),fee=fee,width=width)
    require(sum(r['fee'] for r in actions.values())<=terms['maximum_total_fees_sompi']
            and sum(r['width'] for r in actions.values())<=terms['maximum_signed_bytes']
            and n*FLOAT<=terms['maximum_reserved_input_sompi'],'sponsor envelope exceeded')
    return actions


class SponsorAudit:
    def __init__(self, inventory, directory):
        self.origins = {booking.point(src) for grant in inventory.values() for src in grant['authorized_sources']}
        require(len(self.origins)==46, 'missing sponsor origins')
        self.directory = directory
        self.groups, self.sources, self.accepted = {}, {}, {}
        self.protected = set(self.origins)

    def attach(self, generation, holder, owner, report, terms, fees, signed, point, epoch):
        require(generation in range(2,8) and generation not in self.groups and digest64(owner)
                and report['assignment']==owner and report['feePlan']==terms['fee_plan']
                and setup.decode(signed)['terms']==terms, 'different sponsor authority')
        root = holder/('edge-sponsor-'+owner)
        private_directory(root)
        entries = fees['entries']
        sources = [v['outpoint'] for v in entries]
        require(len(sources)==len(set(sources))==report['outputs']==(13 if generation in (5,6) else 5)
                and sources==list(map(booking.point,terms['authorized_sources']))
                and set(sources)<=self.origins and self.sources.keys().isdisjoint(sources)
                and entries[0]['assignment']==owner, 'changed sponsor fees')
        self.groups[generation] = dict(root=root,owner=owner,authority=report['authority'],terms=terms,
            entries=entries,point=point,epoch=epoch,documents={setup.FILES[setup.POLICY]:signed,
            setup.FILES['common-fees']:canonical(fees)},pin=None,rounds=None)
        self.sources.update({src:(generation,i) for i,src in enumerate(sources)})

    def group(self,n):
        group = self.groups[n]
        root,authority = group['root'],group['authority']
        for name,data in group['documents'].items():
            require(setup.read(root/name,private=True)==data, 'changed sponsor mandate')
        path = root/f'autonomous-reservation-{authority}-0'
        require(list(root.glob('autonomous-reservation-*'))==[path], 'partial or additional sponsor group')
        raw = setup.read(path,private=True)
        pin = sha256(raw).hexdigest()
        require(group['pin'] in (None,pin),'changed sponsor group')
        actions = decode_group(raw,authority,group['terms'],group['entries'],group['point'],group['epoch'])
        group['pin'] = pin
        return actions

    def booking_phase(self, expected, before):
        """Read-only progress on the installed mandate. Never grants a permit.

        A new file can still be in flight. Only the normal transaction review
        authenticates the contents, group bindings and accepted child.
        """
        import os
        import stat
        first = expected['inputs'][0]
        n, i = self.sources[first]
        g = self.groups[n]
        require(i == 0 and g['point'] == before and expected['parent'] == before['sink']
                and g['owner'] == expected['assignment'] and g['authority'] == expected['authority']
                and expected['inputs'] == [entry['outpoint'] for entry in g['entries']]
                and first not in self.accepted, 'changed pending sponsor')
        root = g['root']
        private_directory(root)
        for name, data in g['documents'].items():
            require(setup.read(root/name, private=True) == data, 'changed sponsor mandate')
        action = action_id(g['terms']['genesis'], g['entries'][0])
        names = (f'edge-consent-{action}.intent', f'edge-consent-{action}.signed',
                 f"autonomous-reservation-{g['authority']}-0",
                 f'funded-action-{action}.intent', f'funded-action-{action}.signed')
        for phase, name in enumerate(names):
            try:
                info = (root/name).lstat()
            except FileNotFoundError:
                return phase
            require(stat.S_ISREG(info.st_mode) and info.st_uid == os.geteuid()
                    and info.st_nlink == 1 and not info.st_mode & 0o077, 'unsafe sponsor journal')
            if not info.st_size:
                return phase
        return len(names)

    def inspect(self,tx,row):
        keys = set(row['inputs']) & self.protected
        if not keys:
            require(row['tag']!='TB1EBK01','unapproved sponsor')
            return None
        require(len(keys)==len(row['inputs'])==1 and keys<=self.sources.keys(),'unapproved sponsor change or mixed inputs')
        key, = keys
        require(key not in self.accepted,'reused sponsor input')
        n,i = self.sources[key]
        group = self.groups[n]
        root,terms = group['root'],group['terms']
        entry = group['entries'][i]
        action = action_id(terms['genesis'],entry)
        actions = self.group(n)
        record = actions[action]
        payload = bytes.fromhex(tx['payload'])
        if i==0:
            require(row['tag']=='TB1EBK01' and row['edge']['assignment']==group['owner']
                    and row['edge']['parent']==group['point']['sink']
                    and row['edge']['reserved']==[v['outpoint'] for v in group['entries'][1:]],
                    'sponsor booking does not match group')
            decoded = edge.decode(tx,with_quotes=True)
            require(decoded['cap']==CAP*(len(actions)-1) and decoded['payer']==terms['payer'],
                    'different sponsor consent budget')
            for expected,quote in zip(group['entries'][1:],decoded['quotes'],strict=True):
                purpose,dealer,seat,fee,change,mass,limit = quote
                owner = group['owner'] if purpose==2 else decoded['paidOwner']
                require(expected['assignment']==owner and expected['packet']==booking.consistency(purpose,dealer,seat)[0]
                        and fee==actions[action_id(terms['genesis'],expected)]['fee']
                        and change+fee==FLOAT and limit==CAP, 'different signed fee schedule')
        else:
            require(row['tag']=='TB1VSP03' and group['rounds'] is not None
                    and len(payload)==145+4627 and payload[144]==2, 'unbooked consistency payment')
            purpose,dealer,seat = map(int,entry['packet'].removesuffix('.packet').split('-')[2:])
            require(entry['packet']==booking.consistency(purpose,dealer,seat)[0]
                    and tx['mass']==group['masses'][i-1] and group['rounds'].get(purpose)==payload[8:72].hex()
                    and payload[136:144]==pack('>II',dealer,seat), 'different sponsor duty')
        output, = tx['outputs']
        original = signed_record(tx)
        require(output['scriptPublicKey']=='000076c440'+terms['payer']+'88a6'
                and output['value']==FLOAT-record['fee'] and len(original)==record['width']+64
                and setup.read(root/f'funded-action-{action}.intent',private=True).hex()==record['binding']
                and setup.read(root/f'funded-action-{action}.signed',private=True)==original,
                'different sponsor change or signed original')
        return dict(generation=n,source=key,action=action,fee=record['fee'],signedHash=row['signedHash'],
                    transactionId=row['transactionId'],groupSha256=group['pin'])

    def settle(self,tx,row,child,report=None):
        """Called only after accepted_records has checked all eight direct child receipts."""
        expense = self.inspect(tx,row)
        if expense is None:
            return
        n = expense['generation']
        group = self.groups[n]
        rounds = None
        if row['tag']=='TB1EBK01':
            require(report and report['assignment']==group['owner'] and report['point']==child['sink']
                    and report['generation']==n,'different booking receipt')
            rounds = {2:report['role']['round']}
            if report['paid'] is not None:
                rounds.update({p:report['paid'][name]['round'] for p,name in enumerate(('exec','panel'))})
        change = expense['transactionId']+':0'
        require(change not in self.protected,'recycled sponsor output')
        expense.update(acceptingBlock=child['sink'],acceptingDaa=child['daa'])
        retained(self.directory/f"sponsor-{expense['action']}.json",canonical(expense))
        self.accepted[expense['source']] = expense
        self.protected.add(change)
        if rounds is not None:
            group['rounds'] = rounds
            group['masses'] = [q[5] for q in edge.decode(tx,with_quotes=True)['quotes']]

    def summary(self):
        total = sum(v['fee'] for v in self.accepted.values())
        reserved = sum(row['fee'] for n in self.groups for row in self.group(n).values())
        require(total<=reserved<=46*CAP,'unbalanced sponsor fees')
        return dict(booked=sorted(n for n,g in self.groups.items() if g['rounds'] is not None),
                    accepted=len(self.accepted),paidSompi=total,unspentReservedSompi=reserved-total)


def resident_originals(session, chain, genesis, *, complete):
    """Match each resident payment to its retained reservation, intent and witness.

    A completed ROLE-only replay must account for every resident record. For
    shorter prefixes, later records may exist but cannot replace a missing one.
    """
    import testnet12_tb1_continuous_audit as audit
    from testnet12_tb1_trial_progress import document
    actions = set()
    count = 0
    for i in range(8):
        root = session/f'holder-{i}'
        private_directory(root)
        terms, policy, prefix = audit.mandate(dict(continuation=document(root/setup.FILES[setup.CONTINUE]),
            parent=document(root/setup.FILES[setup.POLICY])),genesis)
        op = terms['operation_policy']
        payments = {row['action']:tid for tid,row in chain.rows.items() if row['bond']==i}
        require(len(payments)==sum(row['bond']==i for row in chain.rows.values()),'duplicate resident action')
        files = set(root.glob('autonomous-reservation-*'))
        require(len(files)<=policy['maximum_actions'] and
                files=={root/f'autonomous-reservation-{op}-{j}' for j in range(len(files))},
                'non-contiguous resident journal')
        expected = set()
        for j in range(len(files)):
            suffix = f'{op}-{j}'
            raw = setup.read(root/f'autonomous-reservation-{suffix}',private=True)
            action = audit.digest(raw[:64].hex())
            stem = 'funded-action-'+action
            require(action not in actions,'shared resident action')
            actions.add(action)
            if not complete and stem not in payments:
                continue
            require(stem in payments,'unaccounted resident payment')
            tid = payments.pop(stem)
            block,tx = chain.transactions[tid]
            intent = root/(stem+'.intent')
            signed = root/(stem+'.signed')
            child_file = root/('tb1-child-'+action)
            pin_file = root/('tb1-source-v1-'+suffix)
            expected.update((intent,signed,child_file,pin_file))
            child = setup.read(child_file,private=True)
            rec = audit.reservation(dict(txid=tid,rawHex=raw.hex(),childHex=child.hex(),
                assignment=child[192:256].hex(),sourcePinHex=setup.read(pin_file,private=True).hex()),prefix)
            original = signed_record(tx)
            require(rec['epoch']==0 and rec['tip'] in chain.by_id
                    and chain.blue(rec['tip'])<chain.blue(block)
                    and terms['not_before_daa']<=rec['daa']<terms['expires_daa']
                    and chain.daa(rec['tip'])<=rec['daa']<=chain.daa(block)
                    and rec['source']==(tx['inputs'][0]['previousOutpoint']['transactionId'],
                                        tx['inputs'][0]['previousOutpoint']['index'])
                    and rec['fee']==chain.rows[tid]['fee'] and rec['amount']==tx['outputs'][0]['value']+rec['fee']
                    and rec['size']==len(original)-64 and setup.read(intent,private=True).hex()==rec['binding']
                    and setup.read(signed,private=True)==original, 'changed resident record or original')
            count += 1
        require(not payments,'missing resident reservation')
        if complete:
            found = {p for pattern in ('funded-action-*.signed','funded-action-*.intent','tb1-source-v1-*','tb1-child-*')
                     for p in root.glob(pattern)}
            require(found==expected,'unmatched resident signature or source pin')
    return count
