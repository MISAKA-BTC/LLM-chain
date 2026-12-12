"""Read-only Testnet-12 block Mass and paid archive transfer summaries."""
import argparse
from collections import defaultdict
import hashlib
import ipaddress
import json
import re
from pathlib import Path

BLOCK_LIMIT = (500_000, 500_000)
# Candidate shapes documented in testnet12-tb1-capacity-adoption-review.md.
TB1 = (94_407, 249_108)
COURT = (52_203, 165_972)
SEND = (18_998, 30_312)
EVENT = "paid-archive-tcp-attempt-v1"


def natural(value):
    if type(value) is not int or value < 0:
        raise ValueError("Expected nonnegative integer evidence")
    return value


def mass_blocks(rows):
    blocks, ids, prior = [], set(), None
    for row in rows:
        if row.get("massMissing", []) != []:
            raise ValueError("Incomplete mass evidence")
        block = row["block"]
        daa = natural(row["daa"])
        if block in ids or (prior is not None and daa not in (prior, prior - 1)):
            raise ValueError("Expected unique blocks in descending consecutive DAA observations")
        ids.add(block)
        prior = daa
        mass = [0, 0]
        for _, _, compute, transient in row["txs"]:
            mass[0] += natural(compute)
            mass[1] += natural(transient)
        blocks.append((daa, tuple(mass), len(row["txs"])))
    if not blocks:
        raise ValueError("No observed blocks")
    return blocks


def complete_daa_windows(blocks, usable):
    # Multiple selected blocks can share a DAA. Neither boundary is necessarily complete.
    counts = defaultdict(int)
    for (daa, _, _), fits in zip(blocks, usable, strict=True):
        counts[daa] += fits
    first, end = blocks[-1][0] + 1, blocks[0][0]
    if end - first < 42:
        return []
    total = sum(counts[daa] for daa in range(first, first + 42))
    windows = [total]
    for daa in range(first + 42, end):
        total += counts[daa] - counts[daa - 42]
        windows.append(total)
    return windows


def mass_scenario(blocks, court, sends, gc2):
    fixed = tuple(TB1[i] + court * COURT[i] + sends * SEND[i] for i in range(2))
    residual = tuple(tuple(BLOCK_LIMIT[i] - fixed[i] - mass[i] for i in range(2))
                     for _, mass, _ in blocks)
    usable = tuple(all(available[i] >= gc2[i] for i in range(2)) for available in residual)
    windows = complete_daa_windows(blocks, usable)
    return dict(courtCarriers=court, ordinarySends=sends, fixedComputeTransient=fixed,
                emptyBlockResidual=tuple(BLOCK_LIMIT[i] - fixed[i] for i in range(2)),
                candidateGc2ComputeTransient=gc2, eligibleBlocks=sum(usable),
                zeroOrdinaryTxEligibleBlocks=sum(fits and not count for (_, _, count), fits in zip(blocks, usable)),
                minimumResidual=tuple(min(row[i] for row in residual) for i in range(2)),
                windows42Daa=dict(count=len(windows), minimumEligible=min(windows, default=None),
                                  maximumEligible=max(windows, default=None), empty=sum(n == 0 for n in windows)))


CYCLE_MS = 600_000
BURSTS = (2, 4, 8, 16, 32)


def validate_calendar_row(row):
    """Check the stored non-coinbase inputs against the Testnet12 two-axis formula."""
    if (row['massMissing'] != [] or natural(row['bodyCount']) != 1 + len(row['txs'])
            or len(row['txMassInputs']) != len(row['txs'])):
        raise ValueError('incomplete block body or mass evidence')
    if not all(re.fullmatch('[0-9a-f]{128}', row[k]) for k in ('block', 'parent')):
        raise ValueError('invalid selected block identity')
    natural(row['timestampMs'])
    if len({t[0] for t in row['txs']}) != len(row['txs']):
        raise ValueError('duplicate transaction within block')
    for (tx, subnet, compute, transient), src in zip(row['txs'], row['txMassInputs'], strict=True):
        sigs, scripts, ops = (src[k] for k in ('signatureScriptBytes', 'scriptPublicKeyBytes', 'sigOpCounts'))
        if (not re.fullmatch('[0-9a-f]{128}', tx) or not re.fullmatch('[0-9a-f]{40}', subnet)
                or subnet == '01'+'00'*19 or len(sigs) != len(ops)):
            raise ValueError('invalid transaction metadata')
        size = (94 + natural(src['payloadBytes']) + sum(84 + natural(n) for n in sigs)
                + sum(18 + natural(n) for n in scripts))
        expected = size + 10 * sum(2 + n for n in scripts) + 10_000 * sum(map(natural, ops))
        if (natural(src['estimatedSize']) != size or natural(src['rpcComputeMass']) != expected
                or natural(compute) != expected or natural(transient) != 4 * size):
            raise ValueError('signed size or compute/transient mass differs')


