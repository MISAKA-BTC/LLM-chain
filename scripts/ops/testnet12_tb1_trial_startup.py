"""Bootstrap the four trial_local --heartbeat nodes up to a selected DAA.

Use PYTHONPATH=scripts/ops:scripts/drills. The isolated nonce worker must
already be available. This is the unsigned, pre-funding stage only. The
existing progress controller owns the permit, clock, lock and stop checks.
A peer repair never authorizes another block or a transaction. Use Startup
in place of Progress for subsequent empty beats up to the reviewed opening.
"""
import argparse
from contextlib import ExitStack
from hashlib import sha256
import os
from pathlib import Path
import signal

import testnet12_tb1_trial_progress as progress
from testnet12_public_fence_preflight import require
from testnet12_tb1_trial_fleet import _selected_body
from testnet12_tb1_isolated_holders import tb


def pending_split(controller, source, packet_bytes, sent):
    """Inspect a previously submitted tb1-isolated-split, never sign or send.

    Use a locked Progress on the original four observers. The caller supplies
    the verified genesis float or before_split result and its send record.
    This returns pins for Progress.transaction only while the original is
    pending. An inclusion or uncertain send needs separate reconciliation.
    """
    before = controller.fleet(synced=True)
    require(len(controller.peers) == 4 and controller.after['network'] == 'devnet-1'
            and controller.after['genesis'] != tb.GENESIS and controller.after['build']['privateIntegrationClock'] is True
            and sent['parent'] == before and sent['sha256'] == sha256(packet_bytes).hexdigest(),
            'different split send or selected parent')
    packet = progress.decode(packet_bytes)
    tx = packet['transaction']
    txid = progress.carrier.transaction_hash(tx, identifier=True)
    signed = progress.carrier.transaction_hash(tx)
    inputs, outputs = tx['inputs'], tx['outputs']
    coin = source['utxoEntry']
    # Match the private Rust example for both untouched and post-binding floats.
    per, extra = divmod(tb.uint(coin['amount']) - 1_000_000, 16)
    require(txid == packet['transactionId'] == sent['txid'] and signed == sent['signed']
            and packet['feeSompi'] == 1_000_000 and tx['subnetworkId'] == '00'*20 and not tx['payload']
            and len(inputs) == 1 and inputs[0]['signatureScript'] and inputs[0]['previousOutpoint'] == source['outpoint']
            and per > 0 and [o['value'] for o in outputs] == [per+extra]+[per]*15
            and all(o['scriptPublicKey'] == coin['scriptPublicKey'] for o in outputs), 'changed signed self-split')
    require(progress.pending(controller.peers, before['sink'], txid)['signedHash'] == signed
            and controller.fleet(synced=True) == before, 'different pending self-split or moving parent')
    return dict(parent=before['sink'], virtual=before['virtual'], txid=txid, signed_hash=signed)


# A missing loopback link and a slow block are different observations.
# Only repair mutually absent links early. Preserve the relay grace period.
RECONNECT_SECONDS = 1
RELAY_SECONDS = 5


