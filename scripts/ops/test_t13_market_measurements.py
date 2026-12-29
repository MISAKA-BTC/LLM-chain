"""Synthetic accounting fixtures only. No node, wall clock or observed measurements."""
import copy
import hashlib
import json
import unittest
import tempfile
from pathlib import Path

import t13_market_measurements as market


def encode(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":")).encode()


def sha(label):
    return market.digest(label.encode())


def fixture():
    standard = dict(cpu="fixture", storage="fixture", dbSha256=sha("db"), ramBytes=1 << 30,
                    diskBytes=1 << 35, ioBytesPerSecond=1 << 30, peerLimit=2, serviceLimit=2)
    conditions = {}
    for label in sorted(market.REQUIRED):
        axis, target = market.PROBES.get(label, (None, None))
        blocks = target if axis == "max_blocks" else market.AXES["max_blocks"]
        spec = dict(historySha256=sha("history"+("pruned" if label == "archival" else label)), workloadSha256=sha("load"+label),
                    counts=dict(admit=1, cancel=1, clear=1, palw=2), historyBlocks=blocks, historySeconds=blocks, sampleCount=1,
                    openedDaa=7, palwWorkUnits=10, palwDeadlinesNs=[20, 10], fulfilments=["payment-1"])
        if label == "simultaneousPeak":
            spec.update(capacityAnalysisSha256=sha("attainable"), simultaneous=market.AXES.copy())
        conditions[label] = spec
    return dict(profile=market.PROFILE, genesisContract=True, bps=1, activationDaa=7, limits=market.LIMITS.copy(),
                network="fixture", session="one", genesis="1"*128, version="fixture", candidateSha256=sha("build"),
                methodSha256=sha("method"), contractSha256=sha("contract"), standardSha256=market.digest(encode(standard)),
                standard=standard, hosts=["h1", "h2", "h3", "h4"], repeats=3, palwLossPpm=0, conditions=conditions,
                thresholds=dict(p95Ns=250*market.NS, p99Ns=500*market.NS, dbP95Ns=250*market.NS,
                                dbP99Ns=500*market.NS, cpuNs=100, rssBytes=1 << 29, verifications=100, dbWriteBytes=100))


def measurement(plan, pinned, label="max_blocks/86400", host="h1", temperature="cold", repeat=1):
    spec = plan["conditions"][label]
    identity = dict(host=host, condition=label, temperature=temperature, repeat=repeat, session=plan["session"])
    row = dict(**identity, planSha256=pinned, arms={})
    axis, target = market.PROBES.get(label, (None, None))
    peak = market.AXES.copy()
    if axis in peak:
        peak[axis] = min(peak[axis], target)
    peak["max_cash_flows"] = min(peak["max_cash_flows"], peak["max_orders"])
    offered = peak.copy()
    if axis in offered:
        offered[axis] = target
    for arm in market.ARMS:
        data = dict(**identity, arm=arm, traceSha256=market.digest(encode([identity, arm])),
                    standardSha256=plan["standardSha256"], methodSha256=plan["methodSha256"],
                    contractSha256=plan["contractSha256"], candidateSha256=plan["candidateSha256"],
                    workloadSha256=spec["workloadSha256"], metrics=dict(cpuNs=100, rssBytes=1 << 28,
                    verifications=2, dbWriteBytes=100), palw=dict(workUnits=10, elapsedNs=100, latenciesNs=[20, 10]))
        row["arms"][arm] = data
        if arm == "solo":
            continue
        roots = dict.fromkeys(market.ROOTS, "a"*128)
        if label in ("maxReorg", "dualBranch", "reorg"):
            data.update(oldRoots=dict(roots, block="b"*128), rolledBackRoots=dict(roots, block="b"*128))
        events = {op: [[0, 5, 30 if arm == "reference" else 20, 10**9, 10**10]] for op in market.OPERATIONS}
        data.update(historySha256=spec["historySha256"], historyBlocks=spec["historyBlocks"],
                    expired=0, unexplainedStops=0, backlog=[0], events=events, peaks=peak.copy(),
                    changedBlocks=1, offered=offered.copy(), stop=None, peers=1, services=1, ioBytesPerSecond=1 << 29,
                    roots=roots, restoredRoots=roots.copy(), fulfilments=["payment-1"], restoredFulfilments=["payment-1"],
                    resultSha256=sha("result"), rebuiltIndexSha256=sha("index"), indexSha256=sha("index"),
                    logicalVerifications=2)
        for unit in ("ram", "disk"):
            data[unit] = dict.fromkeys(market.COMPONENTS, 0)
            data[unit]["oldBranch"] = peak["max_"+unit+"_bytes"]
            for k in ("ibd", "snapshot", "newBranch"):
                data[unit][k] = 1
                data[unit]["oldBranch"] -= 1
            data[unit+"Other"] = dict.fromkeys(("node", "materials", "court", "tb1", "mining"), 1)
        ops = dict.fromkeys(market.OPS, 0)
        ops.update(historyStarts=1, bodies=peak["max_replay_ops"]-1)
        data["restore"] = dict(generation="g", checkpointNs=0, checkedNs=peak["max_replay_millis"]*market.NS,
                               execBudgetNs=120_000*market.NS, segments=[dict(ordinal=0, generation="g", ops=ops,
                               readBytes=peak["max_io_bytes"], writtenBytes=0)])
        if axis in offered and offered[axis] > peak[axis]:
            end = spec["historyBlocks"]
            data["stop"] = dict(firstAxis=axis, exceeded=[axis], refusedAt=43_201 if axis == "max_blocks" else 1,
                                retainedThrough=end, recheckedAt=end, resumedAt=end, pendingThrough=end,
                                before=roots.copy(), after=roots.copy(), newAccepted=0, forcedFinal=0,
                                dropped=0, duplicateEffects=0, progress=dict(control=1, mining=1, redemption=1),
                                resumeUsage=peak.copy(), recheckSha256=sha("recheck"))
        if axis and axis.startswith("reserve_"):
            data["replacement"] = {}
            for key in ("reserve_bytes_per_order", "reserve_keys_per_order"):
                actual = target if key == axis else market.LIMITS[key]
                data["replacement"][key] = dict(before=1, reserved=1+market.LIMITS[key], actual=actual,
                                                after=actual+2, outstanding=1)
    return row


