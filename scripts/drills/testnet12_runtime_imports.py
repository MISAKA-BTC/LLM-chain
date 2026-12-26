"""Bind the reviewed drill directory without making sys local in a caller."""
import ast
import re
from pathlib import Path


def miner_original_candidates(run, cfg):
    """Only public Original observations from this run's ordinary Miner, never proof of acceptance."""
    import hashlib
    import json
    import os
    import re
    import stat

    def check(ok):
        if not ok:
            raise ValueError("unexpected ordinary worker evidence")

    def distinct(pairs):
        value = dict(pairs)
        check(len(value) == len(pairs))
        return value

    directory = run / "ordinary-workers"
    if not directory.exists():
        return []
    check(re.fullmatch(r"runtime-eight-[0-9]+", run.name) and directory.resolve(strict=True) == directory)

    remaining = 8 << 20
    def read(name, cap):
        nonlocal remaining
        path = directory / name
        check(stat.S_ISREG(path.lstat().st_mode))
        with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
            before = os.fstat(stream.fileno())
            check(stat.S_ISREG(before.st_mode) and before.st_size <= min(remaining, cap))
            raw = stream.read(before.st_size)
            check(len(raw) == before.st_size)
        remaining -= len(raw)
        return raw

    manifest = json.loads(read("manifest.json", 2 << 20), object_pairs_hook=distinct)
    binary = manifest["workerBinary"]
    check(manifest["genesis"] == cfg["genesis"] and manifest["sourceCommit"] == cfg["sourceCommit"]
          and re.fullmatch("[0-9a-f]{64}", binary["sha256"])
          and isinstance(manifest["workers"], list) and len(manifest["workers"]) <= 256)
    sources = []
    for index, worker in enumerate(manifest["workers"]):
        if worker["command"] != "mine-paid-series":
            continue
        start = json.loads(read(f"worker-{index}-started.json", 64 << 10), object_pairs_hook=distinct)
        check(type(start["index"]) is int and start["index"] == index
              and start["sourceCommit"] == cfg["sourceCommit"]
              and start["executable"] == binary["path"] and start["binarySha256"] == binary["sha256"])
        name = f"worker-{index}.stdout"
        raw = read(name, 4 << 20)
        # A writer may still be flushing the final line. Hash the exact prefix observed.
        prefix = raw[:raw.rfind(b"\n") + 1]
        claims = set()
        for line in prefix.split(b"\n"):
            if not line.startswith(b"{") or len(line) > 16 << 10:
                continue
            try:
                row = json.loads(line, object_pairs_hook=distinct)
            except (ValueError, RecursionError):
                continue
            if not isinstance(row, dict) or row.get("outcome") != "original_included":
                continue
            if (all(isinstance(row.get(k), str) and re.fullmatch("[0-9a-f]{128}", row[k])
                    for k in ("claim", "originalBlock", "execClose", "sink", "selectedParent", "certificate", "stateRoot"))
                    and all(type(row.get(k)) is int and 0 <= row[k] < 2**64 for k in ("slot", "deadline"))):
                claims.add(row["claim"])
                check(len(claims) <= 32)
        sources.append(dict(path=str(directory / name), prefixBytes=len(prefix),
                            prefixSha256=hashlib.sha256(prefix).hexdigest(), claimIds=sorted(claims)))
    return sources


