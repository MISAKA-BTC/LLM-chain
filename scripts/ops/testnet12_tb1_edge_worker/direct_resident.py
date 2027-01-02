"""Install ordinary resident permissions after a selected W10 start.

The session owner pins direct-resident-plan.json (kind, servicePlanSha256,
candidateIndex, profile, model, decision, fundingAuthority, lease, worker,
reviewPurposes, job and materialsSha256). Lease, worker and Job contain only
their finite CLI terms. No generated grant, source block, tip or future
lease ID belongs in that file. direct-job-materials.borsh is the approved
StaticJobV1 without economics, OriginalFeeV1 and MinimalReviewJobTermsV1.

cli(seat,*args) invokes the pinned JSON CLI. cli.observe(seat,view,key)
reads the decoded getPalwFenceSchedule result on that same node. The
supervisor activates installed policies between calls. Only the ordinary
Holder submits a lease or Job. A local signing receipt never proves intake.
"""
from hashlib import blake2b, sha256, sha3_512
import importlib.util
import json
import os
from pathlib import Path
import stat
import struct

from devnet_verification import unique
from paid_direct_genesis import MANIFEST, JOB_SIGNERS, PAID_SIGNERS, RESERVED_VERSION, base
from protected_claim_observation import hash64, require, unsigned
from testnet12_mad2_payments import canonical, private_directory, retained
from . import direct_preflight, direct_readback, direct_setup


