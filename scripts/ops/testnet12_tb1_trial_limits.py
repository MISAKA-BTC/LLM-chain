"""Wall limits for the isolated driver only. Never select or extend a consensus deadline."""
from pathlib import Path
import os
import sys


from testnet12_tb1_edge_worker.scope import FIRST as INITIAL_SCOPE, SINGLE
INITIAL_OBSERVATION = os.getenv('RETRY_SCOPE') in (INITIAL_SCOPE, SINGLE)


def continuity_candidate(driver, scope):
    # Exactly one reviewed two-Job supervisor. Never accept caller
    # supplied commits, arbitrary worktrees, or a scope flag on its own.
    root = Path(__file__).resolve().parents[3]
    return (scope == 'approved-continuity18-8100-11100'
            and Path(driver).resolve() == root / 'driver/continuity18/trial.py')


def successor_windows(continuity):
    # Only this fresh ordinary G5/G6 pair has a later PANEL opening.
    # Do not reinterpret a previous session or move the expiration.
    panel = 163 if continuity else 162
    return [[156, 162], [panel, 170], [284, 316]]


def first_edge316(driver, scope):
    root = Path(__file__).resolve().parents[3]
    return scope == SINGLE and Path(driver).resolve() in (
        root / 'driver/first19/trial.py', root / 'driver/first20/trial.py',
        root / 'driver/first21/trial.py',
    )


def source_commit(driver, scope):
    if first_edge316(driver, scope):
        return '2e6e59fbf58ea170c4cf9b20e6190ce03ac59b40'
    if continuity_candidate(driver, scope):
        return 'a8144cc6ac33ce8b4f04fd805e6e1dee8fe7077c'
    return 'cada65240507aecae911cebb31ca8ae23443291b'


def _profile(driver, scope, *, preflight=False, fresh=False):
    # Shorter initial setup. No changes to native clocks, permissions, or drive time.
    if scope in (INITIAL_SCOPE, SINGLE):
        return 3000, 7200
    if continuity_candidate(driver, scope):
        # 2026-12-26: the pinned parent consumes its exclusive anchor
        # before starting the single fresh session. No attach or resume.
        if (preflight, fresh) not in ((True, False), (False, True)):
            raise ValueError("continuity trial requires exactly one explicit mode")
        return 8100, 11100
    # Only the reviewed one-shot parent has this exception. Its supervisor
    # separately binds the nonce, original start, source pins and exclusive
    # session path before creating a genesis. Neither flag grants authority.
    if scope == 'approved-edge163-6600-9000':
        parent = Path(__file__).resolve().parents[3] / 'edge135/retry13/trial.py'
        if Path(driver).resolve() == parent:
            return 6600, 9000
    return 5400, 7200


_DRIVER = sys.argv[0] if sys.argv else ''
_SCOPE = os.getenv('RETRY_SCOPE')
SETUP_SECONDS, TOTAL_SECONDS = _profile(
    _DRIVER, _SCOPE, preflight=sys.argv[1:] == ['--preflight'],
    fresh=sys.argv[1:] == ['--fresh-devnet-only'],
)
DRIVE_SECONDS = TOTAL_SECONDS - 45
NATIVE_SOURCE = source_commit(_DRIVER, _SCOPE)
CONTINUITY_PAIR = continuity_candidate(_DRIVER, _SCOPE)
FIRST_EDGE316 = first_edge316(_DRIVER, _SCOPE)


def calendar_matches(windows, first_window):
    if type(first_window) is not bool or (CONTINUITY_PAIR and first_window) or (FIRST_EDGE316 and not first_window):
        return False
    return (windows == successor_windows(CONTINUITY_PAIR or FIRST_EDGE316)
            and all(type(v) is int for pair in windows for v in pair))