def _stage_stop_inventory(source):
    """Embed the reader in the controller's hashed code-only manifest before any worker starts."""
    import inspect
    marker = "def partial_collection(cfg, report_path, stop_context):"
    if "def local_claim_candidates(" not in source:
        return source

    def change(old, new):
        nonlocal source
        if source.count(old) != 1:
            raise ValueError("unexpected retention collector template")
        source = source.replace(old, new)

    change(marker, inspect.getsource(miner_original_candidates) + "\n\n"
           + "def partial_collection(cfg, report_path, stop_context, run):")
    change("record.update(partial_collection(cfg, args.award_report, args.stop_context))",
           "record.update(partial_collection(cfg, args.award_report, args.stop_context, output.parent))")
    change("        claims, sources = local_claim_candidates(report_path)", '''        claims, sources = local_claim_candidates(report_path)
        try:
            require(run.parent == F, "unrelated worker run")
            for src in miner_original_candidates(run, cfg):
                src["claimIdsAdded"] = sorted(set(src["claimIds"]) - set(claims))
                claims = sorted(set(claims).union(src["claimIds"]))
                sources.append(src)
        except TimeoutError:
            raise
        except (OSError, ValueError, KeyError, TypeError, RecursionError):
            out["missing"].append("Ordinary Miner evidence missing, malformed or unrelated to this run.")''')
    change("awardViews={}, errors=[]", "awardViews={}, claimViews={}, errors=[]")
    change('                        entry["awardViews"][claim] = read_view(peer, "moe3-award", claim, cut)',
           '''                        entry["claimViews"][claim] = {}
                        for view in ("claim-lifecycle", "claim-budget", "moe3-award"):
                            try:
                                result = read_view(peer, view, claim, cut)
                                parsed = result["parsed"]
                                field = "claim" if view == "moe3-award" else "claimId"
                                require((parsed is None and result["rpc"].get("found") is False) or (
                                    isinstance(parsed, dict) and result["rpc"].get("found") is True
                                    and parsed.get(field) == claim), "response claim does not match query")
                                if view == "moe3-award":
                                    entry["awardViews"][claim] = result
                                else:
                                    entry["claimViews"][claim][view] = result
                            except TimeoutError:
                                raise
                            except (OSError, ValueError, RuntimeError, KeyError, TypeError, AttributeError):
                                entry["errors"].append(dict(view=view, claim=claim, reason="unavailable at selected cut"))''')
    change('return {"awardViews": row["awardViews"], "settlement":',
           'return {"awardViews": row["awardViews"], "claimViews": row["claimViews"], "settlement":')
    change('        if exact and all(value(row)', '        if 0 < len(out["claimCandidates"]) <= 2 and exact and all(value(row)')
    change('            out["actualClaimObligations"] = "PUBLIC_AWARD_VIEWS_OBSERVED_COURT_AND_MATERIAL_RELEASE_UNKNOWN"',
           '            out["actualClaimObligations"] = "PUBLIC_CLAIM_QUERIES_AGREE_COURT_AND_MATERIAL_RELEASE_UNKNOWN"')
    change("bounded ordinary Original/registration receipts", "bounded Original, registration or ordinary Miner receipts")
    compile(source, "<staged-stop-inventory>", "exec")
    return source


def pin_drill_imports(source, directory):
    source = _stage_stop_inventory(source)
    root = Path(directory)
    if not root.is_absolute() or root.resolve(strict=True) != root or not root.is_dir():
        raise ValueError("expected the pinned absolute drill directory")
    if "_misaka_drill_sys" in source:
        raise ValueError("reserved import name already in use")

    def pin(match):
        indent, statement = match.groups()
        return (f"{indent}import sys as _misaka_drill_sys\n"
                f"{indent}if {str(root)!r} not in _misaka_drill_sys.path[:1]:\n"
                f"{indent}    _misaka_drill_sys.path.insert(0, {str(root)!r})\n"
                f"{indent}{statement}")

    result = re.sub(
        r"(?m)^( *)(from (?:paid_autonomous_four|testnet12_lifecycle_preflight|palw_fleet_pin) import .*)$",
        pin, source,
    )
    if source != result:
        before = ast.parse(source)
        after = ast.parse(result)
        # A scope with an earlier use of sys must never acquire a new binding.
        def bindings(tree):
            return [a.asname or a.name for a in ast.walk(tree) if isinstance(a, ast.alias)
                    and (a.asname or a.name) == 'sys']
        if bindings(before) != bindings(after):
            raise ValueError("changed sys binding in staged operator")
        compile(after, "<pinned-drills>", "exec")
    return result


