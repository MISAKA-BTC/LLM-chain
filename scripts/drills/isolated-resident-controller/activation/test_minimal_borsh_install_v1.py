#!/usr/bin/env python3
"""Offline file/receipt boundaries; native inspection transport is synthetic.

The runtime and activation reader are real pinned source. Only the fleet/evidence
root is relocated to TemporaryDirectory, and the one exact read-only inspector
transport is replaced. No actual signature/adoption/admission is claimed.
"""
from __future__ import annotations
import argparse
import ast
import copy
import hashlib
import importlib.util
import io
import json
import os
from pathlib import Path
import socket
import stat
import subprocess
import sys
import tempfile
import unittest
from contextlib import ExitStack
from types import SimpleNamespace
from unittest import mock

HERE=Path(__file__).resolve().parent
RUNTIME=HERE/'minimal_native_runtime_v1.py'
READER=HERE.parent/'setup/minimal_worker_setup_v1.py'
ACTIVATION=HERE/'minimal_activation_context_v1.py'
BASE=HERE/'fixtures/minimal_native_runtime_pre_borsh_v1.py'
DENIED=[]

def sha(path):return hashlib.sha256(Path(path).read_bytes()).hexdigest()
def load(path,name):
    spec=importlib.util.spec_from_file_location(name,path)
    module=importlib.util.module_from_spec(spec);spec.loader.exec_module(module);return module
def deny(name):
    def stopped(*args,**kwargs):
        DENIED.append(name)
        raise AssertionError('external process/network action forbidden: '+name)
    return stopped

