"""Read-only evidence collection for an uninterrupted eight-peer isolated TB1 trial.

Call after each synchronized selected child. Capture the volatile Ready and
joint views before the next generation replaces them. These samples are
inputs to the continuous audit, never evidence of a release or settlement.
"""
from paid_devnet_resume import read_view
from testnet12_mad2_payments import canonical, retained
from testnet12_public_fence_preflight import require
import testnet12_tb1_isolated_publication as publication
import testnet12_selected_carrier as carrier
import testnet12_tb1_trial_edge as edge
from testnet12_tb1_trial_fleet import _transaction, verify_selected_body
from testnet12_tb1_trial_vss import ready_snapshot
from testnet12_tb1_trial_progress import document


def accepted_records(body, receipts, child):
    """Use only the actual contents accepted by the direct selected child."""
    point = body['selected']
    block = verify_selected_body(body['block'], point)
    require(child['parent'] == receipts['includedBlock'] == point['sink']
            and child['blue'] > point['blue'] and receipts['matchingSyncedPeers'] == 8
            and receipts['resendAuthorized'] is False, 'unconfirmed selected parent')
    ids = block['verboseData']['transactionIds']
    # This trial has a single selected parent. The acceptance batch also
    # includes its coinbase. Verify the whole batch for each signed record.
    root = carrier.chained(block['header']['acceptedIdMerkleRoot'], ids)
    actual = ids[1:]
    rows = receipts['transactions']
    accepted = {item['transactionId']: item for item in rows if item['state'] == 'Accepted'}
    require(actual and receipts['included'] == actual and set(actual) == accepted.keys()
            and len({item['transactionId'] for item in rows}) == len(rows)
            and receipts['notIncluded'] == sorted(item['transactionId'] for item in rows if item['state'] == 'NotIncluded')
            and all(item['state'] == 'Accepted' or (item['state'] == 'NotIncluded' and item['receipt'] is None)
                    for item in rows),
            'different transaction acceptance')
    result = []
    for tx in block['transactions'][1:]:
        wire = _transaction(tx)
        tid = wire['transactionId']
        row = accepted[tid]
        claim = row['receipt']
        require(isinstance(claim, dict) and claim.get('acceptedRoot') == root
                and type(claim.get('acceptedCount')) is int and claim['acceptedCount'] == len(ids)
                and claim['transactionId'] == tid and claim['sources'] == [point['sink']]
                and claim['parent'] == point['sink'] and claim['acceptingBlock'] == child['sink']
                and claim['acceptingDaa'] == child['daa']
                and claim['signedHash'] == row['signedHash'] == wire['signedHash'], 'unmatched receipt')
        result.append((wire['tag'], dict(txid=tid, selectedBlock=point['sink'], blue=point['blue'],
                                         daa=point['daa'], payload=tx['payload'])))
    return result


def capture_ready(fleet, point, generation, proposal, purpose):
    scores = proposal['rounds'][purpose]['vssAndFreezeBlue']
    require(point['blue'] > scores[4], 'no selected child of Ready cut')

    def observe(peer):
        view = read_view(peer, 'tb1-successor-ready', purpose+'/selected')
        anchors = {d['vssEnd']['anchor'] for d in view['dealers'] if d['vssEnd'] is not None}
        require(len(anchors) <= 1, 'disagreeing Ready anchors')
        cuts = {str(scores[4]): view['readyCut']}
        if anchors:
            cuts[str(scores[3])] = anchors.pop()
        for score, digest in cuts.items():
            block = peer.call('getBlock', dict(hash=digest, includeTransactions=False))['block']
            require(block['verboseData']['isChainBlock'] is True
                    and block['verboseData']['hash'] == block['header']['hash'] == digest
                    and block['header']['blueScore'] == int(score), 'different selected cut')
        return view, cuts

    results = fleet._all(observe)
    require(len(set(fleet.ids)) == len(results) == 8 and results.count(results[0]) == 8
            and fleet.fleet(synced=True) == point, 'Ready changed across observers')
    package = dict(selected=point['sink'], blue=point['blue'], cuts=results[0][1],
                   views={peer: result[0] for peer, result in zip(fleet.ids, results, strict=True)})
    return dict(snapshot=package, report=ready_snapshot(generation, proposal, purpose, package))