def _stage_interval_measurement(source, name):
    """Update only newly staged operators. Never rewrite a pinned session or its records."""
    def change(old, new, count=1):
        nonlocal source
        if source.count(old) != count:
            raise ValueError(f"unexpected {name} interval policy")
        source = source.replace(old, new)

    if name == "worker-attach/attach.py":
        # cadence_verdict already checks the jobs, the monotonic clock and the
        # reference flag against the measured interval before returning.
        change("accepted=timing['within600Seconds']", "accepted=(end > begin and interval == end - begin)")
        change("clock['mode'] == 'wall' and result['paidInferenceTiming']['within600Seconds']",
               "result['paidInferenceTiming']['wallClockQualification']")
    elif name == "run_eight_release.py":
        change('    elapsed=timing["intervalNs"]',
               '    elapsed=timing["intervalNs"]\n    measurement=read(workers/"cadence-verdict.json")')
        change('timing["within600Seconds"] is read(workers/"cadence-verdict.json")["accepted"]',
               'measurement["accepted"] is True and measurement["intervalNs"] == elapsed\n'
               '            and measurement["bootId"] == timing["bootId"] and measurement["clock"] == timing["clock"]')
        change('return award,timing', 'return award,timing,measurement["accepted"]')
        change('award,timing=paired_launch(', 'award,timing,measured=paired_launch(')
        change('        cadence=timing["within600Seconds"]\n', '')
        change('within600=cadence', 'within600=timing["within600Seconds"]')
        change('unassistedSuccessfulRuns=int(cadence)', 'unassistedSuccessfulRuns=int(measured)', 2)
        change('acceptancePassed=cadence', 'acceptancePassed=measured', 2)
        change(' if cadence else "TWO_AWARDS_CADENCE_FAILED"', '')
    else:
        raise ValueError("unexpected interval entrypoint")
    return source


REWARD_MODULES = ('paid_session_rewards', 'paid_model_settlement', 'paid_model_admission_fleet', 'palw_fleet_pin')


