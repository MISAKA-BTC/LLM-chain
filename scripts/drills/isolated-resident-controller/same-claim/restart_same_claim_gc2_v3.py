#!/opt/homebrew/bin/python3
"""Root-only reviewed fee-route reload at an exact held source.
Preparation modes do not operate nodes. Execute stops only the authenticated
launcher, archives/replaces four append-only fee files, reopens the same native
binary/profile, and proves the selected state unchanged. No mining, signature,
transaction submit, clock edit or database copy is performed by this helper.
Capacity changes and duty-aware pacing require separate adapters.
"""
from __future__ import annotations
import argparse, copy, fcntl, hashlib, importlib.util, json, os, re, signal
import subprocess, sys, tempfile, time, stat
from contextlib import ExitStack, closing
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT=Path('/Users/wata/Downloads/palw-testnet-work');EV=ROOT/'rdc-same-claim-settlement-20261210'
F=ROOT/'mac-devnet-short-court-rolling-three';V=F/'variable-clock'
REPO=ROOT/'mac-devnet-2b67d21d6';LIVE=ROOT/'t12-candidate-88501446/rdc-p2-live-blue3710'
RECOVERY=EV/'advance_held5565_owner_recovery_locks_v6.py'
RECOVERY_SHA='e3400718bbd59d8cf0b38dca62d9694e739245276979d2b6464f2c352cbdd3a1'
STACK=EV/'native_stack_runtime_v2.py';STACK_SHA='0fe7478d47aaad9909fe9f6aa3caa09ddcfece75203cb1bd57748d32e7832a5c'
FUTURE=EV/'start_future_cohort.py';FUTURE_SHA='c275c7f03e8de80c79f363ec335956cd6813754d64d789d2128f28771622f880'
LEGACY=LIVE/'r12-operations/start_four.py'
CAPACITY=EV/'activate_same_claim_capacity_locks_v6.py'
CAPACITY_SHA='6049d212e6f685242869e14357f876b31d47d4b122b11fe5d74452398c5927bf'
CAPACITY_RETRY=EV/'activate_same_claim_capacity_locks_v7.py'
CAPACITY_RETRY_SHA='c240ccda3542d5fcf5f9f3bc17541dc236e9958663ee9eadd73fd2ff9c41cecc'
FLOOR=24719239750
FEE_PATHS={n:F/f'node-{n}/journal/common-fees-next.json' for n in range(1,5)}

def need(ok,why):
 if not ok:raise RuntimeError(why)
def sha(p):
 with Path(p).open('rb') as stream:return hashlib.file_digest(stream,'sha256').hexdigest()
def load(p):return json.loads(Path(p).read_bytes())
def ref(p):return {'path':str(p),'sha256':sha(p)}
def checked(v):
 need(set(v)=={'path','sha256'},'exact file reference required');p=Path(v['path'])
 need(p.is_absolute() and p.is_file() and not p.is_symlink() and p.resolve(strict=True)==p,'noncanonical file')
 need(re.fullmatch('[0-9a-f]{64}',v['sha256']) and sha(p)==v['sha256'],'changed file: '+str(p));return p
def save(p,v):
 with Path(p).open('x') as f:json.dump(v,f,indent=2,sort_keys=True);f.write('\n');f.flush();os.fsync(f.fileno())
 return ref(p)
def save_bytes(p,raw):
 with Path(p).open('xb') as f:f.write(raw);f.flush();os.fsync(f.fileno())
 return ref(p)
def newdir(p):
 need(p.is_absolute() and p.parent.resolve(strict=True)==EV and not p.exists(),'new direct EV evidence directory required');p.mkdir(mode=0o700)
def module():
 checked({'path':str(RECOVERY),'sha256':RECOVERY_SHA})
 spec=importlib.util.spec_from_file_location('fee_reload_recovery',RECOVERY);m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m);return m
def import_path(name,path):
 spec=importlib.util.spec_from_file_location(name,path);m=importlib.util.module_from_spec(spec);spec.loader.exec_module(m);return m

def stack_module():
 return import_path('same_claim_native_stack',checked({'path':str(STACK),'sha256':STACK_SHA}))
def stack_launch(c,spec,out):
 m=stack_module();need(c['startupRequirements']==m.requirements(),'current native startup requirements differ')
 need(spec['environment'].get('RUST_MIN_STACK')=='67108864','reviewed launch lacks inherited native thread stack')
 return m.prepare(c['candidate'],spec,out)
def attach_stack_launch(launch,call,child=None):return stack_module().attach(launch,call,child)
def validate_stack_launch(launch):return stack_module().validate_launch(launch)

def capacity_module(c=None,*,helper=None):
 item=helper if helper is not None else (c['capacityHelper'] if c is not None else {'path':str(CAPACITY),'sha256':CAPACITY_SHA})
 need(item in ({'path':str(CAPACITY),'sha256':CAPACITY_SHA},
               {'path':str(CAPACITY_RETRY),'sha256':CAPACITY_RETRY_SHA}),
      'unrecognized typed capacity helper')
 return import_path('runtime_capacity_transition',checked(item))

def source_tree(snapshot):
 source=Path(snapshot['source']);head=snapshot['head']
 need(source==ROOT/'rdc-integration-20261209' and re.fullmatch('[0-9a-f]{40}',head),'historical source identity differs')
 manifest_ref={'path':snapshot['manifest'],'sha256':snapshot['manifestSha256']}
 manifest=load(checked(manifest_ref))
 entries=subprocess.check_output(['git','ls-tree','-rz','--full-tree',head],cwd=source).split(b'\0')
 objects={}
 for raw in entries:
  if not raw:continue
  mode,kind,rest=raw.split(b' ',2);object_id,name=rest.split(b'\t',1);name=os.fsdecode(name)
  need(mode in (b'100644',b'100755') and kind==b'blob' and name not in objects,'historical source tree mode/duplicate differs')
  objects[name]=object_id.decode()
 need(set(objects)==set(manifest),'historical Git tree does not contain exact frozen full manifest')
 child=subprocess.Popen(['git','cat-file','--batch'],cwd=source,stdin=subprocess.PIPE,stdout=subprocess.PIPE,stderr=subprocess.PIPE)
 try:
  for name,object_id in sorted(objects.items()):
   child.stdin.write((object_id+'\n').encode());child.stdin.flush()
   header=child.stdout.readline().split()
   need(len(header)==3 and header[0].decode()==object_id and header[1]==b'blob','historical Git object lookup differs')
   remaining=int(header[2]);digest=hashlib.sha256()
   while remaining:
    chunk=child.stdout.read(min(remaining,1048576));need(chunk,'truncated historical Git object');remaining-=len(chunk);digest.update(chunk)
   need(child.stdout.read(1)==b'\n' and digest.hexdigest()==manifest[name],'historical source byte digest differs: '+name)
  child.stdin.close();need(child.wait(timeout=30)==0,'historical Git reader failed')
 finally:
  if child.poll() is None:child.terminate();child.wait(timeout=30)
 rows=[{'path':name,'sha256':digest} for name,digest in sorted(manifest.items()) if Path(name).suffix in ('.rs','.toml','.lock','.py','.sh')]
 need(hashlib.sha256(json.dumps(rows,sort_keys=True).encode()).hexdigest()==snapshot['sourceDigest'],'historical source digest differs')
 return {'commit':head,'tree':subprocess.check_output(['git','rev-parse',head+'^{tree}'],cwd=source,text=True).strip(),
         'manifest':manifest_ref,'sourceDigest':snapshot['sourceDigest'],'fileCount':len(manifest),'workingHeadRequired':False}

def retained_candidate_metadata(candidate,snapshot):
 # The original assembly executed the same fixed native binary and saved its full
 # metadata and version. Exact binary hashes plus these immutable receipts avoid
 # repeating the four-predecessor native audit for every later ordinary step.
 copied_path=checked(candidate['artifactCopy']);copied=load(copied_path)
 directory=Path(candidate['node']['path']).parent
 need(copied_path==directory/'artifact-copy-receipt.json'
      and set(copied)=={'method','sourceNode','fixedNode','sourceCli','fixedCli','sourceSnapshot',
                       'fixedSnapshot','validationStatus','metadata'}
      and copied['method']=='APFS clone, independent inode, SHA256 verified before and after'
      and copied['fixedNode']==candidate['node'] and copied['fixedCli']==candidate['cli']
      and copied['fixedSnapshot']==candidate['snapshot']
      and copied['validationStatus']==candidate['validationStatus'],'immutable native artifact-copy receipt differs')
 native=load(directory/'paid-devnet-metadata.json')
 need(native==copied['metadata']['nodeMetadata'],'retained native metadata copy differs')
 need(load(checked(copied['sourceSnapshot']))==snapshot,'original/fixed native source snapshots differ')
 cache=Path(snapshot['targetCache'])/'debug'
 for kind,filename in [('Node','misaka-rfc12-private-node'),('Cli','misaka')]:
  need(copied['source'+kind]=={'path':str(cache/filename),'sha256':candidate[kind.lower()]['sha256']},
       'assembly cache/fixed artifact hash differs')
 review=load(checked(candidate['assemblyReview']))
 need(review['schema']=='fixed-candidate-preparation-review-v1'
      and review['helper']=={'path':str(EV/'prepare_fixed_candidate_metadata_v2.py'),
       'sha256':'db5e1305447a05ce03f5c293c8914ab45b7f64c1baf8f6cf8fae5ade440e50dc'}
      and review['fixedDirectory']==str(directory),'original assembly review differs')
 checked(review['helper'])
 planned=review['preflight']
 need(planned['metadata']==copied['metadata'] and planned['snapshot']==copied['sourceSnapshot']
      and planned['head']==candidate['commit'] and planned['sourceDigest']==candidate['sourceDigest']
      and planned['node']==copied['sourceNode'] and planned['cli']==copied['sourceCli']
      and planned['manifest']==candidate['manifest']
      and planned['regression']==candidate['regression'],'assembly review does not bind these native artifact metadata bytes')
 need(copied['metadata']['cliVersion'].strip().split()[-1]==candidate['commit'],'retained native CLI full commit differs')
 return native

def historical_candidate(item,switch,common):
 candidate=load(checked(item));need(candidate['schema']=='held5565-candidate-v1','initial immutable candidate schema differs')
 snap=load(checked(candidate['snapshot']))
 need(candidate['commit']==snap['head'] and candidate['sourceDigest']==snap['sourceDigest']
      and candidate['manifest']=={'path':snap['manifest'],'sha256':snap['manifestSha256']},'historical candidate source binding differs')
 tree=source_tree(snap)
 qref=candidate['qualification']['validator'];qpath=checked(qref)
 need(qpath==EV/'isolated_candidate_qualification_metadata_v2.py','unknown historical qualification validator')
 q=import_path('runtime_historical_qualification',qpath)
 status=load(checked(candidate['validationStatus']));q.validate_scope(status)
 need(status['head']==candidate['commit'] and candidate['qualification']==candidate['regression']['qualification'],'historical qualification scope/head differs')
 need(candidate['qualification']['allTestsPassed'] is False and candidate['qualification']['publicReleaseQualified'] is False
      and candidate['qualification']['publicReleaseBlockedBy']==list(q.PUBLIC_FAILURES),'public failure classification changed')
 for name in ('baseline','supplemental','supplementalResolved'):
  checked(candidate['regression'][name])
 baseline=load(checked(candidate['regression']['baseline']));supplement=load(checked(candidate['regression']['supplemental']))
 q.validate_scope(supplement,summary=True)
 need(baseline['head']==supplement['head']==candidate['commit'] and baseline['ok'] is True
      and baseline['distinctSelectedCount']==1257 and baseline['baselineTotals']=={'passed':1239,'failed':0,'ignored':9}
      and baseline['newTotals']=={'passed':9,'failed':0,'ignored':0},'historical full native qualification differs')
 for rref in candidate['regression']['executionReceipts']:
  r=load(checked(rref));need(r['head']==candidate['commit'] and r['source']==snap['source']
       and r['binaryUnchanged'] and not r['diskGuardStopped']
       and r['binarySha256Before']==r['binarySha256After'],'historical native execution binding differs')
  log=checked({'path':r['log'],'sha256':r['logSha256']});checked({'path':r['resources'],'sha256':r['resourcesSha256']})
  if r.get('failed',0):
   need(r['exit']==101 and r['ok'] is False and r['failedNames']==list(q.PUBLIC_FAILURES),'additional historical failure')
  else:need(r['exit']==0 and r['ok'] is True,'historical native execution did not pass')
 owner_logs=[]
 fixture_manifest=load(checked({'path':str(switch.FIXTURE/'fixture-manifest.json'),'sha256':switch.PINS[switch.FIXTURE/'fixture-manifest.json']}))
 fixture={'directory':str(switch.FIXTURE),'manifest':str(switch.FIXTURE/'fixture-manifest.json'),
          'manifestSha256':switch.PINS[switch.FIXTURE/'fixture-manifest.json'],'files':fixture_manifest['files']}
 for gate in candidate['cargoGates']:
  record=load(checked(gate['record']));result=load(checked(gate['result']));log=checked(gate['log'])
  need(record['head']==candidate['commit'] and record['sourceDigest']==candidate['sourceDigest']
       and record['allInputManifest']==candidate['manifest']['path'] and record['allInputManifestSha256']==candidate['manifest']['sha256']
       and result['exit']==0 and result['headUnchanged'] is True and result['changedSources']==[]
       and result['diskGuardStopped'] is False and result['logSha256']==gate['log']['sha256'],'historical Cargo binding failed')
  if record['argv'][1]=='test' and '--no-run' not in record['argv']:
   switch.owner_fixture_binding(record,result,fixture);owner_logs.append(log.read_text())
 for name in switch.OWNER_TESTS:need(re.search(r'(?m)^test .*::'+re.escape(name)+r' \.\.\. ok$', '\n'.join(owner_logs)),'historical owner test missing')
 for name,digest in fixture_manifest['files'].items():checked({'path':str(switch.FIXTURE/name),'sha256':digest})
 node=checked(candidate['node']);cli=checked(candidate['cli'])
 metadata=retained_candidate_metadata(candidate,snap)
 expected=load(switch.META);expected['build']['sourceCommit']=candidate['commit'];q.metadata_scope(metadata,expected,load(switch.TOP))
 probe=load(checked(candidate['cliProbe']))
 need(probe['status']=='PASS' and probe['checks']==12 and probe['expectedCommit']==candidate['commit']
      and probe['cliSha256']==candidate['cli']['sha256'] and probe['publicStateUnchanged']
      and probe['secretInputsProvided']==probe['fundingInputsProvided']==probe['newSigningArtifacts']==0
      and probe['submitFlagUsed'] is False,'historical initial negative probe differs')
 return candidate,tree

