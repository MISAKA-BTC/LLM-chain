"""Compare one private MOE3 award on three local peers without creating a snapshot."""
from paid_profiles import PAID_PROFILES
import argparse
from contextlib import ExitStack, closing
from io import BytesIO
import json
from pathlib import Path
import subprocess
from tempfile import NamedTemporaryFile

from misaka_wrpc_json import WsRpc
from rfc12_acceptance_observe import rfc12_state_value
from palw_devnet_spent import pinned_carriage
from protected_claim_observation import block_read, chain_read, hash64, require


class AwaitingSettlement(ValueError):
    """A later selected block can accept the remaining payment or advance finality."""


def read_state(args, peers, block, command, fields):
    return read_committed_state(args.reader, args.config.resolve(), args.profile, peers, block, command, fields)


def read_committed_state(reader, config, profile, peers, block, command, fields):
    with BytesIO() as data:
        capture = pinned_carriage(peers[0], block, data)
        for peer in peers[1:]:
            require(pinned_carriage(peer, block) == capture, 'selected state carriage differs across peers')
        raw = subprocess.check_output([
            reader.resolve(), command, config, profile, '/dev/stdin',
            capture['parent'], capture['root'], *fields
        ], input=data.getvalue(), timeout=60)
    result = json.loads(raw)
    for peer in peers:
        view = block_read(peer, block)
        require(view['verboseData']['selectedParentHash'] == capture['parent']
                and view['header']['palwStateRoot'] == result['committedRoot'], 'header opening mismatch')
    return capture, result


def funding_output(args, peers, award, tip):
    source, block = hash64(award['source']), hash64(award['awardBlock'])
    bodies = []
    for block_hash in (source, block):
        body = block_read(peers[0], block_hash, transactions=True)
        if block_hash == block:
            require(body['verboseData']['selectedParentHash'] == source, 'award does not select funding source')
        bodies.append([body['header'], body['transactions']])
    raw = subprocess.check_output([
        args.reader.resolve(), '--read-moe3-funding', args.config.resolve(), '--profile', args.profile, source, block, args.claim, args.attempt,
        args.reservation, str(award['coinbaseSompi'])
    ], input=json.dumps(bodies, separators=(',', ':')).encode(), timeout=60)
    funding = json.loads(raw)
    outpoint = f"{funding['fundingTx']}:{funding['fundingIndex']}"
    child = None
    entry = None
    for peer in peers:
        require(block_read(peer, block)['verboseData']['selectedParentHash'] == source,
                'peer disagrees on award funding parent')
        suffix = chain_read(peer, block, 4096, tip=tip)
        require(suffix['addedChainBlockHashes'], 'funding output has no selected acceptance yet')
        accepting = suffix['addedChainBlockHashes'][0]
        require(child is None or child == accepting, 'peers disagree on funding acceptance')
        child = accepting
        accepted = [r for r in suffix['acceptedTransactionIds'] if r['acceptingBlockHash'] == child]
        require(len(accepted) == 1 and accepted[0]['acceptedTransactionIds'].count(funding['fundingTx']) == 1,
                'funding coinbase was not accepted exactly once')
        view = rfc12_state_value(peer, [outpoint])
        required = dict(amount=funding['outputSompi'], scriptPublicKey=funding['scriptPublicKey'], isCoinbase=True,
                        blockDaaScore=block_read(peer, child)['header']['daaScore'])
        require(view['virtualSelectedParent'] == tip and view['pointStates'][outpoint] == required,
                'funding UTXO differs from the accepted award coinbase')
        require(entry is None or entry == required, 'peers disagree on the accepted funding output')
        entry = required
    return dict(**funding, acceptingBlock=child, outpoint=outpoint, utxoAtTip=entry)


