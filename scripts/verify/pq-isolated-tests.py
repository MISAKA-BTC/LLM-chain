#!/usr/bin/env python3
"""Generate an external Cargo project for unchanged public-API integration tests.

Requires Python 3.11+ and uses its standard library. This script never invokes
Cargo. The caller performs offline lockfile reconciliation and test execution.
It avoids unrelated workspace dev-dependencies and the large core cfg(test)
unit-test harness; it does not alter production features or acceptance checks.

Examples:
    python3 scripts/verify/pq-isolated-tests.py generate \
        --repository . --project /tmp/pq-isolated-tests --include-txscript
    python3 scripts/verify/pq-isolated-tests.py check-lock \
        --project /tmp/pq-isolated-tests --metadata /tmp/pq-isolated-tests/metadata.json
"""

import argparse
import copy
import hashlib
import json
from pathlib import Path
import re
import shutil
import sys
import tomllib


PACKAGE_NAME = "pq-isolated-verification"
PACKAGE_VERSION = "0.0.0"
NATIVE_TARGET = 'cfg(not(target_arch = "wasm32"))'
TESTS = (
    ("pq_utxo_policy", "consensus/core/tests/pq_utxo_policy.rs", "consensus/core/Cargo.toml",
     ("kaspa-consensus-core", "kaspa-hashes", "kaspa-muhash")),
    ("pq_mad2_auth", "consensus/core/tests/pq_mad2_auth.rs", "consensus/core/Cargo.toml",
     ("kaspa-consensus-core", "libcrux-ml-dsa", "sha3")),
    ("pq_utxo_commitment_v2", "consensus/tests/pq_utxo_commitment_v2.rs", "consensus/Cargo.toml",
     ("async-channel", "kaspa-consensus", "kaspa-consensus-core", "kaspa-database", "kaspa-muhash", "rand", "tokio")),
    ("pq_db_compatibility", "consensus/tests/pq_db_compatibility.rs", "consensus/Cargo.toml",
     ("async-channel", "bincode", "kaspa-consensus", "kaspa-consensus-core", "kaspa-consensus-notify",
      "kaspa-database", "kaspa-utils", "rocksdb", "serde")),
)
TXSCRIPT_TEST = (
    "pq_policy", "crypto/txscript/tests/pq_policy.rs", "crypto/txscript/Cargo.toml", ("kaspa-txscript",),
)


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def read_toml(path):
    return tomllib.loads(path.read_text(encoding="utf-8"))


def toml_value(value):
    if isinstance(value, str):
        return json.dumps(value, ensure_ascii=False)
    if isinstance(value, bool):
        return str(value).lower()
    if isinstance(value, int):
        return str(value)
    if isinstance(value, list):
        return "[" + ", ".join(toml_value(item) for item in value) + "]"
    if isinstance(value, dict):
        return "{ " + ", ".join(toml_value(key) + " = " + toml_value(item) for key, item in value.items()) + " }"
    raise TypeError(f"unsupported TOML value: {type(value).__name__}")


def dependency_table(value):
    return {"version": value} if isinstance(value, str) else copy.deepcopy(value)


def forbidden_feature(feature):
    leaf = feature.rsplit("/", 1)[-1].lstrip("?")
    return leaf == "evm" or leaf.startswith("private-") or leaf == "rfc12-import-failpoints"


def native_declarations(owner, name):
    for section in ("dependencies", "dev-dependencies"):
        declaration = owner.get(section, {}).get(name)
        if declaration is not None:
            yield section, dependency_table(declaration)
    native = owner.get("target", {}).get(NATIVE_TARGET, {})
    for section in ("dependencies", "dev-dependencies"):
        declaration = native.get(section, {}).get(name)
        if declaration is not None:
            yield f"target.{NATIVE_TARGET}.{section}", dependency_table(declaration)


def absolute_path_entry(entry, repository):
    entry = copy.deepcopy(entry)
    if "path" in entry:
        entry["path"] = str((repository / entry["path"]).resolve())
    return entry


