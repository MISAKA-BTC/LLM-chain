"""Read-only diagnostics for native producer reservations. No Job attribution."""
from hashlib import sha256
from pathlib import Path
import os
import re
import stat

from testnet12_public_fence_preflight import require, uint

# Exact unbudgeted LocalHold::resize warning. Other causes (including a
# storage-cap refusal) must not supply a guessed physical shortfall.
_TAG = b'[palw-producer] holding before inference: class='
_N = rb'(0|[1-9][0-9]{0,19})'
_WARNING = re.compile(
    rb'[0-9]{4}-[0-9]{2}-[0-9]{2} [0-9]{2}:[0-9]{2}:[0-9]{2}\.[0-9]{3}[+-][0-9]{2}:[0-9]{2} '
    rb'\[(WARN|INFO) \] ' + re.escape(_TAG) + rb'[0-9a-f]{128} retention_quote=' + _N +
    rb': retention volume insufficient: free=' + _N + rb' pending_including_attempt=' + _N +
    rb' reserve=' + _N + rb'\n')


def pressure(line):
    match = _WARNING.fullmatch(line)
    if not match:
        return None
    quote, free, pending, reserve = map(int, match.groups()[1:])
    required = pending + reserve
    if not (0 < quote <= pending and reserve >= 8 << 30 and free < required and uint(required)):
        return None
    return dict(stopping=match[1]==b'INFO', attemptBytes=quote, freeBytes=free, pendingIncludingAttemptBytes=pending,
                reserveBytes=reserve, missingBytes=required-free)


def log_position(path):
    require(path.resolve(strict=True)==path,'indirect producer log')
    s = path.lstat()
    require(stat.S_ISREG(s.st_mode) and s.st_nlink==1 and s.st_uid==os.geteuid(),'unsafe producer log')
    return s


def observation(path, start=None):
    """Read one fixed interval. An unavailable observation never changes the draw."""
    scope = dict(scope='producerLog', jobAttributed=False, qualification=False)
    try:
        end = log_position(path)
        offset = 0 if start is None else start.st_size
        if (start is not None and not os.path.samestat(start, end)) or offset > end.st_size:
            return dict(scope, coverage='changed')
        length = end.st_size - offset
        scope.update(offset=offset, length=length)
        if length > (16 << 20 if start is not None else 64 << 20):
            return dict(scope, coverage='oversize')
        digest = sha256()
        stopping = count = 0
        peak = None
        with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), 'rb') as stream:
            opened = os.fstat(stream.fileno())
            if not os.path.samestat(opened, end) or opened.st_size < end.st_size:
                return dict(scope, coverage='changed')
            if offset:
                stream.seek(offset-1)
            partial = bool(offset and stream.read(1) != b'\n')
            rejected = int(partial and length > 0)
            remaining = length
            while remaining:
                line = stream.readline(min(remaining, 4096))
                if not line:
                    return dict(scope, coverage='changed')
                digest.update(line)
                remaining -= len(line)
                if partial or not line.endswith(b'\n'):
                    if not partial:
                        rejected += 1
                    partial = not line.endswith(b'\n')
                    continue
                if _TAG not in line:
                    continue
                metrics = pressure(line)
                if metrics is None:
                    rejected += 1
                    continue
                # The producer logs errors at INFO while exiting. Keep them
                # separate from live refusals and their peak shortfall.
                if metrics['stopping']:
                    stopping += 1
                    continue
                count += 1
                if peak is None or metrics['missingBytes'] > peak['missingBytes']:
                    peak = dict(metrics, offset=end.st_size-remaining-len(line))
            final = log_position(path)
            if not os.path.samestat(end, final) or final.st_size < end.st_size:
                return dict(scope, coverage='changed')
            if start is None and (final.st_size, final.st_mtime_ns) != (end.st_size, end.st_mtime_ns):
                return dict(scope, coverage='changed')
        return dict(scope, coverage='partial' if rejected else 'complete', sha256=digest.hexdigest(),
                    rejectedLines=rejected, reservationWarnings=count, stoppingLines=stopping, peak=peak)
    except (OSError, ValueError, RuntimeError):
        return dict(scope, coverage='unavailable')


if __name__ == '__main__':
    import argparse
    import json
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('log', type=Path, help='absolute path to one stopped runtime/node-1.log')
    result = observation(parser.parse_args().log)
    print(json.dumps(result, sort_keys=True))
    raise SystemExit(0 if result['coverage']=='complete' else 1)