def service_outputs(args, peers, award, funding, tip):
    require(award['bftPaid'] and min(award['panelSompi'], award['bftSompi']) > 0,
            'the integrated fixture needs funded Panel and BFT service legs')
    close = block_read(peers[0], funding['close'], transactions=True)
    with NamedTemporaryFile(mode='w', suffix='.json') as stream:
        json.dump(close, stream, separators=(',', ':'))
        stream.flush()
        cut, plan = read_state(args, peers, award['awardBlock'], '--read-moe3-service', [
            args.claim, award['minerTx'], str(award['minerIndex']), funding['close'], stream.name,
            str(award['panelSompi']), str(award['bftSompi']), award['bftAuthority']
        ])
    require(cut['parent'] == award['source'], 'service plan read at a different source')
    expected, scripts = {}, {}
    for role in ('panel', 'bft'):
        rows = plan[role]
        require(rows and sum(row['amount'] for row in rows) == award[role + 'Sompi'], 'incomplete service allocation')
        for row in rows:
            if row['amount']:
                payee = row['payload']
                scripts[payee] = row['script']
                expected[payee] = expected.get(payee, 0) + row['amount']

    path = chain_read(peers[0], award['awardBlock'], 4096, tip=tip)
    children = path['addedChainBlockHashes']
    remaining = expected.copy()
    points, batches = {}, []
    parent = award['awardBlock']
    for payment, accepting in zip(children, children[1:]):
        cut_queue, queue = read_state(args, peers, payment, '--read-moe3-queue', list(remaining))
        require(cut_queue['parent'] == parent and {r['payload']: r['amount'] for r in queue['rows']} == remaining,
                'isolated award service amounts differ from the pending queue')
        due = [r['payload'] for r in queue['rows'] if r['scheduled']]
        if due:
            body = block_read(peers[0], payment, transactions=True)
            coinbase = body['transactions'][0]
            txid = hash64(coinbase['verboseData']['transactionId'])
            records = [r for r in path['acceptedTransactionIds'] if r['acceptingBlockHash'] == accepting]
            require(len(records) == 1 and records[0]['acceptedTransactionIds'].count(txid) == 1,
                    'payment coinbase acceptance missing')
            accepted = block_read(peers[0], accepting)
            require(accepted['verboseData']['selectedParentHash'] == payment, 'payment acceptance parent differs')
            daa = accepted['header']['daaScore']
            for payee in due:
                script, amount = scripts[payee], remaining.pop(payee)
                indices = [i for i, out in enumerate(coinbase['outputs'])
                           if out['scriptPublicKey'] == script and out['value'] == amount]
                require(len(indices) == 1, 'expected one identifiable service output per funded payee')
                points[f'{txid}:{indices[0]}'] = dict(isCoinbase=True, amount=amount, scriptPublicKey=script, blockDaaScore=daa)
            batches.append(dict(queue=cut_queue, paymentBlock=payment, acceptingBlock=accepting, payees=due))
        if not remaining:
            break
        parent = payment
    if remaining:
        raise AwaitingSettlement('selected chain does not yet include all accepted service payments')
    keys = list(points)
    for peer in peers:
        for start in range(0, len(keys), 64):
            chunk = keys[start:start+64]
            view = rfc12_state_value(peer, chunk)
            require(view['virtualSelectedParent'] == tip and view['pointStates'] == {k: points[k] for k in chunk},
                    'a service UTXO differs at the selected tip')
    return dict(plan=plan, sourceCarriage=cut, batches=batches, outputs=points)


def selected_archive_header(peer, block):
    row = peer.call('getBlock', {'hash': hash64(block), 'includeTransactions': False})['block']
    require(row['header']['hash'] == row['verboseData']['hash'] == block and row['verboseData']['isChainBlock'] is True,
            'archival header is outside the selected payment chain')
    return row['header']


def settled_payments(peers, tip, payments):
    """Date the final service output by the block accepting its coinbase."""
    last = payments['batches'][-1]['acceptingBlock']
    accepting_header = selected_archive_header(peers[0], last)
    accepted = accepting_header['daaScore']
    require(accepted == max(row['blockDaaScore'] for row in payments['outputs'].values()),
            'latest service acceptance differs from the observed UTXOs')
    sink_daa = block_read(peers[0], tip)['header']['daaScore']
    agreed = None
    for peer in peers:
        require(hash64(peer.call('getBlockDagInfo')['sink']) == tip, 'settlement read started at another tip')
        row = peer.call('getPalwSettlement', dict(daaScore=accepted))
        require(row['daaScore'] == accepted and row['sinkDaa'] == sink_daa, 'settlement read has a different cut')
        if not (row['available'] is True and row['settled'] is True):
            raise AwaitingSettlement('latest service payment is not settled at the recorded tip')
        evidence = dict(acceptedBlock=last, acceptedDaa=accepted, selectedTip=tip, sinkDaa=sink_daa,
                        depth=row['depth'], depthIsLowerBound=row['depthIsLowerBound'], retiredAt=row.get('dnsRetiredAt'))
        if evidence['retiredAt'] is None:
            # The RPC settles a DAA score. Several selected blocks can share it.
            if row['safeFrontierBlueScore'] < accepting_header['blueScore']:
                raise AwaitingSettlement('PALW frontier has not reached the accepting block')
            require(row['safeFrontierDaa'] >= accepted, 'PALW frontier has not reached the payment')
            evidence.update(safeFrontierDaa=row['safeFrontierDaa'], safeFrontierBlueScore=row['safeFrontierBlueScore'])
        else:
            snapshot = row['nativeSettlement']
            require(snapshot['generation'] == tip and snapshot['retirementDaa'] == evidence['retiredAt'],
                    'native settlement snapshot belongs to another generation or ruleset')
            safe = hash64(snapshot['safe'])
            # last and safe both belong to the archive's selected chain at the
            # agreed tip. Strict DAA order establishes which one came first.
            safe_header = selected_archive_header(peers[0], safe)
            require(safe_header['daaScore'] > accepted, 'native safe block does not cover the payment DAA')
            evidence.update(safeBlock=safe, safeDaa=safe_header['daaScore'],
                            policyId=snapshot['policyId'], generation=snapshot['generation'])
        require(hash64(peer.call('getBlockDagInfo')['sink']) == tip, 'tip changed during settlement read')
        require(agreed is None or agreed == evidence, 'peers disagree on the payment settlement frontier')
        agreed = evidence
    return agreed


