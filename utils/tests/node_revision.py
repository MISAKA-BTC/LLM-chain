"""Small offline Cargo graph. Uses the actual build scripts without building a node."""
from pathlib import Path
import json
import os
import shutil
import subprocess as sp
import sys
import tempfile

from build_commit import EXPECTED, NO_HASH, UTILS, git

ROOT = UTILS.parent
MODE = 'MISAKA_T12_NODE_ONLY'


def setup(repo):
    repo.mkdir()
    git(repo, 'init', '-q', '-b', 'main')
    for key, value in [('user.name', 'fixture'), ('user.email', 'fixture@example.invalid'), ('commit.gpgsign', 'false'), ('core.abbrev', '7')]:
        git(repo, 'config', key, value)
    (repo/'Cargo.toml').write_text('[workspace]\nmembers=["utils","consensus/core","consensus","kaspad"]\nresolver="3"\n')
    for name, folder, deps in [
        ('kaspa-utils', 'utils', '[build-dependencies]\nduct="0.13.7"'),
        ('kaspa-consensus-core', 'consensus/core', '[dependencies]\nkaspa-utils={path="../../utils"}'),
        ('kaspa-consensus', 'consensus', '[dependencies]\nkaspa-consensus-core={path="core"}'),
        ('kaspad', 'kaspad', '[lib]\nname="kaspad_lib"\ncrate-type=["cdylib","lib"]\n[features]\nevm=[]\n[dependencies]\nkaspa-utils={path="../utils"}\nkaspa-consensus={path="../consensus"}'),
    ]:
        (repo/folder/'src').mkdir(parents=True)
        (repo/folder/'Cargo.toml').write_text(f'[package]\nname="{name}"\nversion="1.1.0"\nedition="2024"\n{deps}\n')
    (repo/'utils/tests').mkdir()
    for file in ['utils/tests/build_commit.py', 'utils/build.rs', 'utils/src/git.rs', 'kaspad/build.rs', 'kaspad/src/revision.rs']:
        shutil.copyfile(ROOT/file, repo/file)
    (repo/'utils/src/lib.rs').write_text("""
pub mod git;
pub mod hex {
    pub trait FromHex: Sized { fn from_hex(text: &str) -> Result<Self, ()>; }
    impl FromHex for Vec<u8> {
        fn from_hex(text: &str) -> Result<Self, ()> {
            if text.len() % 2 == 1 {return Err(());}
            (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i+2],16).map_err(|_|())).collect()
        }
    }
}
pub mod sysinfo {
    #[derive(Default)]
    pub struct SystemInfo {
        pub git_hash: Option<Vec<u8>>, pub git_short_hash: Option<Vec<u8>>, pub version: String,
    }
}
""")
    (repo/'consensus/src/lib.rs').write_text('pub use kaspa_consensus_core::shared;')
    (repo/'consensus/core/src/lib.rs').write_text('pub fn shared() -> Option<&\'static str> { kaspa_utils::git::hash_str() }')
    (repo/'kaspad/src/lib.rs').write_text("""
mod revision;
pub fn run() {
    use kaspa_utils::hex::FromHex;
    let info=revision::system_info();
    let full=revision::hash_str().unwrap();
    assert_eq!(info.git_hash, Vec::from_hex(full).ok());
    let short=info.version.strip_prefix("v1.1.0-").unwrap();
    assert!(full.starts_with(short));
    assert_eq!(info.git_short_hash, Vec::from_hex(short).ok());
    if cfg!(node_revision) {
        assert_eq!(kaspa_consensus::shared(), None);
        assert!(short.len() >= 8 && short.len() % 2 == 0);
        assert_eq!(info.git_short_hash.unwrap(), info.git_hash.unwrap()[..short.len()/2]);
        assert_eq!(revision::with_short_hash("v1.1.0"), info.version);
    }
    else { assert_eq!(kaspa_consensus::shared(), Some(full)); }
    println!("kaspad {}", revision::long_version());
}
""")
    (repo/'kaspad/src/main.rs').write_text('fn main() { kaspad_lib::run(); }')
    sp.run(['cargo', 'generate-lockfile', '--offline'], cwd=repo, check=True)
    git(repo, 'add', '.')
    git(repo, 'commit', '-qm', 'baseline')