def time_capacity(times, start, stop, *, cycle_counts=None):
    """At most one candidate group per qualifying position. No banking unused positions."""
    duration = stop - start
    if duration < CYCLE_MS:
        raise ValueError('no complete 600s window')
    periods = duration // CYCLE_MS
    # Avoid an unbounded allocation from an erroneous timestamp in an export.
    if periods > 100_000:
        raise ValueError('observation exceeds calendar diagnostic bound')
    aligned = [0] * periods
    changes = defaultdict(int)
    changes[start] = 0
    prior = start
    for stamp in times:
        if not prior <= stamp < stop:
            raise ValueError('position outside ordered observation')
        prior = stamp
        index = (stamp - start) // CYCLE_MS
        if index < periods:
            aligned[index] += 1
        # For integer milliseconds, [t, t+600000) contains stamp exactly
        # for stamp-599999 <= t <= stamp. Include all possible offsets.
        changes[max(start, stamp-CYCLE_MS+1)] += 1
        changes[stamp+1] -= 1
    if cycle_counts is not None:
        cycle_counts.extend(aligned)
    live, worst, worst_at = 0, None, None
    for stamp in sorted(changes):
        if stamp > stop - CYCLE_MS:
            break
        live += changes[stamp]
        if worst is None or live < worst:
            worst, worst_at = live, stamp
    stress = []
    for burst in BURSTS:
        pending = peak = misses = short = 0
        for available in aligned:
            pending = max(0, pending + burst - available)
            peak = max(peak, pending)
            short += available < burst
            misses += pending > 0
        stress.append(dict(arrivalsPerCycle=burst, shortCycles=short, cyclesEndingWithDebt=misses,
                           peakUnserved=peak, endUnserved=pending))
    gaps = [b-a for a, b in zip(times, times[1:])]
    return dict(positions=len(times), completeCycles=periods, excludedTailMs=duration % CYCLE_MS,
                minimumPositionsIn600s=worst, firstWorstStartMs=worst_at,
                maxInteriorGapMs=max(gaps, default=None), interiorGapsOver10s=sum(g > 10_000 for g in gaps),
                prefixWaitMs=times[0]-start if times else duration,
                suffixWaitMs=stop-times[-1] if times else duration, bursts=stress)


def minimal_final_mass(job_tokens):
    """FinalWorkV1::read, prepare_holder_carrier and the T12 ML-DSA-87 change shape."""
    if not 1 <= natural(job_tokens) <= 8192:
        raise ValueError('job outside diagnostic range')
    # Input includes PUSHDATA2(signature+sighash) and PUSHDATA2(public key).
    signature = (3 + 4627 + 1) + (3 + 2592)
    base = 94 + 84 + signature + 18 + 69
    # FOW1FN01, MOE2REF1 and TB1QFW01 plus Job tokens (no seed).
    payloads = (8, 8 + 64 + 32 + 64 + 8 + 64, 8 + 4 * job_tokens)
    size = 3 * base + sum(payloads)
    return size + 3 * (10 * (2 + 69) + 10_000), 4 * size