class Startup(progress.Progress):
    parent = None

    def __init__(self, local, root, stack, timeout):
        require(local.HOST == '127.0.0.1', 'expected loopback trial')
        cfg, _, after = local.load_session(root, launch=True)
        require(after['network'] == 'devnet-1' and after['genesis'] != tb.GENESIS
                and after['build']['privateIntegrationClock'] is True, 'expected isolated 316 trial')
        super().__init__(local, root, stack, timeout)
        require((cfg, after) == (self.cfg, self.after), 'changed startup build or profile')
        self.check()

    def check(self):
        super().check()
        require(not any(os.path.lexists(self.root/name) for name in ('opening.json', 'funded-plan.json', 'runtime'))
                and not any(self.root.glob('split-intent-*')) and not any(self.root.glob('tb1-split-*')),
                'startup has handed off to funding')

    def transaction(self, *args, **kwargs):
        raise ValueError('startup cannot carry a transaction')

    def beat(self, before, steps, request=None):
        require(self.parent is None and request is None, 'only an empty startup beat is allowed')
        self.parent = dict(before)
        try:
            return super().beat(before, steps)
        finally:
            self.parent = None

    def _rows(self):
        self.check()
        ids = self.connected['peers']
        rows = list(self.pool.map(lambda i: progress.sample(self.peers[i], self.after, ids, i), range(4)))
        epochs = [row[0] for row in rows]
        require(self.epochs in (None, epochs), 'observer import epoch changed')
        self.epochs = epochs
        self.check()
        return rows

    def fleet(self, *, synced=False):
        waiting, since, checked = None, None, None
        while True:
            rows = self._rows()
            if all(stable and point == rows[0][2] and (ready or not synced) for _, ready, point, stable in rows):
                return rows[0][2]
            now = progress.time.monotonic()
            if rows != waiting:
                waiting, since, checked = rows, now, now
            elif self.parent and now - since >= RELAY_SECONDS:
                self._repair(rows, allow_relay=True)
            elif self.parent and now - checked >= RECONNECT_SECONDS:
                checked = now
                self._repair(rows, allow_relay=False)
            progress.time.sleep(.1)

    def _pin(self, child):
        self.check()
        before = self.parent
        require(before and self.epochs == [0]*4 and progress.binding(self.local, self.root, self.cfg, self.after) == self.connected,
                'changed launcher or imported startup session')
        require(progress.read(self.path, private=True) == progress.canonical(
            dict(coinbaseOnlySink=before['sink'], daa=before['virtual'])), 'not the original empty permit')
        if child != before:
            progress.verify_child(before, child)
            require(child['blue'] == before['blue']+1
                    and progress.read(self.path.with_suffix('.submitted-child'), private=True).hex()
                    == before['sink']+child['sink'], 'different native startup child')

    def _links(self):
        result = []
        ids = self.connected['peers']
        for i, peer in enumerate(self.peers):
            links = [item['id'] for item in peer.call('getConnectedPeerInfo', {})['peerInfo']]
            require(len(set(links)) == len(links) and set(links) <= set(ids[:1] if i else ids[1:]),
                    'unexpected startup connection')
            result.append(set(links))
        return result

    def _repair(self, rows, *, allow_relay):
        """Restore a missing permanent edge or repeat the hub's exact native block."""
        before, child = self.parent, rows[0][2]
        if any(row[2] not in (before, child) for row in rows):
            return  # Never relay across an unrelated or moving selection.
        links = self._links()
        ids = self.connected['peers']
        if not allow_relay and not any(not links[i] and ids[i] not in links[0] for i in range(1, 4)):
            return
        self._pin(child)
        for i in range(1, 4):
            if not links[i] and ids[i] not in links[0]:
                action = 'reconnect'
            elif allow_relay and child != before and rows[i][2] == before and all(row[3] for row in rows):
                action = 'relay'
            else:
                continue
            # One attempt per pinned parent, action and leaf, even across a
            # timeout or restart. Never treat an RPC return as convergence.
            intent = self.directory/f"startup-{action}-{before['sink']}-{i}.json"
            if os.path.lexists(intent):
                continue
            data = dict(action=action, genesis=self.after['genesis'], parent=before, hub=ids[0], leaf=ids[i], observed=child)
            if action == 'relay':
                body = _selected_body(self.peers[0], child)
                require(len(body['transactions']) == 1 and body['header']['parentsByLevel'][0] == [before['sink']]
                        and body['verboseData']['selectedParentHash'] == before['sink'], 'different startup body')
            if self._rows() != rows or self._links() != links:
                return
            self._pin(child)
            progress.issue_once(intent, data)
            if self._rows() != rows or self._links() != links:
                return
            self._pin(child)
            if action == 'relay':
                reply = self.peers[i].call('submitBlock', dict(block=body, allowNonDAABlocks=False))
                require(reply['report']['type'] == 'success', 'startup relay not confirmed')
            else:
                hub = dict(ip=self.local.HOST, port=self.cfg['ports'][0][0])
                self.peers[i].call('addPeer', dict(peerAddress=hub, isPermanent=True))
            self.record(startupAttempt=data)
            return


def main():
    import testnet12_tb1_trial_local as local

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--root', type=Path, required=True)
    parser.add_argument('--target-daa', type=int, required=True)
    parser.add_argument('--max-blocks', type=int, required=True)
    parser.add_argument('--timeout', type=int, required=True)
    args = parser.parse_args()
    require(0 < args.timeout < 2**63 and args.target_daa > 0, 'invalid startup bound')
    os.umask(0o077)
    with ExitStack() as stack:
        startup = Startup(local, args.root, stack, args.timeout)
        require(not any(args.root.glob('unspent-*.json')), 'initial observation already exists')

        def stop(*_):
            startup.interrupted = True

        for sig in (signal.SIGINT, signal.SIGTERM):
            stack.callback(signal.signal, sig, signal.signal(sig, stop))
        try:
            result = startup.advance(args.target_daa, args.max_blocks, 60)
            startup.check()
            observation = local.observe(args.root)
            require(observation['selected'] == result['selected']['sink']
                    and startup.fleet(synced=True) == result['selected'], 'startup selection moved')
        except Exception as exc:
            startup.record(failure=str(exc))
            raise
        print(progress.canonical(dict(progress=result, observation=observation)).decode(), flush=True)


if __name__ == '__main__':
    main()
