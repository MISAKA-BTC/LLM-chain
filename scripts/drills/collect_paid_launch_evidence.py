"""Join Final, first relay, settlement and pruned restore evidence for one local paid trial."""
import argparse
import hashlib
import json
from pathlib import Path

from check_moe3_award import check_trade
from check_pruned_retention_cycles import paid_material_cycles
from paid_moe3_source import publish
from paid_profiles import PAID_FAST, PAID_PROFILES
from pruned_launch_handoff import check_late_opening
from measure_pruned_market_fixture import FAST_PAID_ASSETS
from protected_claim_observation import hash64, require


def check_paid_award_link(final, packet, observation):
    award = observation['award']
    funding = observation['funding']
    require(packet['result']['work'] == final['work'] == award['work']
            and packet['result']['claim'] == final['claim'] == award['claim']
            and packet['attempt'] == final['attempt'] == award['attempt']
            and final['state']['workOwner'] == final['state']['attemptOwner'] == final['claim']
            and award['reservation'] == packet['reservation'] and award['genesisHash'] == final['genesis'],
            'Final rights or original reservation differs from the settled award')
    require(funding['close'] == packet['close'] == final['close'] and funding['slot'] == final['slot']
            and funding['sourceBlock'] == award['source'] and funding['awardBlock'] == award['awardBlock']
            and funding['allocatedSompi'] == award['coinbaseSompi'],
            'funded award reference differs from the Final close, slot, blocks or allocation')


def check_paid_consumer_cuts(final, replay_before, certificates, pending, after):
    for evidence, state in ((pending, replay_before), (after, final['state'])):
        opening, row = evidence['opening'], evidence['consumers']
        require(evidence['selectedChild'] == opening['sink'] and opening['execClose'] == final['close']
                and row['point'] == opening['point'] == opening['carriage']['parent'] == state['point']
                and opening['carriage']['root'] == state['stateRoot'] and opening['carriage']['sha256'] == state['carriageSha256']
                and row['claim'] == final['claim'] and row['work'] == final['work'],
                'consumer observation differs from the paid job or selected state')
    require(after['selectedChild'] == final['selectedChild'] and after['opening'] == certificates
            and pending['selectedChild'] != after['selectedChild'] and replay_before['daa'] < final['state']['daa'],
            'pending and Final consumer observations do not cover the ordered paid cuts')
    before = pending['consumers']
    flags = ('gateCertified', 'certifiedPayment', 'roundFinal', 'execCredited', 'workPaid', 'execSettled',
             'fundingTemplate', 'marketAward', 'replayVerified')
    require(all(before[k] is False for k in flags) and before['workOwner'] is None and before['attemptOwner'] is None,
            'a paid consumer advanced before Replay')
    end = after['consumers']
    require(end['replayVerified'] is True and end['workOwner'] == end['attemptOwner'] == final['claim'],
            'Final consumer rights differ from the paid claim')


def check_paid_court_collections(duties, genesis, award_claim, cuts):
    require(duties, 'missing accepted paid Court prosecution')
    linked = []
    judgements = set()
    for duty in duties:
        require(duty['stage'] == 'prosecute' and duty['genesis'] == genesis, 'Court prosecution belongs to another trial')
        receipt = duty['state']['courtCollection']
        judgement = hash64(receipt['judgement'])
        require(judgement not in judgements and hash64(receipt['claim']) == duty['claim'] != award_claim,
                'Court judgement repeated or linked to a different duty or the paid award')
        judgements.add(judgement)
        hash64(receipt['model'])
        hash64(receipt['plan'])
        require(all(type(receipt[k]) is int and receipt[k] >= 0 for k in (
                    'acceptedDaa', 'firstLotIndex', 'firstLotSequence', 'collectedSompi', 'finderAllocationSompi', 'initialBurnSompi'))
                and receipt['collectedSompi'] == duty['state']['collectedSompi'] > 0
                and receipt['finderAllocationSompi'] + receipt['initialBurnSompi'] == receipt['collectedSompi'],
                'invalid original Court debit or distribution')
        require(isinstance(receipt['fundingBond'], str) and receipt['fundingBond']
                and duty['accepted'] != duty['selectedChild'], 'missing Court funding bond or selected child of acceptance')
        for cut in cuts:
            rows = cut['courtCollections']
            require(isinstance(rows, list) and len(rows) == cut['inventory']['courtCollection']
                    and json.dumps([r for r in rows if r['judgement'] == judgement], sort_keys=True) == json.dumps([receipt], sort_keys=True),
                    'restored Court judgement or distribution differs from accepted prosecution')
        linked.append(dict(submitted=hash64(duty['submitted']), accepted=hash64(duty['accepted']),
                           selectedChild=hash64(duty['selectedChild']), committedRoot=hash64(duty['state']['committedRoot']), receipt=receipt))
    return linked


