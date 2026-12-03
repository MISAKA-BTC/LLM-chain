"""Render the initial testnet-12 paid settings at an explicitly supplied boundary."""
import argparse
import json
from pathlib import Path

from review_smol_committee_terms import initial_profile


def assemble(activation, manifest):
    governance = initial_profile(activation, manifest, service_grant=True)
    settings = json.loads(Path(__file__).with_name('testnet12-initial-paid-template.json').read_text())
    duty = settings['palw_common_duty']
    duty['recovery_daa'] = duty['winner_registration_daa'] = activation
    for name in ('court_clock', 'bond_policy', 'post_final', 'supplier_attribution', 'local_evidence', 'split_filing'):
        duty[name]['from_daa'] = activation
    duty['model_governance'] = governance
    return settings


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--activation-daa', required=True, type=int)
    parser.add_argument('--manifest', required=True, type=Path)
    args = parser.parse_args()
    print(json.dumps(assemble(args.activation_daa, args.manifest.read_bytes()), indent=2))
