"""Emit one unsigned common TB1 worker routing table from the reviewed seat bindings."""
import argparse
import ipaddress
import json
from pathlib import Path

from tb1_common_recovery_request import GENESIS, successor_key_bindings


def socket_address(value):
    host, sep, port = value.rpartition(':')
    if not sep or not port.isascii() or not port.isdigit() or not 0 < int(port) <= 65535:
        raise ValueError('expected a numeric IP address and positive TCP port')
    if host.startswith('[') and host.endswith(']'):
        address = ipaddress.IPv6Address(host[1:-1])
    else:
        address = ipaddress.IPv4Address(host)
    if address.is_unspecified or address.is_multicast:
        raise ValueError('expected a unicast peer address')
    host = f'[{address}]' if address.version == 6 else str(address)
    return f'{host}:{int(port)}'


def peer_settings(directory, local_bond, peers):
    bindings = json.loads((directory / 'candidate-bindings.json').read_bytes())
    rows = bindings['seats']
    if bindings['genesis'] != GENESIS or bindings['network'] != 'testnet-12':
        raise ValueError('incorrect successor network')
    seats = [{k: row[k] for k in ('operator', 'transactionId', 'index')} for row in rows]
    indices = [seat['index'] for seat in seats]
    if len(set(indices)) != 4 or set(indices) != peers.keys() or local_bond not in peers:
        raise ValueError('expected one endpoint per distinct reviewed bond index')
    addresses = {i: socket_address(value) for i, value in peers.items()}
    if len(set(addresses.values())) != 4:
        raise ValueError('successor endpoints must be distinct')
    materials = [json.loads((directory / f'bond-{i}.json').read_bytes()) for i in indices]
    if successor_key_bindings(seats, materials) != rows:
        raise ValueError('public duty keys differ from the reviewed bond bindings')
    return dict(listen=addresses[local_bond],
                endpoints={material['endpointKey']: addresses[i] for i, material in zip(indices, materials)})


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('directory', type=Path, help='directory containing candidate-bindings.json and public keysets')
    parser.add_argument('--local-bond', type=int, required=True)
    parser.add_argument('--peer', action='append', required=True, metavar='BOND_INDEX=IP:PORT')
    args = parser.parse_args()
    try:
        peers = {}
        for item in args.peer:
            index, value = item.split('=', 1)
            index = int(index)
            if index in peers:
                raise ValueError('duplicate endpoint for the same bond')
            peers[index] = value
        print(json.dumps(peer_settings(args.directory, args.local_bond, peers), indent=2))
    except (KeyError, ValueError, OSError, TypeError) as error:
        parser.exit(1, f'{error}\n')
