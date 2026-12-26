"""Read-only Llama recovery check. Matching bytes alone do not establish inventory."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import stat

DOCS = Path(__file__).resolve().parents[2] / "docs"
SEVEN = DOCS / "evidence/palw/devnet-seven-1216"
ARCHIVE = DOCS / "design/palw/rfc-completion-audit-2026-10-17/source_evidence.md"
REPO = "mradermacher/Llama-3.2-3B-Instruct-uncensored-GGUF"
DOMAIN = b"misaka-palw/tir/container-file/v1"


def pins():
    archive = re.sub(r"(?m)^\d+: ", "", ARCHIVE.read_text())
    start = archive.index('"repo": "' + REPO + '"')
    section = archive[archive.rindex('"source":', 0, start):start + 4096]
    source, model, binding = [
        json.JSONDecoder().raw_decode(section.split(f'"{name}": ', 1)[1])[0]
        for name in ("source", "class", "bind_class")
    ]
    registry = (SEVEN / "registry.json").read_bytes()
    evidence = json.loads((SEVEN / "verification.json").read_bytes())
    if hashlib.sha256(registry).hexdigest() != evidence["registrySha256"]:
        raise ValueError("registry changed")
    row, = [r for r in json.loads(registry)["classes"] if r["classId"] == model["class_id"]]
    dist, = [r for r in evidence["sourceDistributions"] if r["classId"] == row["classId"]]
    url = f"https://huggingface.co/{REPO}/resolve/{source['revision']}/{source['file']}"
    if not (
        source["repo"] == REPO and url == dist["url"]
        and source["bytes"] == dist["sourceBytes"] and source["sha256"] == dist["sourceSha256"]
        and model["inventory_root"] == row["artifactRoot"] == row["registeredTirInventoryRoot"] == dist["inventoryRoot"]
        and row["nCtx"] == model["max_context"] and row["registeredDaa"] == 5806
        and dist["archivedDeclaration"] == {k: model[k] for k in (
            "layout_digest", "declared_file_digest", "declared_file_bytes", "max_context", "h_tile")}
        and binding["status"] == "PASS" and binding["class_artifact_unchanged"] is True
    ):
        raise ValueError("inconsistent conversion evidence")
    return source, model, binding["new_pack_digest"]


def verify(path, size, expected, *, tir):
    digest = hashlib.blake2b(key=DOMAIN) if tir else hashlib.sha256()
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as file:
        before = os.fstat(file.fileno())
        if not stat.S_ISREG(before.st_mode) or before.st_size != size:
            raise ValueError("unexpected file type or length")
        remaining = size
        while remaining:
            chunk = file.read(min(remaining, 1 << 20))
            if not chunk:
                raise ValueError("truncated candidate")
            remaining -= len(chunk)
            digest.update(chunk)
        after = os.fstat(file.fileno())
        if (before.st_mtime_ns != after.st_mtime_ns or before.st_ctime_ns != after.st_ctime_ns
                or size != after.st_size or not os.path.samestat(after, os.lstat(path))
                or digest.hexdigest() != expected):
            raise ValueError("candidate changed or digest mismatch")
    return True


def report(gguf=None, tir=None):
    source, model, pack = pins()
    return dict(source=source, archivedClass=model, archivedPackDigest=pack,
                sourceVerified=gguf is not None and verify(gguf, source["bytes"], source["sha256"], tir=False),
                originalFileVerified=tir is not None and verify(
                    tir, model["declared_file_bytes"], model["declared_file_digest"], tir=True),
                inventoryRecomputed=False, executionVerified=False, miningAuthorizationChecked=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--gguf")
    parser.add_argument("--tir")
    print(json.dumps(report(**vars(parser.parse_args())), indent=2))
