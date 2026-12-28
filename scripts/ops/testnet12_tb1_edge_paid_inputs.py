"""Isolated 49-output paid funding review. Returns unsigned requests only."""
from hashlib import sha256, blake2b
import json
import testnet12_tb1_edge_treasury as treasury
from testnet12_tb1_continuous_audit import Selected,digest,json_bytes,tb
from testnet12_selected_carrier import transaction_hash,verify_body,chained,raw,number
from testnet12_mad2_room import mass
from testnet12_public_fence_preflight import require

CAP=treasury.SPLIT_CAP
SYMBOLS='qpzry9x8gf2tvdw0s3jn54khce6mua7l'
MAX=(1<<64)-1
SAFE=dict(signingAuthorized=False,submissionAuthorized=False,resendAuthorized=False)
point=treasury.pos


def encoded(record,sort=True):
    return json.dumps(record,ensure_ascii=False,sort_keys=sort,separators=(',',':'),allow_nan=False).encode()


def pin(record):
    return sha256(encoded(record)).hexdigest()


def jd(record,sort=True):
    data=encoded(record,sort)
    return blake2b(b'MISAKA/local-signing-journal/v1'+len(data).to_bytes(8,'big')+data).hexdigest()


def script(address):
    require(type(address) is str and address.startswith('misakadev:') and len(address)==122,'devnet address required')
    words=[SYMBOLS.index(c) for c in address[10:]]
    check=1
    for value in [ord(c)&31 for c in 'misakadev']+[0]+words:
        top=check>>35
        check=(check&0x07ffffffff)<<5 ^ value
        for i,mask in enumerate((0x98f2bc8e61,0x79b76d99e2,0xf33e5fb3c4,0xae2eabe2a8,0x1e4f43e470)):
            if top&(1<<i):
                check^=mask
    data=sum(w<<(5*i) for i,w in enumerate(reversed(words[:-8]))).to_bytes(65,'big')
    require(check==1 and data[0]==2 and any(data[1:]),'bad devnet checksum or address type')
    return '000076c440'+data[1:].hex()+'88a6'


def prepare(manifest,plan,original,rc,peers,model_rows,worker_rows,owners,source_commit):
    """Use the same private profile, treasury address and accepting child as change_root."""
    root=treasury.change_root(manifest,plan,original,rc)
    meta=plan['installed']
    ident={k:meta[k] for k in ('network','genesis','consensusParamsId','consensusScheduleId')}
    require(meta['build']['sourceCommit']==source_commit and sha256(manifest).hexdigest()==meta['manifestSha256'],
            'different integrated source or genesis manifest')
    ident['sourceCommit']=source_commit
    child=rc['recovery']['child']['header']
    rows={u['outpoint']['index']:u for u in original}
    require(script(rows[41]['address'])==rows[41]['utxoEntry']['scriptPublicKey'],'binding owner mismatch')
    last=next(c['split'] for c in plan['candidates'] if c['bond']==7)
    require(last['virtualDaa']==plan['virtualDaa'],'different funding cut')
    cut=dict(sink=last['selected'],virtual=last['virtualDaa'])
    built=build(ident,child,peers,rows[40]['address'],root,model_rows,worker_rows,owners,cut)
    built.update(manifestSha256=meta['manifestSha256'])
    return built


def protected_roots(protected,change_txid):
    groups={}
    for tid,i in protected:
        groups.setdefault(digest(tid),set()).add(tb.uint(i))
    require(sorted(map(len,groups.values()))==[16]*4+[26]*2+[29]*2 and all(g==set(range(len(g))) for g in groups.values())
            and change_txid not in groups,'wrong protected roots')


