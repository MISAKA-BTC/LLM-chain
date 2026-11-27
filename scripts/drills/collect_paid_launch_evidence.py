"""Join Final, first relay, settlement and pruned restore evidence for one local paid trial."""
import argparse
import hashlib
import json
from pathlib import Path

from paid_moe3_source import publish
from protected_claim_observation import hash64, require


def collect(args):
    digests = {}

    def read(path):
        raw = path.read_bytes()
        digests[str(path.resolve())] = hashlib.sha256(raw).hexdigest()
        return json.loads(raw)

    final = read(args.trial / 'result.json')
    packet = read(args.trial / 'final-submitted.json')['packet']
    relay = read(args.relay)
    observation = read(args.settlement)
    ledger = read(args.stopped)
    measurements = read(args.restore)
    award = observation['award']
    identity = {k: final[k] for k in ('claim', 'work', 'attempt', 'genesis')}
    require(all(award[k] == final[k] for k in ('claim', 'work', 'attempt'))
            and award['reservation'] == packet['reservation'] and award['genesisHash'] == final['genesis']
            and final['state']['workOwner'] == final['state']['attemptOwner'] == final['claim'],
            'Final rights or original reservation differs from the settled award')
    require(relay['report']['type'] == 'success' and len(set(relay['nodeIds'])) == 3
            and set(map(int, relay['selectedAfterMs'])) == set(observation['ports'])
            and dict(zip(relay['ports'], relay['nodeIds'])) == dict(zip(observation['ports'], observation['nodeIds']))
            and relay['source'] == award['source'] and relay['awardBlock'] == award['awardBlock']
            and relay['genesis'] == final['genesis'] and relay['consensusParamsId'] == award['consensusParamsId'],
            'first relay and settlement identify different peers, award or network')
    tip = hash64(observation['selectedTip'])
    handoff = ledger['handoff']
    require(ledger['matchingPeers'] == 3 and ledger['utxoRows'] > 0
            and ledger['selectedTip'] == handoff['tip'] == observation['settlement']['selectedTip'] == tip
            and handoff['claim'] == final['claim'] and handoff['awardBlock'] == award['awardBlock']
            and handoff['profile'] == 'fow1-paid-qf1-v1' and handoff['genesis'] == final['genesis']
            and handoff['consensusParamsId'] == award['consensusParamsId'], 'stopped ledger differs from the paid trial')
    market, restored = measurements['market'], measurements['stopped']
    require(all(run['exitCode'] == 0 and 'error' not in run for run in (market, restored))
            and restored['fullEconomicInventory'] and market['physicalReclaimObserved'],
            'required pruned inventory or physical recovery is missing')
    source = restored['handoff']
    for key, restored_key in [('tip', 'sourceTip'), ('stateRoot', 'sourceRoot'), ('claim', 'claim'),
                              ('awardBlock', 'awardBlock'), ('genesis', 'genesis'), ('consensusParamsId', 'consensusParamsId')]:
        require(handoff[key] == source[restored_key], 'restore input differs at ' + key)
    require(market['binarySha256'] == restored['binarySha256'], 'storage results use different fixture binaries')
    return dict(profile=handoff['profile'], **identity, consensusParamsId=award['consensusParamsId'],
                awardBlock=relay['awardBlock'], source=relay['source'], selectedTip=tip, appliedStateRoot=hash64(handoff['stateRoot']),
                utxoRows=ledger['utxoRows'], multiset=ledger['multiset'], settlement=observation['settlement'],
                physicalReclaim=market['phases']['gc'], restoration=[row['stage'] for row in restored['checkpoints']],
                evidenceSha256=digests)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    for field in ('trial', 'relay', 'settlement', 'stopped', 'restore', 'output'):
        parser.add_argument(field, type=Path)
    args = parser.parse_args()
    publish(args.output, collect(args))
