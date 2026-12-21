"""Verify registered SmolLM2 Final, award and accepted POSITION order identities on four nodes.

With --distribution-only the report stops after checking the accepted award funding and
the POSITION balance transition. For the order series the buy and sell must name the awarded miner bond. --end is a selected child
committing a state at or after both acceptances. This verifies accepted order
IDs, terms and the aggregate market and miner-bond movement at each acceptance.
The sale also requires its order-keyed net payout row and accepted native coinbase output.
The final order-series report requires the previous outputs for both transaction fees.
Order cash flow aggregates the two orders and their fee inputs across payers.
"""
import argparse
from tempfile import TemporaryDirectory
from contextlib import closing, ExitStack
from functools import lru_cache
import json
from pathlib import Path
import subprocess
import sys

from check_moe3_award import check_trade, read_committed_state
from misaka_wrpc_json import WsRpc
from palw_devnet_spent import pinned_carriage
from palw_fleet_pin import observe
from protected_claim_observation import block_read, hash64, require
from protected_registration_workflow import write_new
from t12_paid_final import collect as collect_final, public_profile_bytes

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / 'scripts/ops'))
from smol_admission_carriers import CLASS as SMOL, pinned_candidate


def check_smol_winner(winner):
    candidate = pinned_candidate(REPO / 'docs/evidence/palw/testnet12-smollm2-1.7b-hex64-candidate.json')
    for field, key in (('model', 'classId'), ('descriptor', 'descriptor'), ('inventoryRoot', 'inventoryRoot'), ('tokenizerId', 'tokenizerId')):
        require(winner.get(field) == candidate[key], f'Final {field} differs from reviewed SmolLM2 registration')


def selected_orders(rpc, final, end, txids, maximum):
    """Bound the selected interval at the fixed end even if the live sink advances."""
    chain, seen, events = [final], {final}, {}
    while chain[-1] != end:
        page = rpc.call('getVirtualChainFromBlock', {'startHash':chain[-1], 'includeAcceptedTransactionIds':True,
                                                     'minConfirmationCount':None})
        require(not page['removedChainBlockHashes'], 'Final or cursor left the selected chain')
        added = page['addedChainBlockHashes']
        require(added, 'selected end unavailable on this branch')
        if end in added:
            added = added[:added.index(end)+1]
        require(len(chain)-1+len(added) <= maximum, 'series exceeds the operator scan bound')
        included = set(added)
        require(len(included) == len(added) and seen.isdisjoint(included), 'repeated selected block')
        for row in page['acceptedTransactionIds']:
            accepting = row['acceptingBlockHash']
            if accepting not in included:
                continue
            for txid in row['acceptedTransactionIds']:
                if txid in txids:
                    require(txid not in events, 'order accepted twice')
                    events[txid] = accepting
        chain.extend(added)
        seen.update(included)
    require(set(events) == set(txids), 'order lacks accepted-transaction evidence on the selected interval')
    return chain, events


def order_delta(before, after, order):
    """Compare the observed market/bond movement with a registered model order quote."""
    remaining = int(order['deadline']) - int(after['stateDaa'])
    require(0 <= remaining <= int(order['maxWindowDaa']), 'order outside its signed acceptance window')
    real, virtual, inventory = (int(before[k]) for k in ('realCash', 'virtualCash', 'inventory'))
    reserve = real + virtual
    terms = order['terms']
    buying = order['side'] == 'buy'
    require(buying or order['side'] == 'sell', 'unknown order side')
    if buying:
        gross = int(terms['grossSompi'])
    else:
        atoms = int(terms['atoms'])
        require(0 < atoms <= int(before['minerPosition']), 'sale exceeds the awarded bond balance')
        gross = reserve * atoms // (inventory + atoms)
        require(gross <= real - int(before['seedFloor']), 'sale exceeds spendable reserve')
    require(gross > 0, 'empty cash leg')
    require(type(after.get('burnOnly')) is bool, 'missing accepting market fee contract')
    burn, creator = gross // 20, 0 if after['burnOnly'] else gross // 100
    net = gross - burn - creator
    if buying:
        atoms = inventory * net // (reserve + net)
        require(atoms > 0 and atoms >= int(terms['minAtoms']), 'purchase below minimum')
    else:
        require(net >= int(terms['minNetSompi']), 'sale below minimum')
    moved = atoms if buying else -atoms
    changes = dict(realCash=net if buying else -gross, inventory=-moved, holders=moved, minerPosition=moved,
                   issued=0, retired=0, virtualCash=0, seedFloor=0)
    for cut in (before, after):
        require(sum(int(cut[k]) for k in ('inventory', 'holders', 'retired')) == int(cut['issued']),
                'order cut has inconsistent POSITION supply')
    for key, delta in changes.items():
        require(int(after[key]) - int(before[key]) == delta, f'order interval differs from quote in {key}')
    return dict(atoms=str(atoms), grossSompi=gross, burnSompi=burn, creatorSompi=creator, netSompi=net)