def put(root, data):
    payload = data if isinstance(data, bytes) else encode(data)
    key = market.digest(payload)
    (root/key).write_bytes(payload)
    return key


def gc_fixture(root, label):
    # Two names for one inode and a separate copy on the same device.
    identity = dict(claim="2"*128, genesis="1"*128, version=1)
    name = f"panel-{identity['claim']}.jsonl"
    alias = "g14-"+"3"*128+".jsonl"
    entry = dict(name=name, bytes=80, digest="7"*128, duty_journal=alias)
    inventory = dict(**identity, entries=[entry])
    copies = [dict(location=side, entry=dict(entry, name=key), inode=inode, device=7, allocated_bytes=100)
              for side, key, inode in (("Hot", name, 1), ("Hot", alias, 1), ("Cold", name, 2))]
    release = sha(label)*2
    plan = dict(**identity, inventory_digest=hashlib.blake2b(encode(inventory)).hexdigest(),
                release_id=release, rollback_floor="4"*128,
                copies=copies, volumes=[dict(device=7, available_before=500, location="Hot")])
    after = dict(device=7, availableBefore=500, availableAfter=690, payloadAllocatedBytes=200,
                 retainedGcJournalBytes=10, observedFreeBytesIncrease=190, physicalGcDone=True)
    receipt = dict(**identity, releaseId=release, inventoryDigest=plan["inventory_digest"], rollbackFloor="4"*128,
                   selectedStateRoot="5"*128, finalizedStateRoot="6"*128, completedWallMs=1,
                   volumes=[after], removedPaths=3, allocatedBytesBefore=200, retainedGcJournalBytes=10,
                   observedFreeBytesIncrease=190, physicalGcDone=True)
    return dict(planSha256=put(root, plan), receiptSha256=put(root, receipt), inventorySha256=put(root, inventory))


def original(row, root):
    row = copy.deepcopy(row)
    for arm, run in row["arms"].items():
        token = run.pop("traceSha256")
        trace = dict(planSha256=row["planSha256"], record=run)
        if arm != "solo":
            point = {key: run[key] for key in
                     ("ram", "disk", "ramOther", "diskOther", "peers", "services", "ioBytesPerSecond")}
            point.update(ordinal=0, atNs=1, axes=run["peaks"], active=["palw", "ibd", "gc", "snapshot"])
            trace.update(samples=[point])
            if row["condition"] == "ibdGcSnapshotPalw":
                trace["gc"] = gc_fixture(root, token)
            if row["condition"] in ("pruned", "archival"):
                trace["recovery"] = dict(mode=row["condition"], generation="g", pendingSha256=sha("pending"),
                                         restoredPendingSha256=sha("pending"))
        run["traceSha256"] = put(root, trace)
    return row