def check(repo, env, label, *, stale=None, mode=True, disabled=False):
    head = git(repo, 'rev-parse', 'HEAD')
    child = {**env, EXPECTED: stale or head}
    if mode:
        child[MODE] = '1'
    if disabled:
        child[NO_HASH] = '1'
    run = sp.run(['cargo', 'build', '--offline', '--locked', '-p', 'kaspad', '--bin', 'kaspad',
                  '--message-format=json-render-diagnostics'], cwd=repo, env=child, text=True, capture_output=True)
    if stale or disabled:
        assert run.returncode and ('expected Git commit' in run.stderr or 'disabled node revision' in run.stderr), run.stderr
        return
    assert run.returncode == 0, run.stderr
    artifacts = [json.loads(x) for x in run.stdout.splitlines()]
    rebuilt = {a['target']['name'] for a in artifacts if a['reason']=='compiler-artifact' and not a['fresh']
               and a['target']['name'] in ('kaspa_utils','kaspa_consensus_core','kaspa_consensus','kaspad_lib','kaspad')}
    result = sp.check_output([Path(env['CARGO_TARGET_DIR'])/'debug/kaspad', '--version'], text=True).strip()
    assert result == 'kaspad 1.1.0'+(' '+head if mode else ''), result
    print(label, sorted(rebuilt), flush=True)
    return rebuilt


def supervised_fixture(repo, env):
    target = Path(env['CARGO_TARGET_DIR'])
    probe, = (target/'debug/build').glob('kaspa-utils-*/build-script-build')
    previous = None
    for label in ('baseline', 'same-source', 'commit-only', 'consensus-change'):
        if label == 'consensus-change':
            with (repo/'consensus/core/src/lib.rs').open('a') as source:
                source.write('\npub const NEW_INPUT:u8=2;\n')
            git(repo, 'commit', '-qam', 'consensus core change')
        if label == 'commit-only':
            git(repo, 'commit', '--allow-empty', '-qm', 'new release revision')
        head = git(repo, 'rev-parse', 'HEAD')
        report = target/(label+'.json')
        sp.run([sys.executable, '-B', ROOT/'scripts/ops/testnet12_build_timings.py', '--case', label,
                '--commit', head, '--node-probe', probe, '--output', report], cwd=repo, env=env, check=True)
        if previous:
            sp.run([sys.executable, '-B', ROOT/'scripts/ops/testnet12_compare_node_builds.py',
                    previous, report], cwd=repo, check=True)
        previous = report
        row = json.loads(report.read_bytes())
        assert row['verified_node']['version'].endswith(head)
        assert len(row['verified_node']['sha256']) == 64
        rebuilt = [a['name'] for a in row['artifacts'] if not a['fresh']]
        if label == 'same-source':
            assert not rebuilt, rebuilt
        if label == 'commit-only':
            assert sorted(rebuilt) == ['kaspad', 'kaspad_lib'], rebuilt


def main():
    with tempfile.TemporaryDirectory() as tmp:
        repo = Path(tmp)/'primary'
        env = dict(os.environ, CARGO_TARGET_DIR=str(Path(tmp)/'target'), CARGO_PROFILE_DEV_DEBUG='0', CARGO_INCREMENTAL='0')
        for key in (MODE, NO_HASH, EXPECTED):
            env.pop(key, None)
        setup(repo)
        first = git(repo, 'rev-parse', 'HEAD')
        check(repo, env, 'baseline')
        assert check(repo, env, 'same-source') == set()
        git(repo, 'commit', '--allow-empty', '-qm', 'new revision')
        check(repo, env, 'old pin', stale=first)
        assert check(repo, env, 'commit-only') == {'kaspad_lib', 'kaspad'}
        with (repo/'consensus/src/lib.rs').open('a') as source:
            source.write('\npub const PROBE:u8=1;\n')
        git(repo, 'commit', '-qam', 'consensus change')
        assert check(repo, env, 'consensus-change') == {'kaspa_consensus', 'kaspad_lib', 'kaspad'}
        supervised_fixture(repo, env)
        check(repo, env, 'disabled', disabled=True)
        git(repo, 'checkout', '-q', '--detach', first)
        check(repo, env, 'detached')
        linked = Path(tmp)/'linked'
        git(repo,'worktree','add','-q',str(linked),'main')
        git(repo,'pack-refs','--all','--prune')
        check(linked,env,'linked packed')
        old = git(linked,'rev-parse','HEAD')
        git(linked,'commit','--allow-empty','-qm','unpack')
        check(linked,env,'packed stale',stale=old)
        check(linked,env,'advanced')
        check(linked,env,'ordinary metadata restored',mode=False)


if __name__ == '__main__':
    main()