def _stage_reward_observation(source, name):
    """Only stage a fresh, pinned operator. Keep its original safety and drain limits."""
    def change(old, new):
        nonlocal source
        if source.count(old) != 1:
            raise ValueError(f"unexpected {name} reward observer anchor")
        source = source.replace(old, new)

    if name == 'miner-worker-preparation/prepare.py':
        change("save(P / 'miner-worker.json', dict(node=0, command='mine-paid-series', manifest=",
               "save(P / 'miner-worker.json', dict(node=0, command='mine-paid-series', "
               "modelIds=[MODEL['classId']] * 2, manifest=")
    elif name == 'worker-attach/attach.py':
        # The last builder can exit between two four-peer observations.
        # Preserve its CLI release in the incomplete-run inventory only.
        # A release is neither an award nomination nor a verified stage.
        for guard in ("        while time.monotonic() < deadline:\n            guard(setup=False)",
                      "                    if record['outcome'] == 'palw_awarded':\n                        receipts.append(record)",
                      "            need(len(seen) < len(builders) or len({r['claim'] for r in receipts}) >= 2,"):
            if source.count(guard) != 1:
                raise ValueError("unexpected bounded builder review")
        change("def terminal_receipts(workers, children, files):",
               "def terminal_receipts(workers, children, files, *, include_releases=False):")
        anchor = "        if row.get('outcome') not in ('g14_approved', 'public_final', 'palw_awarded'):"
        change(anchor, """        if include_releases and row.get('outcome') == 'unawarded_reservation_released':
            import re
            hashes = ('claim', 'reservation', 'execClose', 'sink', 'stateAt', 'stateRoot')
            numbers = ('slot', 'expiresAt', 'stateDaa', 'released')
            if (req['operation']['stage'] == 'award'
                    and all(isinstance(row.get(k), str) and re.fullmatch('[0-9a-f]{128}', row[k])
                            and int(row[k], 16) for k in hashes)
                    and all(type(row.get(k)) is int and 0 <= row[k] < 2**64 for k in numbers)
                    and row['slot'] == req['slot'] and row['expiresAt'] <= row['stateDaa']):
                outcomes.append(dict({k: row[k] for k in ('outcome',) + hashes + numbers},
                                     workerIndex=i, stage='award', stdoutSha256=sha(files[i]), qualification=False))
            continue
""" + anchor)
        change("outcomes=terminal_receipts(workers, children, files) if len(children) == len(workers) else []",
               "outcomes=terminal_receipts(workers, children, files, include_releases=True) if len(children) == len(workers) else []")
        change("    pin, nodes, _unused, argv, builders, review = prepare(manifest)",
               """    pin, nodes, _unused, argv, builders, review = prepare(manifest)
    from paid_session_rewards import check_observer_support
    check_observer_support(manifest, pin)""")
        change("    handles = []", """    from paid_session_rewards import attach_observer
    reward_watch = None
    handles = []""")
        anchor = "            if base and all((rpc(n, 'getServerInfo')['isSynced'] for n in nodes)) and (common_tip() == base):"
        change(anchor + "\n                break", anchor + """
                reward_watch = attach_observer(state_dir, manifest, pin, nodes, argv, review, base, observer_facts,
                                               common_tip=common_tip, deadline=deadline)
                guard()
                need(time.monotonic() < deadline, 'reward preflight exceeded launch deadline')
                if reward_watch is not None:
                    break""")
        change("            if observed < 2 and time.monotonic() >= next_sample:",
               "            reward_watch.tick()\n            if observed < 2 and time.monotonic() >= next_sample:")
        anchor = "                save('cadence-verdict.json', cadence_verdict(result['paidInferenceTiming']))"
        change(anchor, anchor + """
                def at_frontier():
                    for node in observer_nodes:
                        tip = rpc(node, 'getBlockDagInfo')['sink']
                        header = rpc(node, 'getBlock', dict(hash=tip, includeTransactions=False))
                        if int(header['block']['header']['daaScore']) < 2034:
                            return False
                    return True
                reward_watch.supply_pair(result, deadline)""")
        # Snapshot completion before collecting receipts. A child that exits
        # during collection must never end the loop with an earlier empty read.
        collect = "                    stages = stage_evidence(e, terminal_receipts(workers, children, files))"
        done = "all((children[i].poll() is not None for i in range(1, len(argv))))"
        condition = "                    if stages['verified'] or "
        change(collect + "\n" + condition + done + ":",
               "                    reward_watch.poll_pair(at_frontier)\n"
               "                    followers_done = " + done + "\n" + collect + "\n"
               + condition + "followers_done:")
        anchor = "                save('claim-stage-evidence.json', stages)"
        change(anchor, """                if stages['verified']:
                    from paid_session_rewards import seal_stage_packets
                    seal_stage_packets(ROOT, workers, stages)
""" + anchor)
        anchor = "                need(stages['verified'], 'incomplete G14, public Final, award or reward lock evidence')"
        change(anchor, anchor + """
                def watch_guard(*, setup):
                    guard(setup=setup)
                    for fact in facts:
                        os.kill(fact['pid'], 0)
                    need(all(p.poll() in (None, 0) for p in children.values()), 'worker failed during settlement')
                both = reward_watch.observe_pair(watch_guard, at_frontier)
                watch_guard(setup=False)
                save('settlement-observation.json', dict(qualification=False, bothSettled=both,
                     workerStartBlock=base, record=reward_watch.record))""")
        change("    finally:\n        sample()", """    finally:
        if reward_watch is not None:
            try:
                reward_watch.close()
            except Exception as exc:
                print('Reward observation cleanup failed', type(exc).__name__, file=sys.stderr)
        sample()""")
    elif name == 'run_eight_release.py':
        if 'if point["checkpoint"]["daa"]>=2034:' not in source:
            raise ValueError('unexpected original holder frontier')
        change('sha256=sha(award)),unassistedSuccessfulRuns=int(measured),',
               'sha256=sha(award)),unassistedSuccessfulRuns=0,')
        change('inferenceTiming=timing,acceptancePassed=measured,observedUnixNs=',
               'inferenceTiming=timing,acceptancePassed=False,settlementCheckPending=True,observedUnixNs=')
        # Preserve the original drain and retained-obligation inventory even
        # when the observation was inconclusive. Never report that as success.
        change('        success=dict(status="TWO_FRESH_CLAIM_UNATTENDED_FUNCTIONAL_RUN_PASSED",',
               """        settlement=read(award.parent/"settlement-observation.json")
        require(settlement["bothSettled"] is True and settlement["workerStartBlock"] == read(award)["workerStartBlock"],
                "both four-peer settlements were not observed")
        record=settlement["record"]
        require(len(record["file"])==8 and record["file"][:3].isdigit() and record["file"][3:]==".json",
                "unexpected reward observation path")
        receipt=award.parent/"reward-observations"/record["file"]
        require(not receipt.is_symlink() and sha(receipt)==record["sha256"], "changed reward observation")
        pair=read(receipt)
        require(0 < pair["readCompletedNs"] < pair["deadlineNs"] and pair["checkpoint"]["daa"] <= 2034
                and pair["settledClaims"]==2 and pair["workerStartBlock"]==settlement["workerStartBlock"]
                and pair["awardReview"]["evidence"]==read(award)["evidence"]
                and pair["observers"]==[[n["peer"],n["importEpoch"]] for n in point["nodes"]],
                "different obligations or generation at holder frontier")
        for i in range(4):
            fleet.safety()
            block=pair["checkpoint"]["block"]
            body=rpc(i,"getBlock",dict(hash=block,includeTransactions=False))["block"]
            require(body["header"]["hash"]==block and body["verboseData"]["isChainBlock"] is True
                    and body["header"]["palwStateRoot"]==pair["checkpoint"]["palwCommitment"]
                    and body["header"]["utxoCommitment"]==pair["checkpoint"]["utxoCommitment"],
                    "settlement left the selected chain")
        fleet.safety()
        success=dict(status="TWO_FRESH_CLAIM_UNATTENDED_FUNCTIONAL_RUN_PASSED",
            settlementPolicy="two-job-v1",settlementReport=dict(path=str(receipt),sha256=record["sha256"]),""")
    else:
        raise ValueError('unexpected reward observation entrypoint')
    compile(source, name, 'exec')
    return source