def position_recipient(award):
    destination = award.get('positionDestination', 'bond')
    if destination == 'wallet':
        return hash64(award.get('positionRecipient'))
    require(destination == 'bond' and award.get('positionRecipient') is None,
            'invalid original POSITION destination')
    return None


def check_trade(before, after, award):
    # This observation covers a single market edge. Mixed edges require the
    # ordered LP journal, never infer a credit from the current balance.
    recipient = position_recipient(award)
    purchase, lp_cash = award['purchaseSompi'], award['lpCashSompi']
    coinbase = award['coinbaseSompi']
    panel, bft = award['panelSompi'], award['bftSompi']
    lp_purchase = coinbase // 5
    miner_budget = purchase - lp_purchase
    require(coinbase > 0 and panel == bft == coinbase // 20 and lp_cash == lp_purchase
            and miner_budget == coinbase - panel - bft - 2 * lp_purchase,
            'market and worker legs do not allocate every source sompi')
    for cut in (before, after):
        require(int(cut['realCash']) >= int(cut['seedFloor']) >= 0 and int(cut['virtualCash']) >= 0,
                'selected market reserve violates the seed floor')
        require(int(cut['inventory']) >= 1 and int(cut['retired']) >= 0
                and 0 <= int(cut['minerPosition']) <= int(cut['holders']),
                'invalid POSITION balance or inventory')
        require(sum(int(cut[k]) for k in ('inventory', 'holders', 'retired')) == int(cut['issued']),
                'selected market POSITION supply does not close')
    inventory = int(before['inventory'])
    reserve = int(before['virtualCash']) + int(before['realCash'])
    require(purchase > 0 and reserve > 0, 'missing purchase or reserve')
    gross = inventory * purchase // (reserve + purchase)
    lp = gross * lp_cash // purchase
    miner = gross - lp
    require(min(lp, miner) > 0 and [gross, lp, miner] == [
        int(award[k]) for k in ('grossAtoms', 'lpAtoms', 'minerAtoms')
    ], 'actual market fill differs from the parent quote')
    changes = dict(realCash=purchase + lp_cash, inventory=-miner, holders=miner, minerPosition=miner,
                   virtualCash=0, seedFloor=0, issued=0, retired=0)
    if recipient is not None:
        for cut in (before, after):
            require(cut.get('positionRecipient') == recipient and cut.get('walletAtoms') is not None
                    and cut.get('walletNonce') is not None, 'missing original Wallet position or nonce')
            require(0 <= int(cut['walletAtoms']) <= int(cut['holders']) - int(cut['minerPosition'])
                    and 0 <= int(cut['walletNonce']) < 2**64, 'invalid Wallet and Bond holdings')
        changes.update(minerPosition=0, walletAtoms=miner, walletNonce=0)
    else:
        require(all(cut.get('positionRecipient') is None for cut in (before, after)),
                'unexpected Wallet observations for a Bond award')
    for key, change in changes.items():
        require(int(after[key]) - int(before[key]) == change, f'incorrect settlement change in {key}')
    return dict(atomsPerPosition=100_000_000, sourceSompi=coinbase, minerPurchaseSompi=miner_budget,
                lpPurchaseSompi=lp_purchase, lpCashSompi=lp_cash, panelSompi=panel, bftSompi=bft,
                grossAtoms=str(gross), permanentLpAtoms=str(lp), minerAtoms=str(miner))


