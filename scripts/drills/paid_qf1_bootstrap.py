"""Enroll and register the paid Qwen class on a fresh three-peer selected chain."""
from paid_profiles import PAID_FAST, paid_profile
from contextlib import contextmanager
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
from time import monotonic, sleep, time

from palw_devnet_reorg import agreed

from palw_devnet_spent import pinned_carriage
from protected_claim_observation import block_read, require
from protected_historical_clock import HEARTBEAT_INTERVAL_MS
from protected_inventory_acceptance import observe_transaction
from protected_private_registration_run import settlement_at_acceptance
from protected_registration_workflow import ContextMoved


def panel_maturity_projection(plan, header, baseline, elapsed, remaining, wall_ms, *, baseline_timestamp=None):
    """Project only the release DAA at the observed pace, independently of finality."""
    daa = header['daaScore']
    target = plan['windows'][1][1]
    distance = max(0, target - daa)
    advanced = daa - baseline
    chain_elapsed = header['timestamp'] - plan['genesisMs']
    available = max(0, wall_ms + int(1000 * max(0, remaining)) - header['timestamp'])
    observed = header['timestamp'] - baseline_timestamp if baseline_timestamp is not None else None
    measured = advanced > 0 and observed is not None and observed > 0
    # Budget the native paid profile's stand-in ticks. Allow the first one
    # immediately because the selected header need not be the clock reference.
    tick_span = max(0, distance - 1) * HEARTBEAT_INTERVAL_MS
    return dict(releaseDaa=target, remainingDaa=distance, observedFromDaa=baseline,
                runSecondsLeft=int(max(0, remaining)),
                projectedRunSeconds=distance * elapsed / advanced if advanced > 0 and elapsed > 0 else None,
                projectedChainMs=distance * chain_elapsed // daa if daa > 0 and chain_elapsed >= 0 else None,
                availableChainMs=available, standInTickIntervalMs=HEARTBEAT_INTERVAL_MS,
                optimisticTickSpanMs=tick_span, optimisticTickShortfallMs=max(0, tick_span - available),
                observedFromTimestampMs=baseline_timestamp,
                observedChainMsPerDaa=observed / advanced if measured else None,
                projectedChainMsFromObservation=distance * observed // advanced if measured else None,
                maxChainMsPerRemainingDaa=available / distance if distance else None)


