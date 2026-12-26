"""Reconcile every private setup output, then the single-flight G1 wallet chain."""
import testnet12_tb1_edge_paid_inputs as f
from testnet12_tb1_edge_worker.paid_provider import COMMIT
from testnet12_tb1_ledger_capture import signed_record
from testnet12_tb1_trial_fleet import _transaction
from testnet12_tb1_trial_local import dev_address

require = f.require
uint = f.tb.uint


def prepare(setup, peers, model_rows, worker_rows, owners):
    """Return the exact plan consumed by funding.resume and paid_transition."""
    plan, opening, ready = setup['plan'], setup['opening'], setup['ready']
    build = plan['installed']['build']
    require(build['sourceCommit'] == setup['sourceCommit'] == COMMIT
            and build['privateIntegrationClock'] is True and build['privateIntegrationConfig'] is True
            and uint(opening['point']['virtual']) <= uint(ready['virtual'])
            and uint(opening['point']['blue']) < uint(ready['blue']) and plan['virtualDaa'] == ready['virtual'],
            'different private setup or clock')
    original = opening['observations']['rows']
    require(all(f.script(r['address']) == r['utxoEntry']['scriptPublicKey'] for r in original),
            'wrong original address')
    require(set(setup['receipts']) == {'recovery', *(f'bond-{i}' for i in range(4))},
            'missing or extra initial payment')
    return f.prepare(setup['manifest'], plan, original, setup['receipts'], peers,
                     model_rows, worker_rows, owners, setup['sourceCommit'])


def queries(setup, p, records):
    """Read targets only. A completed journal may still be absent from the selected chain."""
    require(len(records) <= 49, 'too many journals')
    addresses = {r['address'] for r in setup['opening']['observations']['rows']}
    addresses.update(dev_address(bytes.fromhex(k)) for row in setup['plan']['candidates']
                     for k in row['split'].get('edgeSponsorKeys',{}).values())
    addresses.update(r['address'] for r in p['chain']['requirements'])
    ids = [f.digest(r['journal']['wallet-send.completed.json']['payload']['transactionId']) for r in records]
    targets = [_token(f.out(t, 0)) for t in ids]
    targets.append(_token(f.out(ids[-1], 1) if ids else p['root']['outpoint']))
    return dict(addresses=sorted(addresses), outpoints=targets)


def wallet_match(p, plan_pin, prefix, record, tx, *, template_tx=None):
    """Compare one mempool/template wallet candidate to the pending original. No permit."""
    require(prefix['status'] == 'UNSIGNED_HANDOFF' and len(prefix['receipts']) < 49
            and f.pin(p) == plan_pin == prefix['planSha256'], 'no pending wallet handoff')
    reservation = prefix['reservation']
    pending = dict(record, journal={})
    pending.pop('reply', None)
    require(reservation['journal'] == {} and f.encoded(pending) == f.encoded(reservation),
            'different pending reservation')
    q = record['quote']
    row = p['chain']['requirements'][len(prefix['receipts'])]
    f.check_quote(p, row, prefix['remaining'], q)
    require(q['checkpoint'] == prefix['block'] and record['quoteSha256'] == f.pin(q)
            and record['planSha256'] == plan_pin and record['label'] == row['label']
            and record['journalId'] == f.terms(p, row, prefix['remaining'])['journalId'],
            'different payment terms')
    original = f.wallet_packet(q, record['journal'])
    tid, signed = f.transaction_hash(tx, identifier=True), f.transaction_hash(tx)
    require(original == (tid, f.packet_bytes(tx)) and tx['verboseData']['transactionId'] == tid
            and tx['verboseData']['hash'] == signed, 'wallet witness or transaction differs')
    if template_tx is not None:
        require(original == (f.transaction_hash(template_tx, identifier=True), f.packet_bytes(template_tx))
                and signed == f.transaction_hash(template_tx), 'different proposed wallet bytes')
    if 'reply' in record:
        flag = record['reply']['alreadyInMempool']
        expected = {k:q[k] for k in ('from', 'to', 'amountSompi', 'feeSompi', 'changeSompi')}
        expected.update(ok=True, dryRun=False, inputs=1, txid=tid, alreadyInMempool=flag)
        require(type(flag) is bool and f.encoded(record['reply']) == f.encoded(expected), 'wrong wallet receipt')
    return dict(transactionId=tid, signedHash=signed, inputs=[_token(q['exactOutpoint'])])