def base_context(recovery_ref):
 m=module();op=load(checked(recovery_ref))
 need(op['schema']=='held5565-owner-recovery-operation-v1' and op['status']=='PASS' and op['helper']==ref(RECOVERY),'actual initial owner-recovery receipt required')
 need(op['permitAbsent'] and op['floorParentAbsent'] and 3<=op['selectedChildren']<=16,'initial recovery did not end held')
 oracle=load(checked(op['rejectedCarrierOracle']))
 need(oracle['status']=='PASS' and oracle['ordinaryCarrierCount']==3 and oracle['p2Rows']==oracle['newP2Lots']==0,'initial owner-rejection proof incomplete')
 transition=load(checked(op['switchTransition']));review=load(checked(transition['review']))
 switch_path=checked(review['driver']);need(switch_path==EV/'reconcile_held5565_running_locks_v6.py','unknown initial switch driver')
 switch=import_path('runtime_initial_switch',switch_path);driver,common,recovery,audit=switch.modules()
 need(transition['schema']=='held5565-candidate-transition-v1' and op['candidate']==review['candidate']==transition['candidate'],'initial switch candidate lineage differs')
 candidate,tree=historical_candidate(op['candidate'],switch,common)
 sbefore=load(checked(transition['before']));safter=load(checked(transition['after']));switch.compare_transition(sbefore,safter)
 switch.validate_freshness_transition(transition,sbefore)
 need(safter['checkpoint']['block']==switch.HOLD and safter['checkpoint']['blue']==5565,'initial held origin differs')
 need(transition['clockWrites']==transition['permitWrites']==transition['signatures']==transition['submissions']==transition['newBlocks']==0,'initial switch operated outside reopen scope')
 for field in ('originalKey06','originalSignedOpening','originalHold'):checked(transition[field])
 launch=load(checked(transition['launch']));need(launch==safter['launch'],'initial launch lineage differs')
 validate_stack_launch(launch)
 after=load(checked(op['after']));need(after['checkpoint']['blue']==5565+op['selectedChildren'],'owner proof child count differs')
 inputs={str(p):h for p,h in switch.PINS.items()}
 inputs.update({str(p):h for p,h in m.PINS.items()})
 for item in load(switch.PLAN)['protectedInputs']:
  if Path(item['path'])!=V/'clock.json':inputs[item['path']]=item['sha256']
 x=(switch,driver,common,recovery,audit,candidate,launch,after)
 return {'m':m,'x':x,'switch':switch,'driver':driver,'common':common,'recovery':recovery,'audit':audit,
   'candidate':op['candidate'],'candidateValue':candidate,'sourceProvenance':tree,
   'nodeBinary':candidate['node'],'cliBinary':candidate['cli'],'initialOwnerRecovery':recovery_ref,
   'topology':ref(switch.TOP),'launch':launch,'observed':after,'protectedInputs':inputs,'protectedTrees':after['protected'],
   'launcher':ref(LEGACY),'runtime':None,'installedCapacity':None,'contextKind':'initial-owner-recovery',
   **{k:launch[k] for k in ('startupRequirements','stackSpec','stackReceipt')}}

def ordinary_current_context(item,depth=0):
 need(depth<64,'bounded authenticated context lineage required')
 value=load(checked(item))
 if value['schema']=='held5565-owner-recovery-operation-v1':
  c=base_context(item);c['contextRef']=item;return c
 kind=value.get('contextKind')
 need(value['schema']=='same-claim-current-runtime-context-v1'
      and kind in ('fee-only','protected-additions','same-profile-reopen','capacity'),
      'unknown runtime context; binary changes require a separately authenticated adapter')
 prior=current_context(value['predecessorContext'],depth+1)
 transition=load(checked(value['transition']));before=load(checked(transition['before']));after=load(checked(value['observedAfter']))
 need(transition['schema']=='same-claim-runtime-context-operation-v1' and transition['status']=='PASS'
      and transition['contextKind']==kind and transition['predecessorContext']==value['predecessorContext']
      and transition['after']==value['observedAfter'],'successor context lacks actual typed operation')
 stack=validate_stack_launch(after['launch'])
 need(value['startupRequirements']==transition['startupRequirements']==after['launch']['startupRequirements']==prior['startupRequirements']
      and value['stackSpec']==transition['stackSpec']==after['launch']['stackSpec']
      and value['stackReceipt']==transition['stackReceipt']==after['launch']['stackReceipt']
      and stack['candidate']==prior['candidate'],'runtime context lost its verified native startup lineage')
 if kind=='capacity':
  c=capacity_module(helper=transition['helper']).validate_context(value,prior,transition,before,after)
  need(isinstance(c,dict) and c['candidate']==prior['candidate'] and c['initialOwnerRecovery']==prior['initialOwnerRecovery']
       and c['candidateValue']==prior['candidateValue'] and c['sourceProvenance']==prior['sourceProvenance']
       and c['nodeBinary']==prior['nodeBinary'] and c['cliBinary']==prior['cliBinary']
       and c['observed']==after and c['launch']==after['launch']
       and c['installedCapacity']==value['installedCapacity'] and c['installedCapacity'] is not None,
       'capacity adapter returned an incomplete or unrelated runtime')
  checked(c['installedCapacity']);checked(c['topology']);checked(c['launcher']);checked(c['runtime'])
  c['contextRef']=item;c['contextKind']=kind
  c['x']=(*prior['x'][:5],c['candidateValue'],c['launch'],c['observed'])
  return c
 need(transition['helper']==ref(Path(__file__).resolve()),'unrecognized same-profile transition helper')
 plan=load(checked(transition['plan']));review=load(checked(transition['review']))
 expected_kind={'bind-replacement-keys':'protected-additions','reload-fees':'fee-only','reopen':'same-profile-reopen'}
 need(plan['schema']=='same-claim-runtime-context-plan-v1' and set(plan)==PLAN_KEYS
      and plan['context']==value['predecessorContext'] and expected_kind.get(plan['operation'])==kind
      and transition['operation']==plan['operation'],'runtime plan operation/predecessor differs')
 need(review['schema']=='same-claim-runtime-context-review-v1' and review['helper']==transition['helper']
      and review['plan']==transition['plan'] and review['sourceProvenance']==prior['sourceProvenance']
      and review['runtimeOperations']==0 and review['privateKeyContentsRecorded'] is False,
      'completed runtime transition lacks its immutable read-only review')
 reviewed=review['inputs']
 need(stable(reviewed['before'])==stable(before) and transition['sourceProvenance']==prior['sourceProvenance'],
      'runtime transition before-source differs from the reviewed native state')
 proof=load(checked(transition['nativeCohort']))
 need(proof=={'feeCohort':reviewed['nativeCohort'],'runtimeCohort':reviewed['nativeRuntimeCohort']},
      'runtime transition lost or substituted native cohort evidence')
 for item_ in plan['boundsEvidence']:checked(item_)
 need({k:before['checkpoint'][k] for k in ('block','blue','daa')}==plan['parent']
      and before['checkpoint']['blue']<plan['beforeBlue'] and before['checkpoint']['daa']<plan['beforeDaa'],
      'completed runtime operation exceeded its reviewed native boundary')
 need(all(transition[k]==0 for k in ('helperClockWrites','permitWrites','helperSignatures','helperSubmissions','blocksProduced','databaseCopies'))
      and transition['existingSourceBindingsRewritten'] is False and transition['publicReleaseQualified'] is False,
      'same-profile transition records an operation outside its scope')
 need(value['candidate']==prior['candidate'] and value['initialOwnerRecovery']==prior['initialOwnerRecovery']
      and value['nodeBinary']==prior['nodeBinary'] and value['cliBinary']==prior['cliBinary']
      and value['topology']==prior['topology'] and value['installedCapacity']==prior.get('installedCapacity')
      and all(value.get(k)==prior.get(k) for k in ('capacityPreparation','capacityHelper','contextOwner')),
      'same-profile context changed candidate, topology or installed capacity')
 compare_state(before,after)
 if kind=='protected-additions':
  additions=key_additions(plan['keyReceipt'],plan['keyPlan'],prior,before,check_private=False)
  need(reviewed['additions']==additions and reviewed['stage'] is None and reviewed['launchPlan'] is None
       and proof=={'feeCohort':None,'runtimeCohort':None},'key binding used a restart or cohort change')
  preserve(prior['protectedTrees'],before['protected'],declared_additions=additions)
  preserve(before['protected'],after['protected'])
  prior['m'].same_switched_processes(before['processes'],after['processes'])
  need([r['pendingTransactions'] for r in before['nodes']]==[r['pendingTransactions'] for r in after['nodes']],
       'key-context binding changed the held native pending bodies')
  need(value['authorizedAdditions']==transition['authorizedAdditions']==additions
       and value['authorizedReplacements']==transition['files']==[]
       and value['launcher']==prior['launcher'] and value['runtime']==prior['runtime']
       and after['launch']==prior['launch'],'key additions changed runtime or differ from receipt')
  expected_inputs=dict(prior['protectedInputs'])
  expected_inputs.update({path:row['sha256'] for path,row in additions.items()})
  expected_inputs[plan['keyReceipt']['path']]=plan['keyReceipt']['sha256']
 else:
  preserve(prior['protectedTrees'],before['protected'])
  need(value['authorizedAdditions']==transition['authorizedAdditions']==reviewed['additions']=={},
       'restart added undeclared keys')
  rows=value['authorizedReplacements'];need(rows==transition['files'],'restart replacements differ')
  spec=reviewed['launchPlan'];need(spec is not None,'restart lacks reviewed launch provenance')
  if kind=='fee-only':
   stage=load(checked(plan['feeStage']))
   need(stage==reviewed['stage'] and proof['feeCohort'] is not None
        and proof['feeCohort']['source']==before['checkpoint']
        and proof['feeCohort']['targetCalendar']['assignment']==stage['assignment'],
        'fee restart lacks the actual selected native assignment proof')
   for row in rows:
    staged=next(r for r in stage['files'] if r['node']==row['node'])
    need(row['target']==staged['target'] and row['proposed']==staged['proposed']
         and row['previousArchive']['sha256']==staged['previous']['sha256']
         and row['assignment']==stage['assignment'] and row['addedCount']==staged['addedCount'],
         'installed fee file differs from its selected native review')
   validate_replacements(before['protected'],after['protected'],rows)
  else:
   need(rows==[] and reviewed['stage'] is None and plan['feeStage'] is None,'same-profile reopen changed configuration')
   preserve(before['protected'],after['protected'])
  if plan['runtimeReview'] is not None:
   checked(plan['runtimeReview'])
   need(proof['runtimeCohort']==spec['nativeCohortProof']
        and proof['runtimeCohort']['source']==before['checkpoint'],'restart lacks the native runtime cohort proof')
  else:need(proof['runtimeCohort'] is None,'legacy restart invented a runtime cohort')
  need(value['launcher']==spec['launcher'] and value['runtime']==spec['runtimeRef']
       and after['launch']['launcherScript']==spec['launcher']['path']
       and after['launch']['launcherArgv']==spec['argv']
       and after['launch']['launcherEnvironment']==spec['environment']
       and after['launch']['nodeEnvironments']==spec['nodeEnvironments'],
       'actual launch differs from the reviewed native launch plan')
  expected_inputs=dict(prior['protectedInputs'])
  for r in rows:expected_inputs[r['target']]=r['installed']['sha256']
  need(not ({r['pid'] for r in before['processes']['nodes']}&{r['pid'] for r in after['processes']['nodes']}),'restart reused node PIDs')
 need(value['protectedInputs']==expected_inputs and value['protectedTrees']==after['protected'],'successor protected map differs from typed changes')
 need(value['launch']==transition['launch'] and load(checked(value['launch']))==after['launch'],'successor launch provenance differs')
 c=dict(prior,contextRef=item,contextKind=kind,observed=after,launch=after['launch'],protectedInputs=expected_inputs,
        protectedTrees=value['protectedTrees'],launcher=value['launcher'],runtime=value['runtime'],
        installedCapacity=value['installedCapacity'],
        **{k:value[k] for k in ('startupRequirements','stackSpec','stackReceipt')})
 checked(c['launcher'])
 if c['runtime']:checked(c['runtime'])
 c['x']=(*prior['x'][:5],c['candidateValue'],c['launch'],c['observed'])
 return c

