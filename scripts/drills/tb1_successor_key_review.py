"""Review four proposed public TB1 duty keysets before capacity and activation are fixed."""
import argparse
import json
from pathlib import Path

from tb1_common_recovery_request import GENESIS, successor_key_bindings


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('seats', type=Path, help='ordered JSON array of four operator/Bond outpoints')
    parser.add_argument('keysets', nargs=4, type=Path, help='public outputs of mining prepare-tb1-keys in the same order')
    args = parser.parse_args()
    try:
        seats = json.loads(args.seats.read_bytes())
        materials = [json.loads(path.read_bytes()) for path in args.keysets]
        bindings = successor_key_bindings(seats, materials)
    except (ValueError, TypeError, KeyError, OSError) as exc:
        parser.exit(1, f'{exc}\n')
    print(json.dumps(dict(network='testnet-12', genesis=GENESIS, successorKeyBindings=bindings), indent=2))


if __name__ == '__main__':
    main()