def check_paid_gate_c_lots(duties, genesis, cuts):
    require(duties and len(cuts) == 5, 'missing accepted Gate C attestation or restoration cut')

    def index_lots(rows):
        indexed, funding = {}, set()
        for lot in rows:
            key = (hash64(lot['claim']), hash64(lot['verifier']))
            hash64(lot['owner'])
            hash64(lot['model'])
            require(isinstance(lot['fundingBond'], str) and lot['fundingBond']
                    and type(lot['held']) is bool, 'invalid Gate C lot identity or hold')
            numeric = [lot['index'], lot['sequence'], lot['remainingSompi']]
            if lot['liabilityUntilDaa'] is not None:
                numeric.append(lot['liabilityUntilDaa'])
            require(all(type(n) is int and 0 <= n < 1 << 64 for n in numeric), 'invalid Gate C lot amount or deadline')
            location = (lot['fundingBond'], lot['index'])
            require(key not in indexed and location not in funding, 'duplicate Gate C duty or funding lot')
            indexed[key] = lot
            funding.add(location)
        return indexed

    linked, transactions = [], set()
    for duty in duties:
        state, lot = duty['state'], duty['state']['gateCLot']
        txid = hash64(duty['submitted'])
        require(duty['stage'] == 'attest' and duty['genesis'] == genesis and txid not in transactions
                and type(duty['card']) is int and duty['card'] >= 0 and state['drawn'] is True and state['attested'] is True
                and state['positiveAttestation'] is True and type(state['attestorLockSompi']) is int
                and state['attestorLockSompi'] == lot['remainingSompi']
                and state['claim'] == duty['claim'] == lot['claim'] and lot['held'] is True
                and type(state['gateCLotSompi']) is int and state['gateCLotSompi'] == lot['remainingSompi'] > 0
                and duty['accepted'] != duty['selectedChild'], 'invalid original Gate C attestation')
        linked.append(dict(submitted=txid, accepted=hash64(duty['accepted']), selectedChild=hash64(duty['selectedChild']),
                           committedRoot=hash64(state['committedRoot']), card=duty['card'], lot=lot))
        transactions.add(txid)
    expected = index_lots([r['lot'] for r in linked])
    for cut in cuts:
        rows, count = cut['gateCLots'], cut['inventory']['gateCLot']
        require(isinstance(rows, list) and type(count) is int and len(rows) == count, 'Gate C inventory count differs')
        actual = index_lots(rows)
        require(all(actual.get(key) == lot for key, lot in expected.items()),
                'restored Gate C lot differs from accepted attestation')
    return linked


COURT_ACCOUNTING_TEST = ('palw_state_v2::tests::bond_budget_fold_v1::'
                         'bmr1_priced_receipt_budget_keeps_actual_collateral_until_original_retention')


def check_accounting_fixture(record):
    require(record['test'] == COURT_ACCOUNTING_TEST and record['exitCode'] == 0
            and len(bytes.fromhex(record['binarySha256'])) == 32, 'missing independent Court accounting test')
    row = record['receipt']
    for key in ('judgement', 'claim', 'model'):
        hash64(row[key])
    amount = row['collectedSompi']
    require(type(amount) is int and amount > 0 and row['fundingBond']
            and row['collateralBefore'] - row['collateralAfter'] == amount
            and row['finderAllocationSompi'] == amount * 49 // 100 and row['initialBurnSompi'] == amount - row['finderAllocationSompi']
            and row['repeatCollectedSompi'] == 0, 'independent fixture has inconsistent debit, distribution or repeat')
    return record