def key_additions(item,plan_ref,c,before,*,check_private=True):
 keys=load(checked(item));plan=load(checked(plan_ref))
 need(keys['planSha256']==plan_ref['sha256'] and len(plan['newOwners'])==4,'replacement plan binding differs')
 need(keys['schema']=='same-claim-four-replacement-keys-v1' and keys['privateBytesRecorded'] is False
      and keys['source']==before['checkpoint'] and len(keys['retired'])==8,'replacement key receipt/source differs')
 need(keys['runtimeContext']==c['contextRef'],'replacement key receipt belongs to another runtime lineage')
 config=load(checked(keys['context']));topology=load(checked(c['topology']));argv=topology['node'][0]['argv']
 i=argv.index('--gc2-isolated-profile')
 need(config['schema']=='same-claim-cohort-config-v1' and config['runtimeContext']==c['contextRef']
      and config['cli']==c['cliBinary'] and config['paidProfileArgs']==topology['profile'][1:]
      and config['p2Profile']=={'path':argv[i+1],'sha256':argv[i+2]}
      and config.get('capacity')==c.get('installedCapacity'),
      'replacement operator config changed runtime, CLI, base profile or installed capacity')
 owners=keys['owners'];need([r['existingOwnerNumber'] for r in owners]==list(range(4)),'exact four replacement owners required')
 need(len({r['publicKeySha256'] for r in owners})==len({r['operatorId'] for r in owners})==4,'replacement public identities overlap')
 result={}
 for n,r in enumerate(owners,1):
  expected=plan['newOwners'][n-1];p=F/f'node-{n}/keys/same-claim-owner-{n-1}-replacement.seed'
  need(expected['replacementSeedProposedPath']==str(p) and r['replaces']==expected['replaces']
       and r['roles']==expected['roles'] and r['collateralSompi']==expected['collateralSompi'],
       'replacement key scope differs from the exact normal lifecycle plan')
  need(r['node']==n and r['seedPath']==str(p) and r['seedMode']=='0600' and r['seedBytes']==64
       and r['nativeKeygen'] is True and r['privateBytesRecorded'] is False,'replacement key metadata/path differs')
  need(re.fullmatch('[0-9a-f]{64}',r['seedSha256']) and len(bytes.fromhex(r['publicKeyHex']))==2592
       and hashlib.sha256(bytes.fromhex(r['publicKeyHex'])).hexdigest()==r['publicKeySha256'],'replacement public key/digest differs')
  need(r['generationCommand']==[c['cliBinary']['path'],'--network','devnet-1','--output','json','key','gen','--out',str(p)]
       and r['publicCommand']==[c['cliBinary']['path'],'--network','devnet-1','--output','json','key','pubkey','--key-file',str(p)],
       'replacement keys lack the exact native CLI provenance')
  need(p.name not in c['protectedTrees'][str(p.parent)],'replacement key overwrites an existing protected file')
  row={'bytes':64,'sha256':r['seedSha256']};need(before['protected'][str(p.parent)].get(p.name)==row,'observed replacement key digest differs')
  if check_private:
   checked({'path':str(p),'sha256':r['seedSha256']})
   need(stat.S_IMODE(p.stat().st_mode)==0o600 and p.stat().st_size==64,'replacement key mode/extent differs')
  result[str(p)]=row
 return result

def compare_state(before,after):
 for field in ('checkpoint','clock','clockSha256','origin','permitAbsent'):
  need(before[field]==after[field],'runtime transition changed '+field)
 need(len(before['nodes'])==len(after['nodes'])==4,'four native observations required')
 for left,right in zip(before['nodes'],after['nodes'],strict=True):
  for field in ('node','snapshot','profile','virtualDaa'):
   need(left[field]==right[field],'runtime transition changed native '+field)
  need(right['isSynced'] is True,'successor runtime is not fresh/synced')

def protected(c):
 for p,h in c['protectedInputs'].items():checked({'path':p,'sha256':h})
 c['m'].absent(V/'heartbeat-permit.json');c['m'].absent(V/'floor-parent')
 return {path:c['common'].inventory(path) for path in c['protectedTrees']}
def preserve(prior,current,replacements=None,declared_additions=None):
 replacements=replacements or {};declared_additions=declared_additions or {}
 need(set(prior)==set(current),'protected scope changed')
 additions={}
 for root,files in prior.items():
  actual=current[root]
  for name,row in files.items():
   path=str(Path(root)/name)
   if path in replacements:
    expected=replacements[path];need(actual.get(name)==expected,'reviewed config replacement differs')
   else:need(actual.get(name)==row,'retained key/journal/original record changed: '+path)
  extra=sorted(set(actual)-set(files))
  allowed={Path(path).name:row for path,row in declared_additions.items() if str(Path(path).parent)==root}
  if Path(root).name!='journal':
   need(set(extra)==set(allowed) and all(actual[name]==row for name,row in allowed.items()),
        'undeclared new files in immutable original scope: '+root)
  additions[root]=extra
 return additions
def validate_replacements(before,after,rows):
 need(len(rows)==4 and {r['node'] for r in rows}==set(range(1,5)),'four exact config replacements required')
 changes={}
 for r in rows:
  p=FEE_PATHS[r['node']];need(r['target']==str(p),'unreviewed config target')
  old=checked(r['previousArchive']);new=checked(r['proposed'])
  need(Path(r['installed']['path'])==p and r['installed']['sha256']==sha(new)
       and old.stat().st_size==before[str(p.parent)][p.name]['bytes']
       and sha(old)==before[str(p.parent)][p.name]['sha256'],'old config archive or installed immutable source does not match observation')
  validate_append(load(old),load(new),r['assignment'],r['addedCount'])
  changes[str(p)]={'bytes':new.stat().st_size,'sha256':sha(new)}
 return preserve(before,after,changes)
def retained_reservation_aliases(entries):
 """Only exact already-installed165+C1 groups may share the native alias.

 This is a structural prefix check, not native installation authority. The
 unchanged current_context reader authenticates every original install and
 intervening typed append before a new operation or historical replay uses it.
 """
 need(isinstance(entries,list),'native fee entries must remain a list')
 aliases=[v for v in entries if v.get('outpoint')=='gc2-reservation']
 if not aliases:return []
 g,_,_=install_module().modules();names=g.packet_names()
 need(len(names)==len(set(names))==165,'exact native165 reservation routes required')
 slots=list(dict.fromkeys(v.get('assignment') for v in aliases))
 need(1<=len(slots)<=16,'bounded original native GC2 reservation groups required')
 report=[]
 for slot in slots:
  need(isinstance(slot,str) and re.fullmatch('[0-9a-f]{128}',slot),'original reservation slot identity differs')
  rows=[v for v in entries if v.get('assignment')==slot]
  need(len(rows)==166 and all(set(v)=={'assignment','packet','outpoint'} for v in rows)
       and [v['packet'] for v in rows]==names+['gc2-panel-c1.packet']
       and all(v['outpoint']=='gc2-reservation' for v in rows[:165])
       and re.fullmatch('[0-9a-f]{128}:(0|[1-9][0-9]*)',rows[-1]['outpoint'])
       and int(rows[-1]['outpoint'].split(':')[1])<(1<<32),
       'shared fee alias is not an exact original165+C1 routing group')
  report.append({'slot':slot,'reservationRoutes':165,'ordinaryC1Outpoint':rows[-1]['outpoint']})
 return report

def validate_append(old,new,assignment,count):
 need(isinstance(old,dict) and isinstance(new,dict) and set(old)==set(new),'native fee file schema changed')
 need({k:v for k,v in old.items() if k!='entries'}=={k:v for k,v in new.items() if k!='entries'},'native fee header changed')
 need(isinstance(old.get('entries'),list) and new['entries'][:len(old['entries'])]==old['entries']
      and type(count) is int and len(new['entries'])==len(old['entries'])+count and count>0,
      'fee table is not the exact append-only extension')
 additions=new['entries'][len(old['entries']):]
 need(all(set(r)=={'assignment','packet','outpoint'} and r['assignment']==assignment
          and r['outpoint']!='gc2-reservation' for r in additions),
      'new fee authority differs from selected physical assignment')
 retained=retained_reservation_aliases(old['entries'])
 need(retained_reservation_aliases(new['entries'])==retained,'normal fee append changes original native reservation routes')
 if retained:
  need(all(re.fullmatch('[0-9a-f]{128}:(0|[1-9][0-9]*)',r['outpoint'])
       and int(r['outpoint'].split(':')[1])<(1<<32) for r in additions),'new TB1 fees must be exact physical outpoints')
 ids=[r['outpoint'] for r in new['entries'] if r['outpoint']!='gc2-reservation']
 names=[(r['assignment'],r['packet']) for r in new['entries']]
 need(len(set(ids))==len(ids) and len(set(names))==len(names),'fee input or duty slot reused')
 return additions

def process_set(c,launch=None):
 explicit=launch is not None;launch=launch or c['launch'];binary=checked(c['nodeBinary']);top=load(checked(c['topology']))
 stack=validate_stack_launch(launch)
 need(launch['startupRequirements']==c['startupRequirements'] and stack['candidate']==c['candidate'],
      'actual process launch lost reviewed startup requirements')
 script=Path(launch.get('launcherScript',str(LEGACY)))
 if c.get('installedCapacity') is not None:
  observed=capacity_module(c).verify_processes(c,launch)
 elif script==LEGACY:
  previous=c['observed']['processes'] if explicit else None
  restart_name=Path(launch['restartCheckpoint']['path']).name if explicit else None
  observed=c['driver'].verify_processes(launch,c['common'].fleet,top,previous,restart_name)
 else:
  need(script==FUTURE and stack['launcher']=={'path':str(FUTURE),'sha256':FUTURE_SHA}
       and stack['argv']==launch['launcherArgv'] and stack['environment']==launch['launcherEnvironment']
       and stack['cwd']==str(REPO),'unknown or unbound future launcher')
  checked({'path':str(FUTURE),'sha256':FUTURE_SHA})
  leader=c['driver'].process_record(launch['launcherPid'])
  need(leader['cwd']==str(REPO) and leader['argv']==launch['launcherArgv']
       and leader['environment']==launch['launcherEnvironment'],'future launcher command/cwd/environment differs')
  ids=c['common'].fleet.listeners();need(None not in ids and len(set(ids))==4,'four independent native listeners required')
  producer=load(F/'evidence/mac-devnet-short-court-rolling-three-source-producer-preflight.json')
  extras=[a for a in producer['argv'] if not a.startswith(('--palw-producer-class=','--palw-class-artifact='))]
  nodes=[]
  for n,pid in enumerate(ids,1):
   row=c['driver'].process_record(pid,binary);expected=[str(binary),*top['node'][n-1]['argv'],*(extras if n==1 else [])]
   need(row['ppid']==leader['pid'] and row['cwd']==str(REPO) and row['argv']==expected,'future node ownership/argv/cwd differs')
   need(row['environment']==launch['nodeEnvironments'][str(n)],'future native environment differs')
   row.update(node=n,port=38119+n,mappedExecutable=str(binary),binarySha256=c['nodeBinary']['sha256']);nodes.append(row)
  observed={'launcher':leader,'nodes':nodes}
 if not explicit:
  c['m'].same_switched_processes(c['observed']['processes'],observed)
 return observed

def paced_controller(c):
 if c.get('installedCapacity') is not None:
  value=capacity_module(c).paced_controller(c);checked(value['controller']);return value
 path=F/'pace_to.py';checked({'path':str(path),'sha256':c['m'].PINS[path]})
 return {'controller':ref(path),'arguments':[]}

def runtime_env(c):
 env=dict(c['observed']['processes']['launcher']['environment'])
 env['PYTHONDONTWRITEBYTECODE']='1'
 env['PYTHONPATH']=os.pathsep.join(map(str,(c['switch'].BASE,LIVE/'r13-operations',LIVE/'r12-operations',
             REPO/'scripts/drills',F,ROOT/'mac-devnet-final-calendar',LIVE.parent)))
 env['MISAKA_LOCAL_DEVNET_NODES']=c['topology']['path']
 return env

def capture(c,*,launch=None,require_synced=False):
 explicit=launch is not None;launch=launch or c['launch'];processes=process_set(c,launch if explicit else None);guarded=protected(c)
 audit=c['audit'];profile=c['observed']['nodes'][0]['profile']
 expected_identity=[c['observed']['checkpoint'][k] for k in ('genesis','params','schedule')]
 initial=load(checked(load(checked(c['initialOwnerRecovery']))['after']))['checkpoint']['block']
 def one(n):
  with closing(audit.WsRpc(port=38119+n,timeout=90)) as peer:
   dag=audit.request(peer,'getBlockDagInfo');info=audit.request(peer,'getInfo');status=audit.request(peer,'getPalwNodeStatus')
   need(status['pruningImportStable'] and status['importSessionAvailable'] and status['importSessionPhase'] in ('idle','legacy-stable'),'native import not stable')
   need([status[k] for k in ('genesisHash','consensusParamsId','consensusScheduleId')]==expected_identity,'fee-only restart cannot change params/schedule/genesis')
   peers=audit.request(peer,'getConnectedPeerInfo')['peerInfo']
   need(peers and all(p['address']['ip']=='127.0.0.1' and not p['is_ibd_peer'] for p in peers),'external/disconnected/IBD peer')
   snap=c['common'].snapshot(peer,dag['sink'],[])
   p=audit.request(peer,'getPalwFenceSchedule',{'view':'isolated-gc2-profile-v1','key':''})
   need(p['available'] and p['found'] and json.loads(p['viewJson'])==profile,'fee-only restart cannot adopt a profile')
   old=audit.request(peer,'getBlock',{'hash':initial,'includeTransactions':False})['block']
   need(old['verboseData']['isChainBlock'],'initial owner-recovery proof left selected ancestry')
   pool=audit.request(peer,'getMempoolEntries',{'includeOrphanPool':True,'filterTransactionPool':False})['mempoolEntries']
   txs=sorted([c['switch'].tx_core(e['transaction']) for e in pool],key=lambda t:t['id'])
   if require_synced:need(info['isSynced'],'reopened native node is not synced')
   if not info['isSynced']:
    metrics=audit.request(peer,'getMetrics',{'processMetrics':False,'connectionMetrics':False,'bandwidthMetrics':False,
       'consensusMetrics':False,'storageMetrics':False,'customMetrics':False})
    header=audit.request(peer,'getBlock',{'hash':dag['sink'],'includeTransactions':False})['block']['header']
    need(metrics['serverTime']-header['timestamp']>=7920000,'unsynced reason is not retained historical freshness expiry')
   need(audit.request(peer,'getBlockDagInfo')==dag,'selected source drift during capture')
   return {'node':n,'peerId':info['p2pId'],'isSynced':info['isSynced'],'snapshot':snap,'profile':profile,
           'virtualDaa':dag['virtualDaaScore'],'pendingTransactions':txs}
 with ThreadPoolExecutor(max_workers=4) as pool:rows=list(pool.map(one,range(1,5)))
 need(len({r['peerId'] for r in rows})==4,'four distinct peer identities required')
 for name in ('snapshot','profile','virtualDaa','pendingTransactions'):
  need(all(r[name]==rows[0][name] for r in rows),'four-node '+name+' differs')
 need(process_set(c,launch if explicit else None)==processes and protected(c)==guarded,'runtime/process/files changed during capture')
 need(ref(V/'origin.json')==c['observed']['origin'],'clock origin changed')
 return {'checkpoint':rows[0]['snapshot']['checkpoint'],'nodes':rows,'processes':processes,'launch':launch,
   'protected':guarded,'clock':load(V/'clock.json'),'clockSha256':sha(V/'clock.json'),'origin':ref(V/'origin.json'),'permitAbsent':True}