def generate(args):
    repository = args.repository.resolve()
    project = args.project.resolve()
    if project == repository or repository in project.parents:
        raise ValueError("The verification project must be outside the production repository")
    if project.exists() and any(project.iterdir()):
        raise ValueError("Use a new or empty verification directory; existing outputs are not overwritten")
    manifest = read_toml(repository / "Cargo.toml")
    workspace = manifest["workspace"]
    targets = list(TESTS) + ([TXSCRIPT_TEST] if args.include_txscript else [])
    dependencies = {}
    sources = []
    consumer_manifests = {}
    for name, relative, consumer, names in targets:
        source = repository / relative
        data = source.read_bytes()
        text = data.decode("utf-8")
        # Direct references preserve the entire file, including its attributes,
        # helpers, test bodies and assertions. No source rewriting is performed.
        sources.append({
            "target": name, "source": relative, "sha256": sha256(data),
            "test_count": len(re.findall(r"(?m)^\s*#\[(?:tokio::)?test(?:\([^\]]*\))?\]", text)),
        })
        owner = read_toml(repository / consumer)
        consumer_manifests[consumer] = sha256((repository / consumer).read_bytes())
        for dependency in names:
            inherited = dependency_table(workspace["dependencies"][dependency])
            current = dependencies.setdefault(dependency, copy.deepcopy(inherited))
            for section, declaration in native_declarations(owner, dependency):
                if not declaration.get("workspace"):
                    raise ValueError(f"{consumer}: {section}.{dependency} is not workspace-inherited")
                if declaration.get("optional"):
                    raise ValueError(f"{consumer}: optional dependency {dependency} needs explicit review")
                for key, value in declaration.items():
                    if key in {"workspace", "features"}:
                        continue
                    if inherited.get(key) != value:
                        raise ValueError(f"{consumer}: {dependency}.{key} differs from the workspace declaration")
                extra = declaration.get("features", [])
                if extra:
                    current["features"] = sorted(set(current.get("features", [])) | set(extra))
            if any(forbidden_feature(feature) for feature in current.get("features", [])):
                raise ValueError(f"private or EVM feature requested for {dependency}")
    # Validate current public defaults rather than silently overriding them.
    for name in ("kaspa-consensus", "kaspa-consensus-core", "kaspa-txscript"):
        if name in dependencies:
            library = read_toml(repository / dependencies[name]["path"] / "Cargo.toml")
            if any(forbidden_feature(feature) for feature in library.get("features", {}).get("default", [])):
                raise ValueError(f"{name} defaults now enable an excluded feature; review the changed graph")
    package = {
        "name": PACKAGE_NAME, "version": PACKAGE_VERSION,
        "edition": workspace["package"]["edition"],
        "rust-version": workspace["package"]["rust-version"],
        "publish": False, "autolib": False, "autobins": False,
        "autotests": False, "autoexamples": False, "autobenches": False,
    }
    lines = ["# Generated by pq-isolated-tests.py; production manifests are unchanged.", "[package]"]
    lines += [f"{key} = {toml_value(value)}" for key, value in package.items()]
    lines += ["", "[workspace]", f"resolver = {toml_value(workspace.get('resolver', '2'))}", "", "[dependencies]"]
    for name, entry in sorted(dependencies.items()):
        lines.append(f"{toml_value(name)} = {toml_value(absolute_path_entry(entry, repository))}")
    for registry, entries in manifest.get("patch", {}).items():
        lines += ["", f"[patch.{toml_value(registry)}]"]
        for name, entry in sorted(entries.items()):
            lines.append(f"{toml_value(name)} = {toml_value(absolute_path_entry(dependency_table(entry), repository))}")
    for name, relative, _, _ in targets:
        lines += ["", "[[test]]", f"name = {toml_value(name)}", f"path = {toml_value(str(repository / relative))}"]
    for profile in ("dev", "test"):
        lines += ["", f"[profile.{profile}]", "opt-level = 0", "debug = 0", "incremental = false", "codegen-units = 256"]
    manifest_text = "\n".join(lines) + "\n"
    # Parse our output before writing it, so generation errors cannot look like
    # a valid project. Cargo itself is intentionally not invoked here.
    generated = tomllib.loads(manifest_text)
    if generated.get("dev-dependencies") or generated.get("features"):
        raise ValueError("unexpected verification-only feature or dev-dependency table")
    project.mkdir(parents=True, exist_ok=True)
    (project / "Cargo.toml").write_text(manifest_text, encoding="utf-8")
    for destination in ("Cargo.lock", "workspace.Cargo.lock"):
        shutil.copyfile(repository / "Cargo.lock", project / destination)
    shutil.copyfile(repository / "rust-toolchain.toml", project / "rust-toolchain.toml")
    (project / ".cargo").mkdir()
    (project / ".cargo/config.toml").write_text(
        "[net]\noffline = true\n\n[build]\njobs = 1\n\n"
        "# Large unoptimized Params fixtures need more than libtest's default stack.\n"
        "[env]\nRUST_MIN_STACK = { value = \"33554432\", force = false }\n",
        encoding="utf-8",
    )
    provenance = {
        "repository": str(repository), "purpose": "Unchanged public-API integration tests against ordinary production libraries, excluding unrelated dev-dependency graphs.",
        "package": {"name": PACKAGE_NAME, "version": PACKAGE_VERSION},
        "root_manifest_sha256": sha256((repository / "Cargo.toml").read_bytes()),
        "root_lockfile_sha256": sha256((repository / "Cargo.lock").read_bytes()),
        "generated_manifest_sha256": sha256(manifest_text.encode()),
        "consumer_manifest_sha256": consumer_manifests,
        "test_sources": sources,
        "dependencies_before_path_relocation": dependencies,
        "root_patches_before_path_relocation": manifest.get("patch", {}),
        "cargo_invoked": False,
        "limitations": ["The complete core cfg(test) unit harness is not exercised.",
                        "No EVM or private integration feature is requested; verify the resolved features with the metadata check.",
                        "Native integration tests use real production APIs and the existing assertions; this is not a release profile change."],
    }
    (project / "provenance.json").write_text(json.dumps(provenance, indent=2) + "\n", encoding="utf-8")
    (project / "README.md").write_text(
        "# Isolated PQ integration verification\n\n"
        "This project points directly to the repository's existing integration test files. "
        "It builds the ordinary production libraries and does not edit test bodies, assertions, "
        "production features, or release settings. It avoids the unrelated workspace test/dev graph "
        "that exceeded this environment's build resources. It does not replace the full core unit suite.\n\n"
        "The generator only writes this external project; it never runs Cargo. "
        "Dependencies, their inherited feature additions, patches, and the toolchain come from the repository. "
        "Both dev and test profiles use opt-level 0, debug 0, incremental false, and 256 codegen units. "
        "The generated Cargo config supplies a 32 MiB test-thread stack for the large unoptimized Params fixtures; "
        "this changes test resources, not validation rules.\n\n"
        "## Caller-controlled offline steps\n\n"
        "From this directory, first reconcile the copied lockfile without fetching packages:\n\n"
        "```sh\ncargo metadata --offline --format-version 1 > metadata.json\n```\n\n"
        "Then run the repository helper's `check-lock --project PROJECT --metadata PROJECT/metadata.json`. "
        "It must pass before testing: it rejects package versions, sources, checksums, or dependency edges "
        "absent from the copied workspace lock (except this project itself), and rejects EVM/private features. "
        "Removing unrelated workspace packages from the lock is expected. Do not use `cargo update`.\n\n"
        "```sh\nRUST_MIN_STACK=33554432 cargo test --offline --locked -j 1 --tests -- --test-threads=1\n```\n\n"
        "Keep `workspace.Cargo.lock`, `provenance.json`, metadata, the lock-check report, and test output "
        "as evidence. If a recorded source or manifest changes, regenerate a fresh project.\n",
        encoding="utf-8",
    )
    print(json.dumps({"status": "generated", "test_targets": len(sources), "test_functions": sum(item["test_count"] for item in sources),
                      "direct_dependencies": len(dependencies), "lockfile_copied_verbatim": True, "cargo_invoked": False}))