def order_cash_flow(orders, movements):
    """Cash spent on the buy and received from the settled sale, including both transaction fees."""
    fees = {}
    for side in ('buy', 'sell'):
        order = orders[side]
        fee = order.get('networkFeeSompi')
        require(order.get('unresolvedFeeInputs') == [] and fee is not None,
                f'{side} network fee unresolved; supply --funding-block for {order.get("unresolvedFeeInputs")}')
        require(isinstance(fee, str) and fee.isascii() and fee.isdecimal()
                and fee == str(int(fee)) and int(fee) < 2**64, f'invalid {side} network fee')
        fees[side] = int(fee)
    buy = movements['buy']['quote']
    sell = movements['sell']['quote']
    return dict(buyCashSpentSompi=buy['grossSompi'], saleCashReceivedSompi=sell['netSompi'],
                networkFeesSompi=fees, netCashChangeSompi=sell['netSompi'] - buy['grossSompi'] - sum(fees.values()),
                netPositionChangeAtoms=str(int(buy['atoms']) - int(sell['atoms'])))


def sale_payment(chain, accepting, payee, net, read_queue, read_output, check_acceptance, creator_quote=None):
    """Follow this order's native queue key from insertion to the accepted output."""
    prior_cut, prior = read_queue(accepting)
    key = prior['key']
    require(prior['row'] is None, 'sale-net key already present before acceptance')
    expected = dict(payload=payee, amount=net)
    first = chain.index(accepting) + 1
    admission_cut = None
    fee_evidence = {}
    for i in range(first, len(chain)):
        payment = chain[i]
        cut, view = read_queue(payment)
        require(cut['parent'] == chain[i - 1] and view['key'] == key and view['row'] == expected,
                'named sale-net row missing or changed: check move index, recipient and amount')
        if admission_cut is None:
            admission_cut = cut
            if creator_quote is not None:
                fee_evidence['creatorFees'] = order_creator_fees(prior['creatorFees'], view['creatorFees'], creator_quote)
        if not view['scheduled']:
            continue
        require(i + 1 < len(chain), 'scheduled sale payment needs a later selected acceptance')
        child = chain[i + 1]
        output_cut, opened = read_output(payment)
        require(output_cut == cut and opened['key'] == key and opened['row'] == expected and opened['scheduled'],
                'sale payment opening differs from its schedule')
        out = opened['output']
        require(out and out['block'] == payment and out['amount'] == net, 'incorrect sale coinbase output')
        check_acceptance(payment, child, out['txid'])
        drained_cut, drained = read_queue(child)
        require(drained_cut['parent'] == payment and drained['key'] == key and drained['row'] is None,
                'paid sale row did not drain')
        return dict(queueKey=key, recipient=payee, netSompi=net, beforeOrder=prior_cut,
                    afterOrder=admission_cut, scheduledIn=cut, drainedIn=drained_cut,
                    output=out, outpoint=f"{out['txid']}:{out['index']}", acceptingBlock=child, **fee_evidence)
    raise ValueError('sale-net payment has not been scheduled within the selected interval')


def burn_only_purchase(before, after):
    # A simultaneous unrelated new market payout is inconclusive. Never guess
    # an index from an absent creator payment or treat it as a zero-value row.
    prior, current = before.get('marketPayouts'), after.get('marketPayouts')
    require(after.get('burnOnly') is True and type(prior) is dict and type(current) is dict
            and all(key in prior and prior[key] == row for key, row in current.items())
            and int(before['poolPhiIn']) == int(after['poolPhiIn']),
            'missing market queue or concurrent payout or pool credit on burn-only purchase')
    return dict(quotedSompi=0, queuedSompi=0, poolSompi=0, untracedSompi=0, rows={})