def check_fast_collections(cuts):
    reference = cuts[0]['courtCollections']
    require(len({hash64(r['judgement']) for r in reference}) == len(reference),
            'missing or repeated funded native Court judgement')
    for row in reference:
        amount = row['collectedSompi']
        require(type(amount) is int and amount > 0 and row['finderAllocationSompi'] == amount * 49 // 100
                and row['initialBurnSompi'] == amount - row['finderAllocationSompi'],
                'invalid native collection or 49/51 distribution')
    for cut in cuts:
        require(cut['inventory']['courtCollection'] == len(reference) and cut['courtCollections'] == reference,
                'restored native Court collections differ from the stopped source')
    return reference


def check_fast_retirement(receipt, cuts):
    model, case = hash64(receipt['model']), hash64(receipt['caseId'])
    opening, closing = receipt['stages']
    state = closing['state']
    expected = {key: state[key] for key in ('model', 'caseId', 'terminal', 'quorum', 'burnedSompi', 'poolLive')}
    require(state['model'] == model and state['caseId'] == case and state['poolLive'] is False
            and hash64(opening['block']) == opening['state']['opening'] and opening['state']['terminal'] is None
            and hash64(closing['block']) == state['terminal'] and hash64(state['quorum'])
            and int(state['burnedSompi']) >= 0, 'invalid settled model retirement')
    for cut in cuts:
        require([r for r in cut['retirements'] if r['model'] == model] == [expected],
                'restored model, ballot or retirement amount differs from the paid job')
    return expected


def check_restored_seed(receipt, cuts):
    state = receipt['state']
    amount = receipt['amount']
    require(state['present'] is True and type(amount) is int and amount > 0
            and hash64(receipt['model']) == state['model'] and state['seedSompi'] == state['pledgedSompi'] == amount,
            'legacy market opening differs from the funded receipt')
    expected = dict(model=state['model'], seedSompi=amount, pledgedSompi=amount,
                    seededBy=hash64(state['seededBy']), openedDaa=state['openedDaa'])
    require(type(expected['openedDaa']) is int and expected['openedDaa'] >= 0
            and all(cut.get('seededMarket') == expected for cut in cuts),
            'restored legacy market differs from the funded opening')
    return expected


def check_restored_market_fill(observation, checkpoints):
    award, edge = observation['award'], observation['marketTransition']
    terminal = hash64(award['marketTerminal'])
    require(edge['block'] == edge['afterCarriage']['parent'] == terminal,
            'market settlement carriage does not commit the award fill')
    allocation = check_trade(edge['before'], edge['after'], award)
    require(allocation == observation['allocation'], 'recorded allocation differs from the selected market fill')
    expected = dict(model=hash64(award['model']), marketTerminal=terminal,
                    lpAtoms=allocation['permanentLpAtoms'], minerAtoms=allocation['minerAtoms'])
    for row in checkpoints:
        require(row['economic'].get('positionDestination', 'bond') == award.get('positionDestination', 'bond')
                and row['economic'].get('positionRecipient') == award.get('positionRecipient'),
                'restored POSITION destination differs from original award')
        require(all(row['economic'].get(key) == value for key, value in expected.items()),
                'restored award differs from the paid model, terminal or POSITION allocation')


def check_restored_utxos(ledger, fresh, reopened, tip, state_root):
    for row in (fresh, reopened):
        require(row['tip'] == tip and row['stateRoot'] == state_root and row['utxoRows'] == ledger['utxoRows']
                and hash64(row['multiset']) == hash64(ledger['multiset']),
                'fresh or reopened Pruned peer differs from the settled cut')
    require(fresh['allUtxoRowsSha3_512'] == reopened['allUtxoRowsSha3_512'],
            'cold reopen changed the Pruned UTXO rows')