def package_key(package):
    return package["name"], package["version"], package.get("source", "")


def dependency_key(reference, packages):
    match = re.fullmatch(r"([^ ]+)(?: ([^ ]+))?(?: \((.+)\))?", reference)
    if match is None:
        raise ValueError(f"unrecognized lockfile dependency: {reference}")
    name, version, source = match.groups()
    matches = [key for key in packages if key[0] == name and (version is None or key[1] == version)
               and (source is None or key[2] == source)]
    if len(matches) != 1:
        raise ValueError(f"ambiguous lockfile dependency: {reference}")
    return matches[0]


def check_lock(args):
    project = args.project.resolve()
    provenance = json.loads((project / "provenance.json").read_text(encoding="utf-8"))
    repository = Path(provenance["repository"])
    errors = []
    baseline_bytes = (project / "workspace.Cargo.lock").read_bytes()
    if sha256(baseline_bytes) != provenance["root_lockfile_sha256"]:
        errors.append("workspace lock snapshot was modified")
    if sha256((repository / "Cargo.lock").read_bytes()) != provenance["root_lockfile_sha256"]:
        errors.append("repository lockfile changed after generation")
    if sha256((repository / "Cargo.toml").read_bytes()) != provenance["root_manifest_sha256"]:
        errors.append("repository manifest changed after generation")
    if sha256((project / "Cargo.toml").read_bytes()) != provenance["generated_manifest_sha256"]:
        errors.append("generated manifest changed after generation")
    for relative, expected in provenance["consumer_manifest_sha256"].items():
        if sha256((repository / relative).read_bytes()) != expected:
            errors.append("consumer manifest changed: " + relative)
    for source in provenance["test_sources"]:
        if sha256((repository / source["source"]).read_bytes()) != source["sha256"]:
            errors.append("test source changed: " + source["source"])
    baseline = tomllib.loads(baseline_bytes.decode())
    current = read_toml(project / "Cargo.lock")
    old = {package_key(package): package for package in baseline["package"]}
    new = {package_key(package): package for package in current["package"]}
    harness = (PACKAGE_NAME, PACKAGE_VERSION, "")
    if harness not in new:
        errors.append("external workspace lock has not been reconciled: harness package is missing")
    unexpected = sorted(set(new) - set(old) - {harness})
    for key in unexpected:
        errors.append("new package version or source: " + repr(key))
    edge_additions = []
    for key in sorted(set(new) & set(old)):
        if old[key].get("checksum") != new[key].get("checksum"):
            errors.append("checksum differs: " + repr(key))
        old_edges = {dependency_key(dep, old) for dep in old[key].get("dependencies", [])}
        new_edges = {dependency_key(dep, new) for dep in new[key].get("dependencies", [])}
        for edge in sorted(new_edges - old_edges):
            edge_additions.append({"package": key, "dependency": edge})
            errors.append("dependency edge added: " + repr((key, edge)))
    resolved_feature_check = "not_requested"
    selected_features = {}
    if args.metadata:
        metadata = json.loads(args.metadata.read_text(encoding="utf-8"))
        by_id = {package["id"]: package for package in metadata["packages"]}
        if Path(metadata.get("workspace_root", "")).resolve() != project:
            errors.append("metadata belongs to a different workspace")
        roots = [package for package in metadata["packages"]
                 if package["name"] == PACKAGE_NAME and package["version"] == PACKAGE_VERSION
                 and Path(package["manifest_path"]).resolve() == project / "Cargo.toml"]
        if len(roots) != 1:
            errors.append("metadata does not contain this verification package")
        if metadata.get("resolve") is None:
            errors.append("metadata must include the resolved dependency graph; do not use --no-deps")
        else:
            if roots and metadata["resolve"].get("root") != roots[0]["id"]:
                errors.append("metadata resolve root is not the verification package")
            for node in metadata["resolve"]["nodes"]:
                package = by_id[node["id"]]
                name = package["name"]
                features = node["features"]
                key = (name, package["version"], package.get("source") or "")
                if key not in new:
                    errors.append("resolved metadata package is absent from the reconciled lock: " + repr(key))
                if name in {"kaspa-consensus", "kaspa-consensus-core", "kaspa-txscript", "misaka-palw-remote"}:
                    selected_features[name] = features
                if name == "kaspa-evm" or any(forbidden_feature(feature) for feature in features):
                    errors.append("EVM/private feature graph present: " + name)
            resolved_feature_check = "checked"
    report = {
        "status": "fail" if errors else "pass", "errors": errors,
        "baseline_packages": len(old), "isolated_packages": len(new),
        "removed_workspace_packages": len(set(old) - set(new)),
        "new_packages_other_than_harness": unexpected,
        "new_dependency_edges": edge_additions,
        "resolved_feature_check": resolved_feature_check,
        "selected_production_features": selected_features,
        "lockfile_sha256": sha256((project / "Cargo.lock").read_bytes()),
        "test_sources_unchanged": not any(error.startswith("test source changed") for error in errors),
        "cargo_invoked": False,
    }
    output = args.output or project / "lock-check.json"
    output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(report))
    if errors:
        raise SystemExit(1)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    actions = parser.add_subparsers(dest="action", required=True)
    generator = actions.add_parser("generate", help="Generate only; never execute Cargo")
    generator.add_argument("--repository", type=Path, required=True)
    generator.add_argument("--project", type=Path, required=True)
    generator.add_argument("--include-txscript", action="store_true")
    checker = actions.add_parser("check-lock", help="Check a caller-reconciled lock and optional metadata; no Cargo execution")
    checker.add_argument("--project", type=Path, required=True)
    checker.add_argument("--metadata", type=Path)
    checker.add_argument("--output", type=Path)
    args = parser.parse_args()
    try:
        generate(args) if args.action == "generate" else check_lock(args)
    except (OSError, ValueError, KeyError, TypeError) as error:
        print(f"pq-isolated-tests: {error}", file=sys.stderr)
        raise SystemExit(1) from error


if __name__ == "__main__":
    main()