def _branch(history, start):
    chain = f.selected(history, start)
    blocks = history['blocks']
    for parent, child, group in zip(blocks[:-1], blocks[1:], history['acceptedTransactionIds'], strict=True):
        h, prev = child['header'], parent['header']
        ids = parent['verboseData']['transactionIds']
        accepted = set(group['acceptedTransactionIds'])
        require(h['parentsByLevel'][0] == [prev['hash']] and h['powAlgoId'] == 8
                and h['blueScore'] > prev['blueScore']
                and set(ids[1:]) <= accepted <= set(ids),
                'unobserved merge, missing carrier or non-isolated edge')
    require(len(blocks[-1]['transactions']) == 1, 'wait for a selected accepting child')
    return chain


def _bootstrap(setup, p, chain):
    """Audit the 13 selected parent/child pairs. A split read may be later than its child."""
    original = setup['opening']['observations']['rows']
    plan, receipts = setup['plan'], setup['receipts']
    route = list(chain.blocks)
    ready = setup['ready']
    start = setup['opening']['point']
    require(len(route)>=27 and route[0]==start['sink'] and route[26]==ready['sink']
            and chain.blue(route[0])==start['blue'] and chain.blue(route[26])==ready['blue']
            and route[10]==p['anchor'] and p['cut']==dict(sink=ready['sink'],virtual=ready['virtual']),
            'opening, recovery or standby cut detached')
    roles, frozen = {}, {}
    order = [*range(4), 'recovery', *(f"bond-{s['index']}" for s in plan['proposal']['seats']), *range(4, 8)]
    expected = set()
    for n, action in enumerate(order):
        parent, child = route[1 + 2*n], route[2 + 2*n]
        if type(action) is int:
            candidate = plan['candidates'][action]
            split = candidate['split']
            tx = split['transaction']
            # The first four splits were read together after all four had settled.
            require(split['selected'] == (route[8] if action < 4 else child),
                    'split observed on a different branch')
        else:
            rec = receipts[action]
            tx = rec['receipt']['transaction']
            h = rec['child']['header']
            require(rec['receipt']['inclusionBlock'] == parent and h['hash'] == child
                    and h['daaScore'] == chain.daa(child) and h['blueScore'] == chain.blue(child)
                    and h['acceptedIdMerkleRoot'] == chain.header(child)['acceptedIdMerkleRoot'],
                    'initial receipt detached')
        tid = f.transaction_hash(tx, identifier=True)
        require(chain.accepted.get(tid) == child and chain.transactions[tid][0] == parent
                and f.transaction_hash(chain.transactions[tid][1]) == f.transaction_hash(tx)
                and tx['inputs'][0]['signatureScript'], 'initial signed packet not selected')
        expected.add(tid)
        if type(action) is int:
            addrs = [candidate['source']['address']]*16
            for gen in {4:(2,4),5:(3,7),6:(5,),7:(6,)}.get(action,()):
                addrs.extend([dev_address(bytes.fromhex(split['edgeSponsorKeys'][str(gen)]))]*(5 if action<6 else 13))
            if action==4:
                addrs.append(plan['candidates'][0]['source']['address'])
            for j,(o,read,addr) in enumerate(zip(tx['outputs'],split['reads'][0]['outpoints'][1:],addrs,strict=True)):
                require(read['blockDaaScore']==chain.daa(child) and f.script(addr)==o['scriptPublicKey'],
                        'different split acceptance or destination')
                coin = f.coin(tid,j,o['value'],addr,chain.daa(child))
                if j<16:
                    roles[tid,j] = (action,coin)
                else:
                    frozen[tid,j] = coin
    reserve = (plan['candidates'][4]['split']['transaction']['verboseData']['transactionId'],26)
    protected = set(roles) | (set(frozen)-{reserve})
    require({t for t,(b,_) in chain.transactions.items() if chain.blue(b)<=ready['blue']}==expected
            and len(expected)==13 and len(roles)==128 and len(frozen)==47 and reserve in frozen
            and len(protected)==174 and protected==set(map(tuple,p['protected']))
            and not frozen.keys() & chain.spent.keys()
            and sum(c['utxoEntry']['amount'] for _,c in roles.values())
                +sum(c['utxoEntry']['amount'] for c in frozen.values())==8*10**10-8*10**6-4*652062,
            'unexpected setup spend or wrong protected roots')
    collateral = [r for r in original if r['outpoint']['index'] < 8]
    require(len(collateral) == 8, 'missing genesis collateral')
    return roles, collateral+list(frozen.values()), reserve