def stage_inputs(stage_ref,before):
 stage=load(checked(stage_ref));need(stage['schema']=='same-claim-cohort-worker-stage-v1','exact staged worker fees required')
 need(stage['source']==before['checkpoint'] and before['checkpoint']['blue']<stage['firstPreparationBlue']
      and stage['firstPreparationBlue']==stage['restartDeadlineExclusiveBlue'],'fee reload missed its actual selected boundary')
 need(stage['maximumFeePerPacketSompi']==700000 and stage['maximumFeeAll61Sompi']==42700000
      and stage['retainedKeysChanged']==stage['runtimeFilesChanged']==0 and stage['requiresAllFourWorkerRestart'],'fee scope differs')
 checked(stage['fundingReceipt']);need(stage['assignmentMode'] in ('current','selected-successor'),'explicit current/successor authority required')
 provenance=stage['cohortProvenance'];current=provenance['currentCalendar'];target=provenance['targetCalendar']
 need(provenance['mode']==stage['assignmentMode'] and target['epoch']==stage['generation']
      and target['assignment']==stage['assignment'] and target['authority']==stage['authority'],'target cohort provenance differs')
 if stage['assignmentMode']=='selected-successor':
  need(target['epoch']==current['epoch']+1 and provenance['noBlueDaaConversionAssumed'] is True,'successor is not the actual next native cohort')
  need(provenance['authoritySource'] in ('selected-HCR-edge','native-HCR-certificate-preview'),'successor authority lacks native HCR evidence')
  if provenance['authoritySource']=='native-HCR-certificate-preview':
   need(provenance['nativeHcrPreview'] is not None and provenance['certificate'] is not None,'native HCR preview lacks retained certificate')
  if provenance.get('certificate'):checked(provenance['certificate'])
 else:need(target==current,'current assignment changed')
 need(len(stage['files'])==4 and {r['node'] for r in stage['files']}==set(range(1,5)),'exact four fee files required')
 count=0;new_points=[];old_points=[]
 for row in stage['files']:
  p=FEE_PATHS[row['node']];need(row['target']==str(p) and row['previous']['path']==str(p),'unreviewed live fee path')
  old=checked(row['previous']);new=checked(row['proposed'])
  need(new.is_relative_to(EV) and new.stat().st_size<=1048576,'staged native fee file outside EV or size limit')
  need(before['protected'][str(p.parent)][p.name]=={'bytes':old.stat().st_size,'sha256':sha(old)},'live fee file changed since source capture')
  additions=validate_append(load(old),load(new),stage['assignment'],row['addedCount'])
  new_points.extend(r['outpoint'] for r in additions);old_points.extend(r['outpoint'] for r in load(old)['entries']);count+=len(additions)
 coins=stage['ordinaryInputs'];coin_points=[v['outpoint']['transactionId']+':'+str(v['outpoint']['index']) for v in coins]
 need(count==len(new_points)==len(set(new_points))==61 and set(new_points)==set(coin_points) and len(coins)==61
      and not set(new_points)&set(old_points),'61 distinct new ordinary fee inputs required')
 need(all(not v['utxoEntry']['isCoinbase'] and v['utxoEntry']['amount']>1400000 for v in coins),'native ordinary fee amount/class differs')
 return stage

def verify_fee_coins(c,stage):
 addresses=sorted({x['address'] for x in stage['ordinaryInputs']});wanted=stage['ordinaryInputs'];audit=c['audit']
 for n in range(1,5):
  with closing(audit.WsRpc(port=38119+n,timeout=90)) as peer:
   dag=audit.request(peer,'getBlockDagInfo');need(dag['sink']==stage['source']['block'],'fee source moved')
   coins=audit.request(peer,'getUtxosByAddresses',{'addresses':addresses})['entries']
   need(all(x in coins for x in wanted),'a staged fee is no longer an exact unspent owner-controlled coin')
   need(audit.request(peer,'getBlockDagInfo')==dag,'fee source drift')

def stable(snapshot):
 value=copy.deepcopy(snapshot)
 for row in value['nodes']:row.pop('isSynced',None)
 return value


PLAN_KEYS={'schema','operation','context','parent','operationDirectory','keyReceipt','keyPlan',
           'feeStage','runtimeReview','boundsEvidence','beforeBlue','beforeDaa','maxReopenSeconds'}
def validate_plan(p):
 need(set(p)==PLAN_KEYS and p['schema']=='same-claim-runtime-context-plan-v1','exact runtime context plan required')
 need(p['operation'] in ('bind-replacement-keys','reload-fees','reopen'),'unknown runtime operation')
 need(set(p['parent'])=={'block','blue','daa'} and re.fullmatch('[0-9a-f]{128}',p['parent']['block'])
      and all(type(p['parent'][k]) is int and p['parent'][k]>=0 for k in ('blue','daa')),'exact current parent required')
 need(type(p['beforeBlue']) is int and p['parent']['blue']<p['beforeBlue']
      and type(p['beforeDaa']) is int and p['parent']['daa']<p['beforeDaa'],'exclusive native restart bounds required')
 need(type(p['maxReopenSeconds']) is int and 30<=p['maxReopenSeconds']<=600,'bounded native reopen wait required')
 out=Path(p['operationDirectory']);need(out.is_absolute() and out.parent.resolve(strict=True)==EV and not out.exists(),'new direct EV operation directory required')
 need(p['boundsEvidence'] and isinstance(p['boundsEvidence'],list),'actual native boundary evidence required')
 if p['operation']=='bind-replacement-keys':
  need(p['keyReceipt'] is not None and p['keyPlan'] is not None and p['feeStage'] is None and p['runtimeReview'] is None,'exact four-key bind scope required')
 else:
  need(p['keyReceipt'] is None and p['keyPlan'] is None,'restart cannot also introduce keys')
  need((p['feeStage'] is not None)==(p['operation']=='reload-fees'),'fee stage/reopen scope differs')
 return p

def cohort_context(c,item):
 helper=checked(item['preparationHelper']);need(helper==EV/'same_claim_cohorts.py','unknown native cohort preparation helper')
 context=checked(item['context']);sys.path.insert(0,str(EV))
 module_=import_path('runtime_native_cohort_review',helper);ctx=module_.CohortContext(context)
 need(ref(ctx.cli)==c['cliBinary'],'cohort proof uses another CLI')
 topology=load(checked(c['topology']));args=topology['node'][0]['argv'];i=args.index('--gc2-isolated-profile')
 need(ctx.c['paidProfileArgs']==topology['profile'][1:] and ctx.c['p2Profile']=={'path':args[i+1],'sha256':args[i+2]}
      and (ref(ctx.capacity) if ctx.capacity is not None else None)==c.get('installedCapacity'),
      'fee-only cohort proof changes base profile/capacity')
 return module_,ctx

def native_cohort_proof(c,item,before,*,stage=False):
 module_,ctx=cohort_context(c,item)
 with ctx.peers() as peers:
  snap,rows=ctx.snapshot(peers,True);head=snap['fleet']['checkpoint'];current=snap['calendar']
  need(head==before['checkpoint'],'native cohort proof changed selected source')
  target=current;provenance={'mode':'current','currentCalendar':current,'targetCalendar':current}
  if stage and item['assignmentMode']=='selected-successor':
   target,provenance=module_.successor_calendar(ctx,peers,rows,head,current)
  routes=module_.holder_routes(ctx,rows,target)
  canonical=lambda value:json.loads(json.dumps(value))
  if stage:
   need(canonical(provenance)==item['cohortProvenance'] and canonical(routes)==item['holderRoutes'],
        'staged fee cohort/proposal/HCR/route provenance differs from actual native state')
   for r in item['files']:
    old=load(checked(r['previous']));new=load(checked(r['proposed']))
    names=module_.packet_names(target,routes[r['node']]['seat'],r['node'])
    need([x['packet'] for x in new['entries'][len(old['entries']):]]==names,'staged worker packet selection differs')
  else:
   need(item['source']==head and item['generation']==current['epoch'] and item['assignment']==current['assignment']
        and item['authority']==current['authority'],'runtime review does not match actual current native cohort')
  need(all(peer.call('getBlockDagInfo')['sink']==head['block'] for peer in peers),'cohort source drift')
 return {'source':head,'currentCalendar':current,'targetCalendar':target,'provenance':canonical(provenance),
         'holderRoutes':canonical(routes),'preparationHelper':item['preparationHelper'],'context':item['context']}

def future_node_environments(env,runtime):
 nodes={}
 for n in range(1,5):
  value=dict(env)
  for key in ('MISAKA_HEARTBEAT_MAD2_PACKET','MISAKA_T12_HEARTBEAT_MAD2_PACKET','MISAKA_MOE3_SOURCE_REQUEST',
              'MISAKA_T12_MOE3_SOURCE_REQUEST','MISAKA_PAID_EXEC_DRAFT_INBOX'):
   value.pop(key,None)
  value.update(KASPA_TEST_CLOCK_ISOLATED='1',MISAKA_PAID_DEVNET_CLOCK=str(V/'clock.json'),
    MISAKA_PAID_DEVNET_CLOCK_FROM_MS=(V/'origin.json').read_text().strip(),
    MISAKA_PRIVATE_HEARTBEAT_PERMIT=str(V/'heartbeat-permit.json'),MISAKA_PRIVATE_HEARTBEAT_NONCE_DIR=str(V/'nonce'))
  value.pop('MISAKA_PRIVATE_FLOOR_PARENT',None)
  if n==1:
   value.update(MISAKA_PRIVATE_FLOOR_PARENT=str(V/'floor-parent'),MISAKA_PAID_EXEC_DRAFT_INBOX=runtime['sharedExecInbox'],
     MISAKA_MOE3_SOURCE_REQUEST=str(F/'paid-workers-6/producer-requests'),MISAKA_HEARTBEAT_MAD2_PACKET=runtime['heartbeatPacket'])
  nodes[str(n)]=value
 return nodes

def launch_plan(c,before,p,plan_ref,stage,cohort):
 checkpoint='rdc-runtime-'+plan_ref['sha256'][:24]+'.json';need(not (F/checkpoint).exists(),'restart checkpoint already exists')
 env=dict(before['processes']['launcher']['environment']);env['MISAKA_ISOLATED_RESTART_CHECKPOINT']=checkpoint
 current=cohort['currentCalendar'] if cohort else None
 if p['runtimeReview'] is None:
  need(Path(c['launcher']['path'])==LEGACY and c['launch']['cohort']==5,'future cohort restart requires its native runtime review')
  if current:need(current['epoch']==5,'legacy launcher cannot be reopened as a new cohort')
  return {'launcher':ref(LEGACY),'argv':before['processes']['launcher']['argv'],'environment':env,
          'runtimeValue':None,'runtimeRef':None,'generation':5,'checkpointName':checkpoint,'nodeEnvironments':None,'nativeCohortProof':None}
 runtime=load(checked(p['runtimeReview']))
 need(runtime['schema']=='same-claim-future-cohort-runtime-v1' and runtime['generation']>=6
      and runtime['nodeBinary']==c['nodeBinary'] and runtime['nodes']==c['topology'],'future same-profile runtime binding differs')
 actual=native_cohort_proof(c,runtime,before)
 if current:need(current==actual['currentCalendar'],'stage/runtime current calendar differs')
 current=actual['currentCalendar']
 need(runtime['feePlans']==[ref(FEE_PATHS[n]) for n in range(1,5)],'future runtime fee inputs differ')
 for item in runtime['routeFiles']:checked(item)
 packet=Path(runtime['heartbeatPacket']);inbox=Path(runtime['sharedExecInbox'])
 need(packet.parent==inbox.parent and packet.parent.is_relative_to(EV)
      and packet.parent.resolve(strict=True)==packet.parent,'future runtime paths outside canonical EV scope')
 c['m'].absent(packet);need(inbox.is_dir() and not inbox.is_symlink() and not list(inbox.iterdir()),'future inbox must be fresh and empty')
 planned=copy.deepcopy(runtime);planned['derivedFromNativeRuntimeReview']=p['runtimeReview']
 planned['restartDeadlineExclusiveBlue']=min(p['beforeBlue'],stage['restartDeadlineExclusiveBlue'] if stage else p['beforeBlue'])
 if stage:
  planned['feePlans']=[{'path':r['target'],'sha256':r['proposed']['sha256']} for r in sorted(stage['files'],key=lambda r:r['node'])]
  planned['feeInstallStage']=p['feeStage']
 runtime_path=Path(p['operationDirectory'])/'launch-runtime.json'
 runtime_ref={'path':str(runtime_path),'sha256':hashlib.sha256((json.dumps(planned,indent=2,sort_keys=True)+'\n').encode()).hexdigest()}
 checked({'path':str(FUTURE),'sha256':FUTURE_SHA})
 env.update(PALW_TEST_COHORT=str(current['epoch']),MISAKA_ISOLATED_RUN_ROOT=str(F),MISAKA_LOCAL_DEVNET_NODES=c['topology']['path'])
 for key in ('MISAKA_ISOLATED_RESTART_EVIDENCE','MISAKA_ISOLATED_RESTART_JOURNALS'):env.pop(key,None)
 argv=[before['processes']['launcher']['argv'][0],'-Bu',str(FUTURE),str(runtime_path),runtime_ref['sha256'],checkpoint]
 spec={'launcher':ref(FUTURE),'argv':argv,'environment':env,'runtimeValue':planned,'runtimeRef':runtime_ref,
         'generation':current['epoch'],'checkpointName':checkpoint,'nodeEnvironments':future_node_environments(env,planned),
         'nativeCohortProof':actual}
 return capacity_module(c).transform_launch_spec(c,before,spec) if c.get('installedCapacity') is not None else spec

