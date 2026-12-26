"""Read one stopped-to-running T12 receipt and its systemd pruning log.

The estimate covers delta replay only. Publication and peer sync are separate.
"""
import re

HASH = r"([a-f0-9]{128})"
START = re.compile(r"PALW: pruning snapshot capture " + HASH + r" started \(detached reader\)$")
STEP = re.compile(r"PALW: pruning snapshot " + HASH + r" replay (\d+)/(\d+) deltas, elapsed (\d+) s$")
DONE = re.compile(r"PALW: captured and verified the V2 state at pruning point " + HASH + r" in (\d+) ms$")


TRAVERSAL_START = "Starting Header and Block pruning..."
TRAVERSAL = re.compile(r"Header and Block pruning( completed)?: traversed: (\d+), pruned (\d+)(?:\.\.\.)?$")
INTERRUPTED = "Header and Block pruning interrupted: Process is exiting"


def progress(receipt, before, journal, after):
    """Use systemctl show on each side of journalctl -o cat _SYSTEMD_INVOCATION_ID=..."""
    generation = receipt["generation"]
    if (not re.fullmatch("[0-9a-f]{32}", generation) or receipt["started"] is not True
            or type(receipt["pid"]) is not int or receipt["pid"] <= 0):
        raise ValueError("invalid start receipt")
    expected = dict(InvocationID=generation, MainPID=str(receipt["pid"]), Id=receipt["unit"],
                    ActiveState="active", SubState="running", NRestarts="0")
    if before != expected or after != expected:
        raise ValueError("service changed")
    point, samples, published = None, [], False
    traversal = None
    for line in journal.splitlines():
        start = START.search(line)
        if start:
            point, samples, published = start[1], [], False
            traversal = None
            continue
        # No total is reported. A completed scan still needs independent RPC checks.
        if published and line.endswith(TRAVERSAL_START):
            if traversal is not None:
                raise ValueError("ambiguous traversal")
            traversal = dict(traversed=0, pruned=0, status="running")
            continue
        scan = TRAVERSAL.search(line)
        if published and (scan or line.endswith(INTERRUPTED)):
            if not traversal or traversal["status"] != "running":
                raise ValueError("unexpected traversal event")
            if not scan:
                traversal["status"] = "interrupted"
                continue
            seen, pruned = map(int, scan.groups()[1:])
            if seen < traversal["traversed"] or not traversal["pruned"] <= pruned <= seen:
                raise ValueError("inconsistent traversal counters")
            traversal.update(traversed=seen, pruned=pruned, status="completed" if scan[1] else "running")
            continue
        done, step = DONE.search(line), STEP.search(line)
        if not done and not step:
            continue
        if published or (done or step)[1] != point:
            raise ValueError("ambiguous pruning generation")
        if done:
            published = True
            continue
        count, total, seconds = map(int, step.groups()[1:])
        if not 0 < count <= total or (samples and (
                count <= samples[-1][0] or total != samples[-1][1] or seconds < samples[-1][2])):
            raise ValueError("inconsistent replay counters")
        samples.append((count, total, seconds))
    if not point:
        raise ValueError("no capture start")
    result = dict(point=point, published=published, samples=len(samples))
    if traversal is not None:
        result["headerAndBlockPruning"] = traversal
    if samples:
        count, total, seconds = samples[-1]
        result.update(completed=count, total=total, elapsedSeconds=seconds)
        first, _, then = samples[max(0, len(samples)-11)]
        if not published and count > first and seconds > then and count < total:
            result["estimatedReplaySecondsLeft"] = round((total-count)*(seconds-then)/(count-first))
    return result


def relay_progress(session, receipt):
    """Read only the relay's authenticated invocation. Never issue a service action."""
    import subprocess
    unit = 'kaspad-t12.service'
    if receipt['unit'] != unit or not re.fullmatch('[a-f0-9]{32}', receipt['generation']):
        raise ValueError("invalid relay generation")
    cmd = f"""set -eu
props() {{ systemctl show {unit} -p Id,MainPID,InvocationID,ActiveState,SubState,NRestarts; }}
props
echo =====
journalctl _SYSTEMD_INVOCATION_ID={receipt['generation']} -u {unit} --no-pager -o cat --grep='PALW: (pruning snapshot|captured and verified the V2 state at pruning point)|Header and Block pruning'
echo =====
props"""
    raw = subprocess.check_output([*session, cmd], text=True, timeout=45)
    before, logs, after = raw.split('=====\n')

    def read(s):
        lines = s.splitlines()
        props = dict(line.split('=', 1) for line in lines)
        if len(props) != len(lines):
            raise ValueError("duplicate service property")
        return props

    return progress(receipt, read(before), logs, read(after))