def build(identity, anchor, peers, treasury_address, root, model_rows, worker_rows, owners, cut):
    """root comes from treasury.change_root. Review and independently retain pin(result)."""
    tb.fields(identity,'network genesis consensusParamsId consensusScheduleId sourceCommit')
    require(identity['network']=='devnet-1' and digest(identity['genesis'])!=tb.GENESIS
            and digest(identity['sourceCommit'],40),'different network or source')
    for k in ['consensusParamsId','consensusScheduleId']:
        digest(identity[k],64)
    require(len(peers)==len(set(peers))==8 and all(type(p) is str and p for p in peers),'wrong peer set')
    change,protected,owner0=root
    plan=treasury.unsigned_chain(change,protected,owner0,model_rows,worker_rows,owners)
    coin=change['utxoEntry']
    require(script(treasury_address)==coin['scriptPublicKey'] and tb.uint(coin['amount'])>0
            and tb.uint(coin['blockDaaScore'])>0,'wrong recovery change')
    for r in plan['requirements']:
        script(r['address'])
        if r['stage']=='committeeEnrollment':
            require(r['address']==treasury_address,'enrollment requires the manifest treasury')
    protected_roots(protected,change['outpoint']['transactionId'])
    require(tb.uint(anchor['daaScore'])==coin['blockDaaScore'],'different recovery DAA')
    require(digest(cut['sink']) and tb.uint(cut['virtual'])>=anchor['daaScore'],'wrong funding cut')
    return dict(identity=identity,cut=cut,anchor=digest(anchor['hash']),peers=list(peers),payer=treasury_address,
                recoveryAcceptedRoot=digest(anchor['acceptedIdMerkleRoot']),
                root=change,protected=sorted(protected),chain=plan)


def out(tid,i):
    return dict(transactionId=tid,index=i)


def coin(tid,i,amount,addr,daa):
    return dict(address=addr,outpoint=out(tid,i),utxoEntry=dict(amount=amount,blockDaaScore=daa,
                isCoinbase=False,scriptPublicKey=script(addr)))


def terms(p,row,source):
    amount=row['allocationTargetSompi']
    tid,i=point(source['outpoint'])
    amount_text=f'{amount//10**8}.{amount%10**8:08d}'
    token=f'{tid}:{i}'
    tag=f'{p["identity"]["genesis"]}/{tid}-{i}'
    return dict(label=row['label'],journalId=tag,amount=amount_text,outpoint=token,
                quoteArgs=['wallet','quote-send','--from',p['payer'],'--to',row['address'],
                           '--amount',amount_text,'--outpoint',token,'--maximum-fee-sompi',str(CAP),
                           '--out',tag+'/quote.json'],
                walletFields=dict(to=row['address'],amount=amount_text,outpoint=token,
                                  quote=tag+'/quote.json',signingJournal=tag+'/native'))