def _holders(chain, roots, payments, originals, ready):
    live = dict(roots)
    counts, fees, actions, seen = [0]*8, [0]*8, set(), set()
    for tid, (block, tx) in chain.transactions.items():
        if chain.blue(block) <= ready or tid in payments:
            continue
        row = _transaction(tx)
        source, = tx['inputs']
        out, = tx['outputs']
        key = f.point(source['previousOutpoint'])
        require(tid in originals and key in live and chain.spent.get(key) == tid,
                'unknown payment or unprotected holder input')
        owner, coin = live.pop(key)
        origin = originals[tid]
        name = 'funded-action-' + f.digest(origin['action'].removeprefix('funded-action-'))
        require(uint(origin['owner']) == owner and origin['action'] == name and name not in actions
                and f.digest(origin['intentHex']) and origin['signedHex'] == signed_record(tx).hex()
                and row['transactionId'] == tid, 'holder original, intent or owner mismatch')
        actions.add(name)
        seen.add(tid)
        fee = coin['utxoEntry']['amount'] - uint(out['value'])
        fees[owner] += fee
        counts[owner] += 1
        require(out['scriptPublicKey'] == coin['utxoEntry']['scriptPublicKey'] and out['value'] > 0
                and 0 < fee <= 10**6 and counts[owner] <= 490 and fees[owner] <= 490_000_000,
                'holder destination or duty budget differs')
        live[tid, 0] = (owner, f.coin(tid, 0, out['value'], coin['address'], chain.daa(chain.accepted[tid])))
    require(len(live) == 128 and set(originals) == seen, 'incomplete or excess holder evidence')
    return [coin for _, coin in live.values()]


def _token(outpoint):
    t, i = f.point(outpoint)
    return f'{t}:{i}'


def _parse(text):
    t, sep, i = text.partition(':')
    point = f.out(t, int(i))
    require(sep and _token(point) == text, 'malformed lock')
    return point


def _cut(p, i, view):
    s, info, dag = view['status'], view['info'], view['dag']
    ident, peers = p['identity'], p['peers']
    links = [v['id'] for v in view['links']['peerInfo']]
    require(s['genesisHash'] == ident['genesis']
            and all(s[k] == ident[k] for k in ('consensusParamsId', 'consensusScheduleId'))
            and s['importSessionAvailable'] is True and s['pruningImportStable'] is True
            and s['importSessionPhase'] in ('legacy-stable', 'idle')
            and info['p2pId'] == peers[i] and info['isSynced'] is True and info['isUtxoIndexed'] is True
            and dag['network'] == ident['network'] and dag['virtualParentHashes'] == [dag['sink']]
            and sorted(links) == sorted(peers[1:] if i == 0 else peers[:1]), 'wrong network, import or fleet')
    return f.digest(dag['sink']), uint(dag['virtualDaaScore']), str(uint(s['importSessionEpoch']))


def _peer(p, i, capture, full_pin, suffix_pin, reserved):
    before = _cut(p, i, capture['before'])
    after = _cut(p, i, capture['after'])
    sink, virtual, epoch = before
    locks = capture['locks']
    pool = capture['mempool']['mempoolEntries']
    require(before == after and full_pin == f.pin(capture['history'])
            and locks['available'] is True and locks['chainPoint'] == sink and uint(locks['daaScore']) == virtual
            and type(locks['lockedBondOutpoints']) is list and type(pool) is list,
            'different history, changed cut or missing lock/pool observation')
    pending = [entry['previousOutpoint'] for item in pool for entry in item['transaction']['inputs']]
    return dict(peer=p['peers'][i], identity=p['identity'], sink=sink, virtual=virtual, synced=True, stable=True,
                epochBefore=epoch, epochAfter=after[2], prefixSha256=suffix_pin, entries=capture['utxos']['entries'],
                locked=[_parse(x) for x in locks['lockedBondOutpoints']], pendingInputs=pending, reserved=reserved)