def storage_growth(first, last, reopened=None):
    """Allocation spans the whole interval. Process counters only span a single boot."""
    cuts = [first, last] if reopened is None else [first, reopened, last]
    for cut in cuts:
        require(len(cut['nodes']) == 3 and len({r['peer'] for r in cut['nodes']}) == 3
                and all(r['managedAllocatedBytes'] > 0 for r in cut['nodes']), 'invalid paid storage sample')
    if reopened is None:
        first_by_id = {r['peer']: r for r in first['nodes']}
        require(set(first_by_id) == {r['peer'] for r in last['nodes']}, 'storage peer set changed')
        ordered = [first_by_id[r['peer']] for r in last['nodes']]
        baseline = ordered
    else:
        ordered = first['nodes']
        baseline = reopened['nodes']
        keys = [(r['dataDirectory']['device'], r['dataDirectory']['inode']) for r in ordered]
        require(len(set(keys)) == 3 and all(
            [(r['dataDirectory']['device'], r['dataDirectory']['inode']) for r in cut['nodes']] == keys for cut in cuts[1:]),
            'retained ledger directories differ across restart')
    growth = []
    for original, start, end in zip(ordered, baseline, last['nodes']):
        require(start['peer'] == end['peer'], 'node process changed during storage observation')
        blocks = end['processedBlocks'] - start['processedBlocks']
        transactions = end['processedTransactions'] - start['processedTransactions']
        require(min(blocks, transactions) >= (1 if reopened is None else 0), 'invalid paid processing counter delta')
        growth.append(dict(peer=end['peer'], processedBlocks=blocks, processedTransactions=transactions,
                           counterStartTip=(reopened or first)['tip'], counterEndTip=last['tip'],
                           managedAllocationDeltaBytes=end['managedAllocatedBytes'] - original['managedAllocatedBytes']))
    return growth


