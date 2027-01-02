"""Strict private-only admission checks, with one persistent intent per operation."""
from pathlib import Path
from copy import deepcopy
import testnet12_tb1_paired_model as orig
import testnet12_tb1_paired_wallet as wallet
m,g,f,need=orig.m,orig.g,orig.f,orig.check
READ={'prepare-devnet-genesis-binding','review-mad2-enrollment','review-mad2-service-bonds','review-paid-model'}
SIGN={
 'binding':('binding','submit-object',['modelBinding'],'owner0'),
 'consent':('enroll','fund-mad2-service-bonds',['committeeBondConsent'],None),
 'enroll':('enroll','fund-mad2-enrollment',['committeeEnrollment'],None),
 'proposal':('proposal','prepare-mad2-model-proposal',list(g.GROUPS['proposal']),None),
 'quorum':('vote','prepare-mad2-model-quorum',['quorumCarrier'],None),
 'assign':('capital','assign-capital',['owner0'],'owner0'),
 'capital':('capital','fund-capital-assignment',['capitalAssignmentCarrier'],None)}
for i in range(4):
    SIGN[f'owner{i+4}']=('enroll','sign-mad2-service-bond',[f'owner{i+4}'],None)
    SIGN[f'vote{i}']=('vote','sign-mad2-model-vote',[f'ballot{i}'],None)

def local_command(args,root):
    blocked={'--yes','--submit','--network','--rpc','--allow-duplicate','--key-file'}
    return (len(args)>=2 and all(type(arg) is str and arg not in blocked
            and not (arg.startswith('--') and '=' in arg) for arg in args)
            and all(not a.startswith('/') or (Path(a).resolve()==Path(a) and Path(a).is_relative_to(root)) for a in args))