def recheck_payment_edges(peers, tip, award, early):
    require({k: v for k, v in award.items() if k != 'committedRoot'} ==
            {k: v for k, v in early['award'].items() if k != 'committedRoot'},
            'original paid award changed after payment acceptance')
    selected_archive_header(peers[0], early['selectedTip'])
    funding, services = early['funding'], early['servicePayments']
    require(funding['outpoint'] not in services['outputs'], 'funding and service output overlap')
    outputs = {funding['outpoint']: funding['utxoAtTip'], **services['outputs']}
    keys = list(outputs)
    for peer in peers:
        for offset in range(0, len(keys), 64):
            chunk = keys[offset:offset + 64]
            current = rfc12_state_value(peer, chunk)
            require(current['virtualSelectedParent'] == tip and current['pointStates'] == {k: outputs[k] for k in chunk},
                    'accepted paid outputs differ at the final selected tip')


def observe(args, *, payments_only=False, early=None, data_directories=None):
    require(len(set(args.ports)) == 3, 'expected three distinct local peer ports')
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=port))) for port in args.ports]

        def sinks():
            return [hash64(p.call('getBlockDagInfo')['sink']) for p in peers]

        node_ids = [peer.call('getInfo')['p2pId'] for peer in peers]
        require(all(node_ids) and len(set(node_ids)) == 3, 'expected three independent node identities')
        selected = sinks()
        require(len(set(selected)) == 1, 'peers disagree on the selected tip')
        tip = selected[0]
        capture, award = read_state(args, peers, tip, '--read-moe3-award',
                                    [args.claim, args.attempt, args.work, args.model, args.reservation])
        identities = [p.call('getPalwNodeStatus') for p in peers]
        require(all(p['pruningImportStable'] and p['genesisHash'] == award['genesisHash']
                    and p['consensusParamsId'] == award['consensusParamsId'] for p in identities),
                'peer genesis, profile, or import status mismatch')
        if early is not None:
            require(not payments_only, 'settlement needs a payment observation')
            if early['nodeIds'] != node_ids or early['ports'] != args.ports:
                require(data_directories is not None and len(data_directories) == 3
                        and early.get('dataDirectories') == data_directories
                        and len({(d['device'], d['inode']) for d in data_directories}) == 3,
                        'payment and settlement cuts belong to different ledgers')
                for peer in peers:
                    selected_archive_header(peer, early['selectedTip'])
            recheck_payment_edges(peers, tip, award, early)
            settlement = settled_payments(peers, tip, early['servicePayments'])
            require(sinks() == selected, 'selected tip moved during capture')
            return dict(early, paymentObservationTip=early['selectedTip'], selectedTip=tip, award=award, nodeIds=node_ids, ports=args.ports,
                        carriage=capture, settlement=settlement)
        terminal = hash64(award['marketTerminal'])
        path = chain_read(peers[0], terminal, 4096, tip=tip, include_transactions=False)['addedChainBlockHashes']
        require(path, 'need a selected child committing the filled award')
        fields = [args.model, hash64(award['minerTx']), str(award['minerIndex'])]
        if (recipient := position_recipient(award)) is not None:
            fields.append(recipient)
        before_cut, before = read_state(args, peers, terminal, '--read-moe3-market', fields)
        after_cut, after = read_state(args, peers, path[0], '--read-moe3-market', fields)
        require(after_cut['parent'] == terminal, 'missing immediate market settlement edge')
        require(terminal == award['awardBlock'] or before_cut['parent'] == award['awardBlock'],
                'market fill is outside the original award or its single retry block')
        allocation = check_trade(before, after, award)
        funding = funding_output(args, peers, award, tip)
        services = service_outputs(args, peers, award, funding, tip)
        settlement = None if payments_only else settled_payments(peers, tip, services)
        require(sinks() == selected, 'selected tip moved during capture')
        return dict(allocation=allocation, ports=args.ports, nodeIds=node_ids, selectedTip=tip, carriage=capture, award=award, funding=funding, servicePayments=services, settlement=settlement,
                    marketTransition=dict(block=terminal, child=path[0], beforeCarriage=before_cut, before=before,
                                          afterCarriage=after_cut, after=after))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('reader', type=Path)
    parser.add_argument('config', type=Path)
    for field in ('claim', 'attempt', 'work', 'model', 'reservation'):
        parser.add_argument(field)
    parser.add_argument('--profile', choices=('fow1-public-final-v1', *PAID_PROFILES), default='fow1-public-final-v1')
    parser.add_argument('--ports', type=int, nargs=3, required=True)
    print(json.dumps(observe(parser.parse_args()), indent=2))