def pin_timing_profile(source, name, directory, ledger, expected_hash, native_commit):
    """Bind the actual imported observer, the immutable catalog and the report together."""
    import hashlib
    import json

    root = Path(directory)
    ledger = Path(ledger)
    if root.resolve(strict=True) != root or ledger.resolve(strict=True) != ledger:
        raise ValueError("expected absolute canonical profile paths")
    data = ledger.read_bytes()
    if hashlib.sha256(data).hexdigest() != expected_hash:
        raise ValueError("unexpected drill ledger")
    profile = json.loads(data)
    if (not re.fullmatch('[0-9a-f]{40}', native_commit) or profile['nativeSource'] != native_commit
            or not re.fullmatch('[0-9a-f]{40}', profile['drillSource'])):
        raise ValueError("unexpected native or drill commit")

    def replace(text, pattern, new):
        matches = list(re.finditer(pattern, text, re.MULTILINE))
        if len(matches) != 1:
            raise ValueError(f"unexpected {name} timing dependency")
        match = matches[0]
        return text[:match.start()] + new + text[match.end():]

    dependencies = {}
    modules = ('paid_inference_timing', 'paid_autonomous_four', 'testnet12_lifecycle_preflight', *REWARD_MODULES)
    if not all(f'scripts/drills/{module}.py' in profile['files'] for module in modules):
        raise ValueError('incomplete reward observer profile')
    for module in modules:
        path = root / (module + '.py')
        digest = profile['files']['scripts/drills/' + path.name]
        if path.resolve(strict=True) != path or hashlib.sha256(path.read_bytes()).hexdigest() != digest:
            raise ValueError(f"unexpected observer bytes for {module}")
        dependencies[module] = (str(path), digest)
    if name == 'miner-worker-preparation/prepare.py':
        return _stage_reward_observation(source, name)
    provenance = dict(settlementPolicy='two-job-v1', workerWindow='paired-clocks-v1',
                      nativeSource=native_commit, drillSource=profile['drillSource'],
                      ledgerSha256=expected_hash, timingSha256=dependencies['paid_inference_timing'][1])
    if name == 'run_eight_release.py':
        source = replace(source, r'^    catalog=fixed_gate\(cfg,candidate\)$', f'''    catalog=fixed_gate(cfg,candidate)
    _observer = subprocess.check_output([sys.executable, "-B", F / "worker-attach/attach.py",
                                         "--check-observers", candidate], timeout=30, stdin=subprocess.DEVNULL)
    require(json.loads(_observer) == {provenance!r}, "wrong timing profile before session start")''')
        source = replace(source, r"""Path\(cfg\[["']workspace["']\]\)\s*/\s*["']scripts/drills/paid_inference_timing\.py["']""",
                         f"Path({dependencies['paid_inference_timing'][0]!r}), Path({str(ledger)!r})")
        extra = ', '.join(f'Path({dependencies[m][0]!r})' for m in REWARD_MODULES)
        source = replace(source, re.escape(f'Path({str(ledger)!r})'), f'Path({str(ledger)!r}), {extra}')
        for path, _ in dependencies.values():
            if path not in source:
                raise ValueError("incomplete immutable catalog")
    elif name == 'worker-attach/attach.py':
        # The native miner emits the events. A separately pinned Python profile
        # reads them. Keep both identities in every successful timing report.
        source = replace(source, r"^if __name__ == '__main__':$", '''if __name__ == '__main__':
    if len(sys.argv) == 3 and sys.argv[1] == '--check-observers':
        print(json.dumps(run(argparse.Namespace(lock=Path(sys.argv[2]), mode='check-observers'))))
        sys.exit(0)''')
        check = f"""    need(cfg['sourceCommit'] == {native_commit!r} and sha(Path({str(ledger)!r})) == {expected_hash!r}, 'drill ledger mismatch')
    from importlib import import_module as _timing_module
    for _name, (_file, _digest) in {dependencies!r}.items():
        _actual = Path(_timing_module(_name).__file__)
        need(_actual == Path(_file) == _actual.resolve(strict=True) and sha(_actual) == _digest, 'observer origin mismatch: ' + _name)
    need(PaidInferenceTiming is paid_inference_timing.PaidInferenceTiming and timing_api == ('self', 'evidence', 'chain_clock_mode'), 'native clock observer API differs')
    _timing_profile = {provenance!r}
    if args.mode == 'check-observers':
        return _timing_profile"""
        source = replace(source, r"^    need\(Path\(paid_inference_timing\.__file__\).*timing helper loaded from a different checkout.*$", check)
        source = replace(source, r"""^                result\[["']timingSourceCommit["']\] = cfg\[["']sourceCommit["']\]$""",
                         "                result['timingSourceCommit'] = cfg['sourceCommit']\n"
                         "                result['timingProfile'] = _timing_profile")
    else:
        raise ValueError("unexpected timing entrypoint")
    source = _stage_interval_measurement(source, name)
    source = _stage_reward_observation(source, name)
    compile(source, name, "exec")
    return source