class PaidBootstrap:
    def __init__(self, path, work, *, profile=None):
        self.job = json.loads(path.read_text())
        require(not self.job.get('legacy_duties') and 'legacy_market_seed_cap_sompi' not in self.job,
                'legacy Gate C/Court duties and market seeding are closed to paid launch jobs')
        self.job.setdefault('profile', profile or PAID_FAST)
        selected = paid_profile(self.job)
        require(profile is None or selected == profile, 'paid job and selected private profile must agree')
        if 'legacy_retirement' in self.job:
            require(self.job.get('launch_award') is True, 'configured retirement requires the paid award run')
        for field in ('artifact', 'tokenizer', 'job'):
            self.job[field] = str(Path(self.job[field]).resolve(strict=True))
        for field in ('limits', 'price_limits', 'decode_limit', 'max_leaves', 'deadline_exclusive', 'quote_deadline',
                      'timeout', 'max_blocks', 'fee_cap', 'node_cap_bytes'):
            require(field in self.job, 'paid job missing ' + field)
        self.floor = int(self.job.get('min_free_bytes', 12 * 1024**3))
        self.growth = int(self.job.get('max_growth_bytes', 256 * 1024**2))
        require(min(self.floor, self.growth, self.job['timeout'], self.job['max_blocks'], self.job['node_cap_bytes']) > 0,
                'paid bootstrap requires positive storage and execution budgets')
        self.work = self.data_root = work
        self.checkpoint = None
        self.free = shutil.disk_usage(work.parent).free
        self.lowest_free = self.free
        self.volume_stop = None
        self.volume_lock = threading.Lock()
        self.next_storage_sample = 0
        self.peak_managed_sample = None
        self.maturity_baseline = None
        self.deadline = monotonic() + self.job['timeout']
        require(self.free >= self.floor + self.growth, 'insufficient disk reserve for fresh three-peer trial')

    def plan_run(self, generator):
        self.plan = json.loads(subprocess.check_output([generator, '--describe-paid-plan', paid_profile(self.job), '--quorum'], timeout=30))
        [_, panel] = self.plan['windows']
        close_blue, release_daa, _ = panel
        self.minimum_blue = close_blue + self.plan['pruningDepth']
        self.max_total_blue = self.job.get('max_total_blocks', self.job['max_blocks'])
        require(type(self.max_total_blue) is int and self.max_total_blue > 0, 'positive total block budget required')
        if self.checkpoint:
            require(self.plan == self.checkpoint['bootstrap']['schedule'], 'reopened job uses another genesis or schedule')
            return
        require(type(self.max_total_blue) is int and self.max_total_blue >= self.minimum_blue,
                f"fresh native-maturity run needs blue score >= {self.minimum_blue} for PANEL close {close_blue} "
                f"and pruning depth {self.plan['pruningDepth']}; budget {self.max_total_blue}. "
                "A short replay requires an existing mature checkpoint for the same job and genesis.")
        require(self.job['deadline_exclusive'] > release_daa and self.job['quote_deadline'] >= self.job['deadline_exclusive'],
                f'job and quote deadlines must cover PANEL release DAA {release_daa}')

    def set_resume_budget(self, start_blue):
        # A retry may request a shorter leg, but every leg shares the fresh ledger's absolute ceiling.
        ceiling = self.checkpoint['bootstrap']['maxTotalBlue']
        require(type(ceiling) is int and 0 <= start_blue < ceiling, 'original paid block budget exhausted or invalid')
        self.max_total_blue = min(ceiling, start_blue + self.max_total_blue)

    def check_head(self, clients, view):
        self.check()
        header = block_read(clients[0], view['sink'])['header']
        require(header['blueScore'] < self.max_total_blue, 'paid job reached the total selected blue-score budget')
        if header['daaScore'] and monotonic() >= self.next_storage_sample:
            try:
                sampled = self.sample_storage(clients, view['sink'], header)
            except socket.timeout as error:
                print(f'Capacity observation at {view["sink"]} timed out: {error}', file=sys.stderr, flush=True)
                self.next_storage_sample = monotonic() + 600
            else:
                self.next_storage_sample = monotonic() + (600 if sampled else 5)

    def sample_storage(self, clients, tip, header):
        from paid_live_launch import StorageSampleUnavailable, storage_cut
        try:
            settlement = settlement_at_acceptance(clients[0], header['daaScore'])
            ready = settlement.get('nativeReadiness')
            if not ready or ready['generation'] != tip:
                return False
            cut = storage_cut(self, clients, tip)
        except (ContextMoved, StorageSampleUnavailable):
            return False
        blocking = ready.get('blocking') or {}
        report = dict(tip=tip, blue=header['blueScore'], daa=header['daaScore'], freeBytes=cut['volumeFreeBytes'],
                      nodes=cut['nodes'], producerManagedAllocatedBytes=cut['nodes'][0]['managedAllocatedBytes'],
                      safeFrontierDaa=settlement['safeFrontierDaa'], stop=ready['stop'], pruningPoint=ready['finalized']['pruningPoint'],
                      blockingBlock=blocking.get('block'), waits=[wait['kind'] for wait in blocking.get('waits', [])])
        # The native report includes at most two effects, each with bounded claim
        # and session lists. Preserve its typed waits and evidence at this tip.
        report['nativeReadiness'] = ready
        now = monotonic()
        if self.maturity_baseline is None:
            self.maturity_baseline = (header['daaScore'], header['timestamp'], now)
        first_daa, first_timestamp, first_time = self.maturity_baseline
        report['panelReleaseProjection'] = panel_maturity_projection(
            self.plan, header, first_daa, now - first_time, self.deadline - now, int(time() * 1000),
            baseline_timestamp=first_timestamp)
        # Retain the highest simultaneous allocation even if GC shrinks all three DBs
        # between samples. Independent per-peer maxima cannot be added to get this value.
        total = sum(node['managedAllocatedBytes'] for node in cut['nodes'])
        if self.peak_managed_sample is None or total > self.peak_managed_sample['totalBytes']:
            self.peak_managed_sample = dict(tip=tip, daa=header['daaScore'], totalBytes=total,
                                            peerBytes=[node['managedAllocatedBytes'] for node in cut['nodes']])
        report['peakSampledManagedAllocation'] = self.peak_managed_sample
        # One bounded report per controller invocation, including its observed peak.
        with tempfile.NamedTemporaryFile(mode='w', dir=self.work, delete=False) as tmp:
            path = Path(tmp.name)
            try:
                json.dump(report, tmp)
                tmp.flush()
                os.replace(path, self.work / 'maturity-storage.json')
            finally:
                path.unlink(missing_ok=True)
        return True

    def observe_volume(self):
        with self.volume_lock:
            try:
                free = shutil.disk_usage(self.work).free
            except OSError:
                self.volume_stop = self.volume_stop or 'volume-read-failed'
                return None
            self.lowest_free = min(self.lowest_free, free)
            if self.volume_stop is None:
                if free < self.floor:
                    self.volume_stop = 'free-floor'
                elif self.free - free >= self.growth:
                    self.volume_stop = 'growth-cap'
            return free

    @contextmanager
    def monitor_volume(self):
        from paid_moe3_source import publish
        self.work.mkdir(mode=0o700)
        stopped = threading.Event()

        def sample():
            while not stopped.wait(0.5):
                self.observe_volume()

        watcher = threading.Thread(target=sample, daemon=True)
        watcher.start()
        try:
            self.check()
            yield
        finally:
            stopped.set()
            watcher.join()
            final = self.observe_volume()
            publish(self.work / 'paid-volume.json', dict(
                startFreeBytes=self.free, lowestObservedFreeBytes=self.lowest_free, endFreeBytes=final,
                peakObservedGrowthBytes=self.free - self.lowest_free, minimumFreeBytes=self.floor,
                growthBudgetBytes=self.growth, firstStopReason=self.volume_stop))
        # A crossing observed during clean shutdown also invalidates the run.
        require(self.volume_stop is None, f'paid bootstrap reached disk budget: {self.volume_stop}')

    def check(self):
        self.observe_volume()
        require(self.volume_stop is None, f'paid bootstrap reached disk budget: {self.volume_stop}')
        require(monotonic() < self.deadline, 'paid bootstrap timed out')

    def register(self, clients, expected, config, generator, meta, view, step):
        paid = meta['paid']
        split = paid['split']
        view = step(view, split['id'])
        view = step(view)
        evidences = [observe_transaction(c, dict(**expected, version=1, scanFromBlock=meta['genesis'], transactionId=split['id']),
                                         maximum_chain_blocks=2) for c in clients]
        accepting = evidences[0]['acceptingBlock']
        require(all(e['acceptingBlock'] == accepting for e in evidences), 'paid fee split differs between peers')
        self.split_daa = block_read(clients[0], accepting)['header']['daaScore']
        def phase(stage, anchor):
            self.check()
            with tempfile.NamedTemporaryFile(dir=self.work) as stream:
                cut = pinned_carriage(clients[0], view['sink'], stream)
                stream.flush()
                require(all(pinned_carriage(c, view['sink']) == cut for c in clients[1:]), 'paid admission carriage differs')
                headers = [block_read(c, view['sink'])['header']['palwStateRoot'] for c in clients]
                require(len(set(headers)) == 1, 'peers disagree on selected header commitment')
                args = [generator, '--paid-' + stage, config, paid_profile(self.job), stream.name, cut['parent'], cut['root'], headers[0],
                        self.job['artifact'], config / 'paid/split.json', str(self.split_daa), anchor, str(self.job['fee_cap'])]
                return json.loads(subprocess.check_output(args, timeout=max(1, self.deadline-monotonic())))
        while block_read(clients[0], view['sink'])['header']['daaScore'] < 2:
            require(block_read(clients[0], view['sink'])['header']['blueScore'] < paid['prefix']-9,
                    'DAA activation missed the admission schedule')
            view = step(view)
        anchor = meta['genesis']
        self.blocks = {}
        for stage in ('enroll', 'propose', 'vote', 'register'):
            txs = phase(stage, anchor)['transactions']
            ids = [clients[0].call('submitTransaction', dict(transaction=t, allowOrphan=False))['transactionId'] for t in txs]
            carrying = step(view, ids[-1])
            block = block_read(clients[0], carrying['sink'], transactions=True)
            have = {tx['verboseData']['transactionId']:tx['payload'] for tx in block['transactions']}
            require(all(have.get(i) == tx['payload'] for i, tx in zip(ids, txs)), 'incomplete paid admission ' + stage)
            self.blocks[stage] = carrying['sink']
            anchor = carrying['sink']
            view = step(carrying)
        height = block_read(clients[0], view['sink'])['header']['blueScore']
        require(height <= paid['prefix'], 'admission exceeded TB1 schedule')
        for _ in range(height, paid['prefix']):
            view = step(view)
        self.admission = phase('ready', self.blocks['vote'])
        return view

    def floor_turn(self, clock, clients, expected, view):
        # Give the ordinary bonded producer one parent. An unspent permit
        # cannot authorize a draw on a later parent after the heartbeat wins.
        permit = clock.directory / 'floor-parent'
        parent = view['sink']
        offer = permit.with_suffix(f'.{parent}.offer')
        finishing = permit.with_suffix(f'.{parent}.finishing')
        with tempfile.NamedTemporaryFile(dir=clock.directory) as tmp:
            tmp.write(parent.encode('ascii'))
            tmp.flush()
            os.link(tmp.name, offer)
            try:
                os.link(tmp.name, permit)
            except BaseException:
                offer.unlink()
                raise
        try:
            def wait_for_child(deadline):
                while monotonic() < deadline:
                    self.check()
                    latest = agreed(clients, expected)
                    if latest and latest['sink'] != parent:
                        return latest
                    sleep(0.1)
                return None

            selected = wait_for_child(min(self.deadline, monotonic() + self.job.get('floor_seconds_per_turn', 2)))
            # Close the offer atomically against the winner's hard link.
            offer.unlink()
            permit.unlink()
            if not selected and finishing.exists():
                selected = wait_for_child(min(self.deadline, monotonic() + 30))
            return selected
        finally:
            offer.unlink(missing_ok=True)
            permit.unlink(missing_ok=True)
            finishing.unlink(missing_ok=True)

    def execute(self, generator, config, meta, ports, prepared_child, advance):
        from paid_qf1_run import main
        paid, job, ready = meta['paid'], self.job, self.admission
        actor_dir = config / 'paid'
        def fee(index):
            split = paid['split']
            return dict(point=dict(transactionId=split['id'], index=index), output=split['transaction']['outputs'][index],
                        accepting_daa=self.split_daa, payer_seed=str(actor_dir / 'funding.seed'), fee_cap=job['fee_cap'])
        common = {k:job[k] for k in ('artifact','tokenizer','job')}
        close = dict(**common, **{k:job[k] for k in ('decode_limit','max_leaves','deadline_exclusive')},
                     quote=dict(funding_bond=paid['fundingBond'], valid_from=ready['daa'], deadline=job['quote_deadline'],
                                limits=job['limits'], price_limits=job['price_limits']),
                     owner_seed=str(actor_dir/'owner.seed'), funder_seed=str(actor_dir/'funding.seed'),
                     accepted=ready['accepted'], beneficiary=ready['beneficiary'], accounting=ready['accounting'],
                     nonce=list(os.urandom(32)), slot=0, close_funding=fee(5), program_funding=fee(6))
        original = dict(stage='original', producer_seed=str(actor_dir/'producer.seed'), owner_seed=str(actor_dir/'owner.seed'),
                        producer_bond=paid['producerBond'], fees=[fee(i) for i in (7,8,9)])
        replay = dict(stage='replay', panel_seeds=paid['panelKeys'], fee=fee(10))
        final = dict(stage='final', fees=[fee(i) for i in (11,12,13)])
        if job.get('launch_award'):
            from paid_moe3_source import publish
            publish(actor_dir / 'award.json', dict(**common, operation=dict(stage='award', fees=[fee(i) for i in (14, 15, 16)])))
        result = self.work / 'paid-final'
        argv = ['--profile', paid_profile(self.job), '--fixture',str(generator),'--config',str(config),'--ports',*map(str,ports),'--preparation-child',prepared_child,
                '--output',str(result),'--timeout',str(max(1,int(self.deadline-monotonic()))),'--max-blocks',str(job['max_blocks']),
                '--min-free-bytes',str(self.floor),'--max-growth-bytes',str(self.growth)]
        for name, body in [('close',close),('original',dict(**common,operation=original)),('replay',dict(**common,operation=replay)),
                           ('final',dict(**common,operation=final))]:
            path = actor_dir / (name+'.json')
            with path.open('x') as out:
                json.dump(body,out)
            argv.extend(['--'+name,str(path)])
        from paid_mature_checkpoint import job_terms, launch_terms
        from paid_moe3_source import publish
        receipt = dict(testKind='fresh-native-maturity', terms=job_terms(job), minimumPanelFinalityBlue=self.minimum_blue,
                       maxTotalBlue=self.max_total_blue, schedule=self.plan, genesis=meta['genesis'], admissionBlocks=self.blocks, classAdmission=ready, rpcPorts=ports,
                       holderCount=4, verifierBonds=[s["bond"] for s in paid["floorSeats"]], producerBond=paid["floorSeats"][5]["bond"],
                       preparationChild=prepared_child, feeSplit=paid['split']['id'], splitAcceptingDaa=self.split_daa)
        publish(self.work / 'paid-bootstrap.json', receipt)
        publish(self.work / 'paid-launch-terms.json', dict(genesis=meta['genesis'], terms=receipt['terms'], launch=launch_terms(job)))
        cut = main(argv, advance, stop_at_mature=self.job.get('stop_at_mature', False))
        if cut:
            return dict(bootstrap=receipt, matureState=cut, nodeMeta=meta)
        return dict(**receipt, result=json.loads((result/'result.json').read_text()))

    def resume(self, generator, config, ports, advance):
        from paid_qf1_run import main
        cut = self.checkpoint
        receipt = cut['bootstrap']
        result = self.work / 'paid-final'
        argv = ['--profile', paid_profile(self.job), '--fixture', str(generator), '--config', str(config), '--ports', *map(str,ports),
                '--preparation-child', receipt['preparationChild'], '--output',str(result),
                '--min-free-bytes',str(self.floor),'--max-growth-bytes',str(self.growth),
                '--timeout',str(max(1, int(self.deadline-monotonic()))),'--max-blocks',str(self.job['max_blocks'])]
        for stage in ('close','original','replay','final'):
            argv.extend(['--'+stage,str(config/'paid'/(stage+'.json'))])
        self.split_daa = receipt['splitAcceptingDaa']
        from paid_moe3_source import publish
        from palw_devnet_snapshot import sync_path

        from paid_mature_checkpoint import launch_terms
        publish(self.work / 'paid-launch-terms.json', dict(genesis=receipt['genesis'], terms=cut['terms'], launch=launch_terms(self.job)))
        signed = cut['state'].get('signedOriginal')
        if cut['state'].get('stage') != 'before-original':
            # A sealed pre-Replay cut authenticates the entire submitted packet,
            # including checkpoints made before the pre-broadcast Original journal.
            packet = json.loads((self.evidence_root/'paid-final/original-submitted.json').read_text())['packet']
            require(packet['close'] == cut['state']['close'] and packet['attempt'] == cut['state']['attempt']
                    and packet['result']['claim'] == cut['state']['claim'], 'checkpoint Original identity changed')
            original = self.work/'lineage-original.json'
            publish(original, packet)
            signed = str(original)
        lineage = self.data_root/'paid-pre-original-session.json'
        with tempfile.NamedTemporaryFile(dir=self.data_root, mode='w', delete=False) as f:
            json.dump(dict(close=cut['state']['close'], clock=str(self.work/'clock'), tip=cut['initialTip'],
                           signedOriginal=signed, stageJournals=cut['state'].get('stageJournals', {}),
                           relayReports=cut['state'].get('relayReports', []), terms=cut['terms']), f)
            f.flush()
            os.fsync(f.fileno())
        os.replace(f.name, lineage)
        sync_path(self.data_root)
        if self.job.get('stop_at_mature'):
            with (self.work/'paid-bootstrap.json').open('x') as stream:
                json.dump(receipt,stream)
        if cut['state'].get('relayTrial'):
            from paid_mature_checkpoint import carry_relay_evidence
            carry_relay_evidence(Path(cut['state']['relayTrial']), result, self.job)
            return dict(**{**receipt, 'testKind':'retained-first-relay', 'rpcPorts':ports,
                           'resumeTip':cut['initialTip'], 'maxTotalBlue':self.max_total_blue},
                        result=json.loads((result/'result.json').read_bytes()))
        reached = main(argv, advance, resume=(self.evidence_root/'paid-final', cut['state']), stop_at_mature=self.job.get('stop_at_mature',False))
        if reached:
            return dict(bootstrap=receipt, matureState=reached, nodeMeta=cut['meta'])
        return dict(**{**receipt, 'testKind':('retained-pre-original' if cut['state'].get('stage') == 'before-original' else 'retained-native-maturity'), 'rpcPorts':ports,
                       'resumeTip':cut['initialTip'], 'maxTotalBlue':self.max_total_blue},
                    result=json.loads((result/'result.json').read_text()))
