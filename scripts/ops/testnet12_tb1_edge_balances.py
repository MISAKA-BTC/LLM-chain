"""Eight-peer private drive. Only confirmed direct children advance spending authority."""
from hashlib import sha256

import testnet12_tb1_continuous_setup as setup
import testnet12_tb1_continuous_audit as audit
from testnet12_mad2_payments import canonical, retained
from testnet12_public_fence_preflight import require, uint
from testnet12_tb1_edge_booking import point
from testnet12_tb1_edge_float import ACTIONS, CAP, FLOAT
from testnet12_tb1_ledger_capture import signed_record
from testnet12_tb1_trial_fleet import PAID_TAGS, TAGS, reviewed


class Journal:
    """Index immutable reservation slots once. Reread the selected record for every use."""
    def __init__(self, root, grant, policy, prefix):
        self.root, self.grant, self.policy, self.prefix = root, grant, policy, prefix
        self.op = grant['operation_policy']
        self.records = {}

    def verify(self, path, tx, fee, width):
        action = audit.digest(path.stem.removeprefix('funded-action-'))
        require(path == self.root/f'funded-action-{action}.signed', 'foreign duty original')
        while action not in self.records:
            index = len(self.records)
            require(index < self.policy['maximum_actions'], 'missing resident reservation')
            suffix = f'{self.op}-{index}'
            file = self.root/('autonomous-reservation-'+suffix)
            raw = setup.read(file,private=True)
            key = audit.digest(raw[:64].hex())
            require(key not in self.records and len(raw)==305,'repeated resident reservation')
            self.records[key] = (file,raw,suffix)
        file,raw,suffix = self.records[action]
        require(setup.read(file,private=True)==raw, 'changed resident reservation')
        child = setup.read(self.root/('tb1-child-'+action),private=True)
        pin = setup.read(self.root/('tb1-source-v1-'+suffix),private=True)
        rec = audit.reservation(dict(rawHex=raw.hex(),childHex=child.hex(),assignment=child[192:256].hex(),
                                     sourcePinHex=pin.hex(),txid=tx['verboseData']['transactionId']),self.prefix)
        require(rec['binding']==setup.read(path.with_suffix('.intent'),private=True).hex()
                and rec['epoch']==0 and self.grant['not_before_daa']<=rec['daa']<self.grant['expires_daa']
                and rec['source']==audit.point(tx['inputs'][0]['previousOutpoint'])
                and rec['action']==action and rec['fee']==fee and rec['size']==width
                and rec['amount']==tx['outputs'][0]['value']+fee, 'different resident reservation terms')
        return rec


