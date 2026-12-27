"""Three original votes, G1 recovery and four bindings on the selected private chain."""
from hashlib import blake2b
import os
import struct

from paid_devnet_resume import read_view
from testnet12_mad2_payments import retained, private_directory
from testnet12_public_fence_preflight import require
from testnet12_tb1_paired_admission import (bond_path, canonical, carrier, digest, document, holders,
                                           issue_once, local, read, selected, setup, sponsor_public)

tb = holders.tb


def binding_payload(raw, native, assignment, seat, member, material):
    require(raw[:8]==b'TB1KEY02' and raw[72:136].hex()==assignment
            and raw[136:200].hex()==member['operator'] and raw[200:264].hex()==native['premineTxid']
            and raw[264:269]==struct.pack('<IB',member['index'],seat)
            and raw[269:269+holders.KEY_WIDTH].hex()==material['signingKeyHex']
            and raw[269+holders.KEY_WIDTH:269+holders.KEY_WIDTH+192].hex()
            == ''.join(channel['commitment'] for channel in material['channels']), 'wrong KEY binding')


def funded_tx(packet, result, payment, row, genesis, fee):
    tx, = packet['transactions']
    src, = tx['inputs']
    dst, = tx['outputs']
    require(packet['genesis']==genesis and packet['pinned_block']==row['sink']
            and packet['source_parent']==row['parent'] and tx['subnetworkId']=='4b'+'00'*19
            and src['previousOutpoint']==result['fundingOutpoint']==payment['point']
            and dst['scriptPublicKey']==payment['output']['scriptPublicKey']
            and tb.uint(result['feeSompi'])==payment['output']['value']-tb.uint(dst['value'])==fee
            and 0 < fee <= payment['fee_cap'] and carrier.transaction_hash(tx,identifier=True)==result['transactionId'],
            'different G1 funding packet')
    return tx


