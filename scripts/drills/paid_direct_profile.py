"""Bind W10 supervision, worker and read-only Final profile arguments.

Only kaspad opens the immutable four-store source inventory. The CLI and
the offline reader install the same P2, Minimal and generation descriptors.
"""
from dataclasses import dataclass
from hashlib import sha256
import json
from pathlib import Path

from paid_direct_genesis import MAX_WIRE, direct_wire
from devnet_verification import unique
from protected_claim_observation import hash64, require, unsigned
from t12_paid_profiles import _file, pinned_json

SELECTORS = (
    ('gc2IsolatedProfile', '--gc2-isolated-profile', 4096),
    ('gc2BootstrapSources', '--gc2-bootstrap-sources', 128 << 10),
    ('minimalGc2Activation', '--minimal-gc2-activation', 65536),
)


def _pinned(root, item, limit):
    require(isinstance(item, dict) and set(item) == {'path', 'sha256'} and isinstance(item['path'], str),
            'one pinned W10 path and digest required')
    path = Path(item['path'])
    require(path.is_absolute() and path.resolve(strict=True) == path and str(path) == item['path']
            and path.is_relative_to(root) and 'keys' not in path.relative_to(root).parts,
            'W10 public descriptor outside the pinned session')
    raw = _file(path, limit)
    require(sha256(raw).hexdigest() == item['sha256'], 'changed W10 input')
    return raw


def _canonical(value):
    return json.dumps(value, allow_nan=False, sort_keys=True, separators=(',', ':'))


@dataclass(frozen=True)
class Profile:
    profile: tuple
    node: tuple
    reader: tuple
    minimal: dict
    service: dict

    def check_native(self, native):
        rules = native['tb1Generation']['rules']
        p2 = native['isolatedGc2']
        policy = native['minimalGc2Activation']
        initial = native['tb1DirectService']
        if 'genesisModels' in native or 'genesisModels' in self.service.get('pin', {}):
            rows = native.get('genesisModels')
            plans = self.service['pin']
            from paid_genesis_models import job_catalog
            decisions = job_catalog(rows, fleet="longRunLimits" in self.service["launch"])
            require(rows == plans.get('genesisModels') == self.service["launch"].get("genesisModels")
                    and plans.get('modelDecisions') == decisions,
                    'different Genesis models or decision references in the resident launch')
        require('recoveryDaa' not in native and 'predecessorPlan' not in native
                and initial['configuration'] == self.service['configuration']
                and initial['rulesId'] == self.service['rulesId']
                and all(hash64(initial[k]) for k in ('assignment', 'rolePolicy', 'generationDescriptor'))
                and isinstance(native['fourDbBootstrapInventory'], list) and len(native['fourDbBootstrapInventory']) == 4
                and policy['marketTrial']['paramsId'] == rules['prior_params']
                and policy['marketTrial']['scheduleId'] == rules['prior_schedule']
                and policy['inputPath'] == self.reader[-2] and policy['inputSha256'] == self.reader[-1]
                and policy['publicDeployment'] is False and policy['genesis'] == native['genesis']
                and policy['baseProfileId'] == p2['profileId'] == self.minimal['base_profile_id']
                and policy['activationDaa'] == self.minimal['activation_daa'] == p2['execAnnex']['activationDaa']
                and policy['activationDaa'] < rules['activation_daa'] == self.service['activationDaa'],
                'native W10 inspection differs from the paid profile')