def _source_reader():
    path = Path(__file__).resolve().parents[2]/'verify'/'t13_lease_source.py'
    spec = importlib.util.spec_from_file_location('t13_lease_source',path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


source = _source_reader()
STATE = 'minimal-resident-state-v1'
CYCLE = 'minimal-resident-cycle-v1'
ORDER = 'resident-job-order-v1.json'
TEMPLATE = 'resident-job-template-v2.borsh'
LEASE = 'resident-cycle-lease-policy-v1.json'
WORKER = 'fast-cycle-worker-policy-v1.json'
REVIEW = 'fast-review-randomness-policy-v2.json'
PINS = ('genesis','consensusParamsId','consensusScheduleId')


def _read(path, limit=8<<20):
    with os.fdopen(os.open(path,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK),'rb') as fd:
        info = os.fstat(fd.fileno())
        require(stat.S_ISREG(info.st_mode) and 0 < info.st_size <= limit, 'missing or oversized resident record')
        raw = fd.read(limit+1)
        require(len(raw) == info.st_size,'resident record changed during read')
        return raw


def _document(raw):
    return json.loads(raw,object_pairs_hook=unique,parse_constant=source.reject_number,parse_float=source.reject_number)


def _pin(path, expected):
    raw = _read(path,64<<20)
    require(sha256(raw).hexdigest() == expected, 'resident input differs from fixed grant')
    return raw


def _point(item):
    source.fields(item,'transactionId index')
    return bytes.fromhex(hash64(item['transactionId'])) + struct.pack('<I',unsigned(item['index'],32))


def _directory(root):
    private_directory(root)
    stage = root/'direct-resident'
    stage.mkdir(mode=0o700,exist_ok=True)
    private_directory(stage)
    return stage


def observe(cli, guard, view, kind, suffix=''):
    snapshots = []
    guard()
    for i in range(4):
        v = cli.observe(i,kind,view['block']+suffix)
        require(v['kind'] == kind and v['version'] == 1 and v['readOnly'] is True
                and v['selectedBlock'] == view['block'] and hash64(v['nativePostStateRoot'])
                and all(v[k] == view[k] for k in PINS)
                and source.decimal(v['selectedDaa']) == unsigned(view['daa'])
                and hash64(v['nativeMinimalActivation']) == v['configuredMinimalActivation'],
                'resident query is outside the selected direct branch')
        snapshots.append(v)
    guard()
    if kind == source.KIND:
        return source.common_view(snapshots,direct=view['start']['block'])
    first = {k:v for k,v in snapshots[0].items() if k != 'importEpoch'}
    require(all(canonical(first) == canonical({k:v for k,v in snap.items() if k != 'importEpoch'})
                for snap in snapshots), 'selected resident views differ')
    return first


def _limits(plan, service, candidate, fixed):
    duty = candidate['terms'][0]
    model = service['firstModel']
    funding = service['models'][model]
    require(plan['kind'] == 'tb1-direct-resident-v1' and plan['model'] == model
            and hash64(plan['profile']) and duty['type'] == 'direct'
            and plan['decision'] == funding['decision'] == service['pin']['modelDecisions'][model]
            and plan['fundingAuthority'] == funding['authority']
            and duty['serviceUntilDaa'] == fixed['serviceUntilDaa']
            and duty['evidenceUntilDaa'] == fixed['evidenceUntilDaa'],
            'wrong first model, funding mandate or original duty')
    base = plan['lease']
    last = unsigned(base['maximum_successor_generations']) if 'continuationSha256' in plan else 0
    require(0 < unsigned(base['maximum_leases']) <= len(candidate['terms'])
            and unsigned(base['maximum_successor_generations']) < len(candidate['terms'])
            and base['per_seat_exposure_sompi'] * base['maximum_leases'] <= base['maximum_total_exposure_sompi']
            and base['first_sequence'] == duty['firstSequence']
            and base['end_sequence_exclusive'] == candidate['terms'][last]['endSequenceExclusive']
            and base['coverage_until_ms'] == duty['coverageUntilMs']
            and base['per_seat_exposure_sompi'] >= fixed['exposureSompi']
            and base['not_before_daa'] >= service['activationDaa']
            and base['maximum_total_exposure_sompi'] + fixed['exposureSompi'] <= min(r['bondAvailableSompi'] for r in candidate['registrations'])
            and plan['reviewPurposes'] == [0,1], 'first term or resource grant differs')
    job = plan['job']
    if 'continuationSha256' in plan:
        from . import direct_continuation
        return direct_continuation.validate(plan,service,candidate,fixed)
    require(job['jobs_per_cycle'] == 1 and job['maximum_successor_generations'] == 0
            and 2 <= len(job['original_fee_inputs']) <= base['cycles_per_lease']
            and base['not_before_daa'] <= unsigned(job['not_before_daa']) < unsigned(job['expires_daa']) <= base['expires_daa']
            and job['expires_daa'] <= fixed['serviceUntilDaa'] and unsigned(job['w_job_max'],128) > 0,
            'ordered Job pair does not fit the selected initial lease')
    count = len(job['original_fee_inputs'])
    points = [_point(p) for k in ('original_fee_inputs','review_fee_inputs') for p in job[k]]
    costs = [unsigned(job[k]) for k in ('maximum_total_reward_sompi','maximum_total_original_fees_sompi',
                                       'maximum_total_review_fees_sompi')]
    require(2 <= count <= 1120 and all(len(job[k]) == count for k in ('original_fee_inputs','review_fee_inputs'))
            and len(set(points)) == 2*count and set(points).issubset({_point(p) for p in funding['inputs']})
            and min(costs) > 0 and sum(costs) <= funding['limitSompi']
            and service['pin']['modelJobCounts'][model] >= 2 and len(funding['reservations']) >= 2,
            'unapproved, reused or insufficient Job stock')


def _projection(plan, service, native, fixed, *, preparing=False):
    if 'tb1CarriageRulesId' in native:
        from .direct_carriage import require_lease_resources
        require_lease_resources(native,plan['lease'].get('resources'))
    reserved = preparing and native.get('tb1CarriageVersion') == RESERVED_VERSION
    if reserved:
        candidate = direct_preflight.unsigned_preparation(native,service,fixed,plan['candidateIndex'])
        require(len(plan['operators']) == len(candidate['operatorRegistrations']) == 3
                and all(unsigned(row['fee']['matureDaa']) <= at['daa'] for row,at in
                        zip(plan['operators'],candidate['operatorRegistrations'],strict=True)),
                'W13 operator payment matures after its pre-Start position')
    else:
        projection = direct_preflight.compare(native,service,fixed=fixed)
        candidate = projection['candidates'][unsigned(plan['candidateIndex'])]
        require(candidate['projected'] is True
                and ('longRunLimits' not in service['launch'] or projection['longScenarioFits']),
                'initial lease falls outside the approved candidate')
    # Skipped cycles consume template ordinals, including during handover.
    first = candidate['generations'][0]['firstSequence']
    end = first + len(plan['job']['original_fee_inputs'])
    one,two = candidate['pair']
    last = unsigned(plan['job']['maximum_successor_generations']) if 'continuationSha256' in plan else 0
    require(last < len(candidate['generations']) and first <= one['sequence'] < two['sequence'] < end
            and two['sequence'] < candidate['generations'][0]['endSequenceExclusive']
            and end <= candidate['generations'][last]['endSequenceExclusive'],
            'finite Job stock does not reach the projected second intake')
    if 'continuationSha256' in plan:
        from . import direct_continuation
        if reserved:
            # The continuation screen computes a timetable. It does not
            # consume a live admission or upgrade unsigned_preparation.
            direct_continuation._screen(plan,service,service['candidates'][plan['candidateIndex']],native=native)
        else:
            direct_continuation.projected(plan,service,candidate)


def _terms(plan, service, candidate, fixed, selected, decision, view):
    _limits(plan,service,candidate,fixed)
    st = selected['state']
    role = st['currentRole']
    require(plan['profile'] == st['profileId']
            and role['authority'] == decision['initialAuthority'] and role['assignment'] == decision['assignment']
            and role['keyAcceptanceBlocks'] == [r['block'] for r in view['registrations']]
            and role['capacityPolicy'] == view['capacityPolicy'],
            'grant does not match selected role or adopted model')
    s = st['source']
    base = plan['lease']
    require(s['original_service_until_exclusive_daa'] == fixed['serviceUntilDaa']
            and s['original_evidence_until_exclusive_daa'] == fixed['evidenceUntilDaa'],
            'native lease source changed the original term')
    context = dict(genesis=selected['genesis'],consensus_params=selected['consensusParamsId'],
                   consensus_schedule=selected['consensusScheduleId'],profile=plan['profile'])
    previews = []
    for i in range(4):
        terms = dict(**base,**context,version=3,initial_assignment=decision['assignment'],
                     initial_authority=decision['initialAuthority'],initial_source_anchor=decision['initialSourceAnchor'],
                     owner=st['ownerKeyIds'][i],worker=role['operationalKeyIds'][i])
        previews.append(source.preview(selected,terms,i,direct=decision['initialSourceAnchor']))
    first = max(base['first_sequence'], s['source_cycle_sequence']+4)
    end = min(first+base['cycles_per_lease'],base['end_sequence_exclusive'])
    if 'continuationSha256' in plan:
        from . import direct_continuation
        direct_continuation.window(plan,candidate,first,end)
    else:
        require(len(plan['job']['original_fee_inputs']) <= end-first, 'no room for the first ordered Job pair')
    return previews,context,first,end


def _receipt(doc, kind, verified):
    require(doc['kind'] == kind and doc['signaturesVerified'] is verified
            and doc['nativeAdmissionConfirmed'] is False
            and (doc.get('runtimeConfigurationInstalled') is False
                 or verified and kind == 'job-template' and 'runtimeConfigurationInstalled' not in doc),
            'CLI receipt misstates signing, submission or admission')
    return hash64(doc['authorityId'])


def _call(cli, seat, *args):
    return cli(seat,'palw','resident-authority',*map(str,args),'--json')


def _preview(cli, seat, stage, terms):
    src = stage/'preview-terms.json'
    out = stage/'native-lease.json'
    retained(src,canonical(terms))
    if not out.exists():
        result = _call(cli,seat,'prepare','--kind','native-lease','--terms',src,'--out',out)
        _receipt(result,'native-lease',False)
    info = _call(cli,seat,'inspect','--kind','native-lease','--input',out)
    ident = _receipt(info,'native-lease',False)
    data = _document(_read(out))
    require(canonical(data) == canonical(info['terms'])
            and all(canonical(data[k]) == canonical(v) for k,v in terms.items()), 'altered lease preview')
    return ident,data['derived_lease']


def _grant(cli, guard, seat, stage, kind, terms, keys, *, offer=None, public=None, confirm=None):
    """Recover only the same prepared body and inspect existing signatures."""
    src, prepared, signed = [stage/(kind+ext) for ext in ('.json','.prepared','.signed')]
    if confirm is not None:
        require(kind == 'job-template' and offer is not None, 'expected a pinned Job offer')
        # Abandoned unsigned previews can never claim the durable authority.
        prepared = stage/(hash64(offer.stem)+'.job-template.prepared')
    retained(src,canonical(terms))
    if not prepared.exists():
        require(not signed.exists(),'lost prepared authority')
        args = [] if offer is None else ['--offer',offer]
        result = _call(cli,seat,'prepare','--kind',kind,'--terms',src,*args,'--out',prepared)
        ident = _receipt(result,kind,False)
        require(result['terms'] == terms,'CLI changed requested authority')
    else:
        ident = None
    raw = _read(prepared,24<<20)
    saved = _document(raw)
    expected = hash64(saved['authority_id'])
    require(saved['kind'] == kind and saved['version'] == 1 and saved['terms'] == terms
            and saved['source_offer_hex'] == (None if offer is None else _read(offer,16384).hex())
            and (ident is None or expected == ident), 'prepared authority changed')
    intent = stage/(kind+'.intent')
    if not signed.exists():
        require(not intent.exists(), 'unresolved resident signature, preserve the original journal')
        guard()
        if confirm is not None:
            confirm()
        retained(intent,sha256(raw).digest())
        args = [part for key in keys for part in ('--key-file',key)]
        result = _call(cli,seat,'sign','--prepared',prepared,*args,'--out',signed)
        require(_receipt(result,kind,True) == expected and result['terms'] == terms,'signed different permission')
    require(_read(intent,32) == sha256(raw).digest(), 'signing original no longer matches the request')
    pubs = [] if public is None else (public if isinstance(public,(list,tuple)) else [public])
    options = [arg for key in pubs for arg in ('--public-key-file',key)]
    packet = _read(signed)
    report = _call(cli,seat,'inspect','--kind',kind,'--input',signed,*options)
    require(_receipt(report,kind,True) == expected and packet == _read(signed),
            'authority differs after native verification')
    if offer is None:
        require(report['terms'] == terms and _document(packet)['terms'] == terms,'resident policy changed')
    else:
        body = bytes.fromhex(saved['canonical_body_hex'])
        require(blake2b(b'MISAKA/resident-job-template/v2'+body).hexdigest() == expected
                and packet.startswith(struct.pack('<I',len(body))+body)
                and len(packet) == 4+len(body)+3*(2592+4627)
                and report['initialAuthority'] == terms['initial_authority']
                and report['initialLease'] == terms['lease'] and report['workerPolicy'] == terms['worker_policy']
                and report['originalInputs'] == terms['original_fee_inputs']
                and report['reviewInputs'] == terms['review_fee_inputs'], 'different signed Job or reserved funds')
    retained(stage/(kind+'.verified'),sha256(packet).digest())
    return expected,packet


def _agreed_lease(previews, leases, first, end):
    """Check the four unsigned native bodies before the first owner signs."""
    require(len(previews) == len(leases) == 4, 'missing resident lease preview')
    lease_id, lease = leases[0]
    hash64(lease_id)
    for preview, (ident, body) in zip(previews,leases,strict=True):
        origin, policy = preview['source'], preview['policy']
        expected = dict(version=3, network=preview['profile']['network'], profile=policy['profile'],
                        first_sequence=first, end_sequence_exclusive=end,
                        funding_intent=hash64(lease['funding_intent']),
                        capacity_reservation=hash64(lease['capacity_reservation']))
        for key in ('source_anchor','role_assignment','role_epoch','operational_keys',
                    'original_service_until_exclusive_daa','original_evidence_until_exclusive_daa'):
            expected[key] = origin[key]
        for key in ('resources','phases','per_seat_exposure_sompi','coverage_until_ms'):
            expected[key] = policy[key]
        require(ident == lease_id and unsigned(origin['role_epoch']) == 1
                and canonical(expected) == canonical(body) == canonical(lease),
                'native lease differs from selected source or approved resources')
    return lease_id, lease


def _install(cli, guard, roots, plan, previews, context, first, end, view):
    from .direct_holder import authorize
    pending, leases, workers, identities = [], [], [], []
    for i, (root, preview) in enumerate(zip(roots,previews,strict=True)):
        guard()
        stage = _directory(root)
        for path,kind in ((LEASE,'cycle-lease'),(WORKER,'cycle-worker'),(REVIEW,'review-randomness'),
                          (TEMPLATE,'job-template')):
            if (root/path).exists():
                packet = _read(root/path)
                require(packet == _read(stage/(kind+'.signed'))
                        and sha256(packet).digest() == _read(stage/(kind+'.verified'),32),
                        'installed authority differs from original approval')
        leases.append(_preview(cli,i,stage,preview))
    lease_id, lease = _agreed_lease(previews, leases, first, end)
    worker = plan['worker']
    require(worker['first_sequence'] <= first < end <= worker['end_sequence_exclusive']
            and worker['not_before_daa'] <= plan['lease']['not_before_daa']
            and worker['expires_daa'] >= plan['lease']['expires_daa']
            and worker['drain_until_daa'] >= plan['lease']['drain_until_daa']
            and worker['maximum_leases'] >= plan['lease']['maximum_leases'], 'worker scope cannot serve lease')
    for i, (root, preview) in enumerate(zip(roots,previews,strict=True)):
        stage = _directory(root)
        duty = root/'common-87-keys'/'common-signing-87.seed'
        owner = root/f'bond-{i}-owner.seed'
        lease_policy, signed = _grant(cli,guard,i,stage,'cycle-lease',preview['policy'],[owner,duty])
        pub = stage/'worker.pub'
        retained(pub,_document(signed)['worker_key_hex'].encode('ascii'))
        info = _call(cli,i,'key-identity','--public-key-file',pub)
        require(info['mldsa87KeyId'] == preview['policy']['worker'],'lease worker key changed')
        identity = dict(**context,holder=hash64(info['addressPayload']))
        wid, base = _grant(cli,guard,i,stage,'cycle-worker',dict(**identity,version=1,**worker),[duty])
        workers.append(wid)
        identities.append((lease_policy,wid))
        extension = dict(**identity,version=2,base_authority=wid,purposes=plan['reviewPurposes'])
        _, review = _grant(cli,guard,i,stage,'review-randomness',extension,[duty],public=pub)
        pending.extend([(root/REVIEW,review),(root/LEASE,signed),(root/WORKER,base)])
    require(len(set(workers)) == 4, 'cycle worker authority reused')
    guard()
    for path, packet in pending:
        retained(path,packet)
    if 'gateways' in plan:
        from . import direct_gateways
        direct_gateways.authorize(roots[0].parent.parent,plan,lease_id,cli,guard)
    authorize(roots,plan,identities,cli,guard,view,lease_id=lease_id)
    return lease_id,lease,workers[0]


def _materials(raw, plan):
    # Same canonical widths as StaticJobV1, OriginalFeeV1 and
    # MinimalReviewJobTermsV1 in minimal_worker_setup_v1. Native CLI also
    # decodes the entire object before quoting, preparing and signing.
    require(1+3757+642+2716+482 <= len(raw) <= 16384-266-690 and raw[0] == 0,
            'expected an approved static Job without frozen economics')
    job,fee,review = raw[1:-3198],raw[-3198:-482],raw[-482:]
    terms = plan['job']
    require(job[320:384].hex() == job[3477:3541].hex() == plan['model'] and not any(job[3669:3733])
            and not any(review[66:194]) and fee[2592:2660] == _point(terms['original_fee_inputs'][0])
            and review[310:378] == _point(terms['review_fee_inputs'][0])
            and 0 < 2*int.from_bytes(fee[2660:2668],'little') <= terms['maximum_total_original_fees_sompi']
            and 0 < 2*int.from_bytes(review[378:386],'little') <= terms['maximum_total_review_fees_sompi'],
            'Job model, fee inputs, clock or snapshot differs from fixed grant')
    return job,fee,review


def _approved(network, native, service, plan, selected=None):
    from .direct_job import active_profile, expiry, resources_v2
    if 'continuationSha256' in plan:
        from . import direct_continuation
        candidate = service['candidates'][unsigned(plan['candidateIndex'])]
        direct_continuation.verify_inputs(network,plan,service,candidate,
            direct_readback.readback(native,_read(network/MANIFEST)))
    profile = active_profile(network,native,service,plan)
    if selected is not None:
        require(canonical(selected['state']['profile']) == canonical(profile),
                'selected resident profile differs from the pinned W10 market release')
    resources = resources_v2(native['minimalGc2Activation'],profile)
    materials = _materials(_pin(network/'direct-job-materials.borsh',plan['materialsSha256']),plan)
    job = materials[0]
    require(job[-64:] == expiry(job,plan['profile'],resources), 'wrong resident expiry or resource policy')
    return materials,resources


def verify_inputs(network: Path, plan_sha256, *, preparing=False):
    """Read-only startup check. Never create a seed or sign a request."""
    private_directory(network)
    plan = _document(_pin(network/'direct-resident-plan.json',plan_sha256))
    service = _document(_pin(network/'direct-service-plan.json',plan['servicePlanSha256']))
    native = _document(_read(network/'after.json'))
    wire = _read(network/MANIFEST)
    fixed = direct_readback.readback(native,wire)
    candidate = service['candidates'][unsigned(plan['candidateIndex'])]
    direct_readback.match(native,fixed,service,candidate)
    _limits(plan,service,candidate,fixed)
    _projection(plan,service,native,fixed,preparing=preparing)
    (job,fee,_),_ = _approved(network,native,service,plan)
    bond = fixed['registrations'][0]['bond']
    require(bond['index'] == 0 and job[3409:3477] == _point(bond),
            'ordered pair requires the first registered Genesis reward bond')
    keys = network/'node-1'/'keys'
    private_directory(keys)
    executable = base.check_genesis_openssl()
    registered = wire[10644+2592:10644+2*2592]
    expected = (job[704:3296],registered,fee[:2592])
    require(len(set(expected)) == 3, 'resident Job signers must be independent')
    signers = PAID_SIGNERS if 'publication' in plan else JOB_SIGNERS
    for name,public in zip(signers,expected,strict=True):
        path = keys/name
        info = path.lstat()
        require(stat.S_ISREG(info.st_mode) and info.st_uid == os.geteuid() and not info.st_mode & 0o077
                and info.st_nlink == 1 and info.st_size == 32, 'invalid resident Job custody')
        seed = _read(path,32)
        require(len(seed) == 32 and any(seed) and base._derive_public_key(executable,seed) == public,
                'resident Job signer differs from the approved materials or registered bond')


def job_draft(cli, i, request):
    """Refresh only the source, quote, frozen economics and candidate snapshot."""
    job, fee, review = request['materials']
    terms = request['terms']
    tip = hash64(request['tip'])
    parent = bytes.fromhex(tip)
    fields = bytearray(job)
    fields[3669:3733] = parent
    stage = request['stage']
    quoted = stage/f'{tip}.static'
    retained(quoted,b'\0'+fields)
    quote = cli(i,'palw','quote-job-economics','--pinned-block',tip,'--job',str(quoted),
                '--maximum-ccu',str(terms['w_job_max']),'--json')
    economics = bytes.fromhex(quote['canonicalEconomicsHex'])
    require(quote['selectedBlock'] == tip and quote['network'] == request['network']
            and quote['profile'] == terms['profile'] and len(economics) == 690
            and quote['model'] == request['model'] == economics[194:258].hex()
            and economics[:2] == b'\1\0' and quote['network'] == economics[2:66].hex()
            and quote['profile'] == economics[66:130].hex()
            and quote['descriptor'] == fields[64:128].hex() == economics[322:386].hex()
            and quote['targetSnapshot'] == economics[386:450].hex()
            and quote['admissionProven'] is False and quote['fundsReserved'] is False and quote['signed'] is False
            and int.from_bytes(economics[546:562],'little') == terms['w_job_max']
            and 0 < int.from_bytes(economics[682:690],'little') <= terms['maximum_total_reward_sompi']
            and quote['economicsId'] == sha3_512(b'MISAKA/MinimalGC2/frozen-job-economics/v1'+economics).hexdigest(),
            'native quote differs from selected Job limits')
    fields[576:640] = bytes.fromhex(hash64(quote['targetSnapshot']))
    fields[640:704] = bytes.fromhex(quote['economicsId'])
    fields[3328:3361] = b'\0'+economics[626:658]
    fields[3749:3757] = economics[682:690]
    if request.get('resourcesV2',False):
        from .direct_job import expiry
        require(job[-64:] == expiry(job,terms['profile'],True), 'invalid original V2 resource envelope')
        # V2 also binds the dynamic reserved reward. Never change any clock.
        fields[-64:] = expiry(fields,terms['profile'],True)
    header = b'\x02\x00'+b''.join(bytes.fromhex(hash64(h)) for h in
                   (request['network'],terms['profile'],terms['lease'],tip))
    raw = (header+struct.pack('<Q',terms['first_sequence'])+b'\1'+economics+fields+fee
           +review[:130]+parent+review[194:])
    path = stage/f'{tip}.draft'
    prepared = stage/f'{tip}.offer'
    retained(path,raw)
    if not prepared.exists():
        result = cli(i,'palw','prepare-review-job','--pinned-block',tip,'--offer',str(path),'--out',str(prepared),'--json')
        require(result['selectedBlock'] == tip and result['profile'] == terms['profile']
                and result['canonicalOfferHex'] == _read(prepared,16384).hex()
                and hash64(result['candidateSnapshot']) == result['canonicalOfferHex'][-832:-704],
                'candidate snapshot changed during Job preparation')
    actual = _read(prepared,16384)
    require(actual[:-416] == raw[:-416] and actual[-352:] == raw[-352:] and any(actual[-416:-352]),
            'prepared Job rewrote immutable terms')
    return prepared


def _selected(row, lease_id, lease):
    require(row['id'] == lease_id and row['profile'] == lease['profile']
            and row['sourceAnchor'] == lease['source_anchor'] and row['roleAssignment'] == lease['role_assignment']
            and row['leaseVersion'] == 3 and row['roleEpoch'] == '1'
            and row['firstSequence'] == str(lease['first_sequence'])
            and row['endSequenceExclusive'] == str(lease['end_sequence_exclusive'])
            and row['coverageUntilMs'] == str(lease['coverage_until_ms'])
            and row['operationalKeys'] == lease['operational_keys']
            and row['fundingIntent'] == lease['funding_intent']
            and row['capacityReservation'] == lease['capacity_reservation']
            and hash64(row['acceptedBlock']) and row['releasedSeats'] == 0 and row['closed'] is False,
            'selected lease differs from the native authorization')


def drive(network: Path, native, view, plan_sha256, cli, guard, *, observers=None, opening=None):
    guard()
    decision = direct_setup.action(native,view)
    require(decision['kind'] == 'resident','direct service not selected')
    private_directory(network)
    plan = _document(_pin(network/'direct-resident-plan.json',plan_sha256))
    service = _document(_pin(network/'direct-service-plan.json',plan['servicePlanSha256']))
    fixed = direct_readback.readback(native,_read(network/MANIFEST))
    i = unsigned(plan['candidateIndex'])
    candidate = service['candidates'][i]
    direct_readback.match(native,fixed,service,candidate)
    reserved = native.get('tb1CarriageVersion') == RESERVED_VERSION
    if reserved:
        require('publication' in plan and observers is not None and len(observers) == 8,
                'W13 needs eight selected setup observations')
    _projection(plan,service,native,fixed,preparing=reserved)
    roots = [network/f'node-{i+1}'/'keys' for i in range(4)]
    selected = observe(cli,guard,view,source.KIND,'/initial')
    require(view['stateRoot'] == view['committedParentStateRoot'] and view['capacityPolicy'] == native['capacityPolicy'],
            'different committed parent or adopted capacity')
    previews,context,first,end = _terms(plan,service,candidate,fixed,selected,decision,view)
    materials,resources = _approved(network,native,service,plan,selected)
    origin = dict(planSha256=plan_sha256,**decision)
    if native.get('splitGenesis') is True:
        from .direct_carriage import opening_lease_stock
        require(opening is not None and selected['state']['profile']['origin_ms']==service['originMs'],
                'missing W14 opening or different RateClock origin')
        origin['openingStock'] = opening_lease_stock(native,plan['lease']['resources'],opening,first,end)
    else:
        require(opening is None,'unexpected W14 listing on earlier contract')
    live = observe(cli,guard,view,STATE)
    body = live['state']
    require(live['nativePostStateRoot'] == selected['nativePostStateRoot']
            and live['found'] is True and body['activeLeasesComplete'] is True and body['currentHandover'] is None
            and body['currentRole'] == selected['state']['currentRole'], 'initial role changed during setup')
    rows = [r for r in body['activeLeases'] if r['roleAssignment'] == decision['assignment']]
    require(len(rows) <= 1, 'ambiguous initial lease')
    clock = max(source.decimal(selected['acceptedTimestampMs']),source.decimal(selected['rateClockAbsoluteMs']))
    deadline = direct_preflight.lease_deadline(selected['state']['profile']['origin_ms'], first)
    accepted = source.decimal(rows[0]['acceptedClockMs']) if rows else None
    require((accepted if rows else clock) <= deadline, 'initial lease missed its original selected cutoff')
    # Late polling after a timely acceptance is valid. Until selected,
    # neither a signed authority nor a local dispatch can extend this cutoff.
    guard()
    retained(network/'direct-resident-origin.json',canonical(origin))
    lease_id,lease,wid = _install(cli,guard,roots,plan,previews,context,first,end,view)
    result = dict(origin,kind='await-lease',roots=list(map(str,roots)),lease=lease_id,
                  workerPolicy=wid,submitted=False,finalConfirmed=False,
                  leaseDeadlineMs=deadline,leaseAcceptedMs=accepted)
    if 'publication' in plan:
        from . import direct_operators
        if not direct_operators.advance(network,native,plan,service,view,cli,guard):
            return dict(result,kind='await-operators')
    if not rows:
        return result
    _selected(rows[0],lease_id,lease)
    root = roots[0]
    stage = _directory(root)
    offer_record = stage/'job-parent.json'
    resume = offer_record.exists()
    if resume:
        parent = _document(_read(offer_record))
        offer = stage/(hash64(parent['tip'])+'.offer')
        _pin(offer,parent['sha256'])
    else:
        result['kind'] = 'await-ready'
        cycle = observe(cli,guard,view,CYCLE,f'/{lease_id}/{first}')
        require(cycle['nativePostStateRoot'] == selected['nativePostStateRoot']
                and cycle['found'] is True and cycle['state']['lease'] == rows[0]
                and cycle['state']['directStartBlock'] == decision['initialSourceAnchor']
                and cycle['state']['sequence'] == str(first), 'selected cycle belongs to another lease')
        if cycle['state']['ready'] is None:
            return result
        require(cycle['state']['offersComplete'] is True and not cycle['state']['offers']
                and cycle['state']['queue'] is None and cycle['state']['exec'] is None,
                'initial cycle already consumed')
    job = dict(**plan['job'],version=2,genesis=native['genesis'],profile=plan['profile'],lease=lease_id,
               initial_authority=decision['initialAuthority'],worker_policy=wid,first_sequence=first,
               end_sequence_exclusive=first+len(plan['job']['original_fee_inputs']))
    if not resume:
        guard()
        offer = job_draft(cli,0,dict(stage=stage,tip=view['block'],network=lease['network'],
                                      model=plan['model'],materials=materials,terms=job,resourcesV2=resources))
        if not reserved:
            retained(offer_record,canonical(dict(tip=view['block'],sha256=sha256(_read(offer)).hexdigest())))
    options = {}
    if reserved:
        if resume:
            require((stage/'job-template.signed').exists() and (stage/'job-template.intent').exists(),
                    'unresolved W13 signing journal, preserve the original')
        else:
            require(not any(os.path.lexists(stage/name) for name in ('job-template.signed','job-template.intent')),
                    'missing W13 signing parent')
        def confirm():
            if resume:
                raise ValueError('never re-sign the saved W13 template')
            guard()
            fresh = direct_preflight.require_supply(native,service,live_job=live)
            guard()
            if canonical(fresh) != canonical(observed):
                from .direct_fleet import Pending
                raise Pending('W13 Job resources changed before signature')
            require(_read(offer,16384) == live['offer'], 'changed prepared W13 offer')
            evidence = canonical(dict(plan=plan_sha256,observations=observed))
            digest = sha256(evidence).hexdigest()
            retained(stage/(digest+'.job-resources.json'),evidence)
            retained(offer_record,canonical(dict(tip=view['block'],sha256=sha256(live['offer']).hexdigest(),
                                                 resourcesSha256=digest)))
        if not resume:
            from . import direct_original
            stock = direct_original.response_stock(network,native,plan,service)
            live = dict(cli=cli,rows=observers,view=view,root=selected['nativePostStateRoot'],
                        offer=_read(offer,16384),plan=plan,terms=job,supplier_stock=stock)
            guard()
            observed = direct_preflight.require_supply(native,service,live_job=live)
            guard()
        else:
            digest = parent['resourcesSha256']
            require(type(digest) is str and len(digest) == 64 and all(c in '0123456789abcdef' for c in digest),
                    'invalid W13 observations digest')
            evidence = _document(_pin(stage/(digest+'.job-resources.json'),digest))
            require(evidence['plan'] == plan_sha256 and len(evidence['observations']) == 8
                    and all(v['selectedBlock'] == parent['tip'] for v in evidence['observations']),
                    'different W13 template source')
        options['confirm'] = confirm
    signers = PAID_SIGNERS if 'publication' in plan else JOB_SIGNERS
    template,packet = _grant(cli,guard,0,stage,'job-template',job,[root/k for k in signers],offer=offer,**options)
    if 'publication' in plan:
        from . import direct_original
        direct_original.install(network,native,plan,service,template,cli,guard)
    order = dict(version=1,genesis=native['genesis'],template=template,stopAfterPair='continuationSha256' not in plan)
    guard()
    retained(root/ORDER,canonical(order))
    retained(root/TEMPLATE,packet)
    return dict(result,kind='resident-ready',template=template,order=order,
                leaseEndSequenceExclusive=lease['end_sequence_exclusive'],
                firstSequence=first,endSequenceExclusive=job['end_sequence_exclusive'])