def review_inputs(c,p,plan_ref):
 for item in p['boundsEvidence']:checked(item)
 before=capture(c,require_synced=(p['operation']=='bind-replacement-keys'))
 need({k:before['checkpoint'][k] for k in ('block','blue','daa')}==p['parent'],'runtime plan current source differs')
 need(before['checkpoint']['blue']<p['beforeBlue'] and before['checkpoint']['daa']<p['beforeDaa'],'runtime plan missed an exclusive native bound')
 if p['operation']!='bind-replacement-keys':
  need(before['nodes'][0]['pendingTransactions']==[],'hold and accept/review the existing mempool before a runtime restart')
 additions={};stage=None;cohort=None;launch=None
 if p['operation']=='bind-replacement-keys':
  additions=key_additions(p['keyReceipt'],p['keyPlan'],c,before)
  preserve(c['protectedTrees'],before['protected'],declared_additions=additions)
 else:
  preserve(c['protectedTrees'],before['protected'])
  if p['feeStage'] is not None:
   stage=stage_inputs(p['feeStage'],before);cohort=native_cohort_proof(c,stage,before,stage=True);verify_fee_coins(c,stage)
  launch=launch_plan(c,before,p,plan_ref,stage,cohort)
 return {'before':before,'additions':additions,'stage':stage,'nativeCohort':cohort,
         'nativeRuntimeCohort':launch['nativeCohortProof'] if launch else None,'launchPlan':launch}

def install_fees(c,stage,out):
 rows=[]
 for r in sorted(stage['files'],key=lambda x:x['node']):
  source=checked(r['previous']);proposed=checked(r['proposed']);raw=proposed.read_bytes()
  archive=save_bytes(out/f"node-{r['node']}-previous-common-fees.json",source.read_bytes())
  Path(archive['path']).chmod(0o444)
  need(source.parent.resolve(strict=True)==source.parent and stat.S_IMODE(source.stat().st_mode)&0o022==0,
       'fee destination directory/permissions changed')
  fd,name=tempfile.mkstemp(prefix='.same-claim-fee-',dir=source.parent);temp=Path(name)
  try:
   with os.fdopen(fd,'wb') as stream:
    os.fchmod(stream.fileno(),stat.S_IMODE(source.stat().st_mode));stream.write(raw);stream.flush();os.fsync(stream.fileno())
   need(sha(source)==r['previous']['sha256'] and sha(temp)==r['proposed']['sha256'],'fee replacement changed before atomic installation')
   os.replace(temp,source)
   directory=os.open(source.parent,os.O_RDONLY)
   try:os.fsync(directory)
   finally:os.close(directory)
  finally:
   if temp.exists():temp.unlink()
  rows.append({'node':r['node'],'target':str(source),'previousArchive':archive,'proposed':r['proposed'],
               'installed':ref(source),'assignment':stage['assignment'],'addedCount':r['addedCount']})
 return rows

def save_context(c,p,plan_ref,review_ref,reviewed,before,after,files,additions,launch_ref,spec,out):
 kind={'bind-replacement-keys':'protected-additions','reload-fees':'fee-only','reopen':'same-profile-reopen'}[p['operation']]
 inputs=dict(c['protectedInputs'])
 for r in files:inputs[r['target']]=r['installed']['sha256']
 inputs.update({path:row['sha256'] for path,row in additions.items()})
 if p['keyReceipt']:inputs[p['keyReceipt']['path']]=p['keyReceipt']['sha256']
 after_ref=save(out/'after.json',after)
 cohort_ref=save(out/'native-cohort.json',{'feeCohort':reviewed['nativeCohort'],'runtimeCohort':reviewed['nativeRuntimeCohort']})
 transition=save(out/'operation.json',{'schema':'same-claim-runtime-context-operation-v1','status':'PASS','contextKind':kind,
   'helper':ref(Path(__file__).resolve()),'plan':plan_ref,'review':review_ref,'nativeCohort':cohort_ref,
   'operation':p['operation'],'predecessorContext':p['context'],
   'before':ref(out/'before.json'),'after':after_ref,'launch':launch_ref,'files':files,'authorizedAdditions':additions,
   **{k:after['launch'][k] for k in ('startupRequirements','stackSpec','stackReceipt')},
   'sourceProvenance':c['sourceProvenance'],'pendingNeedsSeparateReview':after['nodes'][0]['pendingTransactions'],
   'helperClockWrites':0,'permitWrites':0,'helperSignatures':0,'helperSubmissions':0,'blocksProduced':0,'databaseCopies':0,
   'existingSourceBindingsRewritten':False,'publicReleaseQualified':False})
 context=save(out/'current-context.json',{'schema':'same-claim-current-runtime-context-v1','contextKind':kind,
   'predecessorContext':p['context'],'transition':transition,'candidate':c['candidate'],'initialOwnerRecovery':c['initialOwnerRecovery'],
   'nodeBinary':c['nodeBinary'],'cliBinary':c['cliBinary'],'topology':c['topology'],'launch':launch_ref,'observedAfter':after_ref,
   **{k:after['launch'][k] for k in ('startupRequirements','stackSpec','stackReceipt')},
   'protectedInputs':inputs,'protectedTrees':after['protected'],'authorizedReplacements':files,'authorizedAdditions':additions,
   'launcher':c['launcher'] if spec is None else spec['launcher'],'runtime':c['runtime'] if spec is None else spec['runtimeRef'],
   'installedCapacity':c.get('installedCapacity'),
   **({k:c[k] for k in ('capacityPreparation','capacityHelper','contextOwner')} if c.get('installedCapacity') is not None else {})})
 return transition,context

def pure_tests():
 old={'genesis':'g','maximum_fee_sompi':700000,'entries':[{'assignment':'old','packet':'p','outpoint':'o'}]}
 new=copy.deepcopy(old);new['entries'].append({'assignment':'new','packet':'n','outpoint':'q'})
 validate_append(old,new,'new',1)
 for bad in [dict(new,maximum_fee_sompi=700001),dict(new,entries=[new['entries'][1],new['entries'][0]]),
             dict(new,entries=[*old['entries'],dict(new['entries'][1],outpoint='o')])]:
  try:validate_append(old,bad,'new',1)
  except RuntimeError:pass
  else:raise AssertionError('unsafe fee append accepted')
 previous={'/x/keys':{'old':{'bytes':32,'sha256':'a'}},'/x/journal':{'old':{'bytes':1,'sha256':'b'}}}
 observed=copy.deepcopy(previous);observed['/x/keys']['new']={'bytes':64,'sha256':'c'};observed['/x/journal']['new']={'bytes':2,'sha256':'d'}
 preserve(previous,observed,declared_additions={'/x/keys/new':{'bytes':64,'sha256':'c'}})
 for declared in ({},{'/x/keys/new':{'bytes':64,'sha256':'wrong'}}):
  try:preserve(previous,observed,declared_additions=declared)
  except RuntimeError:pass
  else:raise AssertionError('unbound key addition accepted')
 bad=copy.deepcopy(observed);bad['/x/keys']['old']['sha256']='changed'
 try:preserve(previous,bad,declared_additions={'/x/keys/new':{'bytes':64,'sha256':'c'}})
 except RuntimeError:pass
 else:raise AssertionError('old key mutation accepted')

def ordinary_main():
 parser=argparse.ArgumentParser(description=__doc__);parser.add_argument('mode',choices=('self-test','review','execute'))
 parser.add_argument('--plan',type=Path);parser.add_argument('--plan-sha256');parser.add_argument('--review',type=Path)
 parser.add_argument('--review-sha256');parser.add_argument('--out',type=Path);a=parser.parse_args();os.umask(0o077)
 need(__debug__ and sys.version_info>=(3,11) and sys.platform=='darwin','unoptimized Python3.11+ on the authorized Mac required')
 pure_tests()
 if a.mode=='self-test':print(json.dumps({'guardTests':'PASS','runtimeOperations':0}));return
 need(a.plan is not None and a.plan_sha256 and a.out is not None,'exact public plan and new evidence output required')
 plan_ref={'path':str(a.plan),'sha256':a.plan_sha256};p=validate_plan(load(checked(plan_ref)));c=current_context(p['context'])
 with ExitStack() as stack:
  for path in (REPO/'target/.palw-native-validation.lock',LIVE/'r13-operations/fleet.lock'):
   lock=stack.enter_context(path.open('r'));fcntl.flock(lock,fcntl.LOCK_EX|fcntl.LOCK_NB)
  c['driver'].disk_guard(FLOOR);c['driver'].scan_operators(c['recovery'])
  inputs=review_inputs(c,p,plan_ref)
  if a.mode=='review':
   need(a.out!=Path(p['operationDirectory']),'review output must differ from prospective operation directory')
   newdir(a.out);value=save(a.out/'review.json',{'schema':'same-claim-runtime-context-review-v1',
     'helper':ref(Path(__file__).resolve()),'plan':plan_ref,'inputs':inputs,'sourceProvenance':c['sourceProvenance'],
     'runtimeOperations':0,'privateKeyContentsRecorded':False})
   print(json.dumps({'review':value,'runtimeOperations':0}));return
  need(a.out==Path(p['operationDirectory']) and a.review is not None and a.review_sha256,'exact reviewed operation destination required')
  review_ref={'path':str(a.review),'sha256':a.review_sha256};review=load(checked(review_ref))
  need(review['schema']=='same-claim-runtime-context-review-v1' and review['helper']==ref(Path(__file__).resolve())
       and review['plan']==plan_ref and review['sourceProvenance']==c['sourceProvenance'],'runtime review identity differs')
  compared=copy.deepcopy(inputs);prior_inputs=copy.deepcopy(review['inputs'])
  compared['before']=stable(compared['before']);prior_inputs['before']=stable(prior_inputs['before'])
  need(compared==prior_inputs,'selected source, native provenance, process, files or launch plan changed since review')
  newdir(a.out);before=inputs['before'];save(a.out/'before.json',before);phase='prepared';child=None;files=[]
  save(a.out/'intent.json',{'review':review_ref,'plan':plan_ref,'operation':p['operation'],'helperClockWrites':0,'blocksProduced':0})
  try:
   if p['operation']=='bind-replacement-keys':
    phase='binding-existing-native-key-receipt';after=capture(c,require_synced=True);compare_state(before,after)
    preserve(before['protected'],after['protected']);c['m'].same_switched_processes(before['processes'],after['processes'])
    need([r['pendingTransactions'] for r in before['nodes']]==[r['pendingTransactions'] for r in after['nodes']],
         'key-context bind observed different pending bodies')
    launch_ref=save(a.out/'launch.json',c['launch'])
    transition,context=save_context(c,p,plan_ref,review_ref,inputs,before,after,[],inputs['additions'],launch_ref,None,a.out)
   else:
    spec=inputs['launchPlan'];phase='stopping-authenticated-launcher'
    need(process_set(c)==before['processes'],'process identity changed before stop')
    c['m'].absent(V/'heartbeat-permit.json');c['m'].absent(V/'floor-parent')
    os.kill(before['processes']['launcher']['pid'],signal.SIGTERM)
    stopped=c['driver'].stopped(before['processes'],c['common'].fleet,load(checked(c['topology'])),c['recovery'],c['common'])
    save(a.out/'stopped.json',stopped);stopped_files=protected(c);preserve(before['protected'],stopped_files)
    need(sha(V/'clock.json')==before['clockSha256'] and ref(V/'origin.json')==before['origin'],'retained clock changed while stopping')
    save(a.out/'stopped-protected.json',stopped_files)
    phase='installing-reviewed-fee-append'
    if inputs['stage']:files=install_fees(c,inputs['stage'],a.out)
    expected_inputs=dict(c['protectedInputs'])
    for r in files:expected_inputs[r['target']]=r['installed']['sha256']
    reopened=dict(c,protectedInputs=expected_inputs,observed=before,launcher=spec['launcher'],
                  runtime=spec['runtimeRef'] if spec['runtimeRef'] is not None else c['runtime'])
    current_files=protected(reopened)
    if files:validate_replacements(before['protected'],current_files,files)
    else:preserve(before['protected'],current_files)
    restart=save(F/spec['checkpointName'],{'checkpoint':before['checkpoint']})
    if spec['runtimeValue'] is not None:
     made=save(Path(spec['runtimeRef']['path']),spec['runtimeValue']);need(made==spec['runtimeRef'],'planned runtime serialization differs')
    phase='starting-same-profile-native-fleet'
    stack_call=stack_launch(reopened,spec,a.out)
    save(a.out/'starting.json',{'launcher':spec['launcher'],'argv':spec['argv'],'environment':spec['environment'],
         'checkpoint':restart,'runtime':spec['runtimeRef'],'files':files,
         'startupRequirements':stack_call['startupRequirements'],'stackSpec':stack_call['spec'],
         'stackTransportArgv':stack_call['argv'],'stackReceiptPath':stack_call['receiptPath']})
    with (a.out/'launcher.log').open('xb') as log:
     child=subprocess.Popen(stack_call['argv'],cwd=stack_call['cwd'],env=stack_call['environment'],stdin=subprocess.DEVNULL,
        stdout=log,stderr=subprocess.STDOUT,start_new_session=True)
    launch={'launcherPid':child.pid,'node':c['nodeBinary']['path'],'nodeSha256':c['nodeBinary']['sha256'],
       'cli':c['cliBinary']['path'],'cliSha256':c['cliBinary']['sha256'],'sourceCommit':c['candidateValue']['commit'],
       'cohort':spec['generation'],'sourceProducer':True,'checkpoint':before['checkpoint'],'launcherScript':spec['launcher']['path'],
       'launcherArgv':spec['argv'],'launcherEnvironment':spec['environment'],'nodeEnvironments':spec['nodeEnvironments'],
       'priorContext':p['context'],'restartCheckpoint':restart}
    attach_stack_launch(launch,stack_call,child);validate_stack_launch(launch)
    reopened.update({k:launch[k] for k in ('startupRequirements','stackSpec','stackReceipt')})
    launch_ref=save(a.out/'launch.json',launch);deadline=time.monotonic()+p['maxReopenSeconds'];phase='awaiting-four-native-peers'
    while True:
     need(child.poll() is None,'new launcher exited');need(time.monotonic()<deadline,'four native same-profile reopen timed out')
     ids=c['common'].fleet.listeners()
     if None not in ids and len(set(ids))==4:
      try:
       if all(c['common'].rpc(port,'getInfo')['isSynced'] and c['common'].dag(port)['sink']==before['checkpoint']['block']
              for port in range(38120,38124)):break
      except (OSError,RuntimeError,ConnectionError):pass
     time.sleep(.5)
    phase='proving-unchanged-native-state';after=capture(reopened,launch=launch,require_synced=True);compare_state(before,after)
    if files:validate_replacements(before['protected'],after['protected'],files)
    else:preserve(before['protected'],after['protected'])
    need(not ({r['pid'] for r in before['processes']['nodes']}&{r['pid'] for r in after['processes']['nodes']}),'new native processes reused old PIDs')
    transition,context=save_context(c,p,plan_ref,review_ref,inputs,before,after,files,{},launch_ref,spec,a.out)
   print(json.dumps({'operation':transition,'currentContext':context,'checkpoint':after['checkpoint'],
      'pendingNeedsSeparateReview':[t['id'] for t in after['nodes'][0]['pendingTransactions']],'blocksProduced':0}),flush=True)
  except BaseException as error:
   save(a.out/'failure.json',{'phase':phase,'errorType':type(error).__name__,'error':str(error),
      'newLauncherPid':None if child is None else child.pid,'installedFiles':files,'automaticRollback':False,'automaticRetry':False,
      'helperClockWrites':0,'blocksProduced':0,'privateKeyContentsRecorded':False})
   raise