class Review:
    def __init__(self,prep,inv,w):
        self.p,self.inv,self.w=prep,inv,w
        self.last=self.supplier=None
        self.original=orig.Originals(prep,plan=inv.admission,plan_pin=inv.admission_pin,
                          invoke=self.invoke,key_stdin=self.key,approve=self.approve,review=self.review)
    def guard(self):
        self.w._guard()
        need(self.w is self.p.cli and self.w.drive is self.p.drive and self.p.watch is self.w.watch
             and self.p.drive.fleet.fleet(synced=True)==self.point, 'different supervised CLI')
        need(self.w.phase=='FINISHED' and self.p.check() and self.p.rounds.point==self.point
             and self.p.capture.fleet is self.w.drive.fleet,'changed wallet or selected point')
    def prepare(self,stage,point,report_pin):
        self.point=deepcopy(point)
        self.stage=stage
        self.directory=self.p.model_dir/(stage+'.cli')
        self.guard()
        return self.original.model_original(stage,point,report_pin)
    def check(self,request):
        self.guard()
        need(request['version']==1 and request['genesis']==self.original.session.native['genesis']
             and request['sourceCommit']==self.original.session.native['build']['sourceCommit'] and request['reportPin']==self.p.report_pin
             and request['planPin']==self.inv.admission_pin==f.pin(self.inv.admission)
             and request['stage']==self.stage and request['point']==self.point
             and request['directory']==str(self.directory)
             and request['coins']=={k:self.p.market.coins[k] for k in g.GROUPS[self.stage]},
             'admission scope changed')
        for name,pin in request['files'].items():
            path=self.directory/name
            need(path.resolve(strict=True)==path and path.is_relative_to(self.directory)
                 and m.hash_bytes(orig.read(path))==pin,'changed admission input')
    def approve(self,request):
        self.check(request)
        step=request['step']
        prefix=self.original.prefix
        argv=request['argv']
        need(self.last is None and argv[:len(prefix)]==prefix and prefix[:2]==['--network','devnet-1']
             and prefix[3].startswith('127.0.0.1:') and SIGN[step]==(self.stage,argv[len(prefix)+1],
             request['roles'],request['stdinRole']) and
             m.decode(orig.read(self.directory/(step+'.request.json')))==request,'wrong signer request')
        tail=argv[len(prefix):]
        group='palw' if step=='binding' else 'bond' if step in ('assign','capital') else 'mining'
        need(local_command(tail,self.original.root) and tail[0]==group,'wrong command or nonlocal arguments')
        if step in ('assign','capital'):
            session = self.original.session
            expected = g.continuity_targets(session.native, session.amount)
            path=self.directory/'continuity.json'
            need(m.same(m.decode(orig.read(path)),expected),'wrong private continuity target')
            if step=='assign':
                need(all(tail.count(flag)==1 and tail[tail.index(flag)+1] == value
                         for flag,value in (('--class-id',g.SMOL),('--amount-sompi',str(session.amount)),('--bond',session.bond)))
                     and tail.count('--continuity')==1 and tail[tail.index('--continuity')+1]==str(path),
                     'unreviewed continuity path')
            else:
                need(m.same(m.decode(orig.read(self.directory/'terms.json'))['continuity'],expected),
                     'capital continuity changed')
        if step.startswith('vote'):
            i=int(step[-1])
            need(i in self.inv.admission['voteSlots'] and tail[tail.index('--directory')+1]==self.inv.admission['ballotDirectories'][i]
                 and tail[tail.index('--slot')+1]==str(i) and tail[tail.index('--decision')+1]=='yes'
                 and tail[tail.index('--model')+1]==g.SMOL,'wrong vote')
        if step.startswith('owner'):
            i=int(step[-1])
            need(tail[tail.index('--owner-seed')+1]==str(orig.consent_owner(self.original.root,self.original.session.native,i)),
                 'wrong consent owner')
        orig.save(self.directory/(step+'.authorized.json'),f.encoded(dict(request=f.pin(request))))
        self.last=deepcopy(request)
        return True
    def key(self,role):
        need(self.supplier is None and self.last and self.last['stdinRole']==role=='owner0','wrong stdin owner')
        called=False
        def secret():
            nonlocal called
            need(not called and self.last is None and self.supplier is None, 'reused or early owner input')
            called=True
            self.guard()
            path=self.original.root/'node-1/keys/bond-0-owner.seed'
            seed=orig.read(path)
            need(len(seed)==32,'invalid seed')
            import mac_paid_devnet_genesis as k
            need(k._derive_public_key(k.check_genesis_openssl(),seed)==self.inv.public[str(path)],'owner changed')
            return bytearray(seed.hex()+'\n','ascii')
        self.supplier=secret
        return secret
    def invoke(self,argv,*,cwd,stage,signing,stdin=None):
        self.guard()
        prefix=self.original.prefix
        need(cwd==self.directory and stage==self.stage and argv[:len(prefix)]==prefix
             and type(signing) is bool and prefix[:2]==['--network','devnet-1']
             and local_command(argv[len(prefix):],self.original.root),
             'wrong model invocation')
        if signing:
            self.check(self.last)
            need(stdin is self.supplier and argv==self.last['argv'] and (stdin is None)==(self.last['stdinRole'] is None),'changed signer')
            self.last=self.supplier=None
        else:
            need(self.last is None and stdin is None and argv[len(prefix)]=='mining' and argv[len(prefix)+1] in READ,'unexpected unsigned command')
        return wallet._execute(self.original.root,self.w.cli,argv,cwd,self.guard,stdin,original=True)
    def review(self,scope,*,packet,receipt,terms):
        self.check(scope)
        stage=self.stage
        reply=m.decode(receipt)
        if stage=='binding':
            parts=dict(packet)
            txs=m.binding(self.original.session.native,self.p.market.coins['modelBinding'],self.point,packet,reply)
        else:
            parts={'signed-stage.json':packet}
            txs=m.decode(packet)['transactions']
        parts['receipt.json']=receipt
        need(all(orig.read(self.directory/('journal' if stage=='binding' and k!='receipt.json' else '.')/k)==v
                 for k,v in parts.items()),'replaced transaction files')
        rows={r:m.validate_tx(tx,self.p.market.coins[r],r) for r,tx in zip(g.GROUPS[stage],txs,strict=True)}
        review={k:scope[k] for k in ('version','sourceCommit','genesis','stage','point','reportPin')}
        review.update(files=m.scope_digest(parts),terms=terms,rows=rows)
        return review,f.pin(review)
    def consume(self,doc):
        self.guard()
        stage=self.stage
        review=self.p.market.retained(stage,doc['review'])
        ids={v['transactionId']:v['signedHash'] for v in review['rows'].values()}
        need(review['point']==self.point and doc==dict(version=1,genesis=review['genesis'],block=self.point['sink'],
             stage=stage,review=f.pin(review),funding=self.p.report_pin,ids=ids),'unreviewed model dispatch')
        orig.save(self.directory/'dispatch-consumed.json',f.encoded(doc))
        return True