class BorshInstallBoundaries(unittest.TestCase):
    def setUp(self):
        self.tmp=tempfile.TemporaryDirectory(prefix='minimal-public-install-')
        self.addCleanup(self.tmp.cleanup)
        self.root=Path(self.tmp.name).resolve()
        self.runtime=load(RUNTIME,'minimal_borsh_runtime_test')
        self.activation=load(ACTIVATION,'minimal_borsh_activation_test')
        self.assertEqual(sha(ACTIVATION),'174895cc009076ac17d8351de809ce0031fcc2ab28c66656de88248b16774727')
        self.runtime.api=lambda:self.activation
        self.runtime.F=self.root/'fleet'
        self.runtime.HERE=self.root/'evidence';self.runtime.HERE.mkdir()
        self.runtime.JOB_TEMPLATE_TARGET=self.runtime.F/'node-1/journal'/self.runtime.JOB_TEMPLATE_NAME
        self.scopes=[]
        for node in range(1,5):
            for name in ('keys','journal','db'):
                p=self.runtime.F/f'node-{node}'/name;p.mkdir(parents=True)
                if name!='db':self.scopes.append(str(p))
        self.target=self.runtime.JOB_TEMPLATE_TARGET
        self.public=self.root/'public';self.public.mkdir()
        self.source=self.public/'retained-original.borsh'
        self.source.write_bytes(b'\x00\xffOFFLINE OPAQUE BYTE FIXTURE; NOT A SIGNED TEMPLATE\x80')
        self.cli=self.public/'qualified-cli-fixture';self.cli.write_bytes(b'not executable; transport only\n')
        self.cli_ref=self.activation.ref(self.cli)
        self.source_ref=self.activation.ref(self.source)
        self.native={
            'version':2,'kind':'job-template','authorityId':'a'*128,'genesis':'b'*128,
            'profile':'c'*128,'workerPolicy':'d'*128,'initialLease':'e'*128,'initialAuthority':'f'*128,
            'maximumSuccessorGenerations':1,'firstSequence':3,'endSequenceExclusive':7,'jobsPerCycle':2,
            'maximumRewardSompi':100,'maximumOriginalFeesSompi':20,'maximumReviewFeesSompi':30,
            'originalInputs':[{'transaction_id':'1'*128,'index':0}],
            'reviewInputs':[{'transaction_id':'2'*128,'index':1}],
            'signaturesVerified':True,'nativeAdmissionConfirmed':False}
        self.argv=[str(self.cli),'palw','resident-authority','inspect','--kind','job-template','--input',str(self.source),'--json']
        self.record={'schema':'same-four-native-resident-inspection-v1','kind':'job-template',
            'binary':self.cli_ref,'input':self.source_ref,'publicKeys':[],'argv':self.argv,
            'exit':0,'stdout':json.dumps(self.native),'stderr':''}
        self.receipt=self.public/'native-inspection.json'
        self.receipt_ref=self.write_receipt()
        self.row={'node':1,'sourceRef':self.source_ref,'targetPath':str(self.target),
            'beforeSha256':None,'newSha256':self.source_ref['sha256'],'mode':0o600}
        self.plan={'phase':'resident-install','files':[self.row],
            'inspections':[{'node':1,'name':self.runtime.JOB_TEMPLATE_NAME,'receipt':self.receipt_ref}]}
        self.ctx={'cliBinary':self.cli_ref,'metadataAfter':{'genesis':self.native['genesis']},
            'minimalProfileId':self.native['profile']}
        self.protected=self.runtime.protected_snapshot(self.scopes,[])
        self.calls=[]
        self.native_result=SimpleNamespace(returncode=0,stdout=json.dumps(self.native),stderr='')

    def write_receipt(self):
        self.receipt.write_text(json.dumps(self.record,sort_keys=True)+'\n')
        item=self.activation.ref(self.receipt)
        if hasattr(self,'plan'):self.plan['inspections'][0]['receipt']=item
        self.receipt_ref=item
        return item

    def scope(self):
        return self.runtime.job_template_install_context(self.plan,self.ctx,self.native['initialLease'])

    def transport(self,argv,**kwargs):
        self.assertEqual(argv,self.argv)
        self.assertEqual(kwargs,{'stdin':subprocess.DEVNULL,'capture_output':True,'text':True,'timeout':30,
            'env':{'PATH':'/usr/bin:/bin','LC_ALL':'C'}})
        self.calls.append((copy.deepcopy(argv),copy.deepcopy(kwargs)))
        return self.native_result

    def validate(self,scope='automatic'):
        chosen=self.scope() if scope=='automatic' else scope
        with mock.patch.object(self.runtime.subprocess,'run',side_effect=self.transport):
            return self.runtime.validate_install_files(self.plan['files'],self.protected,job_template=chosen)

    def blocked(self,scope='automatic'):
        with self.assertRaises((RuntimeError,ValueError,TypeError,KeyError,FileNotFoundError)):
            self.validate(scope)

    def out(self):
        p=self.runtime.HERE/'operation';p.mkdir();return p

    def test_native_replay_binds_exact_original_and_reads_no_borsh_in_python(self):
        self.assertEqual(self.validate(),[self.row]);self.assertEqual(len(self.calls),1)
        self.assertFalse(self.target.exists());self.assertEqual(list(self.runtime.HERE.iterdir()),[])
        self.assertEqual(self.source.read_bytes(),b'\x00\xffOFFLINE OPAQUE BYTE FIXTURE; NOT A SIGNED TEMPLATE\x80')

    def test_no_install_or_retained_template_requires_no_new_scope(self):
        self.plan['files']=[]
        self.plan['retainedPublic']=[{'node':1,'name':self.runtime.JOB_TEMPLATE_NAME,'reference':self.source_ref}]
        self.assertIsNone(self.scope());self.assertEqual(self.calls,[])

    def test_other_node_template_is_not_an_allowed_extension(self):
        self.row['node']=2;self.row['targetPath']=str(self.runtime.F/'node-2/journal'/self.runtime.JOB_TEMPLATE_NAME)
        self.blocked();self.assertEqual(self.calls,[])

    def test_other_borsh_basename_is_rejected(self):
        self.row['targetPath']=str(self.target.with_name('another-template.borsh'));self.blocked()

    def test_nested_borsh_target_is_rejected(self):
        self.row['targetPath']=str(self.target.parent/'nested'/self.target.name);self.blocked()

    def test_json_extension_does_not_make_borsh_source_eligible(self):
        self.row['targetPath']=str(self.target.with_suffix('.json'));self.blocked()

    def test_template_requires_resident_phase(self):
        self.plan['phase']='lease-setup';self.blocked();self.assertEqual(self.calls,[])

    def test_template_node_is_strict_int(self):
        self.row['node']=True;self.blocked();self.assertEqual(self.calls,[])

    def test_inspection_node_is_strict_int(self):
        self.plan['inspections'][0]['node']=True;self.blocked()

    def test_duplicate_install_rejected(self):
        self.plan['files'].append(copy.deepcopy(self.row));self.blocked()

    def test_duplicate_native_inspection_rejected(self):
        self.plan['inspections'].append(copy.deepcopy(self.plan['inspections'][0]));self.blocked()

    def test_wrong_inspection_node_rejected(self):
        self.plan['inspections'][0]['node']=2;self.blocked()

    def test_missing_native_inspection_rejected(self):
        self.plan['inspections']=[];self.blocked()

    def test_unknown_inspection_fields_rejected(self):
        self.plan['inspections'][0]['approved']=True;self.blocked()

    def test_missing_scope_rejected(self):
        self.blocked(None)

    def test_unknown_scope_field_rejected(self):
        scope=self.scope();scope['admitted']=True;self.blocked(scope)

    def test_scope_hash_width_rejected(self):
        self.ctx['minimalProfileId']='a'*64;self.blocked()

    def test_mode_must_be_private_preserved_install_mode(self):
        self.row['mode']=0o644;self.blocked();self.assertEqual(self.calls,[])

    def test_mode_bool_is_rejected(self):
        self.row['mode']=True;self.blocked()

    def test_source_extension_must_be_borsh(self):
        other=self.source.with_suffix('.json');other.write_bytes(self.source.read_bytes())
        self.row['sourceRef']=self.activation.ref(other);self.record['input']=self.row['sourceRef'];self.write_receipt();self.blocked()

    def test_empty_source_rejected(self):
        self.source.write_bytes(b'');self.row['sourceRef']=self.activation.ref(self.source)
        self.row['newSha256']=self.row['sourceRef']['sha256'];self.blocked()

    def test_oversize_source_rejected_before_native_command(self):
        with self.source.open('wb') as f:f.truncate(self.runtime.PUBLIC_CONFIG_LIMIT+1)
        self.row['sourceRef']=self.activation.ref(self.source);self.row['newSha256']=self.row['sourceRef']['sha256']
        self.blocked();self.assertEqual(self.calls,[])

    def test_source_symlink_rejected(self):
        link=self.public/'link.borsh';link.symlink_to(self.source)
        self.row['sourceRef']={'path':str(link),'sha256':self.source_ref['sha256']};self.blocked()

    def test_source_changed_after_ref_rejected(self):
        self.source.write_bytes(b'changed');self.blocked()

    def test_new_digest_cannot_differ_from_input_ref(self):
        self.row['newSha256']='0'*64;self.blocked()

    def test_original_protected_template_cannot_be_replaced_even_identically(self):
        self.protected['keysAndJournals'][str(self.target.parent)][self.target.name]={'sha256':self.source_ref['sha256']}
        self.row['beforeSha256']=self.source_ref['sha256'];self.blocked();self.assertEqual(self.calls,[])

    def test_hidden_existing_protected_template_rejected(self):
        self.protected['keysAndJournals'][str(self.target.parent)][self.target.name]={'sha256':'0'*64};self.blocked()

    def test_prior_digest_cannot_be_invented(self):
        self.row['beforeSha256']='0'*64;self.blocked()

    def test_existing_target_does_not_break_historical_review_replay(self):
        self.target.write_bytes(self.source.read_bytes());self.target.chmod(0o600)
        self.assertEqual(self.validate(),[self.row])
        with self.assertRaises(RuntimeError):self.runtime.install_public_files([self.row],self.out())

    def test_inspection_input_path_not_only_sha_must_match(self):
        other=self.public/'same-bytes.borsh';other.write_bytes(self.source.read_bytes())
        self.record['input']=self.activation.ref(other);self.write_receipt();self.blocked()

    def test_inspection_cli_cannot_change(self):
        self.record['binary']={'path':str(self.cli),'sha256':'0'*64};self.write_receipt();self.blocked()

    def test_inspection_public_key_arguments_cannot_expand(self):
        self.record['publicKeys']=[self.cli_ref];self.write_receipt();self.blocked()

    def test_inspection_sign_command_rejected_before_transport(self):
        self.record['argv'][3]='sign';self.write_receipt();self.blocked();self.assertEqual(self.calls,[])

    def test_inspection_extra_argument_rejected(self):
        self.record['argv'].append('--approve');self.write_receipt();self.blocked()

    def test_inspection_false_exit_rejected(self):
        self.record['exit']=False;self.write_receipt();self.blocked()

    def test_inspection_nonzero_exit_rejected(self):
        self.record['exit']=1;self.write_receipt();self.blocked()

    def test_inspection_stdout_requires_text(self):
        self.record['stdout']=self.native;self.write_receipt();self.blocked()

    def test_inspection_duplicate_json_fields_rejected(self):
        self.record['stdout']='{"version":2,"version":2}';self.write_receipt();self.blocked()

    def test_inspection_unknown_native_output_fields_rejected(self):
        output=dict(self.native,runtimeConfigurationInstalled=True)
        self.record['stdout']=json.dumps(output);self.write_receipt();self.blocked()

    def test_inspection_signature_flag_must_be_true(self):
        output=dict(self.native,signaturesVerified=1)
        self.record['stdout']=json.dumps(output);self.write_receipt();self.blocked()

    def test_inspection_cannot_claim_native_admission(self):
        output=dict(self.native,nativeAdmissionConfirmed=True)
        self.record['stdout']=json.dumps(output);self.write_receipt();self.blocked()

    def test_inspection_version_float_rejected(self):
        output=dict(self.native,version=2.0)
        self.record['stdout']=json.dumps(output);self.write_receipt();self.blocked()

    def test_inspection_genesis_binding_rejected(self):
        self.ctx['metadataAfter']['genesis']='0'*128;self.blocked()

    def test_inspection_profile_binding_rejected(self):
        self.ctx['minimalProfileId']='0'*128;self.blocked()

    def test_inspection_original_lease_binding_rejected(self):
        scope=self.scope();scope['initialLease']='0'*128;self.blocked(scope)

    def test_actual_native_rejection_propagates(self):
        self.native_result.returncode=1;self.blocked();self.assertEqual(len(self.calls),1)

    def test_actual_native_bool_exit_rejected(self):
        self.native_result.returncode=False;self.blocked()

    def test_actual_native_output_change_rejected(self):
        self.native_result.stdout=json.dumps(dict(self.native,maximumRewardSompi=101));self.blocked()

    def test_actual_native_numeric_bool_equivalence_cannot_forge_receipt(self):
        output=dict(self.native,maximumSuccessorGenerations=True)
        self.record['stdout']=json.dumps(output);self.write_receipt();self.blocked()

    def test_actual_native_numeric_float_equivalence_cannot_forge_receipt(self):
        output=dict(self.native,maximumRewardSompi=100.0)
        self.record['stdout']=json.dumps(output);self.write_receipt();self.blocked()

    def test_actual_native_stderr_change_rejected(self):
        self.native_result.stderr='changed diagnostic';self.blocked()

    def test_source_change_during_native_transport_rejected(self):
        original=self.transport
        def change(argv,**kwargs):
            result=original(argv,**kwargs);self.source.write_bytes(b'changed during inspect');return result
        with mock.patch.object(self.runtime.subprocess,'run',side_effect=change):
            with self.assertRaises(ValueError):
                self.runtime.validate_install_files([self.row],self.protected,job_template=self.scope())

    def test_create_new_copy_keeps_original_bytes_and_full_protected_inventory(self):
        self.validate();original=self.source.read_bytes();out=self.out()
        installed=self.runtime.install_public_files([self.row],out)
        self.assertEqual(self.target.read_bytes(),original);self.assertEqual(self.source.read_bytes(),original)
        self.assertEqual(stat.S_IMODE(self.target.stat().st_mode),0o600)
        self.assertIsNone(installed[0]['previousArchive'])
        self.assertEqual(installed[0]['installed']['sha256'],self.source_ref['sha256'])
        self.assertEqual(installed[0]['installed']['bytes'],len(original))
        self.assertEqual(installed[0]['installed']['inode'],self.target.stat().st_ino)
        self.assertEqual(self.activation.read(self.activation.ref(out/'config-000-installed.json')),installed[0])
        after=self.runtime.protected_snapshot(self.scopes,[])
        self.runtime.compare_protected(self.protected,after,replacements=[self.row])
        self.assertEqual(sorted(p.name for p in self.target.parent.iterdir()),[self.target.name])

    def test_existing_file_refused_before_any_staging_write(self):
        self.target.write_bytes(b'other owner');out=self.out()
        with self.assertRaises(RuntimeError):self.runtime.install_public_files([self.row],out)
        self.assertEqual(self.target.read_bytes(),b'other owner');self.assertEqual(list(out.iterdir()),[])
        self.assertEqual(sorted(p.name for p in self.target.parent.iterdir()),[self.target.name])

    def test_existing_symlink_refused_before_any_staging_write(self):
        self.target.symlink_to(self.source);out=self.out()
        with self.assertRaises(RuntimeError):self.runtime.install_public_files([self.row],out)
        self.assertTrue(self.target.is_symlink());self.assertEqual(list(out.iterdir()),[])

    def test_new_target_race_never_overwrites_and_leaves_staging(self):
        self.validate();out=self.out();original_link=os.link
        def collision(src,dst,**kwargs):
            Path(dst).write_bytes(b'concurrent original')
            return original_link(src,dst,**kwargs)
        with mock.patch.object(self.runtime.os,'link',side_effect=collision):
            with self.assertRaises(FileExistsError):self.runtime.install_public_files([self.row],out)
        self.assertEqual(self.target.read_bytes(),b'concurrent original')
        stage=self.target.with_name('.'+self.target.name+'.minimal-install-'+str(os.getpid()))
        self.assertEqual(stage.read_bytes(),self.source.read_bytes());self.assertEqual(list(out.iterdir()),[])

    def test_staging_symlink_substitution_never_emits_success_receipt(self):
        out=self.out();original_link=os.link
        def substitute(src,dst,**kwargs):
            Path(src).unlink();Path(src).symlink_to(self.source)
            return original_link(src,dst,**kwargs)
        with mock.patch.object(self.runtime.os,'link',side_effect=substitute):
            with self.assertRaises(RuntimeError):self.runtime.install_public_files([self.row],out)
        self.assertTrue(self.target.is_symlink());self.assertEqual(list(out.iterdir()),[])
        stage=self.target.with_name('.'+self.target.name+'.minimal-install-'+str(os.getpid()))
        self.assertTrue(stage.is_symlink())

    def test_staging_same_byte_regular_substitution_never_emits_success_receipt(self):
        out=self.out();original_link=os.link
        def substitute(src,dst,**kwargs):
            source=Path(src);old=source.with_suffix('.saved')
            source.rename(old);source.write_bytes(old.read_bytes());source.chmod(0o600)
            return original_link(src,dst,**kwargs)
        with mock.patch.object(self.runtime.os,'link',side_effect=substitute):
            with self.assertRaises(RuntimeError):self.runtime.install_public_files([self.row],out)
        self.assertFalse(self.target.is_symlink());self.assertEqual(self.target.read_bytes(),self.source.read_bytes())
        self.assertEqual(list(out.iterdir()),[])

    def test_first_install_guard_precedes_archive_even_when_directly_called(self):
        self.target.write_bytes(self.source.read_bytes());self.row['beforeSha256']=self.source_ref['sha256'];out=self.out()
        with self.assertRaises(RuntimeError):self.runtime.install_public_files([self.row],out)
        self.assertEqual(list(out.iterdir()),[])

    def test_missing_template_in_after_inventory_rejected(self):
        with self.assertRaises(RuntimeError):
            self.runtime.compare_protected(self.protected,copy.deepcopy(self.protected),replacements=[self.row])

    def test_changed_template_mode_in_after_inventory_rejected(self):
        self.runtime.install_public_files([self.row],self.out());self.target.chmod(0o644)
        after=self.runtime.protected_snapshot(self.scopes,[])
        with self.assertRaises(RuntimeError):self.runtime.compare_protected(self.protected,after,replacements=[self.row])

    def test_unrelated_journal_write_is_not_permitted_by_template_install(self):
        self.runtime.install_public_files([self.row],self.out());(self.target.parent/'unreviewed.json').write_bytes(b'{}')
        after=self.runtime.protected_snapshot(self.scopes,[])
        with self.assertRaises(RuntimeError):self.runtime.compare_protected(self.protected,after,replacements=[self.row])

    def test_json_new_file_behavior_is_preserved_without_native_inspection(self):
        source=self.public/'config.json';source.write_bytes(b'{"public":true}\n')
        row={'node':2,'sourceRef':self.activation.ref(source),'targetPath':str(self.runtime.F/'node-2/journal/settings.json'),
             'beforeSha256':None,'newSha256':sha(source),'mode':0o644}
        self.assertEqual(self.runtime.validate_install_files([row],self.protected),[row])
        installed=self.runtime.install_public_files([row],self.out())
        self.assertEqual(Path(row['targetPath']).read_bytes(),source.read_bytes());self.assertEqual(self.calls,[])
        self.assertIsNone(installed[0]['previousArchive'])

    def test_json_replacement_still_archives_exact_previous_bytes(self):
        source=self.public/'config.json';source.write_bytes(b'{"after":true}\n')
        target=self.runtime.F/'node-2/journal/settings.json';target.write_bytes(b'{"before":true}\n')
        previous=target.read_bytes();before=self.runtime.protected_snapshot(self.scopes,[])
        row={'node':2,'sourceRef':self.activation.ref(source),'targetPath':str(target),
             'beforeSha256':sha(target),'newSha256':sha(source),'mode':0o600}
        self.runtime.validate_install_files([row],before)
        installed=self.runtime.install_public_files([row],self.out())
        self.assertEqual(Path(installed[0]['previousArchive']['path']).read_bytes(),previous)
        self.assertEqual(target.read_bytes(),source.read_bytes())
        self.runtime.compare_protected(before,self.runtime.protected_snapshot(self.scopes,[]),replacements=[row])

    def test_private_json_target_remains_forbidden(self):
        source=self.public/'config.json';source.write_bytes(b'{}')
        row=dict(self.row,sourceRef=self.activation.ref(source),newSha256=sha(source),targetPath=str(self.target.parent/'private-key.json'))
        with self.assertRaises(RuntimeError):self.runtime.validate_install_files([row],self.protected)

    def test_non_json_data_remains_forbidden_for_json_configs(self):
        source=self.public/'config.json';source.write_bytes(b'not json')
        row=dict(self.row,sourceRef=self.activation.ref(source),newSha256=sha(source),targetPath=str(self.target.parent/'settings.json'))
        with self.assertRaises(ValueError):self.runtime.validate_install_files([row],self.protected)

    def test_unrelated_runtime_functions_are_bytecode_ast_identical(self):
        self.assertEqual(sha(BASE),'470edc5e5d686a98262d0c1e03618ac66398a5c55130422d29e422507ab39498')
        old={x.name:ast.dump(x,include_attributes=False) for x in ast.parse(BASE.read_text()).body if isinstance(x,(ast.FunctionDef,ast.AsyncFunctionDef))}
        new={x.name:ast.dump(x,include_attributes=False) for x in ast.parse(RUNTIME.read_text()).body if isinstance(x,(ast.FunctionDef,ast.AsyncFunctionDef))}
        # The reviewed telemetry integration (4b5247805) also binds startup
        # readback in execute and its operation receipt. Pin its exact bytes.
        self.assertEqual(sha(RUNTIME),'04c2055c61e2a5b436c8f35407a971a71d00e49ef1f283a3576cbb41c3e7c76a')
        allowed={'execute','_operation_records','review_runtime_plan','validate_install_files','install_public_files','compare_protected'}
        self.assertEqual({key for key in old if old[key]!=new[key]},allowed)
        self.assertEqual(set(new)-set(old),{'job_template_install_context','validate_job_template_install','installed_job_template_stat',
            '_telemetry_object','_telemetry_read_public','validate_telemetry_configs','telemetry_startup_readback'})