LEGACY_OWNER=EV/'restart_same_claim_cohort_locks_v6.py'
LEGACY_OWNER_SHA='522fa73e3ef744c0b398ba0700958f5847a850ffb2bdb674840a535a5f7cfc86'
INSTALL=EV/'native_gc2_runtime_install_v1.py';INSTALL_SHA='8597a76c7f50a39ce459d8aaa0ad981972516d9c90810dd0a01ce0bb5abaefa6'
COMPLETION=EV/'complete_owner_recovery_observation_v1.py'
COMPLETION_SHA='69f3ae42ddf88cdaa4722ff40944717b7cdf0a6319ee90c0b973d6fdb3832736'
GC2_PLAN_KEYS={'schema','operation','context','parent','operationDirectory','gc2Stage','job','seriesConfig',
               'runtimeReview','boundsEvidence','beforeBlue','beforeDaa','maxReopenSeconds'}
_old_owner=None
_previous_gc2_owner=None
PREVIOUS_GC2_OWNER=EV/'restart_same_claim_gc2_v2.py'
PREVIOUS_GC2_OWNER_SHA='4b52ace4ae13fe763c98ddb1600d9a0cc63cd35fc1c59f50d89e193aa4f5c060'

def install_module():
 return import_path('same_claim_gc2_native_install',checked({'path':str(INSTALL),'sha256':INSTALL_SHA}))
def runtime_api():
 from types import SimpleNamespace
 return SimpleNamespace(preserve=preserve)

def legacy_owner():
 global _old_owner
 if _old_owner is None:
  _old_owner=import_path('unchanged_historical_runtime_owner',checked({'path':str(LEGACY_OWNER),'sha256':LEGACY_OWNER_SHA}))
  _old_owner.historical_current_context=_old_owner.current_context
  # Only historical parsing is delegated. All new execution stays in this
  # new-version file, whose actual digest is recorded in its receipts.
  _old_owner.current_context=current_context
 return _old_owner

def previous_gc2_owner():
 global _previous_gc2_owner
 if _previous_gc2_owner is None:
  _previous_gc2_owner=import_path('unchanged_previous_gc2_runtime',checked({'path':str(PREVIOUS_GC2_OWNER),'sha256':PREVIOUS_GC2_OWNER_SHA}))
  _previous_gc2_owner.historical_current_context=_previous_gc2_owner.current_context
  _previous_gc2_owner.current_context=current_context
 return _previous_gc2_owner

def completion_provenance(value):
 if 'observationRecovery' not in value:return
 need(value['receiptProducer']=={'path':str(COMPLETION),'sha256':COMPLETION_SHA},'unknown recovery observation producer')
 checked(value['receiptProducer']);proof=load(checked(value['observationRecovery']))
 need(proof['schema']=='held5565-observation-recovery-provenance-v1'
      and proof['receiptProducer']==value['receiptProducer'] and proof['originalExecutor']==value['helper']
      and proof['originalExecutionReplayed'] is False
      and all(proof[k]==0 for k in ('writesToNode','helperClockWrites','newSignatures','newSubmissions'))
      and proof['selectedPoint']==load(checked(value['after']))['checkpoint'],
      'append-only owner observation provenance changed')
 failure=load(checked(proof['originalFailure']));intent=load(checked(proof['originalIntent']))
 need(Path(proof['originalFailure']['path'])==EV/'sequence-owner-operation-v6-01/failure.json'
      and Path(proof['originalIntent']['path'])==EV/'sequence-owner-operation-v6-01/intent.json'
      and intent['review']==value['review'] and intent['transition']==value['switchTransition']
      and failure['completedEdges']==value['edges'],'owner completion changes its actual original execution')

def current_context(item,depth=0):
 need(depth<64,'bounded authenticated runtime lineage required');value=load(checked(item))
 if value.get('schema')=='held5565-owner-recovery-operation-v1':
  completion_provenance(value);c=base_context(item);c['contextRef']=item;return c
 if value.get('schema')=='same-claim-current-runtime-context-v1':
  transition=load(checked(value['transition']))
  if transition.get('helper')=={'path':str(PREVIOUS_GC2_OWNER),'sha256':PREVIOUS_GC2_OWNER_SHA}:
   return previous_gc2_owner().historical_current_context(item,depth)
 if value.get('schema')=='same-claim-current-runtime-context-v1' and value.get('contextKind')=='gc2-installed':
  prior=current_context(value['predecessorContext'],depth+1);transition=load(checked(value['transition']))
  before=load(checked(transition['before']));after=load(checked(value['observedAfter']))
  return validate_gc2_context(item,value,prior,transition,before,after)
 transition=load(checked(value['transition']))
 if transition.get('helper')=={'path':str(LEGACY_OWNER),'sha256':LEGACY_OWNER_SHA}:
  return legacy_owner().historical_current_context(item,depth)
 return ordinary_current_context(item,depth)

def validate_gc2_plan(p,*,existing=False):
 need(set(p)==GC2_PLAN_KEYS and p['schema']=='same-claim-gc2-runtime-install-plan-v1'
      and p['operation']=='install-gc2','exact native GC2 install plan required')
 need(set(p['parent'])=={'block','blue','daa'} and re.fullmatch('[0-9a-f]{128}',p['parent']['block'])
      and all(type(p['parent'][k]) is int and p['parent'][k]>=0 for k in ('blue','daa')),'exact selected native parent required')
 need(type(p['beforeBlue']) is int and p['parent']['blue']<p['beforeBlue']
      and type(p['beforeDaa']) is int and p['parent']['daa']<p['beforeDaa'],'exclusive original native restart bounds required')
 need(type(p['maxReopenSeconds']) is int and 30<=p['maxReopenSeconds']<=600,'finite native reopen wall budget required')
 out=Path(p['operationDirectory']);need(out.is_absolute() and out.parent.resolve(strict=True)==EV
      and (out.is_dir() and not out.is_symlink() if existing else not out.exists()),'exact direct EV operation directory required')
 need(isinstance(p['boundsEvidence'],list) and p['boundsEvidence'],'actual immutable native boundary evidence required')
 for r in [p['context'],p['gc2Stage'],p['job'],p['seriesConfig'],*p['boundsEvidence']]:checked(r)
 if p['runtimeReview'] is not None:checked(p['runtimeReview'])
 return p

def gc2_launch_plan(c,before,p,plan_ref,installation):
 spec=launch_plan(c,before,p,plan_ref,None,None)
 if spec['runtimeValue'] is not None:
  value=copy.deepcopy(spec['runtimeValue'])
  need('feeInstallStage' not in value,'use a fresh native runtime review for this later GC2 installation')
  fee=next(v for v in installation['files'] if v['kind']=='fees')
  value['feePlans']=[{'path':r['path'],'sha256':fee['proposed']['sha256']} if r['path']==fee['target'] else r for r in value['feePlans']]
  value['routeFiles']+= [{'path':r['target'],'sha256':r['proposed']['sha256']} for r in installation['files'] if r['kind']=='panel']
  need(len({r['path'] for r in value['routeFiles']})==len(value['routeFiles']),'GC2 runtime repeats configured paths')
  value['gc2InstallStage']=p['gc2Stage'];value['restartDeadlineExclusiveBlue']=p['beforeBlue']
  spec['runtimeValue']=value;spec['runtimeRef']={'path':spec['runtimeRef']['path'],'sha256':hashlib.sha256(serialized(value)).hexdigest()}
  spec['argv'][4]=spec['runtimeRef']['sha256']
 return spec

def gc2_review_inputs(c,p,plan_ref):
 before=capture(c,require_synced=True);preserve(c['protectedTrees'],before['protected'])
 need({k:before['checkpoint'][k] for k in ('block','blue','daa')}==p['parent']
      and before['checkpoint']['blue']<p['beforeBlue'] and before['checkpoint']['daa']<p['beforeDaa'],
      'native GC2 install missed its exact selected source/bounds')
 need(before['nodes'][0]['pendingTransactions']==[],'GC2 installation requires a held empty ordinary mempool')
 installation=install_module().collect(c,p,before,runtime_api())
 spec=gc2_launch_plan(c,before,p,plan_ref,installation)
 need(stable(capture(c,require_synced=True))==stable(before),'native state/process/files changed during GC2 review')
 return {'before':before,'installation':installation,'launchPlan':spec}

def stable_gc2_review(inputs):
 value=copy.deepcopy(inputs);value['before']=stable(value['before']);h=install_module()
 value['installation']['rawOrdinaryC1Inventories']=[h.canonical_inventory(v) for v in value['installation']['rawOrdinaryC1Inventories']]
 return value

def serialized(value):return (json.dumps(value,indent=2,sort_keys=True)+'\n').encode()
def predicted(p,value):return {'path':str(p),'sha256':hashlib.sha256(serialized(value)).hexdigest()}
def once(p,value):
 if p.exists():need(not p.is_symlink() and p.read_bytes()==serialized(value),'retained operation file differs: '+str(p));return ref(p)
 return save(p,value)
def sync_directory(p):
 fd=os.open(p,os.O_RDONLY)
 try:os.fsync(fd)
 finally:os.close(fd)

def actual_configs(files):
 values={}
 for r in files:
  p=Path(r['target']);need(p.parent.resolve(strict=True)==p.parent and not p.is_symlink(),'GC2 target path changed')
  if p.exists():need(stat.S_IMODE(p.stat().st_mode)==r['mode'],'GC2 target permission mode changed')
  values[str(p)]=None if not p.exists() else install_module().row_meta(checked(ref(p)))
 return values

def partial_protected(c,before,installation):
 helper=install_module();states=helper.file_classification(installation['files'],actual_configs(installation['files']))
 expected=dict(c['protectedInputs']);changes={};additions={}
 for r,state in zip(installation['files'],states,strict=True):
  if state['state']=='installed':
   expected[r['target']]=r['proposedMeta']['sha256']
   (changes if r['previousMeta'] is not None else additions)[r['target']]=r['proposedMeta']
 current=protected(dict(c,protectedInputs=expected));preserve(before['protected'],current,changes,additions)
 need(sha(V/'clock.json')==before['clockSha256'] and ref(V/'origin.json')==before['origin'],'clock/origin changed during GC2 recovery')
 return states,current,expected

