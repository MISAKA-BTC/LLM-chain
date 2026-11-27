"""Check byte coverage of a cold S3 generation's palw-retention files in named recovery points."""
import argparse
from collections import defaultdict
import json
from pathlib import Path

from rfc12_acceptance_observe import sha256_file


def manifest(image):
    record = json.loads((image / 'manifest.json').read_bytes())
    if record['version'] != 1 or record['identity']['profile'] != 'tfo3':
        raise ValueError(f'unsupported recovery point: {image}')
    return record


def material_rows(record):
    for name, entry in record['files'].items():
        path = Path(name)
        if 'palw-retention' not in path.parts or entry == {'directory': True}:
            continue
        if path.is_absolute() or '..' in path.parts or set(entry) != {'sha256'}:
            raise ValueError(f'unsupported retained material entry: {name}')
        yield path, entry['sha256']


def verified_size(image, path, digest):
    file = image / 'data' / path
    if file.resolve(strict=True) != file or not file.is_file() or sha256_file(file) != digest:
        raise ValueError(f'retained material differs from manifest: {file}')
    return file.stat().st_size


def compare(source, survivors):
    source = source.resolve(strict=True)
    survivors = [p.resolve(strict=True) for p in survivors]
    if not survivors or source in survivors or len(set(survivors)) != len(survivors):
        raise ValueError('provide distinct source and surviving generations')
    original = manifest(source)
    locations = defaultdict(list)
    for image in survivors:
        record = manifest(image)
        if (record['identity'], record['home']) != (original['identity'], original['home']):
            raise ValueError(f'network or home mismatch: {image}')
        for path, digest in material_rows(record):
            locations[digest].append((image, path))

    missing = []
    checked = {}
    witnesses = defaultdict(int)
    total = 0
    for path, digest in material_rows(original):
        size = verified_size(source, path, digest)
        total += 1
        if not locations[digest]:
            missing.append(dict(path=str(path), sha256=digest, bytes=size))
        else:
            if digest not in checked:
                image, other = locations[digest][0]
                verified_size(image, other, digest)
                checked[digest] = image.name
            witnesses[checked[digest]] += 1
    return dict(source=source.name, survivors=[p.name for p in survivors], sourceFiles=total,
                coveredFiles=total - len(missing), verifiedCopiesByGeneration=dict(witnesses),
                missingBytes=sum(row['bytes'] for row in missing), missing=missing)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('source', type=Path)
    parser.add_argument('survivors', type=Path, nargs='+')
    args = parser.parse_args()
    report = compare(args.source, args.survivors)
    print(json.dumps(report, indent=2))
    raise SystemExit(1 if report['missing'] else 0)
