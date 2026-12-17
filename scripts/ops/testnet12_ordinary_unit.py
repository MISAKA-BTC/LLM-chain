"""Read-only verification of a systemd T12 ordinary cutover or v8 recovery."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import subprocess

import testnet12_ordinary_launcher as launch

require = launch.require
ROOT = Path('/etc/systemd/system')
OVERRIDE = 'z' * 81 + '-ordinary-' + launch.CANDIDATE[:9] + '.conf'
LAUNCHERS = {'original': launch.OLD / 'start-candidate', 'candidate': launch.NEW / 'start-candidate',
             'recovery': launch.NEW / 'recover-v8'}


def check(unit, mode, expected, properties, contents):
    require(unit in launch.TEMPLATES and mode in LAUNCHERS, 'unknown unit or mode')
    require(properties['LoadState'] == 'loaded' and properties['NeedDaemonReload'] == 'no'
            and properties['FragmentPath'] == str(ROOT / unit), 'unit not loaded from expected fragment')
    launcher = LAUNCHERS[mode]
    command = f'{{ path={launcher} ; argv[]={launcher} ; ignore_errors=no ; '
    start = properties['ExecStart']
    require(start.startswith(command) and start.count('path=') == 1, 'effective command changed')
    override = ROOT / (unit + '.d') / OVERRIDE
    paths = properties['DropInPaths'].split()
    require(paths and len(paths) == len(set(paths)), 'missing or repeated drop-in')
    base = contents
    if mode == 'original':
        require(str(override) not in paths, 'unexpected cutover drop-in')
    else:
        require(paths[-1] == str(override), 'cutover not last')
        suffix = f'\n# {override}\n[Service]\nExecStart=\nExecStart={launcher}\n'.encode()
        require(contents.endswith(suffix), 'unexpected cutover contents')
        base = contents[:-len(suffix)]
        paths = paths[:-1]
    require(all(Path(path).name < OVERRIDE for path in paths), 'competing override')
    require(sha256(base).hexdigest() == expected, 'original unit changed')
    return dict(unit=unit, mode=mode, baseSha256=expected, effectiveSha256=sha256(contents).hexdigest(),
                launcher=str(launcher), override=str(override), deploymentAuthorized=False)


def observe(unit, mode, expected):
    require(unit in launch.TEMPLATES, 'unknown unit')
    fields = 'LoadState,NeedDaemonReload,FragmentPath,DropInPaths,ExecStart'
    def read():
        raw = subprocess.check_output(['systemctl', 'show', unit, '--property=' + fields], text=True)
        return dict(line.split('=', 1) for line in raw.splitlines())
    props = read()
    data = subprocess.check_output(['systemctl', 'cat', unit])
    report = check(unit, mode, expected, props, data)
    require(props == read() and data == subprocess.check_output(['systemctl', 'cat', unit]), 'unit changed during read')
    return report


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('unit', choices=sorted(launch.TEMPLATES))
    parser.add_argument('mode', choices=sorted(LAUNCHERS))
    parser.add_argument('original_sha256')
    args = parser.parse_args()
    print(json.dumps(observe(args.unit, args.mode, args.original_sha256), sort_keys=True))
