"""Compare one private MOE3 award on three local peers without creating a snapshot."""
import argparse
from contextlib import ExitStack, closing
from io import BytesIO
import json
from pathlib import Path
import subprocess

from misaka_wrpc_json import WsRpc
from palw_devnet_spent import pinned_carriage
from protected_claim_observation import block_read, chain_read, hash64, require


def read_state(args, peers, block, command, fields):
    with BytesIO() as data:
        capture = pinned_carriage(peers[0], block, data)
        for peer in peers[1:]:
            require(pinned_carriage(peer, block) == capture, 'selected state carriage differs across peers')
        raw = subprocess.check_output([
            args.reader.resolve(), command, args.config.resolve(), 'fow1-public-final-v1', '/dev/stdin',
            capture['parent'], capture['root'], *fields
        ], input=data.getvalue(), timeout=60)
    result = json.loads(raw)
    for peer in peers:
        view = block_read(peer, block)
        require(view['verboseData']['selectedParentHash'] == capture['parent']
                and view['header']['palwStateRoot'] == result['committedRoot'], 'header opening mismatch')
    return capture, result


def funding_output(args, peers, award):
    source, block = hash64(award['source']), hash64(award['awardBlock'])
    bodies = []
    for block_hash in (source, block):
        body = block_read(peers[0], block_hash, transactions=True)
        if block_hash == block:
            require(body['verboseData']['selectedParentHash'] == source, 'award does not select funding source')
        bodies.append([body['header'], body['transactions']])
    raw = subprocess.check_output([
        args.reader.resolve(), '--read-moe3-funding', args.config.resolve(), source, block, args.claim, args.attempt,
        args.reservation, str(award['coinbaseSompi'])
    ], input=json.dumps(bodies, separators=(',', ':')).encode(), timeout=60)
    for peer in peers[1:]:
        require(block_read(peer, block)['verboseData']['selectedParentHash'] == source,
                'peer disagrees on award funding parent')
    return json.loads(raw)


def check_trade(before, after, award):
    purchase, lp_cash = award['purchaseSompi'], award['lpCashSompi']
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
    for key, change in changes.items():
        require(int(after[key]) - int(before[key]) == change, f'incorrect settlement change in {key}')


def observe(args):
    require(len(set(args.ports)) == 3, 'expected three distinct local peer ports')
    with ExitStack() as stack:
        peers = [stack.enter_context(closing(WsRpc(port=port))) for port in args.ports]

        def sinks():
            return [hash64(p.call('getBlockDagInfo')['sink']) for p in peers]

        selected = sinks()
        require(len(set(selected)) == 1, 'peers disagree on the selected tip')
        tip = selected[0]
        capture, award = read_state(args, peers, tip, '--read-moe3-award',
                                    [args.claim, args.attempt, args.work, args.model, args.reservation])
        identities = [p.call('getPalwNodeStatus') for p in peers]
        require(all(p['pruningImportStable'] and p['genesisHash'] == award['genesisHash']
                    and p['consensusParamsId'] == award['consensusParamsId'] for p in identities),
                'peer genesis, profile, or import status mismatch')
        terminal = hash64(award['marketTerminal'])
        path = chain_read(peers[0], terminal, 4096, tip=tip, include_transactions=False)['addedChainBlockHashes']
        require(path, 'need a selected child committing the filled award')
        fields = [args.model, hash64(award['minerTx']), str(award['minerIndex'])]
        before_cut, before = read_state(args, peers, terminal, '--read-moe3-market', fields)
        after_cut, after = read_state(args, peers, path[0], '--read-moe3-market', fields)
        require(after_cut['parent'] == terminal, 'missing immediate market settlement edge')
        require(terminal == award['awardBlock'] or before_cut['parent'] == award['awardBlock'],
                'market fill is outside the original award or its single retry block')
        check_trade(before, after, award)
        funding = funding_output(args, peers, award)
        require(sinks() == selected, 'selected tip moved during capture')
        return dict(ports=args.ports, selectedTip=tip, carriage=capture, award=award, funding=funding,
                    marketTransition=dict(block=terminal, child=path[0], beforeCarriage=before_cut, before=before,
                                          afterCarriage=after_cut, after=after))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('reader', type=Path)
    parser.add_argument('config', type=Path)
    for field in ('claim', 'attempt', 'work', 'model', 'reservation'):
        parser.add_argument(field)
    parser.add_argument('--ports', type=int, nargs=3, required=True)
    print(json.dumps(observe(parser.parse_args()), indent=2))