def order_creator_fees(before, after, quoted):
    terms = before['terms']
    if quoted == 0:
        terms = dict(contributorPermille=0, poolPermille=0, contributor=None, owner=None)
    else:
        require(terms and terms == after['terms'] and terms['owner'], 'sale fee recipients or policy changed across acceptance')
    share = min(1000, terms['contributorPermille'])
    contributor = quoted * share // 1000 if terms['contributor'] else 0
    owner = quoted - contributor
    pool = owner * terms['poolPermille'] // 1000
    amounts = dict(owner=owner-pool, contributor=contributor)
    require(int(after['poolPhiIn']) - int(before['poolPhiIn']) == pool, 'sale fee differs from pool accrual')
    queued = 0
    evidence = {}
    for role in ('owner', 'contributor'):
        prior, current = before[role], after[role]
        require(prior['key'] == current['key'] and prior['row'] is None,
                'creator fee key changed or already existed before sale')
        row = current['row']
        expected = dict(amount=amounts[role], payload=terms[role]) if amounts[role] else None
        require(row == expected, f'{role} sale fee differs from registered recipient or expected amount')
        if row is not None:
            queued += row['amount']
        evidence[role] = current
    require(after['owner']['key'] != after['contributor']['key'] and queued <= quoted,
            'creator payout keys overlap or exceed the quoted fee')
    return dict(rows=evidence, quotedSompi=quoted, queuedSompi=queued, poolSompi=pool, untracedSompi=quoted - queued - pool)


def order_fee_payments(chain, accepting, fees, queue, output, accepted, outpoints):
    payments = {}
    for role, fee in fees['rows'].items():
        if fee['row'] is None:
            continue
        row = fee['row']
        payment = sale_payment(chain, accepting, row['payload'], row['amount'],
                               lambda block: queue(block, role), lambda block: output(block, role), accepted)
        require(payment['queueKey'] == fee['key'] and payment['outpoint'] not in outpoints,
                'sale fee payment differs from its order leg or repeats a paid outpoint')
        outpoints.add(payment['outpoint'])
        payments[role] = payment
    return payments


def service_accrual(award, plan, before, after):
    require(plan['bftPaid'] is award['bftPaid'], 'source plan and award disagree on BFT service')
    require(len(plan['panel']) == 1 and bool(plan['bft']) == award['bftPaid'], 'unexpected service roster')
    credits = {}
    for role, total in [('panel', award['panelSompi']), ('bft', award['bftSompi'] if award['bftPaid'] else 0)]:
        rows = plan[role]
        require(sum(r['amount'] for r in rows) == total, 'service allocation differs from award')
        for row in rows:
            if row['amount']:
                key = row['payload']
                credits[key] = credits.get(key, 0) + row['amount']
    def balances(view, drain):
        return {r['payload']: (0 if drain and r['scheduled'] else r['amount']) for r in view['rows']}
    prior, following = balances(before, True), balances(after, False)
    for key, amount in credits.items():
        require(following.get(key, 0) == prior.get(key, 0) + amount, 'award service queue delta differs')
    return credits


def service_payments(chain, award, credits, after, queue_at, open_body, accepted):
    remaining = {r['payload']: r['amount'] for r in after['rows'] if r['payload'] in credits}
    require(set(remaining) == set(credits), 'missing credited service row')
    payments = {}
    for i in range(chain.index(award) + 1, len(chain) - 1):
        if not remaining:
            break
        block, child = chain[i:i+2]
        cut, view = queue_at(block, list(remaining))
        require(cut['parent'] == chain[i-1], 'service payment cut has another parent')
        rows = {r['payload']: r for r in view['rows']}
        require(set(rows) == set(remaining), 'service liability disappeared before payment')
        for payee, amount in remaining.items():
            require(rows[payee]['amount'] >= amount, 'service liability decreased before payment')
        due = [k for k, row in rows.items() if row['scheduled']]
        if due:
            proof_cut, proof = open_body(block, due)
            require(proof_cut == cut, 'payment body and queue name different states')
            outputs = {r['payload']:r for r in proof['rows']}
            require(set(outputs) == set(due), 'scheduled service output absent')
            for payee in due:
                row = outputs[payee]
                out = row['output']
                require(row['scheduled'] and row['amount'] == rows[payee]['amount'] and out['block'] == block,
                        'service output differs from scheduled liability')
                accepted(block, child, out['txid'])
                payments[payee] = dict(out, acceptingBlock=child, awardSompi=credits[payee], outputSompi=row['amount'])
        remaining = {k:r['amount'] for k,r in rows.items() if k not in payments}
    require(not remaining, 'selected interval ends before service payment acceptance')
    require(len({(p['txid'], p['index']) for p in payments.values()}) == len(payments), 'duplicate service outpoint')
    return payments