def check_quote(p,row,source,q):
    tb.fields(q,'version purpose genesis consensusParamsId consensusScheduleId checkpoint virtualDaaScore from to '
              'amountSompi exactOutpoint maximumFeeSompi coinbaseOnly inputs feeSompi changeSompi '
              'computeMass transientMass storageMass maxBlockMass')
    ident=p['identity']
    require(all(q[k]==ident[k] for k in ('genesis','consensusParamsId','consensusScheduleId'))
            and tb.uint(q['version'])==1 and q['purpose']=='ordinary-wallet-unsigned-send'
            and q['coinbaseOnly'] is False and q['from']==p['payer'] and q['to']==row['address']
            and digest(q['checkpoint']) and tb.uint(q['virtualDaaScore'])>=source['utxoEntry']['blockDaaScore']
            and encoded(q['exactOutpoint'])==encoded(source['outpoint'])
            and encoded(q['inputs'])==encoded([{k:source[k] for k in ('outpoint','utxoEntry')}])
            and tb.uint(q['amountSompi'])==row['allocationTargetSompi'] and tb.uint(q['maximumFeeSompi'])==CAP
            and 0<tb.uint(q['feeSompi'])<=CAP and 0<tb.uint(q['changeSompi'])
            and source['utxoEntry']['amount']==q['amountSompi']+q['feeSompi']+q['changeSompi'],
            'wrong quote, identity, input or accounting')
    limits=[tb.uint(q[k]) for k in ('computeMass','transientMass','storageMass')]
    # KIP-0009, p(input)=2, sum p(outputs)=4, arithmetic branch.
    c=10**12
    storage=max(0,4*c//q['amountSompi']+4*c//q['changeSompi']-2*(c//(source['utxoEntry']['amount']//2)))
    require(storage==limits[2] and max(limits)<=480000 and tb.uint(q['maxBlockMass'])==500000 and min(limits[:2])>0
            and q['feeSompi']==max(250000,limits[0]*10+limits[0]*10//4),'wallet fee or mass differs')
    size_only=dict(inputs=[dict(signatureScript='00'*7226,sigOpCount=1)],mass=limits[2],payload='',
                   outputs=[dict(scriptPublicKey=script(q[k])) for k in ('to','from')])
    require(tuple(limits)==mass(size_only),'native shape differs')


def packet_bytes(tx):
    """Borsh Transaction, matching send_quote/journal.rs and the two-output wallet shape."""
    def vec(b):
        return number(len(b),4)+b
    entry,=tx['inputs']
    dest,change=tx['outputs']
    point_=entry['previousOutpoint']
    def output(o):
        s=raw(o['scriptPublicKey'])
        return number(o['value'])+s[:2][::-1]+vec(s[2:])
    return (number(tx['version'],2)+number(1,4)+raw(point_['transactionId'],64)+number(point_['index'],4)
            +vec(raw(entry['signatureScript']))+number(entry['sequence'])+number(entry['sigOpCount'],1)
            +number(2,4)+output(dest)+output(change)+number(tx['lockTime'])+raw(tx['subnetworkId'],20)
            +number(tx['gas'])+vec(raw(tx['payload']))+number(tx['mass'])+raw(transaction_hash(tx,identifier=True),64))


HANDOFF = ("destination.json", "dispatch.json", "ack.json")


def quote_binding(q):
    # Rust hashes the typed Quote in serde declaration order. Stored JSON
    # snapshots sort object keys, including the nested RPC UTXO and outpoint.
    fields = ("version purpose genesis consensusParamsId consensusScheduleId checkpoint virtualDaaScore "
              "from to amountSompi exactOutpoint maximumFeeSompi coinbaseOnly inputs feeSompi changeSompi "
              "computeMass transientMass storageMass maxBlockMass")
    typed = {k:q[k] for k in fields.split()}
    typed["exactOutpoint"] = out(*point(q["exactOutpoint"]))
    entry, = q["inputs"]
    values = {k:entry["utxoEntry"][k] for k in ("amount", "scriptPublicKey", "blockDaaScore", "isCoinbase")}
    typed["inputs"] = [dict(outpoint=out(*point(entry["outpoint"])), utxoEntry=values)]
    require(encoded(typed) == encoded(q), "unexpected typed wallet quote fields")
    return jd(typed, False)


def check_delivery(q, journal, body, *, endpoint=None, header=None):
    target = journal["destination.json"]
    url = target["endpoint"] if endpoint is None else jd(["service-wrpc-v1", endpoint])
    root = target["headerCommitment"] if header is None else header["palwStateRoot"]
    require(digest(root) == root and digest(url) == url and (header is None or header["hash"] == q["checkpoint"]),
            "invalid delivery endpoint or checkpoint")
    destination = dict(version=1, purpose="ordinary-wallet-send-v1", subject=journal["scope.json"]["binding"],
                       genesis=q["genesis"], parameters=q["consensusParamsId"], schedule=q["consensusScheduleId"],
                       endpoint=url, parent=q["checkpoint"], headerCommitment=root, nativePostState=None, importEpoch=0)
    record = dict(destination=destination, binding=quote_binding(q),
                  signedPacket=jd(["ordinary-wallet-send-v1", list(body)]), attempt=1, remaining=0)
    require(encoded(target) == encoded(destination) and encoded(journal["dispatch.json"]) == encoded(record)
            and encoded(journal["ack.json"]) == encoded(record), "different wallet delivery or acknowledgement")


def check_reply(q, journal, tid, reply):
    known = reply["alreadyInMempool"]
    expected = {k:q[k] for k in ("from","to","amountSompi","feeSompi","changeSompi")}
    expected.update(ok=True, dryRun=False, inputs=1, txid=tid, alreadyInMempool=known)
    if "ack.json" in journal:
        expected.update(operationId=journal["scope.json"]["binding"], defaultAmount=False,
                        submission="rpc-acknowledged", selectedAcceptance=None)
    require(type(known) is bool and encoded(reply) == encoded(expected), "wrong CLI receipt")


def wallet_packet(q,journal):
    # No output means reconciliation only. A missing intent cannot be paired with completed bytes.
    names=('scope.json','wallet-send.intent.json','wallet-send.completed.json')
    delivered = set(journal) == set(names + HANDOFF)
    require(delivered or set(journal)==set(names[:len(journal)]), 'journal gap or unknown entry')
    pt=q['exactOutpoint']
    scope=jd(['ordinary-wallet-send-v1',q['genesis'],out(*point(pt))],False)
    if names[0] in journal:
        require(encoded(journal[names[0]])==encoded(dict(version=1,binding=scope)),'wrong native scope')
    intent=dict(version=1,binding=scope,request=json_bytes(encoded(q)))
    if names[1] in journal:
        require(encoded(journal[names[1]])==encoded(intent),'native intent differs')
    if names[2] not in journal:
        return None
    done=journal[names[2]]
    payload=done['payload']
    tb.fields(payload,'nativeTransactionHex transactionId')
    require(encoded(done)==encoded(dict(version=1,binding=scope,request=jd(intent,False),
            payload=payload,payload_digest=jd(payload))),'wrong request or payload digest')
    tid=digest(payload['transactionId'])
    body=raw(payload['nativeTransactionHex'])
    # 2-byte version, 4-byte vector count, 68-byte outpoint and 4-byte script length.
    # The signature bytes are opaque. Recreate every other byte before accepting even a pending packet.
    require(len(body)<=65536 and len(body[78:78+7226])==7226,'wrong retained length')
    tx=dict(version=0,inputs=[dict(previousOutpoint=pt,signatureScript=body[78:78+7226].hex(),
                sequence=MAX,sigOpCount=1)],subnetworkId='00'*20,gas=0,lockTime=0,payload='',mass=q['storageMass'],
            outputs=[dict(value=q['amountSompi'],scriptPublicKey=script(q['to'])),
                     dict(value=q['changeSompi'],scriptPublicKey=script(q['from']))])
    require(transaction_hash(tx,identifier=True)==tid and packet_bytes(tx)==body,'wrong retained bytes or cached ID')
    if delivered:
        check_delivery(q, journal, body)
    return tid,body


def selected(history,anchor):
    chain=Selected(history)
    blocks=list(chain.blocks.values())
    groups=history['acceptedTransactionIds']
    require(blocks[0]['header']['hash']==anchor and len(groups)+1==len(blocks),'wrong start or acceptance count')
    for i,block in enumerate(blocks):
        h,meta=block['header'],block['verboseData']
        txs=block['transactions']
        require(txs and txs[0]['subnetworkId']=='01'+'00'*19
                and meta['transactionIds']==[tx['verboseData']['transactionId'] for tx in txs]
                and verify_body(block,h['hash'],meta['transactionIds'][0],txs[0]['verboseData']['hash']),'body mismatch')
        if i:
            parent=blocks[i-1]['header']
            group=groups[i-1]
            require(group['acceptingBlockHash']==h['hash']
                    and chained(parent['acceptedIdMerkleRoot'],group['acceptedTransactionIds'])==h['acceptedIdMerkleRoot'],
                    'broken accepted ID root')
    return chain


def inspect_record(p,row,source,record,chain,after,virtual):
    t=terms(p,row,source)
    q=record['quote']
    require(record['journalId']==t['journalId'] and record['label']==t['label']
            and record['planSha256']==pin(p) and record['quoteSha256']==pin(q),
            'wrong journal, quote or label')
    check_quote(p,row,source,q)
    cp=q['checkpoint']
    require(chain.blue(p['cut']['sink'])<=chain.blue(cp) and p['cut']['virtual']<=q['virtualDaaScore'] and chain.blue(after)<=chain.blue(cp) and chain.daa(cp)<=q['virtualDaaScore']<=virtual,
            'quote off branch, before source or after current clock')
    packet=wallet_packet(q,record['journal'])
    if packet is None:
        require('reply' not in record,'reply without completed wallet packet')
        return None
    tid,body=packet
    if 'reply' in record:
        check_reply(q, record['journal'], tid, record['reply'])
    if "ack.json" in record["journal"]:
        require(record["journal"]["destination.json"]["headerCommitment"] == chain.blocks[cp]["header"]["palwStateRoot"],
                "wallet handoff is on a different parent state")
    if tid not in chain.transactions:
        require(tid not in chain.accepted,'unresolved merged source')
        return None
    block,tx=chain.transactions[tid]
    entry,=tx['inputs']
    require(chain.blue(cp)<chain.blue(block) and packet_bytes(tx)==body and
            point(entry['previousOutpoint'])==point(source['outpoint']) and
            len(raw(entry['signatureScript']))==7226 and entry['sequence']==MAX and entry['sigOpCount']==1
            and tx['subnetworkId']=='00'*20 and tx['gas']==tx['lockTime']==tx['version']==0
            and tx['payload']=='' and tx['mass']==q['storageMass']
            and [(o['value'],o['scriptPublicKey']) for o in tx['outputs']]==[
                (q['amountSompi'],script(q['to'])),(q['changeSompi'],script(q['from']))],
            'selected wallet bytes, source or outputs differ')
    if tid not in chain.accepted:
        require(block==next(reversed(chain.blocks)),'wallet packet omitted by selected child')
        return None
    child=chain.accepted[tid]
    require(chain.spent.get(point(source['outpoint']))==tid and chain.daa(child)>=q['virtualDaaScore'],
            'conflicting acceptance or clock')
    return dict(label=row['label'],transactionId=tid,signedHash=transaction_hash(tx),includedBlock=block,
                acceptingBlock=child,acceptedRoot=chain.header(child)['acceptedIdMerkleRoot'],
                acceptingDaa=chain.daa(child),quoteSha256=pin(q),journalSha256=pin(record['journal']))


def observe(p,history,chain,peers):
    sink=next(reversed(chain.blocks))
    history_pin=pin(history)
    require([v['peer'] for v in peers]==p['peers'],'missing or reordered peers')
    virtual=tb.uint(peers[0]['virtual'])
    for v in peers:
        require(v['identity']==p['identity'] and v['sink']==sink and v['prefixSha256']==history_pin
                and v['synced'] is True and v['stable'] is True
                and v['epochBefore']==v['epochAfter'] and type(v['epochBefore']) is str and v['epochBefore']
                and tb.uint(v['virtual'])==virtual>=chain.daa(sink),'stale, mixed or partial peer view')
    return sink,virtual


def reconcile(peers,chain,needed,spent):
    required={point(r['outpoint']):r for r in needed}
    require(len(required)==len(needed) and not required.keys() & (spent|chain.spent.keys()),'spent or duplicated outputs')
    tip=chain.blocks[next(reversed(chain.blocks))]
    for tx in tip['transactions'][1:]:
        require(not {point(i['previousOutpoint']) for i in tx['inputs']} & (required.keys()|spent),
                'unaccepted conflicting tip input')
    views=[]
    for v in peers:
        observed={}
        for entry in v['entries']:
            key=point(entry['outpoint'])
            require(key not in observed and key not in spent,'duplicated or stale spent input')
            observed[key]=entry
        for field in ['pendingInputs','reserved','locked']:
            require(type(v[field]) is list and not {point(key) for key in v[field]} & (required.keys()|spent),
                    'pending spend or competing reservation')
        require(all(key in observed and encoded(observed[key])==encoded(expected)
                    for key,expected in required.items()),'missing or changed funding output')
        views.append([observed[key] for key in required])
    return views


def resume(p,expected_pin,history,peers,records,inventory,sealed,quote=None):
    """Replay pinned input and receipt prefix, return at most one unsigned wallet handoff.

    inventory is the complete set of dispatch reservations, including ambiguous attempts.
    sealed contains previously persisted child receipts, in order. Never sends or retries.
    """
    require(pin(p)==digest(expected_pin,64),'plan changed')
    rows=p['chain']['requirements']
    require(len(rows)==49 and type(inventory) is list and len(set(inventory))==len(inventory)
            and set(inventory)=={r['journalId'] for r in records} and len(records)==len(inventory)<=49
            and len(sealed)<=len(records)<=len(sealed)+1,'untracked reservation, duplicate or receipt gap')
    chain=selected(history,p['anchor'])
    anchor=chain.header(p['anchor'])
    require(anchor['daaScore']==p['root']['utxoEntry']['blockDaaScore']
            and anchor['acceptedIdMerkleRoot']==p['recoveryAcceptedRoot'],'different recovery acceptance')
    sink,virtual=observe(p,history,chain,peers)
    cut=p['cut']
    require(cut['sink'] in chain.blocks and chain.daa(cut['sink'])<=cut['virtual']<=virtual
            and chain.blue(sink)>=chain.blue(cut['sink']), 'funding child not selected')
    excluded=set(map(tuple,p['protected']))
    protected_roots(excluded,p['root']['outpoint']['transactionId'])
    source=dict(p['root'],address=p['payer'])
    require(len(excluded)==len(p['protected'])==174 and point(source['outpoint']) not in excluded,'holder reservation')
    after=p['anchor']
    fee=0
    receipts,paid,outputs,spent=[],[],[],set()
    result=dict(**SAFE,planSha256=expected_pin,block=sink,receipts=receipts)
    for i,r in enumerate(records):
        row=rows[i]
        receipt=inspect_record(p,row,source,r,chain,after,virtual)
        if receipt is None:
            require(i==len(sealed) and quote is None,'lost acceptance or parallel payment')
            require(point(source['outpoint']) not in chain.spent,'different transaction spent payment source')
            return dict(result,status='RECONCILE_ONLY',label=row['label'])
        if i<len(sealed):
            require(encoded(receipt)==encoded(sealed[i]),'sealed acceptance changed')
        receipts.append(receipt)
        spent.add(point(source['outpoint']))
        tid,after,daa=receipt['transactionId'],receipt['acceptingBlock'],receipt['acceptingDaa']
        require(not {(tid,i) for i in (0,1)} & (excluded|spent),'reserved or recycled outpoint')
        q=r['quote']
        fee+=q['feeSompi']
        source=coin(tid,1,q['changeSompi'],p['payer'],daa)
        paid.append(coin(tid,0,q['amountSompi'],q['to'],daa))
        outputs.append(dict(out(tid,0),label=row['label'],sourceLabel=row['label'],purpose=row['stage'],
                            address=q['to'],amountSompi=q['amountSompi']))
    views=reconcile(peers,chain,paid+[source],spent)
    result.update(feeSompi=fee,remaining=source)
    if len(receipts)>len(sealed):
        require(quote is None,'seal the accepting child before proceeding')
        return dict(result,status='SEAL_RECEIPT')
    if len(paid)==49:
        require(quote is None and fee<=p['chain']['maximumSplitFeeSompi']
                and sum(r['amountSompi'] for r in outputs)==p['chain']['maximumAllocationSompi'],
                'allocation, fee or extra transfer')
        return dict(result,status='CONFIRMED',confirmed=dict(genesis=p['identity']['genesis'],block=sink,
                    nodes=p['peers'][:4],outputs=outputs),views=[v[:-1] for v in views[:4]])
    row=rows[len(paid)]
    t=terms(p,row,source)
    if quote is None:
        return dict(result,status='QUOTE_REQUIRED',label=t['label'],quoteArgs=t['quoteArgs'])
    check_quote(p,row,source,quote)
    require(quote['checkpoint']==sink and quote['virtualDaaScore']==virtual,'quote not current')
    reservation=dict(label=t['label'],planSha256=expected_pin,journalId=t['journalId'],
                     quote=quote,quoteSha256=pin(quote),journal={})
    return dict(result,status='UNSIGNED_HANDOFF',reservation=reservation,walletFields=t['walletFields'])


def subset(report,purposes):
    require(report['status']=='CONFIRMED' and purposes and len(set(purposes))==len(purposes),
            'incomplete funding or duplicate purpose')
    confirmed=report['confirmed']
    outputs=[o for o in confirmed['outputs'] if o['purpose'] in purposes]
    require({o['purpose'] for o in outputs}==set(purposes),'unknown purpose')
    keys={point(o) for o in outputs}
    views=[[u for u in v if point(u['outpoint']) in keys] for v in report['views']]
    require(len(views)==4 and all(len(v)==len(outputs)==len(keys) for v in views),'inconsistent view subset')
    return dict(confirmed,outputs=outputs),views