def install_gc2_files(installation,out):
 """Durable per-file journal; exact-byte resume only, no automatic rollback."""
 directory=out/'install';directory.mkdir(mode=0o700,exist_ok=True)
 need(not directory.is_symlink() and directory.resolve(strict=True)==directory,'noncanonical install journal')
 rows=[];helper=install_module()
 for i,r in enumerate(installation['files']):
  target=Path(r['target']);proposed=checked(r['proposed']);previous=r['previousMeta'];archive=None
  state=helper.file_classification([r],actual_configs([r]))[0]
  ap=directory/f'{i:02d}-previous.json'
  if previous is not None:
   if ap.exists():need(helper.row_meta(checked(ref(ap)))==previous,'original config archive differs');archive=ref(ap)
   else:
    need(state['state']=='pending' or previous==r['proposedMeta'],'installed config has no durable before-image; hold')
    need(helper.row_meta(target)==previous,'before-image changed before archival')
    archive=save_bytes(ap,target.read_bytes());ap.chmod(0o444);sync_directory(directory)
  intent={'schema':'same-claim-gc2-file-install-intent-v1','file':r,'previousArchive':archive,
          'automaticRollback':False,'scope':'public native worker configuration only'}
  once(directory/f'{i:02d}-intent.json',intent);sync_directory(directory)
  if state['state']=='pending':
   raw=proposed.read_bytes();fd,name=tempfile.mkstemp(prefix='.same-claim-gc2-',dir=target.parent);temporary=Path(name)
   try:
    with os.fdopen(fd,'wb') as stream:
     os.fchmod(stream.fileno(),r['mode']);stream.write(raw);stream.flush();os.fsync(stream.fileno())
    need(actual_configs([r])[r['target']]==previous and helper.row_meta(temporary)==r['proposedMeta'],'GC2 target changed before atomic install')
    if previous is None:os.link(temporary,target);temporary.unlink()
    else:os.replace(temporary,target)
    sync_directory(target.parent)
   finally:
    if temporary.exists():temporary.unlink()
  need(helper.row_meta(target)==r['proposedMeta'] and stat.S_IMODE(target.stat().st_mode)==r['mode'],'GC2 installed bytes/mode differ')
  row={'target':r['target'],'previousArchive':archive,'proposed':r['proposed'],'installed':ref(target),'mode':r['mode']}
  once(directory/f'{i:02d}-complete.json',row);sync_directory(directory);rows.append(row)
 return rows

def launch_value(c,p,before,spec,restart,pid):
 return {'launcherPid':pid,'node':c['nodeBinary']['path'],'nodeSha256':c['nodeBinary']['sha256'],
   'cli':c['cliBinary']['path'],'cliSha256':c['cliBinary']['sha256'],'sourceCommit':c['candidateValue']['commit'],
   'cohort':spec['generation'],'sourceProducer':True,'checkpoint':before['checkpoint'],'launcherScript':spec['launcher']['path'],
   'launcherArgv':spec['argv'],'launcherEnvironment':spec['environment'],'nodeEnvironments':spec['nodeEnvironments'],
   'priorContext':p['context'],'restartCheckpoint':restart}

def validate_gc2_context(item,value,prior,transition,before,after):
 need(value['schema']=='same-claim-current-runtime-context-v1' and value['contextKind']=='gc2-installed'
      and transition['schema']=='same-claim-gc2-runtime-install-operation-v1' and transition['status']=='PASS'
      and transition['helper']==ref(Path(__file__).resolve()) and transition['receiptProducer']==transition['helper']
      and value['predecessorContext']==transition['predecessorContext']==prior['contextRef']
      and value['observedAfter']==transition['after'],'typed GC2 runtime operation lineage differs')
 p=load(checked(transition['plan']));review=load(checked(transition['review']));reviewed=review['inputs']
 need(set(p)==GC2_PLAN_KEYS and p['schema']=='same-claim-gc2-runtime-install-plan-v1' and p['operation']=='install-gc2'
      and p['context']==prior['contextRef'] and review['schema']=='same-claim-gc2-runtime-install-review-v1'
      and review['helper']==transition['helper'] and review['plan']==transition['plan']
      and review['runtimeOperations']==0 and review['privateKeyContentsRecorded'] is False
      and review['sourceProvenance']==transition['sourceProvenance']==prior['sourceProvenance']
      and stable(reviewed['before'])==stable(before),'typed GC2 installation lost its original read-only review')
 need({k:before['checkpoint'][k] for k in ('block','blue','daa')}==p['parent'] and before['nodes'][0]['pendingTransactions']==[],
      'GC2 operation did not begin at exact reviewed empty-pool source')
 installation=load(checked(transition['nativeInstallation']))
 need(installation==reviewed['installation'],'GC2 operation changed its native installation proof')
 h=install_module();g,w,reader=h.modules();h.validate_recorded(prior,p,before,installation,g,w,reader)
 for r in p['boundsEvidence']:checked(r)
 need(all(transition[k]==0 for k in ('helperClockWrites','permitWrites','helperSignatures','helperSubmissions','blocksProduced','databaseCopies'))
      and transition['existingSourceBindingsRewritten'] is False and transition['publicReleaseQualified'] is False,
      'GC2 runtime operation exceeded its same-profile installation authority')
 compare_state(before,after);spec=reviewed['launchPlan'];files=transition['files']
 changed=h.validate_file_result(before['protected'],after['protected'],installation['files'],files,runtime_api())
 preserve(prior['protectedTrees'],before['protected']);stack=validate_stack_launch(after['launch'])
 need(value['candidate']==prior['candidate'] and value['initialOwnerRecovery']==prior['initialOwnerRecovery']
      and value['nodeBinary']==prior['nodeBinary'] and value['cliBinary']==prior['cliBinary'] and value['topology']==prior['topology']
      and value['installedCapacity']==prior.get('installedCapacity')
      and all(value.get(k)==prior.get(k) for k in ('capacityPreparation','capacityHelper','contextOwner')),
      'GC2 install changed native binary, profile, source or capacity')
 need(value['startupRequirements']==transition['startupRequirements']==after['launch']['startupRequirements']==prior['startupRequirements']
      and value['stackSpec']==transition['stackSpec']==after['launch']['stackSpec']
      and value['stackReceipt']==transition['stackReceipt']==after['launch']['stackReceipt'] and stack['candidate']==prior['candidate'],
      'GC2 install lost native startup/stack provenance')
 need(value['launcher']==spec['launcher'] and value['runtime']==spec['runtimeRef']
      and after['launch']['launcherScript']==spec['launcher']['path'] and after['launch']['launcherArgv']==spec['argv']
      and after['launch']['launcherEnvironment']==spec['environment'] and after['launch']['nodeEnvironments']==spec['nodeEnvironments']
      and not ({r['pid'] for r in before['processes']['nodes']}&{r['pid'] for r in after['processes']['nodes']}),
      'GC2 actual relaunched processes differ from exact native plan')
 expected=dict(prior['protectedInputs']);expected.update({r['target']:r['proposedMeta']['sha256'] for r in installation['files']})
 need(value['protectedInputs']==expected and value['protectedTrees']==after['protected']
      and value['authorizedReplacements']==files and value['authorizedAdditions']==changed['additions']
      and value['launch']==transition['launch'] and load(checked(value['launch']))==after['launch'],'GC2 typed protected map/launch differs')
 binding={'stage':p['gc2Stage'],'job':p['job'],'seriesConfig':p['seriesConfig'],'nativeInputs':transition['nativeInstallation'],
          'operation':value['transition']}
 need(value['gc2Installation']==binding,'typed GC2 installation source binding differs')
 c=dict(prior,contextRef=item,contextKind='gc2-installed',observed=after,launch=after['launch'],protectedInputs=expected,
        protectedTrees=after['protected'],launcher=value['launcher'],runtime=value['runtime'],gc2Installation=binding,
        **{k:value[k] for k in ('startupRequirements','stackSpec','stackReceipt')})
 checked(c['launcher'])
 if c['runtime']:checked(c['runtime'])
 c['x']=(*prior['x'][:5],c['candidateValue'],c['launch'],c['observed']);return c

def publish_gc2(c,p,plan_ref,review_ref,reviewed,after,files,launch_ref,out,recovery_ref=None):
 before=reviewed['before'];spec=reviewed['launchPlan'];h=install_module()
 changed=h.validate_file_result(before['protected'],after['protected'],reviewed['installation']['files'],files,runtime_api())
 after_ref=once(out/'after.json',after);native_ref=once(out/'native-installation.json',reviewed['installation'])
 transition={'schema':'same-claim-gc2-runtime-install-operation-v1','status':'PASS','contextKind':'gc2-installed',
   'helper':ref(Path(__file__).resolve()),'receiptProducer':ref(Path(__file__).resolve()),'plan':plan_ref,'review':review_ref,
   'operation':'install-gc2','predecessorContext':p['context'],'before':ref(Path(p['operationDirectory'])/'before.json'),
   'after':after_ref,'launch':launch_ref,'files':files,'nativeInstallation':native_ref,'recoveryReview':recovery_ref,
   'sourceProvenance':c['sourceProvenance'],**{k:after['launch'][k] for k in ('startupRequirements','stackSpec','stackReceipt')},
   'pendingNeedsSeparateReview':after['nodes'][0]['pendingTransactions'],'nativeWorkersMayCreatePendingPackets':True,
   'helperClockWrites':0,'permitWrites':0,'helperSignatures':0,'helperSubmissions':0,'blocksProduced':0,'databaseCopies':0,
   'existingSourceBindingsRewritten':False,'publicReleaseQualified':False}
 tr=predicted(out/'operation.json',transition);expected=dict(c['protectedInputs'])
 expected.update({r['target']:r['proposedMeta']['sha256'] for r in reviewed['installation']['files']})
 value={'schema':'same-claim-current-runtime-context-v1','contextKind':'gc2-installed','predecessorContext':p['context'],
   'transition':tr,'candidate':c['candidate'],'initialOwnerRecovery':c['initialOwnerRecovery'],'nodeBinary':c['nodeBinary'],
   'cliBinary':c['cliBinary'],'topology':c['topology'],'launch':launch_ref,'observedAfter':after_ref,
   **{k:after['launch'][k] for k in ('startupRequirements','stackSpec','stackReceipt')},'protectedInputs':expected,
   'protectedTrees':after['protected'],'authorizedReplacements':files,'authorizedAdditions':changed['additions'],
   'launcher':spec['launcher'],'runtime':spec['runtimeRef'],'installedCapacity':c.get('installedCapacity'),
   'gc2Installation':{'stage':p['gc2Stage'],'job':p['job'],'seriesConfig':p['seriesConfig'],'nativeInputs':native_ref,'operation':tr},
   **({k:c[k] for k in ('capacityPreparation','capacityHelper','contextOwner')} if c.get('installedCapacity') is not None else {})}
 # Validate complete values before publishing either advertised PASS receipt.
 pending=predicted(out/'current-context.json',value);validate_gc2_context(pending,value,c,transition,before,after)
 once(out/'publish-intent.json',{'operation':transition,'context':value});sync_directory(out)
 need(once(out/'operation.json',transition)==tr,'operation serialization changed')
 result=once(out/'current-context.json',value);need(result==pending,'context serialization changed');sync_directory(out)
 return tr,result

def replay_review(c,p,plan_ref,review_ref):
 review=load(checked(review_ref))
 need(review['schema']=='same-claim-gc2-runtime-install-review-v1' and review['helper']==ref(Path(__file__).resolve())
      and review['plan']==plan_ref and review['sourceProvenance']==c['sourceProvenance']
      and review['runtimeOperations']==0 and review['privateKeyContentsRecorded'] is False,
      'original GC2 read-only review differs')
 reviewed=review['inputs'];h=install_module();g,w,reader=h.modules()
 h.validate_recorded(c,p,reviewed['before'],reviewed['installation'],g,w,reader)
 return reviewed