def collect(args):
    digests = {}

    def read(path):
        raw = path.read_bytes()
        digests[str(path.resolve())] = hashlib.sha256(raw).hexdigest()
        return json.loads(raw)

    final = read(args.trial / 'result.json')
    packet = read(args.trial / 'final-submitted.json')['packet']
    original = read(args.trial / 'original-submitted.json')['packet']
    replay = read(args.trial / 'replay-submitted.json')['packet']
    replay_cut = read(args.trial / 'final-before.json')
    service = read(args.trial / 'service-plan.json')
    funding = read(args.trial / 'funding-block.json')
    certificates = read(args.trial / 'certificates.json')
    require(certificates['execClose'] == final['close'] and certificates['sink'] == final['selectedChild']
            and certificates['certificates']['execCertificate'] == packet['certificate'], 'TB1 certificate pair differs from Final')
    pending_consumers = read(args.trial / 'pending-consumers.json')
    final_consumers = read(args.trial / 'final-consumers.json')
    check_paid_consumer_cuts(final, read(args.trial / 'replay-before.json'), certificates, pending_consumers, final_consumers)
    relay = read(args.relay)
    observation = read(args.settlement)
    payment_file = args.trial / 'payment-acceptance.json'
    reopen_file = args.trial / 'storage-at-reopen.json'
    reopened = read(reopen_file) if reopen_file.exists() else None
    if 'paymentObservationTip' in observation or payment_file.exists():
        early = read(payment_file)
        if (early['ports'], early['nodeIds']) != (observation['ports'], observation['nodeIds']):
            require(reopened and early.get('dataDirectories') == [r['dataDirectory'] for r in reopened['nodes']],
                    'payment acceptance comes from different ledger directories')
        require(early['selectedTip'] == observation['paymentObservationTip']
                and all(early[k] == observation[k] for k in ('allocation', 'funding',
                                                             'servicePayments', 'marketTransition'))
                and {k: v for k, v in early['award'].items() if k != 'committedRoot'} ==
                    {k: v for k, v in observation['award'].items() if k != 'committedRoot'},
                'stopped settlement differs from the original payment acceptance')
    ledger = read(args.stopped)
    measurements = read(args.restore)
    award = observation['award']
    identity = {k: final[k] for k in ('claim', 'work', 'attempt', 'genesis')}
    check_paid_award_link(final, packet, observation)
    for stage in (original, replay, packet):
        require(stage['attempt'] == final['attempt'] and stage['result']['claim'] == final['claim']
                and stage['close'] == final['close'] and stage['reservation'] == award['reservation'],
                'original, replay or Final belongs to a different trial')
    winner, checked = original['result'], replay['result']
    require(winner['won'] is True and winner['z'] == checked['z'] and winner['answer'] == checked['answer']
            and replay_cut['replayVerified'] is True and replay_cut['daa'] >= replay_cut['drawDeadline'],
            'missing the winning ticket, matching readout or replay verdict at the Final cut')
    bft = observation['servicePayments']['plan']
    require(service['plan']['authority'] == award['bftAuthority']
            and service['period'] == service['plan']['period'] == bft['period']
            and service['plan']['payees'] == [row['payload'] for row in bft['bft']]
            and funding['header']['hash'] == award['source']
            and service['firstDaa'] <= funding['header']['daaScore'] <= service['lastDaa']
            and service['selectedParent'] == funding['verboseData']['selectedParentHash'],
            'BFT payment differs from the service authorization for the actual funding block')
    require(relay['report']['type'] == 'success' and len(relay['nodeIds']) == len(set(relay['nodeIds'])) == 3
            and len(relay['ports']) == len(set(relay['ports'])) == 3 and relay['submittedPort'] == relay['ports'][0]
            and set(map(int, relay['selectedAfterMs'])) == set(relay['ports'])
            and relay['source'] == award['source'] and relay['awardBlock'] == award['awardBlock']
            and relay['genesis'] == final['genesis'] and relay['consensusParamsId'] == award['consensusParamsId'],
            'first relay and settlement identify different peers, award or network')
    tip = hash64(observation['selectedTip'])
    handoff = ledger['handoff']
    require(ledger['settlementParent'] == {key: observation['carriage'][key] for key in ('parent', 'root')},
            'stopped parent or its PALW root differs from the live settlement carriage')
    require(ledger['matchingPeers'] == 3 and ledger['utxoRows'] > 0
            and ledger['selectedTip'] == handoff['tip'] == observation['settlement']['selectedTip'] == tip
            and handoff['claim'] == final['claim'] and handoff['awardBlock'] == award['awardBlock']
            and handoff['profile'] in PAID_PROFILES and handoff['genesis'] == final['genesis']
            and handoff['consensusParamsId'] == award['consensusParamsId'], 'stopped ledger differs from the paid trial')
    storage = [read(args.trial / name) for name in ('storage-at-final.json', 'storage-at-settlement.json')]
    require(storage[0]['tip'] == final['selectedChild'] and storage[1]['tip'] == tip
            and [r['peer'] for r in storage[0]['nodes']] == relay['nodeIds']
            and [r['peer'] for r in storage[1]['nodes']] == observation['nodeIds'], 'different processes or selected cuts')
    if reopened is None:
        require((relay['ports'], relay['nodeIds']) == (observation['ports'], observation['nodeIds']),
                'first relay and settlement identify different peers')
    else:
        require(reopened['ports'] == observation['ports'], 'settlement ports differ from the reopened session')
    growth = storage_growth(*storage, reopened)
    market, restored = measurements['market'], measurements['stopped']
    require(all(run['exitCode'] == 0 and 'error' not in run for run in (market, restored))
            and restored['fullEconomicInventory'] and market['physicalReclaimObserved'],
            'required pruned inventory or physical recovery is missing')
    paid_gc = restored.get('paidRetentionGc')
    require(isinstance(paid_gc, dict) and paid_gc['tip'] == tip and restored['physicalReclaimObserved'] is True,
            'physical reclamation was not observed on the settled source ledger')
    inputs = paid_gc['inputs']
    require(len(inputs) == 2 and [row['retentionOwed'] for row in inputs] == [True, False]
            and hash64(inputs[0]['claim']) != hash64(inputs[1]['claim']),
            'paid reclamation requires distinct retained and expired claim materials')
    physical = restored['phases']['gc']
    require(physical['retainedMaterialAllocationReleasedBytes'] > 0 and physical['volumeFreeChangeBytes'] > 0
            and paid_gc['janitorReportedBytes'] == physical['retainedMaterialAllocationReleasedBytes'],
            'paid reclamation did not free the expired material and release physical capacity')
    source = restored['handoff']
    for key, restored_key in [('tip', 'sourceTip'), ('stateRoot', 'sourceRoot'), ('claim', 'claim'),
                              ('awardBlock', 'awardBlock'), ('genesis', 'genesis'), ('consensusParamsId', 'consensusParamsId')]:
        require(handoff[key] == source[restored_key], 'restore input differs at ' + key)
    award_replay = restored['awardRollbackReplay']
    require(award_replay['award'] == award['awardBlock'] and award_replay['originalTip'] == tip
            and type(award_replay['transitions']) is int and award_replay['transitions'] > 0,
            'same-award undo and replay is missing')
    checkpoints = restored['checkpoints']
    require([row['stage'] for row in checkpoints] == ['fresh-ibd', 'cold-reopen', 'rollback', 'reapply'],
            'restore evidence is missing IBD, cold reopen or the two reorg cuts')
    check_restored_market_fill(observation, checkpoints)
    cuts = [restored['stoppedSource'], *checkpoints]
    if handoff['profile'] == PAID_FAST:
        require(source['profile'] == PAID_FAST and restored['requiredEconomicAssets'] == sorted(FAST_PAID_ASSETS),
                'restore inventory scope differs from the selected fast paid profile')
        require(all(row.get('prunedReplicaCount') == 2 and len(row['prunedReplicaJournals']) == 2 for row in checkpoints),
                'each paid restoration stage needs both independent pruned peers')
        for cut in cuts:
            inventory = cut['inventory']
            require(all(inventory[key] == 0 for key in ('legacyMarket', 'gateCLot')),
                    'independent legacy market or Gate C present on fast paid ledger')
        originals = read(args.trial / 'freeprompt-originals.json')
        earlier = originals['materials'][1]
        require(originals['tip'] == tip and earlier['claim'] == inputs[1]['claim'], 'different paid retention window')
        measured = read(args.trial / 'live-material-gc.json')
        origin = measured['origin']
        period = origin['traceRetentionDaa'] - origin['acceptedDaa']
        require(measured['genesis'] == final['genesis'] and measured['params'] == award['consensusParamsId']
                and measured['cycles']['passed'] and origin['classId'] == earlier['classId']
                and period == earlier['traceRetentionDaa'] - earlier['acceptedDaa'] > 0
                and hash64(origin['observedTip']) == originals['gcOriginTip']
                and hash64(measured['tip']) == originals['gcCompletionTip']
                and origin['claim'] not in {x['claim'] for x in inputs}
                and origin['acceptedDaa'] <= origin['observedDaa'] <= measured['completionDaa']
                <= min(r['acceptedDaa'] for r in originals['materials']),
                'ordinary GC observation and evidentiary originals do not share the fast retention schedule')
        log_trial = Path(measured['logTrial']).resolve(strict=True)
        require(log_trial.name == 'paid-final' and read(log_trial / 'live-material-gc.json') == measured
                and measured['dataDirectories'] == [r['dataDirectory'] for r in storage[1]['nodes']],
                'GC report belongs to different ledger directories')
        history = read(log_trial / 'payment-acceptance.json')
        require(history['award']['awardBlock'] == award['awardBlock'] and history['award']['claim'] == final['claim'],
                'material collection comes from a different paid job')
        ids = [p['runtime']['peer'] for p in measured['cycles']['peers']]
        origin_storage = log_trial / 'storage-at-reopen.json'
        actual_nodes = read(origin_storage if origin_storage.exists() else log_trial / 'storage-at-final.json')['nodes']
        require(ids == [n['peer'] for n in actual_nodes[1:]] and measured['dataDirectories'] ==
                [n['dataDirectory'] for n in actual_nodes], 'different GC peer identities')
        cycles = paid_material_cycles([log_trial.parent / 'clock' / f'peer-{i}.log' for i in (1, 2)],
                                      final['genesis'], award['consensusParamsId'], ids,
                                      origin['acceptedDaa'], period)
        volume = read(args.trial.parent / 'paid-volume.json')
        gc_volume = volume if log_trial == args.trial.resolve() else read(log_trial.parent / 'paid-volume.json')
        require(cycles['passed'] and all(v['lowestObservedFreeBytes'] >= v['minimumFreeBytes'] >= 12 << 30
                                        and v['firstStopReason'] is None for v in (gc_volume, volume)),
                'fast retention cycles or host disk floor unverified')
        collections = check_fast_collections(cuts)
        independent = None
        if not collections:
            require(args.court_accounting is not None, 'supply the independent Court accounting fixture for an ordinary paid run')
            independent = check_accounting_fixture(read(args.court_accounting))
        end = read(args.trial / 'paid-end-evidence.json')
        require(end['genesis'] == final['genesis'] and end['claim'] == final['claim'] and end['close'] == final['close']
                and end['attempt'] == final['attempt'] and end['original'] == read(args.trial / 'original-block.json')['header']['hash']
                and end['deadline'] == replay_cut['drawDeadline']
                and end['outcome'] == 'ChallengeNotEstablished' and 0 < end['wireBytes'] <= 8445
                and len(bytes.fromhex(end['wireHex'])) == end['wireBytes']
                and len(end['peerIds']) == len(set(end['peerIds'])) == 3
                and len(end['requests']) == len(set(end['requests'])) == 2
                and len(end['replies']) == len(set(end['replies'])) == 2,
                'missing paid Original public End request, timely reply or authenticated Court decision')
        for index, block_hash in enumerate(end['replies']):
            block = read(args.trial / f'paid-end-reply-{index}.json')
            require(block['header']['hash'] == block_hash and block['header']['daaScore'] < end['deadline'],
                    'paid End reply exceeds its original deadline')
        extra = dict(publicEnd=end, retirement=check_fast_retirement(read(args.trial / 'live-retirement.json'), cuts),
                     courtCollections=collections, independentCourtAccounting=independent, retentionCycles=cycles, gcOrigin=origin, gcVolume=gc_volume, volume=volume)
    else:
        duties = [read(path) for path in sorted(args.trial.glob('legacy-*-result.json'))]
        seed = check_restored_seed(read(args.trial / 'legacy-market.json'), cuts)
        gate_c = check_paid_gate_c_lots([d for d in duties if d.get('stage') == 'attest'], final['genesis'], cuts)
        courts = check_paid_court_collections([d for d in duties if d.get('stage') == 'prosecute'], final['genesis'],
                                             final['claim'], cuts)
        extra = dict(seededMarket=seed, gateCAttestations=gate_c, courtProsecutions=courts)
    for row in checkpoints:
        economic = row['economic']
        require(row['sourceTip'] == tip and economic['claim'] == final['claim']
                and economic['work'] == final['work'] and economic['awardBlock'] == award['awardBlock']
                and economic['reservation'] == award['reservation']
                and row['pruningPoint'] != final['genesis'],
                'restore observation belongs to a different award or has not pruned')
        require(type(row['utxoRows']) is int and row['utxoRows'] > 0,
                'restore observation has no matching UTXO rows')
        hash64(row['allUtxoRowsSha3_512'])
    held = inputs[0]
    check_late_opening(paid_gc['lateOpening'], held, tip)
    held_digest = hash64(held['sha3_512'])
    require(paid_gc['heldAfterGc'] == [
        dict(stage=row['stage'], tip=row['tip'], claim=held['claim'], sha3_512=held_digest)
        for row in checkpoints[1:]
    ], 'retained material differs after restart or branch selection')
    fresh, reopened, rollback, reapplied = checkpoints
    check_restored_utxos(ledger, fresh, reopened, tip, handoff['stateRoot'])
    require(len({tip, hash64(rollback['tip']), hash64(reapplied['tip'])}) == 3,
            'rollback and reapply did not record distinct selected tips')
    require(market['binarySha256'] == restored['binarySha256'], 'storage results use different fixture binaries')
    return dict(evidenceScope='isolated-three-peer-paid-trial', profile=handoff['profile'], **identity,
                pendingConsumerCut=pending_consumers['selectedChild'], finalConsumerCut=final_consumers['selectedChild'],
                consensusParamsId=award['consensusParamsId'],
                awardBlock=relay['awardBlock'], source=relay['source'], selectedTip=tip, appliedStateRoot=hash64(handoff['stateRoot']),
                utxoRows=ledger['utxoRows'], multiset=ledger['multiset'], settlement=observation['settlement'],
                physicalReclaim=physical, paidRetentionGc=paid_gc, marketFixtureReclaim=market['phases']['gc'],
                restoration=checkpoints, **extra, awardRollbackReplay=award_replay,
                storageBetweenCuts=growth, volumeFreeChangeBytes=storage[1]['volumeFreeBytes'] - storage[0]['volumeFreeBytes'],
                ticket=winner['ticket'], servicePeriod=service['period'], servicePlanBlock=service['planBlock'],
                evidenceSha256=digests)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--court-accounting', type=Path)
    for field in ('trial', 'relay', 'settlement', 'stopped', 'restore', 'output'):
        parser.add_argument(field, type=Path)
    args = parser.parse_args()
    publish(args.output, collect(args))