def main():
    parser=argparse.ArgumentParser();parser.add_argument('--out',type=Path,required=True);args=parser.parse_args()
    if args.out.exists():raise SystemExit('new output path required')
    log=io.StringIO()
    with ExitStack() as stack:
        for name in ('run','Popen','call','check_call','check_output','getoutput','getstatusoutput'):
            stack.enter_context(mock.patch.object(subprocess,name,side_effect=deny('subprocess.'+name)))
        for name in ('socket','create_connection'):
            stack.enter_context(mock.patch.object(socket,name,side_effect=deny('socket.'+name)))
        for name in ('system','popen','kill','killpg','fork','forkpty','posix_spawn','posix_spawnp'):
            if hasattr(os,name):stack.enter_context(mock.patch.object(os,name,side_effect=deny('os.'+name)))
        for name in dir(os):
            if name.startswith(('exec','spawn')) and callable(getattr(os,name)):
                stack.enter_context(mock.patch.object(os,name,side_effect=deny('os.'+name)))
        suite=unittest.defaultTestLoader.loadTestsFromTestCase(BorshInstallBoundaries)
        result=unittest.TextTestRunner(stream=log,verbosity=2).run(suite)
    report={'schema':'same-four-minimal-borsh-offline-boundaries-v1','status':'PASS' if result.wasSuccessful() and not DENIED else 'FAIL',
        'testsRun':result.testsRun,'failures':len(result.failures),'errors':len(result.errors),'skipped':len(result.skipped),
        'externalActionsAttempted':DENIED,'actualNativeCommands':0,'actualRpcCalls':0,'actualFleetWrites':0,
        'fixtureScope':'Synthetic native inspection transport and opaque bytes; real validator, native receipt schema, temporary file publication and inventory.',
        'files':{str(p):sha(p) for p in (RUNTIME,READER,BASE,ACTIVATION,Path(__file__))},'log':log.getvalue()}
    with args.out.open('x') as f:json.dump(report,f,indent=2,sort_keys=True);f.write('\n')
    print(log.getvalue(),end='');print(json.dumps({key:report[key] for key in ('status','testsRun','failures','errors','skipped','externalActionsAttempted')}))
    return 0 if report['status']=='PASS' else 1

if __name__=='__main__':raise SystemExit(main())
