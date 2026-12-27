"""Wall limits for the isolated driver only. Never select or extend a consensus deadline."""
from pathlib import Path
import os
import sys


from testnet12_tb1_edge_worker.scope import FIRST as INITIAL_SCOPE, AWARD, SINGLE, PAIRED
INITIAL_OBSERVATION = os.getenv('RETRY_SCOPE') in (INITIAL_SCOPE, AWARD, SINGLE)


def _profile(driver, scope):
    # Shorter initial setup. No changes to native clocks, permissions, or drive time.
    if scope in (INITIAL_SCOPE, AWARD, SINGLE, PAIRED):
        return 3000, 7200
    # Only the reviewed one-shot parent has this exception. Its supervisor
    # separately binds the nonce, original start, source pins and exclusive
    # session path before creating a genesis. Neither flag grants authority.
    if scope == 'approved-edge163-6600-9000':
        parent = Path(__file__).resolve().parents[3] / 'edge135/retry13/trial.py'
        if Path(driver).resolve() == parent:
            return 6600, 9000
    return 5400, 7200


SETUP_SECONDS, TOTAL_SECONDS = _profile(sys.argv[0] if sys.argv else '', os.getenv('RETRY_SCOPE'))
DRIVE_SECONDS = TOTAL_SECONDS - 45
