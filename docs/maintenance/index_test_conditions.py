"""Print a TSV index of Rust test declarations and their file-level RFC audit references.

Use alongside the non-Rust drill and Markdown inventories. A reference is a review lead,
not a claim about the body of a test, its compiled feature set, or its runtime result.
"""
import csv
from pathlib import Path
import re
import subprocess
import sys
from urllib.parse import unquote

ROOT = Path(__file__).resolve().parents[2]
MATRIX = ROOT / "docs/devnet/palw-testnet-spec-audit.md"
TEST = re.compile(r"^\s*#\[\s*(?:(?:[\w]+::)*test|wasm_bindgen_test|rstest|test_case)\s*[\](]")
FUNCTION = re.compile(r"\bfn\s+([a-zA-Z_][\w]*)\s*[(<]")


def audit_refs():
    refs = {}
    section = None
    for line in MATRIX.read_text().splitlines():
        heading = re.match(r"### (\d\d)\s", line)
        if heading:
            section = int(heading[1])
        elif line.startswith("## "):
            section = None
        if section is None or not line.startswith("|"):
            continue
        for target in re.findall(r"\]\(([^)#]+\.rs)\)", line):
            path = (MATRIX.parent / unquote(target)).resolve().relative_to(ROOT)
            refs.setdefault(path, set()).add(section)
    return refs


def declarations(source):
    marker = None
    for n, line in enumerate(source.splitlines(), 1):
        if TEST.match(line):
            marker = n
        if marker is None:
            continue
        function = FUNCTION.search(line)
        if function:
            yield marker, function[1]
            marker = None
        elif line.strip() and not line.lstrip().startswith(("#", "//", "/*", "*")) and line.rstrip().endswith((";", "}")):
            yield marker, "(inspect macro or registration)"
            marker = None
    if marker is not None:
        yield marker, "(inspect registration)"


def main():
    refs = audit_refs()
    output = csv.writer(sys.stdout, delimiter="\t", lineterminator="\n")
    output.writerow(["source", "attribute_line", "declared_case", "RFC_ADR_in_file_matrix"])
    paths = subprocess.check_output(["git", "ls-files", "-z", "--", "*.rs"], cwd=ROOT).decode().split("\0")
    for name in filter(None, paths):
        path = Path(name)
        pairs = ",".join(f"{n:04}" for n in sorted(refs.get(path, [])))
        for line, case in declarations((ROOT / path).read_text()):
            output.writerow([name, line, case, pairs])


if __name__ == "__main__":
    main()