class RoundCapture:
    def __init__(self, fleet, directory, manifest, initial, point, committee, *, successor_session=None):
        self.fleet, self.directory, self.manifest = fleet, directory, manifest
        self.session = successor_session
        if self.session is not None:
            require(self.session.fleet is fleet and self.session.manifest == manifest
                    and 'edge_commitments' in fleet.after['tb1Generation']['rules'], 'different successor session')
        self.proposal = initial
        self.committee = committee
        self.generation = committee['currentGeneration']
        require(self.generation['generation'] == 1 and self.generation['keysRegistered'] == 4
                and committee['selectedTip'] == point['sink'] and len(set(fleet.ids)) == 8
                and fleet.after['network'] == 'devnet-1' and fleet.after['build']['privateIntegrationClock'] is True,
                'expected first isolated committee')
        self.point, self.records, self.ready = point, [], {}
        self.predecessor = self.certified = None
        self.fleet.edge_current = self.fleet.edge_joint = self.fleet.edge_expected = None
        self.certified_view = None
        self.arm_role_freeze()

    def arm_role_freeze(self):
        # Only an authenticated opening supplies a one-edge publication cut.
        # This hint can block an empty permit. It cannot authorize a carrier.
        role = self.proposal["rounds"]["ROLE"]
        self.fleet.role_freeze_cut = (role["vssAndFreezeBlue"][5], role["releaseFromDaa"])

    def save(self, number, kind, data):
        path = self.directory / f'generation-{number}-{kind}.json'
        require(not path.exists(), 'duplicate continuous observation')
        retained(path, canonical(dict(genesis=self.fleet.after['genesis'], peers=list(self.fleet.ids),
                                      importEpochs=list(self.fleet.epochs), **data)))

    def joint(self, current, point, txid, block):
        replies = self.fleet._all(lambda p: read_view(p, 'tb1-successor-joint-ready', point['sink']))
        require(len(replies) == replies.count(replies[0]) == 8 and self.fleet.fleet(synced=True) == point
                and replies[0]['point'] == point['sink'] and replies[0]['jointReady'] is not None,
                'no common joint Ready observation')
        joint = replies[0]['jointReady']
        preview = self.fleet.edge_joint
        if self.fleet.edge_current:
            require(preview is not None, 'missing selected joint preview')
            edge.check_joint(preview, block, joint, current, txid)
        else:
            publication.check_joint_body(block, joint, current, self.proposal, txid)
            for purpose in ('EXEC', 'PANEL'):
                publication.check_retained_round(joint[purpose.lower()], self.ready[purpose])
        data = dict(selected=point, jointTxid=txid, joint=joint)
        if preview:
            data['preview'] = preview[1]
        self.save(current['generation'], 'joint', data)
        self.fleet.edge_joint = None

    def accept_certificate(self, point, view, record):
        # The committee reflects inclusion at the parent. Its direct child
        # confirms the payment and may already be serving the next generation.
        current = view['currentGeneration']
        selected, committee = point, view
        if current['generation'] != self.generation['generation'] or current['stage'] != 'WaitingForService':
            selected, committee = self.point, self.committee
        certified = committee['currentGeneration']
        require(self.certified is None and certified['stage'] == 'WaitingForService'
                and certified['assignment'] == self.generation['assignment']
                and certified['successor']['certificateBlock'] == record['selectedBlock'] == self.point['sink']
                and certified['successor']['keysRegistered'] == 4 and len(self.records) == 5
                and all(r['payload'].startswith(b'TB1KEY02'.hex()) for r in self.records[:4])
                and record['payload'].startswith(b'TB1HCR01'.hex()),
                'missing accepted successor keys or certificate')
        self.certified = certified
        self.certified_view = committee
        self.save(certified['generation'], 'certified', dict(selected=selected, committee=committee, acceptedAt=point))

    def observe(self, point, view, receipts):
        current = view['currentGeneration']
        previous = self.generation
        number = current['generation']
        require(view['selectedTip'] == point['sink'] and view['selectedTipBlueScore'] == point['blue']
                and view['nowDaa'] == point['daa'] and point['parent'] == self.point['sink']
                and point['blue'] > self.point['blue'] and (self.point['transactions'] > 1) == (receipts is not None),
                'non-contiguous observation')
        accepted_opening = False
        if receipts is not None:
            body = document(self.directory / f"body-{self.point['blue']}.json")
            require(body['selected'] == self.point, 'receipt for different point')
            records = accepted_records(body, receipts, point)
            sponsor = getattr(self.fleet,'sponsor_audit',None)
            for index,(tag, record) in enumerate(records,1):
                report = None
                if tag == 'TB1EBK01':
                    require(self.fleet.edge_current == previous and previous['assignment'] == current['assignment'],
                            'unexpected edge booking')
                    report = edge.snapshot(self.fleet, point, current)
                    require(report['handoverTransaction'] == self.opening_tx and report['acceptingChild'] == self.opening_child,
                            'booking on a different accepted opening')
                    if self.session is not None:
                        expected = self.fleet.edge_expected
                        require(expected and self.point['parent'] == expected['parent']
                                and record['txid'] == expected['transactionId'], 'unmatched sponsored booking')
                        self.fleet.edge_expected = None
                    self.fleet.edge_booked = current['assignment']
                    self.save(number, 'booking', dict(selected=point, booking=report, record=record))
                if sponsor is not None:
                    tx = body['block']['transactions'][index]
                    sponsor.settle(tx,_transaction(tx),point,report)
                if tag in ('TB1JRD02', 'TB1JRD03'):
                    require((tag == 'TB1JRD03') == bool(self.fleet.edge_current), 'wrong joint version')
                    self.joint(current, point, record['txid'], body['block'])
                if tag in ('TB1KEY02', 'TB1HCR01', 'TB1CHO01'):
                    self.records.append(record)
                    if tag == 'TB1HCR01':
                        self.accept_certificate(point, view, record)
                    if tag == 'TB1CHO01':
                        self.proposal = publication.successor_proposal(
                            self.manifest, self.fleet.after, current,
                            dict(predecessor=self.predecessor, records=self.records))
                        if 'edge_commitments' in self.fleet.after.get('tb1Generation', {}).get('rules', {}):
                            require(not accepted_opening and self.certified_view is not None
                                    and self.certified_view['currentGeneration'] == self.predecessor,
                                    'missing certified predecessor view')
                            accepted_opening = True
                            self.opening_tx, self.opening_child = record['txid'], point['sink']
                            self.fleet.edge_current, self.fleet.edge_joint = current, None
                            self.fleet.edge_booked = None
                            self.fleet.role_freeze_cut = None
                        else:
                            self.arm_role_freeze()
                        self.save(number, 'start', dict(selected=point, committee=view, records=self.records,
                                                       proposal=self.proposal))
                        self.records, self.ready, self.predecessor = [], {}, None
        if number != previous['generation']:
            # The predecessor may already be reporting RecheckSuccessorStart.
            # Retain its earlier, certified incarnation from the same history.
            require(number == previous['generation']+1 and self.certified is not None
                    and previous['stage'] in ('WaitingForService', 'RecheckSuccessorStart')
                    and previous['assignment'] == self.certified['assignment']
                    and previous['successor'] == self.certified['successor']
                    and previous['successor']['assignment'] == current['assignment']
                    and current['startBlock'] == point['sink'], 'unexpected generation change')
            self.predecessor, self.certified = self.certified, None
        else:
            require(current['assignment'] == previous['assignment'], 'assignment changed within generation')
            require(self.predecessor is None, 'missing successor start receipt')
            if self.fleet.edge_current:
                self.fleet.edge_current = current
            for purpose in (() if self.fleet.edge_current else publication.PURPOSES):
                scores = self.proposal['rounds'][purpose]['vssAndFreezeBlue']
                if point['blue'] == scores[4]+1:
                    captured = capture_ready(self.fleet, point, current, self.proposal, purpose)
                    self.save(number, purpose, dict(committee=view, **captured))
                    self.ready[purpose] = next(iter(captured['snapshot']['views'].values()))
        if accepted_opening and self.session is not None:
            require(not self.fleet.edge_expected and current['startBlock'] == point['parent']
                    and number == previous['generation'], 'incomplete receipt before sponsor installation')
            expected = self.session.accepted(point, view, self.certified_view, self.proposal)
            self.save(number, 'sponsor', dict(selected=point, sponsor=expected))
            self.fleet.edge_expected = expected
        self.point, self.generation, self.committee = point, current, view
