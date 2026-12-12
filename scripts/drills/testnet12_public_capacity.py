"""Read-only Testnet-12 block Mass and paid archive transfer summaries."""
import argparse
from collections import defaultdict
import hashlib
import ipaddress
import json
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


def mass_scenario(blocks, court, sends, gc2):
    fixed = tuple(TB1[i] + court * COURT[i] + sends * SEND[i] for i in range(2))
    residual = tuple(tuple(BLOCK_LIMIT[i] - fixed[i] - mass[i] for i in range(2))
                     for _, mass, _ in blocks)
    usable = tuple(all(available[i] >= gc2[i] for i in range(2)) for available in residual)
    high, low = blocks[0][0], blocks[-1][0]
    # Exclude the sample's first and last DAA as boundary cuts may be partial.
    windows = [sum(fits for (daa, _, _), fits in zip(blocks, usable) if start <= daa < start + 42)
               for start in range(low + 1, high - 42 + 1)]
    return dict(courtCarriers=court, ordinarySends=sends, fixedComputeTransient=fixed,
                emptyBlockResidual=tuple(BLOCK_LIMIT[i] - fixed[i] for i in range(2)),
                candidateGc2ComputeTransient=gc2, eligibleBlocks=sum(usable),
                zeroOrdinaryTxEligibleBlocks=sum(fits and not count for (_, _, count), fits in zip(blocks, usable)),
                minimumResidual=tuple(min(row[i] for row in residual) for i in range(2)),
                windows42Daa=dict(count=len(windows), minimumEligible=min(windows, default=None),
                                  maximumEligible=max(windows, default=None), empty=sum(n == 0 for n in windows)))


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
    parser.add_argument("--gc2-mass", type=int, nargs=2, metavar=("COMPUTE", "TRANSIENT"))
    parser.add_argument("--tcp-log", type=Path, action="append", default=[])
    parser.add_argument("--genesis", help="require matching genesis when including TCP logs")
    args = parser.parse_args()
    if args.tcp_log and not args.genesis:
        parser.error("--tcp-log requires --genesis")
    raw = args.mass_snapshot.read_bytes()
    blocks = mass_blocks(json.loads(raw))
    gc2 = tuple(map(natural, args.gc2_mass)) if args.gc2_mass is not None else (0, 0)
    results = dict(
        snapshotSha256=hashlib.sha256(raw).hexdigest(),
        daa=[blocks[-1][0], blocks[0][0]],
        selectedBlocks=len(blocks), recordedNoncoinbaseTransactions=sum(n for _, _, n in blocks),
        selectedBlocksWithTransactions=sum(n > 0 for _, _, n in blocks),
        maxObservedComputeTransient=tuple(max(mass[i] for _, mass, _ in blocks) for i in range(2)),
        gc2DemandSpecified=args.gc2_mass is not None,
        scenarios=[mass_scenario(blocks, court, sends, gc2)
                   for court, sends in ((0, 0), (1, 0), (1, 1), (1, 2), (2, 0))],
        tcp=tcp_summary(read_attempts(args.tcp_log, args.genesis)) if args.tcp_log else [],
        scope="historical transaction sums with hypothetical additions; two Mass axes only",
        tcpScope="application TCP stream bytes per summed monotonic attempt time; kernel deltas group by OS source",
        kernelScope="own socket counters sampled across the exchange; no IP/link bytes, late retransmissions, or wire rate",
    )
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    main()