def direct_profile(launch, topology):
    network, wire, digest, economics = topology['profile']
    with Path(wire).open('rb') as stream:
        direct = stream.read(8) in (b'MSKPDW10', b'MSKPDW11', b'MSKPDW12', b'MSKPDW13', b'MSKPDW14', b'MSKPDW15', b'MSKPDW16')
    requested = 'directService' in launch or any(k in obj for k, _, _ in SELECTORS for obj in (launch, topology))
    if not direct:
        require(not requested, 'direct paid selectors require W10 Genesis')
        return None

    from mac_paid_devnet_genesis import RELEASE_PROFILE_SHA256
    from paid_direct_genesis import MANIFEST
    root = Path(wire).parent
    require(network == launch['network'] == 'devnet-1' and root.is_absolute() and root.resolve(strict=True) == root
            and str(root/MANIFEST) == wire and str(root/'economics.json') == economics
            and digest == launch['manifestSha256'] and launch['releaseProfileSha256'] == RELEASE_PROFILE_SHA256
            and launch.get('clock') == {'mode':'wall'} and len(topology['node']) == 8
            and _canonical(topology) == _canonical(pinned_json(launch['topology']))
            and not any(obj.get(k) is not None for obj in (launch, topology) for k in ('paidFalcon','roleReleaseV2')),
            'W10 requires one fixed wall-clock Devnet fleet')
    # The four audited predecessor databases are immutable. Continue only
    # on the separate P2 stores built by the eight prefix nodes.
    for i, peer in enumerate(topology['node'], 1):
        store = root / f'node-{i}' / 'p2-db'
        argv = peer['argv']
        require(store.resolve(strict=True) == store and store.is_dir()
                and [a for a in argv if a.split('=', 1)[0] == '--appdir'] == [f'--appdir={store}']
                and all([a for a in argv if a.split('=', 1)[0] == flag] == [flag]
                        for flag in ('--devnet', '--archival', '--utxoindex')),
                'W10 needs the corresponding indexed archival P2 prefix store')
    raw = _file(wire, MAX_WIRE)
    require(direct_wire(raw) and sha256(raw).hexdigest() == digest and not any(raw[188:10644])
            and sha256(_file(economics,16384)).hexdigest() == raw[28:60].hex() == RELEASE_PROFILE_SHA256,
            'different W10 Genesis, legacy recovery rights or economics')
    node, reader, records = [], [], {}
    for name, flag, limit in SELECTORS:
        pin = launch.get(name)
        require(pin and pin == topology.get(name), 'missing or inconsistent W10 selector')
        data = _pinned(root, pin, limit)
        if name == 'gc2IsolatedProfile':
            require(data.startswith(b'MSKGC203'), 'W10 requires the inspected P2 EXEC annex')
        else:
            records[name] = json.loads(data, object_pairs_hook=unique)
        flags = [flag, pin['path'], pin['sha256']]
        node.extend(flags)
        if name != 'gc2BootstrapSources':
            reader.extend(flags)
    sources = records['gc2BootstrapSources']
    policy = records['minimalGc2Activation']
    minimal = policy['release']['minimal']
    require(set(sources) == {'version', 'sources', 'journalBaseline', 'journalBaselineSha256'}
            and unsigned(sources['version']) == 1 and type(sources['sources']) is list and len(sources['sources']) == 4
            and policy['market'] and policy['release']['tx'] and minimal['genesis'] == hash64(launch['genesis'])
            and hash64(minimal['base_profile_id']) and unsigned(minimal['activation_daa']) > 0,
            'W10 requires four bootstrap sources and a matching Minimal policy')
    rules = launch.get('tb1Generation')
    require(rules and rules == topology.get('tb1Generation'), 'missing W10 generation pin')
    generation = json.loads(_pinned(root,rules,4096), object_pairs_hook=unique)
    require(type(generation) is dict and generation.get('genesis') == launch['genesis'] and 'first_exec_v4_daa' not in generation
            and all(generation.get(k) is True for k in ('candidate_intent','receipt_calendar','bounded_role_controls',
                                                       'protected_key_intake','shared_job_capacity'))
            and generation.get('restart') and len(generation['edge_commitments']) == 3
            and 'succession' not in generation and unsigned(generation['activation_daa']) > minimal['activation_daa'], 'different W10 generation')
    auth = launch.get('directService')
    require(type(auth) is dict and set(auth) == {'candidateIndex','serviceSha256','residentSha256'},
            'missing pinned W10 service and resident plans')
    def plan(name, key):
        raw = _pinned(root, dict(path=str(root/name), sha256=auth[key]), 32<<20)
        return json.loads(raw,object_pairs_hook=unique)
    service = plan('direct-service-plan.json','serviceSha256')
    resident = plan('direct-resident-plan.json','residentSha256')
    index = unsigned(auth['candidateIndex'])
    require(service['kind'] == 'tb1-direct-preflight-v1' and service['genesis'] == launch['genesis']
            and service['sourceCommit'] == launch['sourceCommit'] and index < len(service['candidates'])
            and _canonical(service['launch']) == _canonical({k:v for k,v in launch.items() if k != 'directService'})
            and resident['kind'] == 'tb1-direct-resident-v1' and resident['servicePlanSha256'] == auth['serviceSha256']
            and unsigned(resident['candidateIndex']) == index and unsigned(service['activationDaa']) == generation['activation_daa'],
            'W10 service or resident plan differs from the launch')
    return Profile(tuple(topology['profile']), tuple(node), tuple(reader), minimal, service)