def observer_contract(fleet):
    # Different selected blocks are expected across Final and settlement.
    # The tunnel-to-peer mapping, import generation and deployed profile must
    # stay fixed throughout this single collection.
    checkpoint, nodes = fleet['checkpoint'], fleet['nodes']
    profile = tuple(checkpoint[k] for k in ('genesis', 'params', 'schedule'))
    require(len(nodes) == 4 and len({n['peer'] for n in nodes}) == 4
            and all(type(n['importEpoch']) is int and 0 <= n['importEpoch'] < 2**64 for n in nodes),
            'invalid settlement observers or import generation')
    return profile, tuple((n['peer'], n['importEpoch']) for n in nodes)


def collect(args, peers):
    # Read once so a replaced configuration cannot change the reward or
    # market rules between the two Final reads and settlement observations.
    profile = getattr(args, 'profile', None)
    if profile is None:
        return _collect(args, peers, None)
    with TemporaryDirectory(prefix='t12-public-profile-') as directory:
        snapshot = Path(directory) / 'profile.json'
        snapshot.write_bytes(public_profile_bytes(profile))
        return _collect(args, peers, snapshot)


def _collect(args, peers, profile):
    config = str(profile) if profile is not None else '-'
    distribution_only = getattr(args, 'distribution_only', False)
    sides = () if distribution_only else ('buy', 'sell')
    if sides:
        require(all((args.buy_source, args.buy_tx, args.sell_source, args.sell_tx)), 'supply the buy and sell sources and transaction IDs')
        require(args.buy_tx != args.sell_tx, 'buy and sell require distinct transaction IDs')
    args.output.mkdir(parents=True, exist_ok=False)
    final = collect_final(peers,args.final_child,args.claim,args.marker,args.attempt,args.fixture,args.output/'final',profile)
    claim = final['final']
    check_smol_winner(claim['winner'])
    first = observe(peers,args.end)
    checkpoint = first['checkpoint']
    contract = observer_contract(final['fleet'])
    require(observer_contract(first) == contract, 'consensus profile or observer changed after Final')
    carriage_path = args.output/'terminal-state.borsh'
    with carriage_path.open('xb') as output:
        carriage = pinned_carriage(peers[0],args.end,output)
    require((carriage['parent'],carriage['root']) == (checkpoint['parent'],checkpoint['parentStateRoot']),
            'terminal carriage differs from checkpoint')
    for peer in peers[1:]:
        require(pinned_carriage(peer,args.end) == carriage, 'terminal state differs among four nodes')
    sources = {}
    for side in sides:
        block = getattr(args, side + '_source')
        path = args.output / (side + '-source.json')
        write_new(path, block_read(peers[0], block, True))
        sources[block] = path
    for block in args.funding_block:
        if block not in sources:
            path = args.output / f'order-funding-{block}.json'
            write_new(path, block_read(peers[0], block, True))
            sources[block] = path
    def read_position(evidence):
        return json.loads(subprocess.check_output([
            str(args.fixture.resolve(strict=True)), '--read-t12-position', config, 'testnet-12', str(carriage_path),
            carriage['parent'], carriage['root'], checkpoint['palwCommitment'], args.claim, args.attempt,
            claim['payout'], *evidence]))

    views = {}
    for side in sides:
        body_hash = getattr(args, side + '_source')
        txid = getattr(args, side + '_tx')
        source = sources[body_hash]
        funding_files = [str(path) for block, path in sources.items() if block != body_hash]
        result = read_position([str(source), txid, side, *funding_files])
        require(result['order']['sourceBlock'] == body_hash and result['order']['txid'] == txid
                and result['order']['side'] == side, 'POSITION order identity differs')
        views[side] = result
    if sides:
        require({k:v for k,v in views['buy'].items() if k != 'order'} ==
                {k:v for k,v in views['sell'].items() if k != 'order'}, 'different terminal award or state')
        state = views['buy']
    else:
        state = read_position([])
    require(state['model'] == SMOL and state['claim'] == args.claim and state['attempt'] == args.attempt
            and state['reservation'] == claim['reservation'] and state['bondPayout'] == claim['payout']
            and state['minerBondTx'] == claim['minerBond']['transactionId'] and state['minerBondIndex'] == claim['minerBond']['index']
            and state['committedRoot'] == checkpoint['palwCommitment'], 'POSITION award differs from the Final or terminal state')
    require(state['creator'] == 'registered', 'unexpected SmolLM2 market fee schedule')
    agreed = None
    for peer in peers:
        chain, events = selected_orders(peer,claim['finalBlock'],args.end,[views[side]['order']['txid'] for side in sides],args.max_blocks)
        rank = {block:i for i,block in enumerate(chain)}
        require(len(chain)>1 and chain[1] == args.final_child, 'Final commitment no longer selected')
        source, award, market = state['awardSource'], state['awardBlock'], state['marketTerminal']
        require(all(b in rank for b in (source,award,market)), 'award or market settlement outside Final lineage')
        require(rank[source]+1 == rank[award] <= rank[market] < rank[args.end], 'award or allocation out of sequence')
        if sides:
            require(rank[market] < rank[events[args.buy_tx]] < rank[events[args.sell_tx]] < rank[args.end],
                    'accepted orders out of sequence')
        for side in sides:
            tx_source = views[side]['order']['sourceBlock']
            accepting = events[views[side]['order']['txid']]
            require(tx_source in rank and rank[tx_source]+1 == rank[accepting],
                    'source body must be the selected parent of the accepting block')
        require(agreed is None or agreed == (chain,events), 'four nodes disagree on selected series or acceptances')
        agreed = chain, events
    chain, _ = agreed
    terminal = state['marketTerminal']
    index = chain.index(terminal)
    child = chain[index + 1]
    fields = [SMOL, state['minerBondTx'], str(state['minerBondIndex'])]

    @lru_cache(maxsize=6)
    def market_at(block):
        return read_committed_state(args.fixture, config, 'testnet-12', peers, block, '--read-t12-market', fields)
    before_cut, before = market_at(terminal)
    after_cut, after = market_at(child)
    require(before_cut['parent'] == chain[index - 1] and after_cut['parent'] == terminal,
            'award settlement snapshots do not bracket the selected market transition')
    allocation = check_trade(before, after, dict(state, minerAtoms=state['rewardAtoms']))
    movements = {}
    for side, view in views.items():
        order = view['order']
        accepting = agreed[1][order['txid']]
        successor = chain[chain.index(accepting) + 1]
        prior_cut, prior = market_at(accepting)
        next_cut, following = market_at(successor)
        require(prior_cut['parent'] == order['sourceBlock'] and next_cut['parent'] == accepting,
                'order snapshots do not bracket its acceptance')
        movements[side] = dict(acceptingBlock=accepting, child=successor, beforeCarriage=prior_cut, before=prior,
                               afterCarriage=next_cut, after=following, quote=order_delta(prior, following, order))
    last = observe(peers,args.end)
    require(first['checkpoint'] == last['checkpoint'] and observer_contract(last) == contract,
            'terminal checkpoint or import generation changed')
    result = dict(final=claim, awardAndPositions={k:v for k,v in state.items() if k != 'order'},
                  acceptedOrders={side:dict(views[side]['order'],acceptingBlock=agreed[1][views[side]['order']['txid']])
                                  for side in sides}, fleet=last)
    result['orderNetworkFeesVerified'] = all(views[side]['order'].get('networkFeeSompi') is not None for side in sides) if sides else None
    result['marketTransition'] = dict(block=terminal, child=child, beforeCarriage=before_cut, before=before,
                                      afterCarriage=after_cut, after=after)
    result['allocation'] = allocation
    result['orderMarketDeltas'] = movements
    def accepted_coinbase(block, child, txid):
        for peer in peers:
            payment_chain, ids = selected_orders(peer, block, child, [txid], 1)
            require(payment_chain == [block, child] and ids[txid] == child, 'coinbase acceptance differs among nodes')

    award_block = state['awardBlock']
    award_file = args.output/'award-block.json'
    write_new(award_file, block_read(peers[0], award_block, True))
    funding = read_position([str(award_file)])
    require(funding['block'] == award_block and funding['subsidySompi'] == state['coinbaseSompi']
            and all(funding[key] == claim[key] for key in ('claim', 'attempt', 'close', 'slot', 'reservation')),
            'award funding output differs from the Final slot or subsidy')
    source_header = block_read(peers[0], state['awardSource'], False)['header']
    require(source_header['hash'] == state['awardSource'] and source_header['daaScore'] == funding['sourceDaa'],
            'issuance DAA differs from the selected funding source header')
    award_child = chain[chain.index(award_block) + 1]
    accepted_coinbase(award_block, award_child, funding['txid'])
    result['awardFunding'] = dict(funding, acceptingBlock=award_child)

    if distribution_only:
        closing_view = observe(peers, args.end)
        require(closing_view['checkpoint'] == last['checkpoint'] and observer_contract(closing_view) == contract,
                'terminal state changed during funding check')
        result['fleet'] = closing_view
        write_new(args.output/'position-distribution.json', result)
        return result

    plan_cut, plan = read_committed_state(args.fixture, config, 'testnet-12', peers, award_block, '--read-t12-service',
        [args.claim, state['minerBondTx'], str(state['minerBondIndex']), claim['close'], str(args.output/'final'/'exec-close.json'),
         str(state['panelSompi']), str(state['bftSompi']), state['bftAuthority']])
    payees = sorted({row['payload'] for role in ('panel', 'bft') for row in plan[role] if row['amount']})
    prior_cut, prior = read_committed_state(args.fixture, config, 'testnet-12', peers, award_block, '--read-t12-queue', payees)
    next_cut, following = read_committed_state(args.fixture, config, 'testnet-12', peers, award_child, '--read-t12-queue', payees)
    require(prior_cut == plan_cut and prior_cut['parent'] == state['awardSource'] and next_cut['parent'] == award_block,
            'service queue snapshots do not bracket the award')
    result['serviceAccrual'] = dict(plan=plan, beforeCarriage=prior_cut, afterCarriage=next_cut,
        before=prior, after=following, bftUnpaidSompi=0 if state['bftPaid'] else state['bftSompi'],
        credits=service_accrual(state, plan, prior, following))

    def service_queue(block, keys):
        return read_committed_state(args.fixture, config, 'testnet-12', peers, block, '--read-t12-queue', keys)

    def service_body(block, keys):
        file = args.output/('service-' + block + '.json')
        write_new(file, block_read(peers[0], block, True))
        return service_queue(block, ['--body', str(file), *keys])

    # Keep the verified order evidence if the chain ends before the sale pays.
    write_new(args.output/'order-market-evidence.json', result)
    sell = movements['sell']
    daa = sell['after']['stateDaa']
    move_index = args.sell_move_index
    require(move_index is None or 0 <= move_index < 2**32, 'sale move index outside native u32')
    if move_index is None:
        _, located = read_committed_state(args.fixture, config, 'testnet-12', peers, sell['child'], '--read-t12-sell-payout',
                                          [SMOL, args.sell_tx, str(daa), 'auto'])
        move_index = located['moveIndex']
    queue_fields = [SMOL, args.sell_tx, str(daa), str(move_index)]

    def queue_at(block, files=()):
        return read_committed_state(args.fixture, config, 'testnet-12', peers, block, '--read-t12-sell-payout',
                                    [*queue_fields, *files])

    sale_bodies = {}
    def sale_body(block, filename):
        if block not in sale_bodies:
            file = args.output / filename
            write_new(file, block_read(peers[0], block, True))
            sale_bodies[block] = str(file)
        return sale_bodies[block]

    def open_output(block):
        return queue_at(block, [sale_body(block, 'sale-payment-block.json')])

    result['salePayment'] = dict(orderTx=args.sell_tx, acceptingDaa=daa, moveIndex=move_index,
                                 **sale_payment(chain, sell['acceptingBlock'], claim['payout'], sell['quote']['netSompi'],
                                                queue_at, open_output, accepted_coinbase, sell['quote']['creatorSompi']))
    used_outputs = {result['salePayment']['outpoint']}
    result['saleCreatorPayments'] = order_fee_payments(
        chain, sell['acceptingBlock'], result['salePayment']['creatorFees'],
        lambda block, role: queue_at(block, ['--leg', role]),
        lambda block, role: queue_at(block, ['--leg', role, sale_body(block, 'sale-fee-' + block + '.json')]), accepted_coinbase, used_outputs)
    buy = movements['buy']
    if buy['after']['burnOnly']:
        result['buyCreatorFees'] = dict(orderTx=args.buy_tx, moveIndex=None,
                                        **burn_only_purchase(buy['before'], buy['after']))
        result['buyCreatorPayments'] = {}
    else:
        buy_index = args.buy_move_index
        require(buy_index is None or 0 <= buy_index < 2**32, 'buy move index outside native u32')
        buy_fields = [SMOL, args.buy_tx, str(buy['after']['stateDaa'])]
        def buy_queue(block, role=None, body=None):
            fields = [*buy_fields, 'auto-creator' if buy_index is None else str(buy_index)]
            if role is not None:
                fields += ['--leg', role]
            if body is not None:
                fields.append(body)
            return read_committed_state(args.fixture, config, 'testnet-12', peers, block, '--read-t12-sell-payout', fields)
        next_cut, buy_after = buy_queue(buy['child'])
        buy_index = buy_after['moveIndex']
        prior_cut, buy_before = buy_queue(buy['acceptingBlock'])
        require(next_cut == buy['afterCarriage'] and prior_cut == buy['beforeCarriage'],
                'buy fee snapshots differ from order acceptance')
        buy_fees = order_creator_fees(buy_before['creatorFees'], buy_after['creatorFees'], buy['quote']['creatorSompi'])
        result['buyCreatorFees'] = dict(orderTx=args.buy_tx, moveIndex=buy_index, **buy_fees)
        result['buyCreatorPayments'] = order_fee_payments(
            chain, buy['acceptingBlock'], buy_fees, buy_queue,
            lambda block, role: buy_queue(block, role, sale_body(block, 'buy-fee-' + block + '.json')),
            accepted_coinbase, used_outputs)
    result['servicePayments'] = service_payments(chain, award_block, result['serviceAccrual']['credits'],
                                                following, service_queue, service_body, accepted_coinbase)
    closing_view = observe(peers, args.end)
    require(closing_view['checkpoint'] == last['checkpoint'] and observer_contract(closing_view) == contract,
            'terminal state changed during payout proof')
    if not result['orderNetworkFeesVerified']:
        write_new(args.output/'order-payout-evidence.json', result)
    result['orderCashFlow'] = order_cash_flow(result['acceptedOrders'], movements)
    write_new(args.output/'order-series.json',result)
    return result


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--ports',type=int,nargs=4,required=True)
    parser.add_argument('--fixture',type=Path,required=True)
    parser.add_argument('--profile', type=Path, help='Public testnet-12 override JSON for Final and settlement. Omit for compiled parameters')
    parser.add_argument('--output',type=Path,required=True)
    parser.add_argument('--max-blocks',type=int,default=4096)
    parser.add_argument('--funding-block', type=hash64, action='append', default=[],
                        help='block containing an order input transaction; repeat to verify both native network fees')
    parser.add_argument('--buy-move-index', type=int,
                        help='exact purchase move index; required when no creator payout row was queued or discovery exceeds 1023')
    parser.add_argument('--sell-move-index', type=int,
                        help='exact native market move index (default: search indices 0 through 1023)')
    parser.add_argument('--attempt',required=True)
    parser.add_argument('--distribution-only', action='store_true', help='verify the reward distribution before any market orders')
    for field in ('buy-source','buy-tx','sell-source','sell-tx'):
        parser.add_argument('--'+field,type=hash64)
    for field in ('claim','marker','final-child','end'):
        parser.add_argument('--'+field,type=hash64,required=True)
    args = parser.parse_args()
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=p,timeout=90))) for p in args.ports]
        print(json.dumps(collect(args,peers),indent=2))