class MarketMeasurements(unittest.TestCase):
    def setUp(self):
        self.plan = fixture()
        self.raw = encode(self.plan)
        self.pinned = market.digest(self.raw)
        self.row = measurement(self.plan, self.pinned)
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        for label in ("build", "method", "contract", "db", "attainable", "pending", "index", "result", "recheck"):
            put(self.root, label.encode())
        for name in self.plan["conditions"]:
            put(self.root, ("history"+name).encode())
            put(self.root, ("load"+name).encode())

    def reconcile(self, *rows):
        return market.reconcile(self.raw, self.pinned, (encode(original(row, self.root))+b"\n" for row in rows), self.root)

    def check(self, row):
        name = row["condition"]
        return market.trial(self.plan, self.plan["conditions"][name], row["host"], name, row, set())

    def test_complete_grid_per_machine_temperature_repeat_and_condition(self):
        lines = (encode(original(measurement(self.plan, self.pinned, label, host, temp, i), self.root))+b"\n"
                 for label in self.plan["conditions"] for host in self.plan["hosts"]
                 for temp in ("cold", "warm") for i in range(1, 4))
        report = market.reconcile(self.raw, self.pinned, lines, self.root)
        self.assertEqual(report["count"], 57*4*2*3)
        self.assertEqual(report["result"], "MATCHED_MEASUREMENTS_ONLY")
        stats = report["trials"][0]["arms"]["optimized"]["latency"]["clear"]
        self.assertEqual((stats["processNs"]["p99"], stats["inclusionNs"]["p99"]), (20, 10**10))

    def test_missing_replaced_or_detached_evidence_holds(self):
        with self.assertRaisesRegex(ValueError, "missing raw evidence"):
            market.reconcile(self.raw, self.pinned, [])
        captured = original(self.row, self.root)
        raw = captured["arms"]["solo"]["traceSha256"]
        captured["arms"]["solo"]["metrics"]["cpuNs"] -= 1
        with self.assertRaisesRegex(ValueError, "raw arm"):
            market.reconcile(self.raw, self.pinned, [encode(captured)], self.root)
        (self.root/raw).write_bytes(b"truncated")
        with self.assertRaisesRegex(ValueError, "changed evidence"):
            market.reconcile(self.raw, self.pinned, [encode(captured)], self.root)
        (self.root/sha("contract")).unlink()
        with self.assertRaises(FileNotFoundError):
            self.reconcile(self.row)

    def test_market_and_palw_need_the_same_active_sample_before_visibility(self):
        label = "singleMarket"
        row = original(measurement(self.plan, self.pinned, label), self.root)
        arm = row["arms"]["optimized"]
        raw = market.decode((self.root/arm["traceSha256"]).read_bytes())
        for at, active in ((1, []), (20, ["palw"])):
            raw["samples"][0].update(atNs=at, active=active)
            with self.assertRaisesRegex(ValueError, "no simultaneous sample"):
                market.samples(label, self.plan["conditions"][label], arm, raw, self.plan["standard"])

    def test_restore_counts_cannot_all_be_history_starts(self):
        arm = copy.deepcopy(self.row["arms"]["optimized"])
        ops = arm["restore"]["segments"][0]["ops"]
        ops["historyStarts"] += ops["bodies"]
        ops["bodies"] = 0
        with self.assertRaisesRegex(ValueError, "replay omits retained blocks"):
            market.resources(arm, self.plan["standard"])

    def test_individual_peaks_are_not_a_joint_peak_or_concurrent_gc(self):
        for label in ("simultaneousPeak", "ibdGcSnapshotPalw", "dualBranch"):
            plan = copy.deepcopy(self.plan)
            plan["conditions"][label]["sampleCount"] = 2
            raw = encode(plan)
            pinned = market.digest(raw)
            row = original(measurement(plan, pinned, label), self.root)
            with self.assertRaisesRegex(ValueError, "missing resource samples"):
                market.reconcile(raw, pinned, [encode(row)], self.root)
            reference = row["arms"]["reference"]
            ref = market.decode((self.root/reference["traceSha256"]).read_bytes())
            ref["samples"].append(dict(ref["samples"][0], ordinal=1, atNs=2))
            reference["traceSha256"] = put(self.root, ref)
            run = row["arms"]["optimized"]
            trace = market.decode((self.root/run["traceSha256"]).read_bytes())
            one = trace["samples"][0]
            two = copy.deepcopy(one)
            two.update(ordinal=1, atNs=2)
            if label == "simultaneousPeak":
                one["axes"]["max_replay_ops"] -= 1
                two["axes"]["max_changed_keys"] -= 1
            elif label == "ibdGcSnapshotPalw":
                one["active"].remove("gc")
                two["active"].remove("ibd")
            else:
                for field in ("ram", "disk"):
                    one[field]["oldBranch"] += one[field]["newBranch"]
                    one[field]["newBranch"] = 0
                    two[field]["newBranch"] += two[field]["oldBranch"]
                    two[field]["oldBranch"] = 0
            trace["samples"].append(two)
            run["traceSha256"] = put(self.root, trace)
            with self.assertRaisesRegex(ValueError, "sample peaks|no simultaneous sample"):
                market.reconcile(raw, pinned, [encode(row)], self.root)

    def test_pruned_and_archival_preserve_the_same_history_and_pending_ledger(self):
        plan = copy.deepcopy(self.plan)
        plan["conditions"]["pruned"]["historySha256"] = sha("another branch")
        with self.assertRaisesRegex(ValueError, "same selected history"):
            market.plan_grid(plan)
        for mode in ("pruned", "archival"):
            row = original(measurement(self.plan, self.pinned, mode), self.root)
            run = row["arms"]["optimized"]
            trace = market.decode((self.root/run["traceSha256"]).read_bytes())
            trace["recovery"]["restoredPendingSha256"] = sha("discarded")
            run["traceSha256"] = put(self.root, trace)
            with self.assertRaisesRegex(ValueError, "IBD obligations"):
                market.reconcile(self.raw, self.pinned, [encode(row)], self.root)

    def test_managed_gc_requires_one_allocation_per_inode_and_real_volume_recovery(self):
        refs = gc_fixture(self.root, "first")
        files = market.EvidenceFiles(self.root)
        releases = set()
        report = market.gc_capacity(files, refs, self.plan["genesis"], releases)
        self.assertEqual((report["logicalPathBytes"], report["allocatedBytes"], report["observedFreeIncrease"]), (240, 200, 190))
        with self.assertRaisesRegex(ValueError, "inventory differs"):
            market.gc_capacity(files, dict(refs, inventorySha256=sha("contract")), self.plan["genesis"], set())
        with self.assertRaisesRegex(ValueError, "reused"):
            market.gc_capacity(files, refs, self.plan["genesis"], releases)
        for change in ("physicalGcDone", "allocatedBytesBefore", "observedFreeBytesIncrease", "availableAfter"):
            done = files.read(refs["receiptSha256"], True)
            if change == "physicalGcDone":
                done[change] = False
            elif change == "availableAfter":
                done["volumes"][0][change] -= 1
            else:
                done[change] += 1
            with self.assertRaises(ValueError):
                market.gc_capacity(files, dict(refs, receiptSha256=put(self.root, done)), self.plan["genesis"], set())

    def test_managed_gc_checks_shared_contents_and_journal_bounds_before_retry(self):
        refs = gc_fixture(self.root, "links")
        files = market.EvidenceFiles(self.root)
        plan = files.read(refs["planSha256"], True)
        inventory = files.read(refs["inventorySha256"], True)
        added = dict(name=f"original-{plan['claim']}.tiles", digest="8"*128, bytes=80, duty_journal=None)
        inventory["entries"].append(added)
        plan["inventory_digest"] = hashlib.blake2b(encode(inventory)).hexdigest()
        plan["copies"].append(dict(plan["copies"][-1], entry=added))
        done = files.read(refs["receiptSha256"], True)
        done.update(removedPaths=4, inventoryDigest=plan["inventory_digest"])
        refs.update(planSha256=put(self.root, plan), inventorySha256=put(self.root, inventory),
                    receiptSha256=put(self.root, done))
        with self.assertRaisesRegex(ValueError, "inode contents"):
            market.gc_capacity(files, refs, self.plan["genesis"], set())
        for field, value, limit in (("planSha256", plan, 65536), ("receiptSha256", done, 65536),
                                    ("inventorySha256", inventory, 4096)):
            oversized = put(self.root, encode(value).ljust(limit + 1))
            files.read(oversized)
            with self.assertRaisesRegex(ValueError, "oversized evidence"):
                market.gc_capacity(files, dict(refs, **{field: oversized}), self.plan["genesis"], set())

    def test_managed_gc_allows_an_empty_hot_volume_but_pins_the_cold_device(self):
        refs = gc_fixture(self.root, "two")
        files = market.EvidenceFiles(self.root)
        plan = files.read(refs["planSha256"], True)
        done = files.read(refs["receiptSha256"], True)
        plan["copies"] = [record for record in plan["copies"] if record["location"] == "Cold"]
        plan["volumes"][0]["location"] = "Cold"
        plan["volumes"].insert(0, dict(device=8, location="Hot", available_before=600))
        done["volumes"][0].update(availableAfter=590, payloadAllocatedBytes=100, observedFreeBytesIncrease=90)
        done["volumes"].insert(0, dict(device=8, availableBefore=600, availableAfter=600, payloadAllocatedBytes=0,
                                       observedFreeBytesIncrease=0, retainedGcJournalBytes=0, physicalGcDone=True))
        done.update(removedPaths=1, allocatedBytesBefore=100, observedFreeBytesIncrease=90)
        releases = set()

        def check():
            data = dict(refs, planSha256=put(self.root, plan), receiptSha256=put(self.root, done))
            return market.gc_capacity(files, data, self.plan["genesis"], releases)

        hot, cold = plan["volumes"]
        hot["location"], cold["location"] = "Cold", "Hot"
        with self.assertRaisesRegex(ValueError, "wrong volume"):
            check()
        hot["location"] = "Hot"
        with self.assertRaisesRegex(ValueError, "volume location"):
            check()
        cold["location"] = "Cold"
        self.assertEqual(check()["allocatedBytes"], 100)
        done["volumes"][0]["extra"] = 1
        with self.assertRaisesRegex(ValueError, "expected fields"):
            check()

    def test_missing_duplicate_foreign_trial_or_different_hardware(self):
        with self.assertRaisesRegex(ValueError, "incomplete"):
            self.reconcile(self.row)
        with self.assertRaisesRegex(ValueError, "duplicate"):
            self.reconcile(self.row, self.row)
        with self.assertRaisesRegex(ValueError, "plan was changed"):
            market.reconcile(self.raw+b" ", self.pinned, [])
        other = measurement(self.plan, self.pinned, host="h2")
        other["session"] = "two"
        with self.assertRaisesRegex(ValueError, "mixed sessions"):
            self.reconcile(self.row, other)
        for key, value in (("standardSha256", sha("different")), ("arm", "solo"), ("repeat", 2),
                           ("traceSha256", self.row["arms"]["solo"]["traceSha256"])):
            row = copy.deepcopy(self.row)
            row["arms"]["optimized"][key] = value
            with self.assertRaises(ValueError):
                self.check(row)

    def test_fixed_market_contract_and_exact_matrix(self):
        for key, value in (("hosts", ["h1"]*4), ("repeats", 2), ("bps", True),
                           ("activationDaa", 8), ("palwLossPpm", 1)):
            with self.assertRaises(ValueError):
                market.plan_grid(dict(self.plan, **{key: value}))
        for label in ("max_blocks/21600", "max_blocks/43201", "max_blocks/86400", "max_ram_bytes/134217727",
                      "reserve_keys_per_order/65", "cacheFlush", "pruned", "archival", "ibdGcSnapshotPalw"):
            plan = copy.deepcopy(self.plan)
            del plan["conditions"][label]
            with self.assertRaises(ValueError):
                market.plan_grid(plan)
        for raw in (b'{"a":1,"a":2}', b'{"n":1.0}', b'{"n":NaN}'):
            with self.assertRaises(ValueError):
                market.decode(raw)

    def test_nearest_rank_independent_limits_one_nanosecond(self):
        self.assertEqual(market.percentile(range(1, 102)), dict(count=101, maximum=101, p95=96, p99=100))
        samples = [[0, 1, t*market.NS, 0, 0] for t in [250]*95+[500]*4+[501]]
        events = dict.fromkeys(market.OPERATIONS, samples)
        counts = dict.fromkeys(market.OPERATIONS, 100)
        market.market_latency(events, counts, self.plan["thresholds"])
        for i in (94, 98):
            samples[i][2] += 1
            with self.assertRaises(ValueError):
                market.market_latency(events, counts, self.plan["thresholds"])
            samples[i][2] -= 1

    def test_no_throughput_loss_substitution_or_new_miss(self):
        for arm in self.row["arms"].values():
            arm["palw"]["workUnits"] = 1
        with self.assertRaises(ValueError):
            self.check(self.row)
        solo = market.palw(dict(workUnits=2, elapsedNs=2**60, latenciesNs=[10, 20]), [10, 10])
        for times, elapsed in (([10, 20], 2**60+1), ([10, 21], 2**60), ([20, 10], 2**60)):
            with self.assertRaises(ValueError):
                market.paired(solo, market.palw(dict(workUnits=2, elapsedNs=elapsed, latenciesNs=times), [10, 10]))

    def test_protected_long_history_and_recheck_before_resumption(self):
        for key, value in (("refusedAt", 43_200), ("retainedThrough", 43_201), ("resumedAt", 86_399),
                           ("pendingThrough", 86_399), ("duplicateEffects", 1), ("forcedFinal", 1), ("dropped", 1),
                           ("newAccepted", 1), ("progress", dict(control=1, mining=0, redemption=1))):
            row = copy.deepcopy(self.row)
            row["arms"]["optimized"]["stop"][key] = value
            with self.assertRaises(ValueError):
                self.check(row)

    def test_an_earlier_blocker_requires_a_pinned_reason(self):
        label = "max_orders/131072"
        row = measurement(self.plan, self.pinned, label)
        for key in ("reference", "optimized"):
            data = row["arms"][key]
            data["stop"] = measurement(self.plan, self.pinned, "max_model_orders/65537")["arms"][key]["stop"]
            data["offered"]["max_model_orders"] += 1
            data["stop"]["blockingConditionSha256"] = sha("model collision")
        with self.assertRaises(ValueError):
            self.check(row)
        self.plan["conditions"][label].update(blockedBy="max_model_orders", blockingConditionSha256=sha("model collision"))
        self.check(row)

    def test_restore_does_not_reset_time_bytes_or_operations(self):
        for kind in ("bytes", "generation", "ops", "deadline"):
            row = copy.deepcopy(self.row)
            restore = row["arms"]["optimized"]["restore"]
            segment = dict(ordinal=1, generation="g", readBytes=0, writtenBytes=0, ops=dict.fromkeys(market.OPS, 0))
            restore["segments"].append(segment)
            if kind == "bytes":
                segment["writtenBytes"] = 1
            if kind == "generation":
                segment["generation"] = "another"
            if kind == "ops":
                segment["ops"]["undo"] = 1
            if kind == "deadline":
                restore["execBudgetNs"] = restore["checkedNs"]-1
            with self.assertRaises(ValueError):
                self.check(row)

    def test_host_disagreement_and_changed_external_effects(self):
        row = measurement(self.plan, self.pinned, host="h4")
        for key in ("reference", "optimized"):
            arm = row["arms"][key]
            arm["roots"]["accounting"] = arm["restoredRoots"]["accounting"] = "b"*128
        with self.assertRaisesRegex(ValueError, "outcome mismatch"):
            self.reconcile(self.row, row)
        for key, value in (("restoredFulfilments", ["payment-1"]*2), ("indexSha256", sha("unrebuilt")),
                           ("backlog", [1]), ("expired", 1), ("unexplainedStops", 1)):
            row = copy.deepcopy(self.row)
            row["arms"]["optimized"][key] = value
            with self.assertRaises(ValueError):
                self.check(row)

    def test_branch_reversal_and_closing_improvement(self):
        row = measurement(self.plan, self.pinned, "reorg")
        row["arms"]["optimized"]["rolledBackRoots"]["accounting"] = "b"*128
        with self.assertRaises(ValueError):
            self.check(row)
        self.row["arms"]["optimized"]["events"]["clear"][0][2] = 30
        with self.assertRaises(ValueError):
            self.check(self.row)

    def test_replacement_and_simultaneous_limits_not_reset(self):
        row = measurement(self.plan, self.pinned, "reserve_bytes_per_order/32769")
        row["arms"]["optimized"]["replacement"]["reserve_bytes_per_order"]["after"] += 32_768
        with self.assertRaises(ValueError):
            self.check(row)
        for key in market.AXES:
            row = measurement(self.plan, self.pinned, "simultaneousPeak")
            row["arms"]["optimized"]["peaks"][key] += 1
            with self.assertRaises(ValueError):
                self.check(row)


if __name__ == "__main__":
    unittest.main()