def check_index(expected, entries):
    """Use the union of both ledgers, including change and unspent genesis collateral."""
    def index(coins):
        result = {}
        for coin in coins:
            if coin['utxoEntry']['isCoinbase'] is True:
                continue
            key = f.point(coin['outpoint'])
            require(key not in result and coin['utxoEntry']['isCoinbase'] is False, 'duplicate or invalid index')
            result[key] = f.encoded(coin)
        return result
    require(index(expected) == index(entries), 'unaccounted or missing non-coinbase balance')


def _reads(capture, peer, paid):
    required = {_token(c['outpoint']): c['utxoEntry'] for c in paid}
    observed = capture['reads']
    require(observed['available'] is True and observed['sink'] == peer['sink']
            and uint(observed['virtualDaa']) == peer['virtual'] and set(capture['stakes']) == required.keys()
            and len(required) == len(paid) == len(observed['outpoints']), 'partial or off-tip fee observations')
    for row in observed['outpoints']:
        k = row['outpoint']
        require(k in required and capture['stakes'][k]['available'] is False, 'duplicate or staked payment')
        entry = required.pop(k)
        require(row['present'] is True and row['isCoinbase'] is False and uint(row['amount']) == entry['amount']
                and uint(row['blockDaaScore']) == entry['blockDaaScore']
                and f"{uint(row['scriptVersion'], 16):04x}" + row['scriptHex'] == entry['scriptPublicKey'],
                'native UTXO observation differs')


def review(setup, peers, model_rows, worker_rows, owners, *, plan_pin, inventory, records, sealed,
           captures, holder_originals, reservations, reservation_pin, quote=None):
    """Reconcile a prefix without authorizing a send. Store only a newly returned child receipt."""
    p = prepare(setup, peers, model_rows, worker_rows, owners)
    require(f.digest(plan_pin, 64) == f.pin(p) and len(captures) == 8, 'changed plan or partial fleet')
    history = captures[0]['history']
    chain = _branch(history, setup['opening']['point']['sink'])
    roots, collateral, reserve = _bootstrap(setup, p, chain)
    cut = list(chain.blocks).index(p['anchor'])
    suffix = {k: history[k][cut:] for k in ('blocks', 'acceptedTransactionIds')}
    full_pin, suffix_pin = f.pin(history), f.pin(suffix)
    require(f.digest(reservation_pin, 64) == f.pin(reservations)
            and reservations['block'] == next(reversed(chain.blocks)) and reservations['planSha256'] == plan_pin
            and type(reservations['protected']) is list and type(reservations['reserved']) is list
            and sorted(map(f.point, reservations['protected'])) == sorted(map(tuple,p['protected']))
            and reservations['inventory'] == inventory, 'wrong reservation inventory or protected origins')
    held = reservations['protected'] + reservations['reserved']
    observed = [_peer(p, i, c, full_pin, suffix_pin, held) for i, c in enumerate(captures)]
    for v in observed:
        require(all(reserve not in map(f.point,v[field]) for field in ('pendingInputs','reserved','locked')),
                'source-only output unavailable')
    report = f.resume(p, plan_pin, suffix, observed, records, inventory, sealed, quote)
    if report['status'] == 'RECONCILE_ONLY':
        return report
    payments = {r['transactionId'] for r in report['receipts']}
    live = _holders(chain, roots, payments, holder_originals, setup['ready']['blue'])
    paid = [f.coin(r['transactionId'], 0, rec['quote']['amountSompi'], rec['quote']['to'], r['acceptingDaa'])
            for r, rec in zip(report['receipts'], records, strict=True)] + [report['remaining']]
    for capture, peer in zip(captures, observed, strict=True):
        check_index(collateral + live + paid, peer['entries'])
        _reads(capture, peer, paid)
    return report


def confirm(*args, **kwargs):
    result = review(*args, **kwargs)
    require(result['status'] == 'CONFIRMED', 'funding incomplete or child not yet sealed')
    return result
