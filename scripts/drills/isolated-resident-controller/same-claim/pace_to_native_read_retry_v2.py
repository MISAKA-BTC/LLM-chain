#!/opt/homebrew/bin/python3
"""Exact native clock helper with bounded retry of one proven read contention.

The selected direct or capacity helper remains byte-pinned and owns every clock/permit operation.
Only getBlock(includeTransactions=False) and the exact native WouldBlock cause
below may retry. Transactions, signatures, state changes and edges never retry.
"""
from __future__ import annotations
import ast
import hashlib
import importlib.util
import json
import re
import runpy
import sys
import time
from pathlib import Path
from types import ModuleType

ROOT = Path('/Users/wata/Downloads/palw-testnet-work')
ORIGINAL = ROOT / 'mac-devnet-short-court-rolling-three/pace_to.py'
ORIGINAL_SHA = '7bcbf65e2f7c2af1b7a4f63e5702e4d29baca7a029f0e6008ce200e197695b12'
CAPACITY = ROOT / 'rdc-same-claim-settlement-20261210/pace_same_claim_capacity.py'
CAPACITY_SHA = '103abf6d445fce3154cc07e7ba31c4ca3a621f97ea574cfcb54cebc1174d5bf4'
RPC = ROOT / 'mac-devnet-2b67d21d6/scripts/drills/misaka_wrpc_json.py'
RPC_SHA = 'abc03536262f13fe812f01b111f8ea7b27fd8fa1d1f2d9c364c31517d94811ad'
NATIVE_MESSAGE = ('native semantic chain read: unsupported GC2 execution history '
                  '(kaspa_consensus::pipeline::virtual_processor::processor::VirtualStateProcessor): '
                  'native root store is changing')
MAX_ATTEMPTS = 8
MAX_SECONDS = 2.0
DELAY_SECONDS = 0.2

def need(ok, why):
    if not ok:
        raise RuntimeError(why)

def checked(path, digest):
    path = Path(path)
    need(path.is_absolute() and path.is_file() and not path.is_symlink()
         and path.resolve(strict=True) == path, 'noncanonical pinned helper')
    need(hashlib.sha256(path.read_bytes()).hexdigest() == digest, 'pinned helper changed')
    return path

def retryable(method, params, error):
    if (method != 'getBlock' or type(params) is not dict
            or set(params) != {'hash', 'includeTransactions'}
            or params['includeTransactions'] is not False
            or type(params['hash']) is not str
            or re.fullmatch('[0-9a-f]{128}', params['hash']) is None
            or type(error) is not RuntimeError):
        return False
    prefix = 'getBlock: '
    if not str(error).startswith(prefix):
        return False
    try:
        value = ast.literal_eval(str(error)[len(prefix):])
    except (ValueError, SyntaxError):
        return False
    return (type(value) is dict and set(value) == {'code', 'message', 'data'}
            and type(value['code']) is int and value['code'] == 0
            and value['message'] == NATIVE_MESSAGE and value['data'] is None)

def bounded_call(call, method, params=None, *, monotonic=time.monotonic,
                 sleep=time.sleep, report=None):
    started = monotonic()
    for attempt in range(1, MAX_ATTEMPTS + 1):
        try:
            return call(method, params)
        except RuntimeError as error:
            elapsed = monotonic() - started
            if (not retryable(method, params, error) or attempt == MAX_ATTEMPTS
                    or elapsed + DELAY_SECONDS >= MAX_SECONDS):
                raise
            if report is not None:
                report({'schema': 'native-read-contention-retry-v1', 'method': method,
                        'hash': params['hash'], 'attempt': attempt,
                        'maximumAttempts': MAX_ATTEMPTS, 'maximumSeconds': MAX_SECONDS,
                        'delaySeconds': DELAY_SECONDS, 'cause': NATIVE_MESSAGE})
            sleep(DELAY_SECONDS)
    raise AssertionError('unreachable finite read retry')

def native_source(arguments):
    """Select only the two pinned algorithms; capacity identity remains native-owned."""
    need(type(arguments) is list and all(type(item) is str for item in arguments),
         'exact native controller arguments required')
    if arguments == []:
        return ORIGINAL, ORIGINAL_SHA
    need(len(arguments) == 3 and arguments[0] == '--capacity-runtime'
         and re.fullmatch('[0-9a-f]{64}', arguments[2]) is not None,
         'exact pinned capacity runtime arguments required')
    checked(Path(arguments[1]), arguments[2])
    return CAPACITY, CAPACITY_SHA

def controller(value):
    """Wrap one exact native controller without replacing its identity validation."""
    need(type(value) is dict and set(value) == {'controller', 'arguments'},
         'exact native controller object required')
    original, digest = native_source(value['arguments'])
    need(value['controller'] == {'path': str(original), 'sha256': digest},
         'retry wrapper requires an exact direct or capacity native controller')
    checked(original, digest)
    checked(RPC, RPC_SHA)
    return {'controller': {'path': str(Path(__file__).resolve()),
                           'sha256': hashlib.sha256(Path(__file__).read_bytes()).hexdigest()},
            'arguments': list(value['arguments']), 'wrappedClockWriter': value['controller'],
            'readRetryPolicy': {'maximumAttempts': MAX_ATTEMPTS,
                                'maximumSeconds': MAX_SECONDS,
                                'delaySeconds': DELAY_SECONDS,
                                'method': 'getBlock', 'includeTransactions': False,
                                'cause': NATIVE_MESSAGE}}

def validate_arguments(argv):
    need(type(argv) is list and all(type(item) is str for item in argv),
         'exact native command argument list required')
    prefix = argv[:3] if argv and argv[0] == '--capacity-runtime' else []
    original, digest = native_source(prefix)
    command = argv[3:] if prefix else argv
    need(len(command) in (4, 6) and command[:2] == ['--blocks', '1']
         and command[2] == '--before-blue' and re.fullmatch('[1-9][0-9]*', command[3]),
         'only the original finite one-edge command is allowed')
    if len(command) == 6:
        need(command[4] == '--require-transaction'
             and re.fullmatch('[0-9a-f]{128}', command[5]), 'exact ordinary transaction restriction required')
    return original, digest

def main():
    need(__debug__ and sys.platform == 'darwin', 'authorized Mac only')
    original, digest = validate_arguments(sys.argv[1:])
    checked(original, digest)
    checked(RPC, RPC_SHA)
    need('misaka_wrpc_json' not in sys.modules, 'fresh pinned RPC import required')
    spec = importlib.util.spec_from_file_location('native_retry_original_rpc', RPC)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    original_rpc = module.WsRpc
    class ReadRetryRpc(original_rpc):
        def call(self, method, params=None):
            return bounded_call(super().call, method, params,
                report=lambda row: print(json.dumps(row, sort_keys=True), flush=True))
    proxy = ModuleType('misaka_wrpc_json')
    proxy.__dict__.update(module.__dict__)
    proxy.WsRpc = ReadRetryRpc
    sys.modules['misaka_wrpc_json'] = proxy
    try:
        runpy.run_path(str(original), run_name='__main__')
    finally:
        sys.modules.pop('misaka_wrpc_json', None)

if __name__ == '__main__':
    main()
