"""Wall limits for the isolated driver only. Never select or extend a consensus deadline."""
from pathlib import Path
import os
import sys


from testnet12_tb1_edge_worker.scope import FIRST as INITIAL_SCOPE, SINGLE
INITIAL_OBSERVATION = os.getenv('RETRY_SCOPE') in (INITIAL_SCOPE, SINGLE)


def continuity_candidate(driver, scope):
    # Offline review of one specific two-Job supervisor. Never accept caller
    # supplied commits, arbitrary worktrees, or a scope flag on its own.
    root = Path(__file__).resolve().parents[3]
    return (scope == 'approved-continuity14-6600-9000'
            and Path(driver).resolve() == root / 'driver/continuity14/trial.py')


def source_commit(driver, scope):
    if continuity_candidate(driver, scope):
        return '19aecb932a155d63bcc13cbbb1a4c0b5bcb282e9'
    return 'cada65240507aecae911cebb31ca8ae23443291b'


def _profile(driver, scope, *, preflight=False):
    # Shorter initial setup. No changes to native clocks, permissions, or drive time.
    if scope in (INITIAL_SCOPE, SINGLE):
        return 3000, 7200
    if continuity_candidate(driver, scope):
        # This candidate is for assessment only. No live duration
        # exception is implied by selecting the new binary.
        if not preflight:
            raise ValueError("continuity trial is preflight-only")
        return 6600, 9000
    # Only the reviewed one-shot parent has this exception. Its supervisor
    # separately binds the nonce, original start, source pins and exclusive
    # session path before creating a genesis. Neither flag grants authority.
    if scope == 'approved-edge163-6600-9000':
        parent = Path(__file__).resolve().parents[3] / 'edge135/retry13/trial.py'
        if Path(driver).resolve() == parent:
            return 6600, 9000
    return 5400, 7200


SETUP_SECONDS, TOTAL_SECONDS = _profile(
    sys.argv[0] if sys.argv else '', os.getenv('RETRY_SCOPE'), preflight=sys.argv[1:] == ['--preflight'])
DRIVE_SECONDS = TOTAL_SECONDS - 45

NATIVE_SOURCE = source_commit(sys.argv[0] if sys.argv else '', os.getenv('RETRY_SCOPE'))