class Recovery:
    def __init__(self, session, preview):
        s = session
        self.s,self.preview = s,preview
        self.out = s.root/'initial'
        self.genesis = s.native['genesis']
        self.origin = s.wire[holders.PLAN_START:holders.PLAN_START+holders.PLAN_LEN]
        self.materials = {c['bond']:c['material'] for c in s.plan['candidates']}
        commitments = tb.paid_devnet_successor_key_bindings(s.seats,[self.materials[c['index']] for c in s.seats],
                                                             self.genesis)
        start, = struct.unpack_from('<Q',self.origin,64+4*holders.KEY_WIDTH+48)
        base = tb.body_for(s.plan['proposal'],start,genesis=self.genesis,predecessor=s.native['predecessorPlan'])
        self.body = base + b''.join(bytes.fromhex(m['keyCommitment']) for m in commitments)
        self.authority = tb.hash_bytes(tb.KEY_BOUND_RECOVERY_CONTEXT,self.body).hex()
        self.assignment = tb.hash_bytes(tb.COMMON_RECOVERY_CONTEXT,base).hex()
        require(len(self.body)==1708 and self.authority==preview['native']['assignment']
                and s.row['sink']==preview['selected'] and len(s.receipts)==4, 'changed initial assignment')
        for i in range(8):
            terms = document(s.root/f'holder-{i}'/setup.FILES[setup.DUTY])['terms']
            require(terms['initial_authority']==self.authority and terms['initial_assignment']==self.assignment
                    and terms['maximum_successor_generations']==6, 'different initial duty')
        self.openssl = local.genesis.check_genesis_openssl()
        self.voters = [s.root/f'node-{i+1}/keys/predecessor.seed' for i in range(4)]
        for i,path in enumerate(self.voters):
            require(sponsor_public(path)==self.origin[64+i*holders.KEY_WIDTH:64+(i+1)*holders.KEY_WIDTH],
                    'wrong predecessor voter')
        self.pay = holders.initial_payments(s.wire,s.native,s.original,s.seats,s.held,**s.caps)
        require(canonical(self.pay)==canonical(s.reserved['payments']), 'changed initial payment inputs')
        self.owners = {}
        for name,item in self.pay.items():
            i = item['point']['index']-41
            path = s.root/'node-1/keys/treasury.seed' if i==-1 else bond_path(s.root,i,'owner')
            script = '000076c440'+blake2b(sponsor_public(path),key=b'kaspa-pq-v2/address/mldsa87').hexdigest()+'88a6'
            require(script==item['output']['scriptPublicKey'],'different initial fee owner')
            self.owners[name] = path

    def check_splits(self,ctrl):
        s = self.s
        for peer in ctrl.peers:
            for key,rec in s.receipts.items():
                block = peer.call('getBlock',dict(hash=rec['inclusionBlock'],includeTransactions=True))['block']
                signed = carrier.transaction_hash(rec['transaction'])
                require(carrier.verify_body(block,rec['inclusionBlock'],rec['transactionId'],signed),
                        'different split body')
                proof = carrier.receipt(peer,block['verboseData']['selectedParentHash'],s.row['sink'],
                                        rec['transactionId'],signed)
                require(proof['parent']==rec['inclusionBlock'] and proof['sources']==[rec['inclusionBlock']]
                        and proof['acceptingBlock']==s.children[key]['header']['hash']
                        and proof['acceptingDaa']==rec['acceptingDaa'], 'changed selected split')
        self.verify(ctrl,0,'recovery')

    def verify(self,ctrl,n,stage=None):
        s = self.s
        source = None
        if stage:
            source, = [coin for coin in s.original if coin['outpoint']==self.pay[stage]['point']]
        entries,amounts = s.balances(ctrl,source)
        require(len(entries)==81+n and s.row['blue']==290+2*n,'unexpected initial payment sequence')
        views = [read_view(peer,'tb1-committee',self.origin.hex()) for peer in ctrl.peers]
        view = views[0]
        require(views.count(view)==4 and view['network']=='devnet-1' and view['selectedTip']==s.row['sink']
                and ctrl.fleet(synced=True)==s.row,'changed initial committee')
        if n==0:
            require(view['initialRecovery']['state']==view['bootstrapPreparation']['state']=='absent'
                    and s.row['sink']==self.preview['selected'],'prior recovery')
        else:
            gen = view['currentGeneration']
            require(view['initialRecovery']['state']=='authorized' and gen['generation']==1
                    and gen['assignment']==self.assignment and gen['authority']==self.authority
                    and gen['keysRegistered']==n-1,'changed selected generation')
        return dict(view=view,entries=entries,amounts=amounts)

    def check_preview(self,ctrl):
        self.verify(ctrl,0,'recovery')
        require(canonical(self.s.preview(ctrl))==canonical(self.preview),'changed native recovery preview')
        self.verify(ctrl,0,'recovery')

    def run(self,i,action,*args):
        return self.s.cli(i,'--output','json','mining',action,*args)

    def intent(self,name,**fields):
        issue_once(self.out/(name+'-intent.json'),dict(genesis=self.genesis,authority=self.authority,
                                                      point=self.s.row['sink'],**fields))

    def certificate(self,ctrl):
        proposal = self.out/'proposal'
        retained(proposal,tb.review_packet(self.body,self.origin,b''))
        votes = {}
        for i in range(3):
            self.verify(ctrl,0,'recovery')
            home = self.out/f'original-{i}'
            home.mkdir(mode=0o700)
            private_directory(home)
            dest = home/'signing.seed'
            with os.fdopen(os.open(self.voters[i],os.O_RDONLY|os.O_NOFOLLOW),'rb') as f:
                seed = f.read(33)
            require(len(seed)==32 and local.genesis._derive_public_key(self.openssl,seed)
                    == self.origin[64+i*holders.KEY_WIDTH:64+(i+1)*holders.KEY_WIDTH], 'changed vote owner')
            retained(dest,seed)
            sig = self.out/f'original-{i}.sig'
            self.intent(f'original-{i}',seat=i,proposalSha=digest(proposal))
            result = self.run(i,'authorize-tb1-recovery','--local-rpc-port',str(self.s.cfg['ports'][i][2]),
                              '--custody',home,'--review-packet',proposal,'--approved-assignment',self.authority,
                              '--seat',str(i),'--output-signature',sig)
            require(result['assignment']==self.authority and result['seat']==i
                    and read(home/'testnet12-rebootstrap-authorization-generation-1',private=True)==self.body,
                    'different predecessor vote')
            votes[i] = read(sig,private=True)
            tb.verified_votes(self.body,self.origin,votes,b'',self.authority,self.openssl)
        cert = tb.assemble(self.body,self.origin,votes,b'',self.authority,self.openssl,quorum_only=True)
        retained(self.out/'cert',cert)
        self.check_preview(ctrl)
        return cert

    def stage(self,ctrl,n,name):
        s,row = self.s,self.s.row
        self.verify(ctrl,n,name)
        funding = self.out/(name+'-funding.json')
        issue_once(funding,dict(self.pay[name],payer_seed=str(self.owners[name])))
        path = self.out/(name+'.packet')
        require(not os.path.lexists(path),'prior G1 packet')
        if n==0:
            cert = self.certificate(ctrl)
            self.intent(name,fee=self.pay[name],certificateSha=digest(self.out/'cert'))
            result = self.run(0,'fund-tb1-recovery','--pinned-block',row['sink'],'--local-rpc-port',
                              str(s.cfg['ports'][0][2]),'--approved-assignment',self.authority,
                              '--certificate',self.out/'cert','--funding',funding,'--output-packet',path)
        else:
            seat = n-1
            member = s.seats[seat]
            i = member['index']
            home = s.root/f'holder-{i}'
            require(i<4 and name==f'bond-{i}' and not any(home.glob('funded-tb1-key-*')), 'prior binding')
            self.intent(name,seat=seat,bond=i,fee=self.pay[name])
            result = self.run(i,'bind-tb1-keys','--pinned-block',row['sink'],'--assignment',self.assignment,
                              '--seat',str(seat),'--owner-seed',bond_path(s.root,i,'owner'),'--custody',home,
                              '--funding',funding,'--output-packet',path)
        issue_once(self.out/(name+'-funded.json'),result)
        tx = funded_tx(document(path),result,self.pay[name],row,self.genesis,554025 if n==0 else 652062)
        raw = bytes.fromhex(tx['payload'])
        if n==0:
            require(result['assignment']==self.authority and result['pinnedBlock']==row['sink']
                    and result['sourceParent']==row['parent'] and raw==cert,'wrong recovery certificate')
        else:
            require(result['assignment']==self.assignment and result['seat']==seat and result['point']==row['parent']
                    and result['transactions']==[tx], 'wrong registered binding')
            binding_payload(raw,s.native,self.assignment,seat,member,self.materials[i])
        self.verify(ctrl,n,name)
        s.pins[path] = digest(path)
        require(document(path)['transactions']==[tx],'changed packet before submission')
        self.intent(name+'-submit',txid=result['transactionId'],feeSompi=result['feeSompi'],packetSha=s.pins[path])
        sent = self.run(0,'submit-paid-hex64','--packet',path)
        issue_once(self.out/(name+'-sent.json'),sent)
        require(sent['transactionIds']==[result['transactionId']],'different submitted payment')
        s.row,s.receipts[name],s.children[name],proof = selected(ctrl,row,tx,s.check)
        issue_once(self.out/(name+'-receipt.json'),dict(receipt=s.receipts[name],child=s.children[name],accepted=proof))
        issue_once(self.out/(name+'-audited.json'),self.verify(ctrl,n+1))

    def execute(self,ctrl):
        self.check_preview(ctrl)
        self.out.mkdir(mode=0o700)
        private_directory(self.out)
        issue_once(self.out/'review.json',self.preview)
        for n,stage in enumerate(['recovery']+[f"bond-{m['index']}" for m in self.s.seats]):
            self.stage(ctrl,n,stage)
        issue_once(self.out/'submitted-and-confirmed.json',dict(history=self.s.history,row=self.s.row))