class Balances:
    def __init__(self, session, rows, policies, sponsor, directory, journals):
        require(set(journals)==set(range(8)), "missing resident journal")
        self.journals = journals
        self.root, self.sponsor, self.directory = session, sponsor, directory
        self.owners, self.unspent, self.spent = {}, {}, set()
        self.counts, self.fees, self.widths = [0]*8, [0]*8, [0]*8
        self.actions = set()
        self.reserve = 'sourceOwner' in rows[4]['split']
        self.source_key = (rows[4]['split']['transaction']['verboseData']['transactionId']+':26'
                           if self.reserve else None)
        for i in range(8):
            terms = policies[i]
            require(terms['maximum_actions'] == ACTIONS and terms['maximum_fee_per_action_sompi'] == CAP
                    and terms['maximum_total_fees_sompi'] == ACTIONS*CAP
                    and terms['maximum_signed_bytes'] == ACTIONS*(1<<20), 'different resident limits')
            tx = rows[i]['split']['transaction']
            tid = tx['verboseData']['transactionId']
            require(list(map(point,terms['authorized_sources'])) == [f'{tid}:{j}' for j in range(16)],
                    'resident roots do not match the signed split')
            for j,out in enumerate(tx['outputs']):
                key = f'{tid}:{j}'
                amount, script = out['value'], out['scriptPublicKey']
                require(key not in self.unspent and uint(amount) and (key in sponsor.origins) == (j>=16 and not (self.reserve and i==4 and j==26)),
                        'overlapping isolated split')
                if j < 16:
                    require(amount > ACTIONS*CAP and script == '000076c440'+terms['payer']+'88a6',
                            'different resident payer')
                    self.owners[key] = i
                else:
                    require(amount == FLOAT, 'wrong sponsor allocation')
                self.unspent[key] = (amount, script)
        self.initial = sum(v for v,_ in self.unspent.values())
        require(len(self.owners)==128 and len(self.unspent)==174+int(self.reserve) and len(sponsor.origins)==46
                and self.initial==8*10**10-8*CAP-4*652062, 'incomplete isolated balance')

    def inspect(self, tx, row):
        """Called by the hub before permitting a template and again at acceptance."""
        inputs = set(row['inputs'])
        require(self.spent.isdisjoint(inputs), 'spent duty source')
        expense = self.sponsor.inspect(tx,row)
        if expense is not None:
            return dict(row,sponsor=expense)
        if row['tag'] not in TAGS:
            require(row['tag'] in PAID_TAGS | {'WALLET01','MODEL001'} and inputs.isdisjoint(self.unspent),
                    'paid transaction spends a duty source')
            return row
        require(len(row['inputs']) == 1 and inputs <= self.owners.keys(), 'unknown resident fee source')
        key, = inputs
        i = self.owners[key]
        amount, script = self.unspent[key]
        output, = tx['outputs']
        fee = amount - output['value']
        require(uint(output['value']) and output['value'] and script == output['scriptPublicKey']
                and 0 < fee <= CAP, 'different resident fee or change')
        original = signed_record(tx)
        holder = self.root/f'holder-{i}'
        matches = [p for p in holder.glob('funded-action-*.signed')
                   if p.lstat().st_size == len(original) and setup.read(p,private=True)==original]
        require(len(matches)==1 and len(setup.read(matches[0].with_suffix('.intent'),private=True))==64,
                'missing resident signed original or intent')
        width = len(original)-64
        require(self.counts[i]<ACTIONS and self.fees[i]+fee<=ACTIONS*CAP
                and self.widths[i]+width<=ACTIONS*(1<<20), 'resident budget exhausted')
        self.journals[i].verify(matches[0],tx,fee,width)
        return dict(row,bond=i,action=matches[0].stem,fee=fee,width=width)

    def prepare(self, transactions, transaction):
        """Validate a whole batch against one prior state, without consuming any inputs."""
        seen, actions = set(), set()
        fees, counts, widths = self.fees.copy(), self.counts.copy(), self.widths.copy()
        changes = {}
        for tx in transactions:
            row = self.inspect(tx,reviewed(tx,transaction))
            require(seen.isdisjoint(row['inputs']), 'repeated batch input')
            seen.update(row['inputs'])
            if 'bond' not in row and 'sponsor' not in row:
                continue
            source, = row['inputs']
            dest = row['transactionId']+':0'
            output, = tx['outputs']
            amount, script = self.unspent[source]
            if 'bond' in row:
                i = row['bond']
                require(row['action'] not in self.actions | actions, 'reused resident action')
                actions.add(row['action'])
                counts[i] += 1
                fees[i] += row['fee']
                widths[i] += row['width']
                require(counts[i]<=ACTIONS and fees[i]<=ACTIONS*CAP and widths[i]<=ACTIONS*(1<<20),
                        'resident budget exhausted')
                fee = row['fee']
            else:
                fee = row['sponsor']['fee']
            require(dest not in changes and dest not in self.spent and dest not in self.unspent
                    and script==output['scriptPublicKey'] and amount-output['value']==fee,
                    'unbalanced duty change')
            changes[dest] = (source,output['value'],script)
        require(seen.isdisjoint(changes), 'unconfirmed change dependency')
        return changes,actions,counts,fees,widths

    def commit(self, prepared, child):
        changes, actions, counts, fees, widths = prepared
        if not changes:
            return
        owners, coins = self.owners.copy(), self.unspent.copy()
        for dest,(source,value,script) in changes.items():
            if source in owners:
                owners[dest] = owners.pop(source)
            else:
                expense = self.sponsor.accepted[source]
                require(expense['acceptingBlock']==child['sink'] and expense['transactionId']+':0'==dest,
                        'unmatched sponsor change')
            del coins[source]
            coins[dest] = (value,script)
        paid = sum(fees)+sum(e['fee'] for e in self.sponsor.accepted.values())
        require(len(owners)==128 and len(coins)==174+int(self.reserve) and self.initial==sum(v for v,_ in coins.values())+paid,
                'isolated balance mismatch')
        retained(self.directory/('balance-'+child['sink']+'.json'),canonical(dict(
            child=child,changes=changes,counts=counts,fees=fees,widths=widths,paid=paid,
            unspentSha256=sha256(canonical(coins)).hexdigest())))
        self.spent.update(src for src,_,_ in changes.values())
        self.actions.update(actions)
        # Keep the same mapping for paid worker exclusion checks.
        self.owners.clear()
        self.owners.update(owners)
        self.unspent = coins
        self.counts,self.fees,self.widths = counts,fees,widths

    def reconcile(self, fleet, selected):
        """At a quiet child, verify all duty and optional source outputs in bounded RPC calls."""
        require(selected['transactions']==1 and len(set(fleet.ids))==8 and fleet.fleet(synced=True)==selected,
                'need a quiet synchronized child')
        epochs = tuple(fleet.epochs)
        keys = sorted(self.unspent)
        def observe(peer):
            results = []
            for offset in range(0,len(keys),64):
                part = keys[offset:offset+64]
                report = peer.call('getPalwAcceptanceReads',dict(reserveBlocks=[],outpoints=part))
                require(report['available'] is True and report['sink']==selected['sink']
                        and report['virtualDaa']==selected['virtual']
                        and [item['outpoint'] for item in report['outpoints']]==part, 'changed balance read')
                for item in report['outpoints']:
                    require(item['present'] is True and item['isCoinbase'] is False and uint(item['amount'])
                            and 0 < item['blockDaaScore'] <= selected['virtual']
                            and (item['amount'],format(item['scriptVersion'],'04x')+item['scriptHex'])
                            == self.unspent[item['outpoint']], 'missing or different duty change')
                results.extend(report['outpoints'])
            return sha256(canonical(results)).hexdigest()
        hashes = fleet._all(observe)
        require(len(hashes)==8 and len(set(hashes))==1 and fleet.fleet(synced=True)==selected
                and epochs==tuple(fleet.epochs), 'different duty observations')
        retained(self.directory/('reconciled-'+selected['sink']+'.json'),canonical(dict(
            selected=selected,peers=fleet.ids,epochs=epochs,observations=hashes,
            unspentSha256=sha256(canonical(self.unspent)).hexdigest())))