def separate_positions(positions, start, stop, final_mass):
    """One indivisible group per position, TB1 and two sends protected at each position."""
    protected = tuple(t + 2*s for t, s in zip(TB1, SEND))
    shared = tuple(p + c + f for p, c, f in zip(protected, COURT, final_mass))
    final, court, either = [], [], []
    for stamp, used in positions:
        room = tuple(limit-p-u for limit, p, u in zip(BLOCK_LIMIT, protected, used))
        has_final = all(f <= r for f, r in zip(final_mass, room))
        has_court = all(c <= r for c, r in zip(COURT, room))
        if has_final:
            final.append(stamp)
        if has_court:
            court.append(stamp)
        if has_final or has_court:
            either.append(stamp)

    # For two types of demand with a common interval it is necessary and
    # sufficient to bound each type and their union. A shared slot is used once.
    counts = [[], [], []]
    minimum = [time_capacity(t, start, stop, cycle_counts=aligned)['minimumPositionsIn600s']
               for t, aligned in zip((final, court, either), counts)]
    f, c, u = minimum
    # The Court load represents earlier obligations already eligible at the
    # start. This upper bound neither assumes a new Final has been challenged
    # nor moves a late carrier into another window.
    pressure = []
    for n in BURSTS:
        for k in (0, 1, 2):
            missing, binding = [], dict(final=0, court=0, union=0)
            for nf, nc, nu in zip(*counts, strict=True):
                deficits = dict(final=n-nf, court=k*n-nc, union=(k+1)*n-nu)
                missing.append(max(0, *deficits.values()))
                for name, deficit in deficits.items():
                    binding[name] += deficit > 0
            pressure.append(dict(finals=n, concurrentCourtCarriers=k*n, completeCycles=len(missing),
                                 cyclesWithInsufficientRoom=sum(x > 0 for x in missing),
                                 lowerBoundUnservedCarriers=sum(missing), peakShortfall=max(missing),
                                 constraintViolations=binding))
    return dict(protectedComputeTransient=protected, finalComputeTransient=final_mass, concurrentPressure=pressure,
                samePositionResidual=tuple(limit-x for limit, x in zip(BLOCK_LIMIT, shared)),
                finalPositions=len(final), courtPositions=len(court), distinctPositions=len(either),
                minimumCountsIn600s=dict(final=f, court=c, union=u),
                minimumCompleteGroupsIn600s={str(k): min(f, c // k, u // (k + 1)) for k in (1, 2)},
                scope='keys 1 and 2 count Court carriers per Final, common 600s window only')


def calendar_pressure(rows, first, gc2, job_tokens=None):
    """Replay one observed public calendar, preserving every historical transaction."""
    first = natural(first)
    end = first + 4 * 180
    if len(gc2) != 2 or any(natural(x) > 2**64 - 1 for x in gc2):
        raise ValueError('invalid two-axis GC2 mass')
    blocks = mass_blocks(rows)
    if blocks[-1][0] >= first or blocks[0][0] < end:
        raise ValueError('both calendar boundaries must be witnessed')
    for row, (_, mass, _) in zip(rows, blocks, strict=True):
        validate_calendar_row(row)
        if any(n > cap for n, cap in zip(mass, BLOCK_LIMIT)):
            raise ValueError('observed block exceeds Mass budget')
    for a, b in zip(rows, rows[1:]):
        if a['parent'] != b['block'] or a['timestampMs'] < b['timestampMs']:
            raise ValueError('selected path disconnected or header clock reversed')
    positions = [(row['timestampMs'], mass) for row, (daa, mass, _) in zip(reversed(rows), reversed(blocks))
                 if first <= daa < end]
    start = positions[0][0]
    stop = next(r['timestampMs'] for r in reversed(rows) if r['daa'] >= end)
    pressure = []
    for court, sends in ((0, 0), (1, 0), (1, 1), (1, 2), (2, 0)):
        fixed = tuple(TB1[i] + court*COURT[i] + sends*SEND[i] + gc2[i] for i in range(2))
        times = [t for t, used in positions if all(used[i]+fixed[i] <= BLOCK_LIMIT[i] for i in range(2))]
        pressure.append(dict(courtCarriers=court, ordinarySends=sends, demand=fixed,
                             **time_capacity(times, start, stop)))
    extra = {}
    if job_tokens is not None:
        if gc2 != minimal_final_mass(job_tokens):
            raise ValueError('inconsistent Final shape')
        extra['minimalFinal'] = dict(jobTokens=job_tokens, **separate_positions(positions, start, stop, gc2))
    return dict(daaHalfOpen=[first, end], headerMsHalfOpen=[start, stop], **extra,
                observed=time_capacity([t for t, _ in positions], start, stop), scenarios=pressure,
                qualification=False, scope='header timestamps only, one hypothetical candidate per position; '
                'unserved work is diagnostic and does not extend deadlines or grant eligibility')


def address_is_loopback(value):
    if not value:
        return None
    addr = ipaddress.ip_address(value.rsplit(":", 1)[0].strip("[]"))
    mapped = addr.ipv4_mapped if isinstance(addr, ipaddress.IPv6Address) else None
    return (mapped or addr).is_loopback


def read_attempts(paths, genesis):
    seen = {}
    for path in paths:
        with path.open() as stream:
            for line in stream:
                if EVENT not in line or not line.lstrip().startswith("{"):
                    continue
                event = json.loads(line)
                if event.get("event") != EVENT or event["genesis"] != genesis:
                    continue
                key = tuple(event[k] for k in ("operation", "genesis", "claim", "processId", "startedUnixMs", "local", "peer",
                                               "elapsedMicros", "tcpStreamReadBytes", "tcpStreamWrittenBytes"))
                if key in seen and seen[key] != event:
                    raise ValueError("Conflicting duplicated TCP attempt record")
                seen[key] = event
    return list(seen.values())


def tcp_summary(events):
    groups = defaultdict(list)
    for event in events:
        local, peer = address_is_loopback(event["local"]), address_is_loopback(event["peer"])
        path = "loopback" if local or peer else "non-loopback-endpoints" if local is False and peer is False else "unclassified"
        initial = event["initialProviderReceipt"]
        if initial is None:
            cache = "no-provider-receipt"
        elif initial["complete"] is True:
            cache = "already-complete"
        elif natural(initial["journalOffset"]) or natural(initial["tilesOffset"]):
            cache = "resume"
        else:
            cache = "zero-offset"
        groups[event["operation"], path, cache].append(event)
    result = []
    for (operation, path, cache), rows in sorted(groups.items()):
        successful = [e for e in rows if e["completed"] is True]
        failed = [e for e in rows if e["completed"] is False]
        if len(successful) + len(failed) != len(rows):
            raise ValueError("TCP completion must be boolean")

        def summarize(attempts):
            read = sum(natural(e["tcpStreamReadBytes"]) for e in attempts)
            written = sum(natural(e["tcpStreamWrittenBytes"]) for e in attempts)
            elapsed = sum(natural(e["elapsedMicros"]) for e in attempts)
            return dict(attempts=len(attempts), elapsedMicros=elapsed, readBytes=read, writtenBytes=written,
                        readBytesPerAttemptSecond=read * 1_000_000 // elapsed if elapsed else None,
                        writtenBytesPerAttemptSecond=written * 1_000_000 // elapsed if elapsed else None)

        result.append(dict(operation=operation, endpointClass=path, initialReceipt=cache,
                           successful=summarize(successful), failed=summarize(failed),
                           kernelTcpSuccessful=kernel_totals(successful), kernelTcpFailed=kernel_totals(failed)))
    return result


def kernel_totals(attempts):
    sources = defaultdict(list)
    for attempt in attempts:
        sample = attempt.get("kernelTcp")
        if sample is not None:
            sources[sample["source"]].append(sample.get("delta") or {})
    summaries = []
    for source, samples in sorted(sources.items()):
        totals = {}
        for field in ("stackSentBytes", "stackReceivedBytes", "localRetransmittedBytes"):
            values = [natural(delta[field]) for delta in samples if delta.get(field) is not None]
            totals[field] = dict(attempts=len(values), bytes=sum(values) if values else None)
        summaries.append(dict(source=source, attemptsWithSnapshot=len(samples), counters=totals))
    return dict(attemptsWithoutSnapshot=len(attempts) - sum(map(len, sources.values())), sources=summaries)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mass_snapshot", type=Path)
    parser.add_argument("--calendar-start-daa", type=int,
                        help="read descending selected-blocks.ndjson with a witnessed 720-DAA calendar")
    shape = parser.add_mutually_exclusive_group()
    shape.add_argument("--minimal-final-job-tokens", type=int, help="price the three ordinary signed Final carriers")
    shape.add_argument("--gc2-mass", type=int, nargs=2, metavar=("COMPUTE", "TRANSIENT"))
    parser.add_argument("--tcp-log", type=Path, action="append", default=[])
    parser.add_argument("--genesis", help="require matching genesis when including TCP logs")
    args = parser.parse_args()
    if args.tcp_log and not args.genesis:
        parser.error("--tcp-log requires --genesis")
    raw = args.mass_snapshot.read_bytes()
    rows = (json.loads(raw) if args.calendar_start_daa is None
            else [json.loads(line) for line in raw.splitlines()])
    blocks = mass_blocks(rows)
    gc2 = tuple(map(natural, args.gc2_mass)) if args.gc2_mass is not None else (0, 0)
    if args.minimal_final_job_tokens is not None:
        gc2 = minimal_final_mass(args.minimal_final_job_tokens)
    results = dict(
        snapshotSha256=hashlib.sha256(raw).hexdigest(),
        daa=[blocks[-1][0], blocks[0][0]],
        selectedBlocks=len(blocks), recordedNoncoinbaseTransactions=sum(n for _, _, n in blocks),
        selectedBlocksWithTransactions=sum(n > 0 for _, _, n in blocks),
        maxObservedComputeTransient=tuple(max(mass[i] for _, mass, _ in blocks) for i in range(2)),
        gc2DemandSpecified=args.gc2_mass is not None or args.minimal_final_job_tokens is not None,
        scenarios=[mass_scenario(blocks, court, sends, gc2)
                   for court, sends in ((0, 0), (1, 0), (1, 1), (1, 2), (2, 0))],
        tcp=tcp_summary(read_attempts(args.tcp_log, args.genesis)) if args.tcp_log else [],
        scope="historical transaction sums with hypothetical additions; two Mass axes only",
        tcpScope="application TCP stream bytes per summed monotonic attempt time; kernel deltas group by OS source",
        kernelScope="own socket counters sampled across the exchange; no IP/link bytes, late retransmissions, or wire rate",
    )
    if args.calendar_start_daa is not None:
        results['calendar'] = calendar_pressure(rows, args.calendar_start_daa, gc2, args.minimal_final_job_tokens)
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
