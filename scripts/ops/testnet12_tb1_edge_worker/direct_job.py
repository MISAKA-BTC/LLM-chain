"""Unsigned W10 Job material for direct_resident.job_draft.

prepare(network, resident, config) runs before pinning the resident plan.
Supply its servicePlanSha256, candidateIndex, profile, model, decision,
fundingAuthority and finite grants. Add the returned digest as materialsSha256.
verify() recreates the public bytes for a pinned plan without writing.

config uses the existing paid HEX64 request, CLI jobOpening as opening, prompt
token IDs as prompt, selected confirm_decisions result as admission, TIR
classIdentity (graph, layout, inventory, tokenizer), beneficiary, policy,
nonce (32 bytes hex), vocab, max_positions, max_leaves and three DAA fields
from StaticJobV1. quote supplies policy, valid_from, deadline, limits and
price_limits. original supplies maximum_fee and envelope. review supplies
miner_bond and the explicit deadline, price and envelope fields consumed
below. All inputs are public. No signature, submission, grant or block is
created here. The ordinary CLI still validates the exact native draft.
"""
from hashlib import blake2b, sha256, sha3_512
import os
from pathlib import Path
import stat
from struct import pack

from paid_direct_genesis import MAX_WIRE, direct_wire
from paid_direct_genesis import JOB_SIGNERS, PAID_SIGNERS, MANIFEST, RESERVED_VERSION, base
from paid_model_admission_fleet import BASE
from protected_claim_observation import hash64, require, unsigned
from t12_paid_profiles import _decoder, _file
from testnet12_mad2_payments import private_directory, retained
from . import direct_readback, direct_resident as resident

MATERIALS = 'direct-job-materials.borsh'
MAX = (1 << 64)-1


def _hash(value):
    return bytes.fromhex(hash64(value))


def _fields(row, names, codes):
    names = names.split()
    require(len(names) == len(codes),'wrong wire description')
    return pack('<'+codes,*(unsigned(row[key],{'Q':64,'I':32,'H':16,'B':8}[code])
                            for key,code in zip(names,codes,strict=True)))


def _pair(values):
    require(type(values) is list and len(values) == 2,'expected the two original role terms')
    return pack('<QQ',*map(unsigned,values))


def _keyed(domain, *parts):
    return blake2b(b''.join(parts),key=domain).digest()


