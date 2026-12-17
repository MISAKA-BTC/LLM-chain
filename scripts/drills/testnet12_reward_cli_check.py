"""Check a pinned CLI's reward-error protocol with a synthetic two-job authority.

The missing authorization fields must fail before the CLI opens an RPC connection.
No existing miner directory or signing material is supplied.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile

from paid_model_settlement import RewardAuthorityMismatch, receipt_bytes


def check(executable, expected):
    cli = executable.resolve(strict=True)

    def verify_binary():
        with cli.open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != expected:
                raise ValueError("unexpected CLI digest")

    verify_binary()
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp).resolve()
        series = root / "series.json"
        authority = root / "miner-series-authority.json"
        jobs = [dict(assignment=k*128, request="unused", mine_request="unused", panel_signers="unused")
                for k in "bc"]
        inputs = {series: json.dumps(dict(genesis="a"*128, assignments=jobs)).encode(), authority: b"{}"}
        for path, data in inputs.items():
            path.write_bytes(data)
        outputs = {}
        for fmt in ("human", "json"):
            argv = [cli, "--rpc", "127.0.0.1:1", "--output", fmt, "mining", "mine-paid-series",
                    "--manifest", series, "--outbox", root, "--inspect-rewards", "--expected-reward-peer",
                    "unused", "--checkpoint", "1:" + "d"*128]
            proc = subprocess.Popen(argv, cwd=root, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                    stderr=subprocess.PIPE)
            try:
                receipt_bytes(proc, timeout=15)
            except RewardAuthorityMismatch:
                if proc.returncode != 1:
                    raise ValueError("wrong CLI exit status")
                outputs[fmt] = "RewardAuthorityMismatch"
            else:
                raise ValueError("invalid reward authority accepted")
            if set(root.iterdir()) != set(inputs) or any(p.is_symlink() or p.read_bytes() != data
                                                       for p, data in inputs.items()):
                raise ValueError("inspection changed the synthetic outbox")
    verify_binary()
    return dict(cliSha256=expected, formats=outputs, syntheticOnly=True, publicQualification=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("executable", type=Path)
    parser.add_argument("sha256")
    args = parser.parse_args()
    print(json.dumps(check(args.executable, args.sha256), sort_keys=True))