def recovery_observation(c,p,plan_ref,review_ref,reviewed):
 """Read-only classification. An unreceipted launch is deliberately held."""
 original=Path(p['operationDirectory']);intent=load(original/'intent.json')
 need(intent=={'schema':'same-claim-gc2-runtime-install-intent-v1','helper':ref(Path(__file__).resolve()),
      'plan':plan_ref,'review':review_ref,'operation':'install-gc2','helperClockWrites':0,'blocksProduced':0},
      'original install intent differs')
 before=load(original/'before.json');need(stable(before)==stable(reviewed['before']),'original install before-image changed')
 # A published context is reused, never installed or restarted a second time.
 attempts=[original]
 links=sorted(original.glob('recovery-attempt-*.json'));need(len(links)<=8,'bounded GC2 recovery attempts exceeded')
 for i,path in enumerate(links,1):
  link=load(path);destination=Path(link['outputDirectory'])
  need(path.name==f'recovery-attempt-{i:02d}.json' and link['schema']=='same-claim-gc2-recovery-attempt-v1'
       and link['helper']==ref(Path(__file__).resolve()) and link['plan']==plan_ref and link['originalReview']==review_ref
       and destination.parent==EV and destination.is_dir() and not destination.is_symlink(),
       'recorded GC2 recovery attempt lineage differs')
  checked(link['recoveryReview']);attempts.append(destination)
 for directory in reversed(attempts):
  completed=directory/'current-context.json'
  if completed.exists():
   value=current_context(ref(completed));need(value['gc2Installation']['stage']==p['gc2Stage'],'completed context belongs to another install')
   return {'state':'completed','currentContext':ref(completed),'operation':value['gc2Installation']['operation']}
 states,trees,expected=partial_protected(c,before,reviewed['installation']);spec=reviewed['launchPlan'];launch=None;observed=None
 # Stack exec writes its authenticated PID receipt before exec. Therefore a
 # crash between Popen and launch.json can be adopted from that exact receipt,
 # never from a process-name guess or a reused PID.
 active=next((d for d in reversed(attempts) if any((d/n).exists() for n in ('launch.json','native-stack-exec.json','starting.json'))),original)
 launch_path=active/'launch.json';stack_receipt=active/'native-stack-exec.json';stack_spec=active/'native-stack-spec.json'
 if launch_path.exists():launch=load(launch_path)
 elif stack_receipt.exists():
  need(stack_spec.exists(),'GC2 launch receipt lacks its exact spec')
  saved=load(stack_receipt);restart=ref(F/spec['checkpointName'])
  launch=launch_value(c,p,before,spec,restart,saved['pid'])
  launch.update(startupRequirements=c['startupRequirements'],stackSpec=ref(stack_spec),stackReceipt=ref(stack_receipt))
  validate_stack_launch(launch)
 if launch is not None:
  validate_stack_launch(launch);need(all(r['state']=='installed' for r in states),'fleet launched before all exact GC2 files were installed')
  if c['driver'].process_command(launch['launcherPid']) is not None:
   reopened=dict(c,protectedInputs=expected,observed=before,launcher=spec['launcher'],runtime=spec['runtimeRef'],
       **{k:launch[k] for k in ('startupRequirements','stackSpec','stackReceipt')})
   observed=capture(reopened,launch=launch,require_synced=True);compare_state(before,observed)
   state='new-fleet-running'
  else:
   need(all(pid is None for pid in c['common'].fleet.listeners()),'dead recorded launcher left unowned native listeners')
   c['driver'].stopped(before['processes'],c['common'].fleet,load(checked(c['topology'])),c['recovery'],c['common'])
   state='fleet-stopped'
 elif (active/'starting.json').exists():
  raise RuntimeError('start intent has no verified pre-exec PID receipt; hold for a separately reviewed process reconciliation')
 elif c['driver'].process_command(before['processes']['launcher']['pid']) is not None:
  need(all(r['state']=='pending' or f['previousMeta']==f['proposedMeta'] for r,f in zip(states,reviewed['installation']['files'],strict=True)),
       'original fleet is running with partially changed GC2 configurations')
  observed=capture(c,require_synced=True);need(stable(observed)==stable(before),'original fleet/source changed during interrupted install')
  state='original-fleet-running'
 else:
  c['driver'].stopped(before['processes'],c['common'].fleet,load(checked(c['topology'])),c['recovery'],c['common'])
  state='fleet-stopped'
 return {'state':state,'files':states,'protected':trees,'expectedProtectedInputs':expected,'launch':launch,'observed':observed,
         'clockSha256':sha(V/'clock.json'),'origin':ref(V/'origin.json'),'automaticRollback':False,'automaticRetry':False}

def start_gc2(c,p,reviewed,files,out):
 before=reviewed['before'];spec=reviewed['launchPlan'];expected=dict(c['protectedInputs'])
 expected.update({r['target']:r['proposedMeta']['sha256'] for r in reviewed['installation']['files']})
 reopened=dict(c,protectedInputs=expected,observed=before,launcher=spec['launcher'],runtime=spec['runtimeRef'])
 actual=protected(reopened);install_module().validate_file_result(before['protected'],actual,reviewed['installation']['files'],files,runtime_api())
 restart=once(F/spec['checkpointName'],{'checkpoint':before['checkpoint']})
 if spec['runtimeValue'] is not None:need(once(Path(spec['runtimeRef']['path']),spec['runtimeValue'])==spec['runtimeRef'],'GC2 launch runtime bytes differ')
 stack_call=stack_launch(reopened,spec,out)
 once(out/'starting.json',{'launcher':spec['launcher'],'argv':spec['argv'],'environment':spec['environment'],
      'checkpoint':restart,'runtime':spec['runtimeRef'],'files':files,'startupRequirements':stack_call['startupRequirements'],
      'stackSpec':stack_call['spec'],'stackTransportArgv':stack_call['argv'],'stackReceiptPath':stack_call['receiptPath']})
 sync_directory(out)
 with (out/'launcher.log').open('xb') as log:
  child=subprocess.Popen(stack_call['argv'],cwd=stack_call['cwd'],env=stack_call['environment'],stdin=subprocess.DEVNULL,
       stdout=log,stderr=subprocess.STDOUT,start_new_session=True)
 launch=launch_value(c,p,before,spec,restart,child.pid);attach_stack_launch(launch,stack_call,child);validate_stack_launch(launch)
 once(out/'launch.json',launch);sync_directory(out);reopened.update({k:launch[k] for k in ('startupRequirements','stackSpec','stackReceipt')})
 deadline=time.monotonic()+p['maxReopenSeconds']
 while True:
  need(child.poll() is None,'new GC2 launcher exited; retain files and review recovery')
  need(time.monotonic()<deadline,'four-peer GC2 restart timed out; retain exact process and review recovery')
  ids=c['common'].fleet.listeners()
  if None not in ids and len(set(ids))==4:
   try:
    if all(c['common'].rpc(port,'getInfo')['isSynced'] and c['common'].dag(port)['sink']==before['checkpoint']['block'] for port in range(38120,38124)):break
   except (OSError,RuntimeError,ConnectionError):pass
  time.sleep(.5)
 after=capture(reopened,launch=launch,require_synced=True);compare_state(before,after)
 return launch,after

def perform_gc2(c,p,plan_ref,review_ref,reviewed,out,*,recovery=None,recovery_ref=None):
 before=reviewed['before'];original=Path(p['operationDirectory']);phase='prepared';files=[]
 try:
  state='original-fleet-running' if recovery is None else recovery['state']
  if state=='original-fleet-running':
   phase='stopping-authenticated-original-launcher';need(process_set(c)==before['processes'],'original fleet identity changed before stop')
   c['m'].absent(V/'heartbeat-permit.json');c['m'].absent(V/'floor-parent')
   os.kill(before['processes']['launcher']['pid'],signal.SIGTERM)
   stopped=c['driver'].stopped(before['processes'],c['common'].fleet,load(checked(c['topology'])),c['recovery'],c['common'])
   once(out/'stopped.json',stopped);partial_protected(c,before,reviewed['installation'])
  if state!='new-fleet-running':
   phase='installing-exact-reviewed-public-configurations';files=install_gc2_files(reviewed['installation'],original)
   partial_protected(c,before,reviewed['installation']);phase='starting-same-native-fleet'
   launch,after=start_gc2(c,p,reviewed,files,out)
  else:
   # Files already installed by this operation are only reconciled/sealed.
   files=install_gc2_files(reviewed['installation'],original);launch=recovery['launch'];after=recovery['observed']
   once(out/'launch.json',launch)
  phase='validating-typed-complete-runtime';launch_ref=ref(out/'launch.json')
  return publish_gc2(c,p,plan_ref,review_ref,reviewed,after,files,launch_ref,out,recovery_ref)
 except BaseException as error:
  save(out/'failure.json',{'schema':'same-claim-gc2-runtime-install-failure-v1','phase':phase,'errorType':type(error).__name__,'error':str(error),
       'originalOperationDirectory':str(original),'perFileJournal':str(original/'install'),'completedFileRows':files,
       'automaticRollback':False,'automaticRetry':False,'helperClockWrites':0,'blocksProduced':0,'privateKeyContentsRecorded':False})
  raise

def main():
 # Ordinary v6 semantics remain in this new version and write this actual
 # executor's identity. Old receipts remain verifiable via pinned delegation.
 if len(sys.argv)>1 and sys.argv[1] in ('self-test','review','execute'):
  if sys.argv[1]=='self-test':return ordinary_main()
  try:plan_arg=Path(sys.argv[sys.argv.index('--plan')+1]);schema=load(plan_arg).get('schema')
  except (ValueError,IndexError,KeyError):return ordinary_main()
  if schema!='same-claim-gc2-runtime-install-plan-v1':return ordinary_main()
 parser=argparse.ArgumentParser(description='Typed same-native GC2 installation and exact-byte interrupted-operation recovery')
 parser.add_argument('mode',choices=('review','execute','review-recovery','recover','status'))
 for name in ('plan','review','recovery-review'):
  parser.add_argument('--'+name,type=Path);parser.add_argument('--'+name+'-sha256')
 parser.add_argument('--out',type=Path);a=parser.parse_args();os.umask(0o077)
 need(__debug__ and sys.platform=='darwin' and sys.version_info>=(3,11),'authorized Mac unoptimized Python3.11+ required')
 need(a.plan is not None and a.plan_sha256,'exact immutable installation plan required')
 plan_ref={'path':str(a.plan),'sha256':a.plan_sha256};existing=a.mode in ('review-recovery','recover','status')
 p=validate_gc2_plan(load(checked(plan_ref)),existing=existing);c=current_context(p['context'])
 with ExitStack() as locks:
  for path in (REPO/'target/.palw-native-validation.lock',LIVE/'r13-operations/fleet.lock'):
   handle=locks.enter_context(path.open('r'));fcntl.flock(handle,fcntl.LOCK_EX|fcntl.LOCK_NB)
  c['driver'].disk_guard(FLOOR);c['driver'].scan_operators(c['recovery'])
  if a.mode in ('review','execute'):
   inputs=gc2_review_inputs(c,p,plan_ref)
   if a.mode=='review':
    need(a.out is not None and a.out!=Path(p['operationDirectory']),'new separate review directory required');newdir(a.out)
    value=save(a.out/'review.json',{'schema':'same-claim-gc2-runtime-install-review-v1','helper':ref(Path(__file__).resolve()),
      'plan':plan_ref,'inputs':inputs,'sourceProvenance':c['sourceProvenance'],'runtimeOperations':0,'privateKeyContentsRecorded':False})
    print(json.dumps({'review':value,'runtimeOperations':0}));return
   need(a.review is not None and a.review_sha256 and a.out==Path(p['operationDirectory']),'exact original reviewed operation destination required')
   review_ref={'path':str(a.review),'sha256':a.review_sha256};reviewed=replay_review(c,p,plan_ref,review_ref)
   need(stable_gc2_review(inputs)==stable_gc2_review(reviewed),'GC2 source, custody, admission, fee or launch plan changed since review')
   newdir(a.out);save(a.out/'before.json',inputs['before']);save(a.out/'intent.json',{'schema':'same-claim-gc2-runtime-install-intent-v1',
     'helper':ref(Path(__file__).resolve()),'plan':plan_ref,'review':review_ref,'operation':'install-gc2','helperClockWrites':0,'blocksProduced':0})
   sync_directory(a.out);operation,context=perform_gc2(c,p,plan_ref,review_ref,reviewed,a.out)
  else:
   need(a.review is not None and a.review_sha256,'exact original read-only install review required')
   review_ref={'path':str(a.review),'sha256':a.review_sha256};reviewed=replay_review(c,p,plan_ref,review_ref)
   observation=recovery_observation(c,p,plan_ref,review_ref,reviewed)
   if observation['state']=='completed':print(json.dumps(dict(observation,runtimeOperations=0)));return
   if a.mode=='status':print(json.dumps({'state':observation['state'],'files':observation['files'],'runtimeOperations':0}));return
   need(a.out is not None and a.out!=Path(p['operationDirectory']),'new append-only recovery evidence directory required')
   if a.mode=='review-recovery':
    newdir(a.out);result=save(a.out/'review.json',{'schema':'same-claim-gc2-runtime-recovery-review-v1','helper':ref(Path(__file__).resolve()),
      'plan':plan_ref,'originalReview':review_ref,'observation':observation,'runtimeOperations':0,'automaticRollback':False,'automaticRetry':False})
    print(json.dumps({'recoveryReview':result,'state':observation['state'],'runtimeOperations':0}));return
   need(a.recovery_review is not None and a.recovery_review_sha256,'a separate exact observed recovery review is required')
   recovery_ref={'path':str(a.recovery_review),'sha256':a.recovery_review_sha256};review=load(checked(recovery_ref))
   need(review=={'schema':'same-claim-gc2-runtime-recovery-review-v1','helper':ref(Path(__file__).resolve()),'plan':plan_ref,
      'originalReview':review_ref,'observation':observation,'runtimeOperations':0,'automaticRollback':False,'automaticRetry':False},
      'interrupted install state/process/files changed after recovery review')
   newdir(a.out);save(a.out/'recovery-intent.json',{'originalPlan':plan_ref,'originalReview':review_ref,'recoveryReview':recovery_ref,
     'helper':ref(Path(__file__).resolve()),'originalFailurePreserved':True,'sameNativeScope':True})
   original=Path(p['operationDirectory']);number=len(list(original.glob('recovery-attempt-*.json')))+1
   need(number<=8,'at most eight explicitly reviewed recovery attempts')
   save(original/f'recovery-attempt-{number:02d}.json',{'schema':'same-claim-gc2-recovery-attempt-v1','helper':ref(Path(__file__).resolve()),
     'plan':plan_ref,'originalReview':review_ref,'recoveryReview':recovery_ref,'outputDirectory':str(a.out)})
   sync_directory(original)
   operation,context=perform_gc2(c,p,plan_ref,review_ref,reviewed,a.out,recovery=observation,recovery_ref=recovery_ref)
  print(json.dumps({'operation':operation,'currentContext':context,'helperClockWrites':0,'blocksProduced':0,
                    'nativePendingPacketsRequireSeparatePaidReview':True}),flush=True)


if __name__=='__main__':main()