def _prompt(ids):
    # palw_prompt_ids_v1 uses length framing on tiles and the outer root.
    # Only the step-tree interior uses unframed pairs and odd-node promotion.
    def framed(tag,*parts):
        return _keyed(b'misaka-palw/prompt-token-ids/'+tag+b'/v1',
                      *(pack('<Q',len(v))+v for v in parts))
    require(type(ids) is list and 0 < len(ids) <= 2**32-1, 'missing prompt tokens')
    count = pack('<Q',len(ids))
    level = []
    for pos in range(0,len(ids),32):
        index = pack('<Q',pos//32)
        tokens = b''.join(pack('<I',unsigned(token,32)) for token in ids[pos:pos+32])
        tile = framed(b'tile',count,index,tokens)
        level.append(_keyed(b'misaka-palw/step-merkle-leaf/v1',index,tile))
    while len(level) > 1:
        level = [_keyed(b'misaka-palw/step-merkle-node/v1',level[i],level[i+1])
                 if i+1 < len(level) else level[i] for i in range(0,len(level),2)]
    return framed(b'root',count,level[0])


def _opening(plan, config):
    model,request = hash64(plan['model']),config['request']
    observed = config['admission']
    reg,view = observed['models'][model]
    row = view['model']
    from paid_model_admission_fleet import selected_reference
    accepted = row["genesisOpening"] if "genesisReference" in row else row['effectiveAdmissionOpening']
    identity = config['classIdentity']
    root = hash64(identity['inventory'])
    require(model != BASE and reg['status'] == view['status'] == 'observed'
            and reg['classStatus'] == 'Active' and reg['isBaseClass'] is False
            and row['model'] == model and row['stopped'] is False
            and row['authorized'] is True and row['miningAuthorized'] is True
            and selected_reference(row) == request['accepted'] == plan['decision']
            and root == reg['artifactRoot'] == row['registeredTirInventoryRoot'] == accepted['artifactRoot']
            and hash64(observed['point']['block']) and hash64(row['containerBinding']['containerRoot'])
            and unsigned(row['containerBinding']['boundDaa']) <= unsigned(observed['point']['daa']),
            'unconfirmed paid model or different selected authorization')
    result = local_opening(model,config)
    require(accepted['descriptor'] == result['descriptor'].hex(), 'different selected decoder')
    return result


def local_opening(model, config):
    """Check local assets before a decision exists. Does not attest model admission."""
    request, identity = config['request'], config['classIdentity']
    root = hash64(identity['inventory'])
    decoded = _decoder(request,root)
    opening = config['opening']
    prompt = _prompt(config['prompt'])
    source = blake2b(_file(request['job'],32<<10)).digest()
    graph,layout = (_hash(identity[k]) for k in ('graph','layout'))
    tokenizer = _hash(decoded['tokenizerId'])
    require(_keyed(b'misaka-palw/tir/class-id/v1',pack('<H',1),graph,layout,_hash(root),tokenizer).hex() == model
            and opening['tokenizer'] == decoded['tokenizerId'] == identity['tokenizer']
            and source.hex() == opening['source'] and prompt.hex() == opening['tokenRoot'],
            'TIR identity, decoder, source or token opening changed')
    spec = _file(request['hex64']['base'],218)
    frame = _file(request['hex64']['frame'],1<<17)
    require(_keyed(b'MISAKA/PALW/TIR/hex64-decoder-frame/v1',frame).hex() == decoded['descriptor']
            and frame[:64] == _keyed(b'MISAKA/PALW/TIR/local-decoder-final-carry/v1',spec),
            'decoder changed while opening the model')
    vocab,positions = (unsigned(config[k],32) for k in ('vocab','max_positions'))
    length = len(config['prompt'])
    decode = decoded['decodeLimit']
    total = 64+length+decode
    require(vocab >= 259 and all(unsigned(token,32) < vocab for token in config['prompt'])
            and total-1 <= positions and total <= unsigned(config['max_leaves']),
            'GC2 Job exceeds registered geometry')
    # DecoderSpec ends with max_new_tokens, Option<eos>, block/layer/node/slot/width.
    runtime = pack('<HH',1,1)+spec[-13:]+spec[196:-13]
    prefix = b'MISAKA/PALW/GC2/'
    return dict(model=_hash(model),source=source,root=_hash(root),descriptor=_hash(decoded['descriptor']),
                tokenizer=tokenizer,job=prompt,geometry=pack('<4IQ',length,vocab,positions,decode,config['max_leaves']),
                rule=sha3_512(prefix+b'numerical-rule/v1'+pack('<H',1)+graph+layout).digest(),
                decoder=sha3_512(prefix+b'decoder/v1'+spec).digest(),
                runtime=sha3_512(prefix+b'tir-v1/byte-seed-prefix64/greedy-lowest/eos-final-carry/v1'+runtime).digest(),
                generator=sha3_512(prefix+b'seed-token-alphabet/v1'+pack('<256I',*range(3,259))).digest(),
                prompt=sha3_512(prefix+b'prompt-root-and-count/v1'+prompt+pack('<I',length)).digest())


def _review_policy(policy):
    rand,supply = policy['randomness'],policy['supply']
    require(policy['version'] == rand['version'] == supply['version'] == 2
            and 0 <= policy['max_replacements'] < policy['max_candidates'] <= 64,
            'unknown Minimal review contract')
    raw = (_fields(policy,'version','H')
           + b''.join(_hash(policy[k]) for k in ('clock_policy','operator_boundary_policy','candidate_rules'))
           + _fields(policy,'max_candidates max_active_reviews max_registered_operators max_operator_registrations','HIII')
           + _fields(rand,'version exchange_end_ms complaints_end_ms reveals_end_ms consistent_end_ms '
                         'ready_end_ms freeze_end_ms release_end_ms certificate_end_ms','HQQQQQQQQ')
           + _fields(supply,'version','H')+_hash(supply['probe_rule'])
           + _fields(supply,'probes_per_tree startup_timeout_ms max_probe_bytes max_probe_fee_sompi max_simultaneous_probes','HQQQH')
           + _fields(policy,'max_replacements response_timeout_ms','HQ')
           + b''.join(_pair(policy[k]) for k in ('role_liability_sompi','role_fee_cap_sompi','replacement_fee_cap_sompi'))
           + _fields(policy,'max_retained_bytes','Q'))
    return sha3_512(b'MISAKA/PALW/MinimalGC2/review-policy/v1'+raw).digest()


def _envelope(data, outputs, limit):
    require(data['max_inputs'] == 1 and data['max_outputs'] == outputs and data['max_sig_ops'] == 1
            and (209 if outputs == 2 else 1) <= data['max_payload_bytes'] <= limit
            and min(data['max_signature_script_bytes'],data['max_output_script_bytes']) > 0,
            'incomplete or excessive fee envelope')
    return _fields(data,'max_payload_bytes max_inputs max_outputs max_signature_script_bytes '
                        'max_output_script_bytes max_sig_ops max_storage_mass','QIIQQQQ')


def _review(review, terms, profile):
    policy = profile['review']
    price,repeat = review['role_fee_sompi'],review['replacement_fee_sompi']
    replacements = unsigned(policy['max_replacements'],16)
    tx = unsigned(review['fee_transaction_maximum_sompi'])
    maximum = unsigned(review['fee_maximum_sompi'])
    require(all(0 < unsigned(value) <= cap for value,cap in zip(price,policy['role_fee_cap_sompi'],strict=True))
            and all(int(replacements>0) <= unsigned(value) <= cap
                    for value,cap in zip(repeat,policy['replacement_fee_cap_sompi'],strict=True))
            and tx and sum(price)+replacements*sum(repeat)+2*(1+replacements)*tx <= maximum
            and 2*maximum <= terms['maximum_total_review_fees_sompi'],
            'review originals, replacements or transaction costs exceed the finite grant')
    return (pack('<H',2)+_review_policy(policy)+bytes(128)+resident._point(review['miner_bond'])
            + _fields(review,'original_deadline_ms original_deadline_daa','QQ')
            + _pair(policy['role_fee_cap_sompi'])+_pair(policy['role_liability_sompi'])
            + resident._point(terms['review_fee_inputs'][0])+pack('<Q',maximum)
            + _envelope(review['fee_envelope'],2,profile['max_payload_bytes'])+pack('<Q',tx)
            + _pair(price)+_pair(repeat)+_fields(review,'fee_finalization_daa','Q'))


def _court(native, economics, config):
    registration = native['v5Registration']
    opened = unsigned(registration['fromDaa'])
    clock,post = registration['courtClock'],registration['postFinalPolicy']
    deferred = post['deferred_award']
    first,last,deadline = (unsigned(config[k]) for k in ('earliest_open_daa','latest_open_daa','deadline_exclusive_daa'))
    quote,review = config['quote'],config['review']
    window = unsigned(clock['notice'])-unsigned(post['notice_width_daa'])
    require(opened == clock['from_daa'] == post['from_daa'] == deferred['from_daa']
            and deferred['court_marker_period'] == registration['markerPeriod'] and deferred['economic_depth'] > 0
            and 0 < window and clock['hard'] >= clock['notice'] and opened <= first <= last
            and first >= unsigned(quote['valid_from']) and last+window < deadline <= unsigned(quote['deadline']) < MAX
            and last+clock['hard'] < deadline
            and last+max(clock['material'],clock['liability']) <= quote['deadline']
            and 0 < unsigned(review['original_deadline_ms']) < MAX
            and 0 < unsigned(review['original_deadline_daa']) <= first+window
            and review['original_deadline_daa'] <= unsigned(review['fee_finalization_daa']) < first+clock['notice'],
            'original review, Final or Court window does not fit the adopted award contract')
    duties = economics['palw_common_duty']
    # W10 overrides these activation heights in Manifest::assemble. V5's
    # expanded Court service clock is read back directly from native Params.
    court = _fields(clock,'from_daa notice hard material liability data reexecution filing adjudication inclusion '
                          'daa_per_service_unit replay_units_per_daa network_stock_bytes evidence_bytes source_body_bytes '
                          'max_position_tiles','Q'*15+'I')
    local = _fields(dict(duties['local_evidence'],from_daa=opened),
                    'from_daa concurrent_cases openings_per_case parameter_pieces_per_case parallel_openings','QIIII')
    split = _fields(dict(duties['split_filing'],from_daa=opened),
                    'from_daa cases_per_claim witness_bytes chunk_bytes min_fee_per_part','QIIIQ')
    final = (_fields(post,'from_daa notice_width_daa miner_liability_sompi panel_liability_sompi max_reward_sompi','QQQQQ')
             + b'\1'+_fields(deferred,'from_daa economic_depth court_marker_period','QQB'))
    return court+local+split,final


def resources_v2(activation, profile):
    # A calendar version, lease version or model name cannot opt in.
    require(hash64(profile['job_class']) == activation['jobClass'], 'different admitted class policy')
    return profile['job_class'] == hash64(activation['admittedResourcesPolicyId'])


def expiry(fields, profile_id, resources):
    """Reprice V2 from exactly the signed fields following the economics option."""
    require(len(fields)==4680 and fields[3797] == 2 and fields[4020] == 1
            and fields[-642:-640] == pack('<H',4), 'expected the finite v5 award and Minimal V4 envelope')
    court,local,split = fields[3804:3928],fields[3928:3952],fields[3952:3980]
    prior = sha3_512(b'MISAKA/PALW/MinimalGC2/pre-EXEC-expiry/v4'+_hash(profile_id)
                    +fields[3401:3409]+fields[3733:3749]+court+local+split).digest()
    if not resources:
        return prior
    resource = sha3_512(b'MISAKA/PALW/GC2/resource-envelope/v1'+pack('<I',64)+fields[3361:3385]
                        +b'\1'+court+b'\1'+local+b'\1'+split+fields[3749:3797]).digest()
    return sha3_512(b'MISAKA/PALW/MinimalGC2/pre-EXEC-resources/v2'+prior+resource).digest()


def _encode(native, fixed, plan, config, public, economics, profile, opening):
    # Native, unsigned Borsh: StaticJobV1 without frozen economics,
    # OriginalFeeV1, MinimalReviewJobTermsV1. Optional future fields are zero.
    owner,reward,payer = public
    require(all(len(key) == 2592 and any(key) for key in public) and len(set(public)) == 3,
            'different Job signing roles required')
    terms,quote,original = plan['job'],config['quote'],config['original']
    bond = fixed['registrations'][0]['bond']
    miner = config['review']['miner_bond']
    require(bond['index'] == 0 and miner['transactionId'] == bond['transactionId']
            and unsigned(miner['index'],32) < native['bondCount']
            and all(p not in (miner,bond) for p in terms['original_fee_inputs']+terms['review_fee_inputs']),
            'invalid Genesis funding bond or fees borrowed from a protected bond')
    limits = quote['limits']
    price = quote['price_limits']
    require(0 < unsigned(limits['max_reward']) <= native['v5Registration']['postFinalPolicy']['max_reward_sompi']
            and 2*limits['max_reward'] <= terms['maximum_total_reward_sompi']
            and 0 < 2*unsigned(original['maximum_fee']) <= terms['maximum_total_original_fees_sompi']
            and unsigned(price['max_output_slippage_bps']) <= 10_000,
            'insufficient reward or Original fee authority for two Jobs')
    window = _fields(quote,'valid_from deadline','QQ')
    contract = (resident._point(bond)+opening['model']+opening['root']+_hash(quote['policy'])+bytes(64)+window
                + _fields(limits,'max_reward max_purchase_sompi min_out max_purchase_units max_lp_sompi max_lp_units','QQQQQQ')
                + b'\2'+_fields(price,'max_output_slippage_bps max_purchase_impact_bps','HI'))
    registered = native['v5Registration']
    duty = economics['palw_common_duty']
    fast = profile['court']
    require(fast['local'] == dict(duty['local_evidence'],from_daa=registered['fromDaa'])
            and fast['split'] == dict(duty['split_filing'],from_daa=registered['fromDaa'])
            and all(fast[k] == registered['courtClock'][k] for k in
                    ('evidence_bytes','source_body_bytes','network_stock_bytes','max_position_tiles')),
            'minimal Court limits or fees differ from the original duty')
    court,final = _court(native,economics,config)
    resources = resources_v2(native['minimalGc2Activation'],profile)
    gc2 = (pack('<H',4)+_hash(native['isolatedGc2']['profileId'])+bytes(64)+opening['descriptor']
           + opening['rule']+opening['decoder']+opening['runtime']+opening['generator']+opening['prompt']
           + _hash(profile['capacity_commitment'])+bytes(64))
    nonce = bytes.fromhex(config['nonce'])
    target = bytes(unsigned(v,8) for v in [duty['target_high'],*duty['target_low']])
    require(len(nonce) == 32 and nonce.hex() == config['nonce'] and len(target) == 33 and any(target),
            'wrong canonical Job nonce or initial quote parameters')
    # quote-job-economics decodes the whole StaticJobV1 before pricing.
    # The prequote carries the original target snapshot and budget policy.
    # The selected native quote replaces all economic fields before signing.
    job = (b'\0'+_hash(plan['decision'])+opening['descriptor']+opening['source']+_hash(config['beneficiary'])
           + opening['root']+opening['model']+opening['tokenizer']+opening['job']+_hash(config['policy'])
           + _hash(duty['difficulty_snapshot'])+_hash(quote['policy'])+owner+nonce+target+opening['geometry']
           + _fields(config,'earliest_open_daa latest_open_daa deadline_exclusive_daa','QQQ')
           + contract+court+final+gc2)
    job = job[:-64]+expiry(job[1:],plan['profile'],resources)
    fee = (payer+resident._point(terms['original_fee_inputs'][0])+pack('<Q',original['maximum_fee'])
           + _envelope(original['envelope'],1,profile['max_payload_bytes']))
    review = _review(config['review'],terms,profile)
    require(len(gc2)==642 and len(fee)==2716 and len(review)==482,'unsupported Job framing')
    raw = job+fee+review
    require(resident._materials(raw,plan) == (job[1:],fee,review),'native Job framing differs from resident worker')
    return raw


def _public(network, wire, signers=JOB_SIGNERS):
    home = network/'node-1'/'keys'
    private_directory(home)
    executable = base.check_genesis_openssl()
    result = []
    for name in signers:
        path = home/name
        info = path.lstat()
        require(stat.S_ISREG(info.st_mode) and info.st_uid == os.geteuid() and not info.st_mode & 0o077
                and info.st_nlink == 1 and info.st_size == 32,'unexpected W10 Job custody')
        seed = _file(path,32)
        require(len(seed)==32 and any(seed),'missing W10 Job key')
        result.append(base._derive_public_key(executable,seed))
    require(result[1] == wire[10644+2592:10644+5184], 'reward owner differs from Genesis bond 0')
    return result


def active_profile(network, native, service, plan):
    # Same pinned market release as the prefix inspection and all eight nodes.
    from .direct_launch import _json
    activation = native['minimalGc2Activation']
    pin = service['launch']['minimalGc2Activation']
    require(pin == dict(path=activation['inputPath'],sha256=activation['inputSha256']),
            'different W10 Minimal launch input')
    trial = _json(network,pin,65536)
    require(isinstance(trial,dict) and isinstance(trial.get('release'),dict)
            and trial.get('market') and trial['release'].get('tx')
            and isinstance(trial['release'].get('minimal'),dict) and 'minimal' not in trial,
            'expected the pinned W10 market release')
    minimal = trial['release']['minimal']
    profile = minimal['profile']
    require(activation['publicDeployment'] is False and minimal['version'] == activation['version']
            and activation['minimalProfileId'] == plan['profile']
            and activation['genesis'] == minimal['genesis'] == native['genesis'] == service['genesis']
            and minimal['base_profile_id'] == activation['baseProfileId'] == native['isolatedGc2']['profileId']
            and minimal['network'] == profile['network'] == activation['network']
            and minimal['prior_params_id'] == activation['priorParamsId']
            and minimal['prior_schedule_id'] == activation['priorScheduleId']
            and minimal['prior_identity_id'] == activation['priorIdentityId'] == native['consensusIdentityId']
            and resident.canonical(minimal['adoption_anchor']) == resident.canonical(activation['adoptionAnchor'])
            and profile['activation_daa'] == activation['activationDaa'] == minimal['activation_daa']
            and profile['origin_ms'] == service['originMs'] and profile['economics'] and profile['review']
            and profile['job_class'] == activation['jobClass']
            and profile['job_class'] in (plan['model'],activation['admittedClassesPolicyId'],activation['admittedResourcesPolicyId']),
            'different Minimal activation or missing economics')
    return profile


def _build(network, plan, config):
    private_directory(network)
    service = resident._document(resident._pin(network/'direct-service-plan.json',plan['servicePlanSha256']))
    native = resident._document(_file(network/'after.json',8<<20))
    wire = _file(network/MANIFEST,MAX_WIRE)
    fixed = direct_readback.readback(native,wire)
    require(fixed['registrationVersion'] == 2 and native['genesis'] == service['genesis']
            and native['build']['sourceCommit'] == service['sourceCommit']
            and wire[28:60].hex() == base.RELEASE_PROFILE_SHA256, 'unknown W10 registration or release')
    candidate = service['candidates'][unsigned(plan['candidateIndex'])]
    direct_readback.match(native,fixed,service,candidate)
    resident._limits(plan,service,candidate,fixed)
    resident._projection(plan,service,native,fixed,preparing=True)
    economics = resident._document(resident._pin(network/'economics.json',base.RELEASE_PROFILE_SHA256))
    profile = active_profile(network,native,service,plan)
    opening = _opening(plan,config)
    roots = service['pin'].get('fleetRoots')
    if isinstance(roots,dict):
        require(roots[plan['model']] == opening['root'].hex(),'different selected TIR inventory')
    return _encode(native,fixed,plan,config,_public(network,wire,PAID_SIGNERS if "publication" in plan else JOB_SIGNERS),economics,profile,opening)


def prepare(network: Path, resident: dict, config: dict) -> str:
    """Create once, refusing a changed existing material or a different pin."""
    raw = _build(network,resident,config)
    digest = sha256(raw).hexdigest()
    require(resident.get('materialsSha256',digest) == digest,'different original Job grant')
    retained(network/MATERIALS,raw)
    return digest


def verify(network: Path, resident: dict, config: dict) -> str:
    raw = _build(network,resident,config)
    require(_file(network/MATERIALS,16384) == raw and sha256(raw).hexdigest() == resident['materialsSha256'],
            'existing Job materials differ from the pinned authorized opening')
    return resident['materialsSha256']


def inspect_pair(root, native, *, inspector, model, tokenizer, base_path, frame_path, text, guard, deadline):
    from testnet12_tb1_edge_model_gate import first_listing
    """Derive the short resident template's public input from this Genesis and native decoder."""
    import json
    from devnet_verification import unique
    from paid_autonomous_four import _preflight_output
    from testnet12_tb1_paired_inputs import OPENING, PINS
    from . import direct_launch as launch
    from .job_plan import SMOL

    guard()
    private_directory(root)
    profile, wire = launch.profile(root)
    cli = launch.executable(inspector,native['build']['sourceCommit'])
    candidate = launch.local.first_candidate()
    del candidate['container']
    opening = wire[85812:99814]
    require(native['tb1CarriageVersion'] == RESERVED_VERSION and profile[2] == native['manifestSha256']
            and sha256(opening).hexdigest() == OPENING and first_listing(native) ==
            dict(model=SMOL,artifact=candidate['inventoryRoot']) and model['sha256'] == PINS['artifact']
            and type(text) is str and 0 < len(text.encode()) <= 32<<10, 'different direct model or empty Job')
    launch.pinned(model)
    guard()
    dest = root/'job-inputs'
    dest.mkdir(mode=0o700,exist_ok=True)
    private_directory(dest)
    retained(dest/'smol-genesis-class-opening.borsh',opening)
    retained(dest/'smol-devnet-candidate.json',resident.canonical(candidate))
    for name, path in (('base',base_path),('frame',frame_path)):
        raw = _file(path,1<<17)
        require(sha256(raw).hexdigest()==PINS[name], 'different HEX64 decoder asset')
        retained(dest/f'smol-{name}.borsh',raw)
    require(sha256(_file(tokenizer,32<<20)).hexdigest()==PINS['tokenizer'], 'different tokenizer')
    source = dest/'resident-prompt.txt'
    retained(source,text.encode())
    guard()
    raw = _preflight_output([str(cli),*profile,str(dest),str(tokenizer),str(source)],45,deadline,
                            cwd=dest,env=launch.local.environment(dest))
    guard()
    require(0 < len(raw) <= 1<<20 and launch.pinned(inspector)==cli, 'invalid Job inspection')
    row = json.loads(raw,object_pairs_hook=unique)
    require(row['class']==SMOL and row['genesis']==native['genesis'] and row['descriptor']==candidate['descriptor']
            and row['classIdentity']['inventory']==candidate['inventoryRoot']
            and row['courtPolicyFromDaa']==native['v5Registration']['courtClock']['from_daa']
            and unsigned(row['workMaterialBytes']) > 0 and unsigned(row['winnerReservedBytes']) > 0,
            'foreign Genesis or different decoder geometry')
    config = dict(request=dict(job=str(source),tokenizer=str(tokenizer),decode_limit=row['decodeLimit'],
                  hex64={k:str(dest/f'smol-{k}.borsh') for k in ('base','frame')}),
                  opening=dict(source=blake2b(text.encode()).hexdigest(),tokenRoot=_prompt(row['jobTokenIds']).hex(),
                               tokenizer=row['tokenizerCommitment']),
                  classIdentity=row['classIdentity'],prompt=row['jobTokenIds'],vocab=row['vocab'],
                  max_positions=row['maxPositions'],max_leaves=row['maxLeaves'])
    decoded = local_opening(SMOL,config)
    require(decoded['descriptor'].hex() == candidate['descriptor'], 'unexpected native decoder')
    retained(dest/'direct-job-inspection.json',raw)
    return config
