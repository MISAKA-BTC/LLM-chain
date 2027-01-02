"""Synthetic files only. No model loads, node access or signing."""
from copy import deepcopy
from hashlib import blake2b, sha256
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import patch

from paid_model_admission_fleet import BASE
from testnet12_exec_carriers import network_domain
from testnet12_tb1_edge_worker import direct_models as models


def h(n):
    return f'{n:0128x}'


def store(path, raw):
    models.retained(path, raw)
    return dict(path=str(path), sha256=sha256(raw).hexdigest())


class ResidentModels(TestCase):
    def setUp(self):
        tmp = TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name).resolve() / 'session'
        self.root.mkdir(mode=0o700)
        self.source = self.root.parent / 'existing'
        self.source.mkdir(mode=0o700)
        self.assets = {h(n):store(self.source / f'{n}.tir', bytes([n])*20) for n in range(6, 0, -1)}
        self.native = dict(network='devnet-1', genesis=h(41))
        self.roots = {BASE:h(10), **{h(n):h(10+n) for n in range(1, 7)}}
        self.service = dict(pin=dict(**self.native, fleetRoots=self.roots),
                            genesis=h(41), models={k:{} for k in self.assets})

    def prepare(self, assets=None):
        return models.prepare(self.root, self.native, self.service, self.assets if assets is None else assets)

    def verify(self, pin, quick=False):
        return models.verify(self.root, self.native, self.service, pin, check_files=not quick)

    def test_genesis_models_bind_inventory_and_worker_on_restart(self):
        from tests.w15_fixture import catalog
        rows = catalog()
        self.assets = {r["model"]: self.assets[h(i+1)] for i,r in enumerate(rows)}
        self.roots = {BASE:h(10), **{r["model"]:r["artifact"] for r in rows}}
        self.service["pin"]["fleetRoots"] = self.roots
        self.service["models"] = {m:{} for m in self.assets}
        rows[0]["tirSha256"] = self.assets[rows[0]["model"]]["sha256"]
        self.native.update(genesisModels=rows)
        self.service["pin"].update(genesisModels=deepcopy(rows),
                                   modelDecisions={r["model"]:r["acceptedModel"] for r in rows})
        for r in rows:
            self.service["models"][r["model"]]["decision"] = r["acceptedModel"]
        pin = self.prepare()
        self.verify(pin, quick=True)
        other = deepcopy(self.assets)
        other[rows[0]["model"]]["sha256"] = "88"*32
        with self.assertRaisesRegex(ValueError, "differ from Genesis"):
            self.prepare(other)
        for item, key in ((rows[2],"artifact"), (self.service["models"][rows[0]["model"]],"decision"),
                          (self.service["pin"]["modelDecisions"], rows[-1]["model"])):
            original = item[key]
            item[key] = h(88)
            with self.assertRaisesRegex(ValueError, "differ from Genesis"):
                self.verify(pin, quick=True)
            item[key] = original

    def test_exact_wire_restart_and_no_model_copy(self):
        pin = self.prepare()
        rows = [dict(classId=k, inventoryRoot=self.roots[k], **self.assets[k]) for k in sorted(self.assets)]
        doc = dict(version=1, network=network_domain('devnet-1', h(41)).hex(), models=rows)
        raw = models.canonical(doc)
        path = self.root / f'resident-models-v1-{blake2b(raw).hexdigest()}.json'
        self.assertEqual(pin, dict(path=str(path), sha256=sha256(raw).hexdigest()))
        self.assertEqual(self.prepare(dict(reversed(self.assets.items()))), pin)
        self.assertEqual(list(self.root.iterdir()), [path])
        self.assertEqual(path.read_bytes(), raw)
        self.assertEqual(self.verify(pin), doc)
        with patch.object(models, 'file_digest', side_effect=AssertionError):
            self.assertEqual(self.verify(pin, quick=True), doc)

    def test_only_six_paid_classes_with_separate_registered_roots(self):
        for other in (BASE, h(99)):
            assets = self.assets.copy()
            assets[other] = assets.pop(h(1))
            with self.assertRaises(ValueError):
                self.prepare(assets)
        for wrong in (self.roots[h(1)], self.roots[BASE], h(0), 'A'*128):
            with patch.dict(self.roots, {h(2):wrong}), self.assertRaises(ValueError):
                self.prepare()
        with patch.dict(self.service['models'], {BASE:{}}), self.assertRaises(ValueError):
            self.prepare()
        del self.roots[BASE]
        with self.assertRaises(ValueError):
            self.prepare()
        self.assertFalse(list(self.root.iterdir()))

    def test_identical_content_path_inode_or_unpinned_bytes_rejected(self):
        one = self.assets[h(1)]
        copy = store(self.source/'copy.tir', Path(one['path']).read_bytes())
        for asset in (one, copy, dict(one, sha256='0'*64), dict(one, sha256='A'*64),
                      dict(one, sha256='1'*64), dict(one, extra=False), dict(one, path='relative.tir'),
                      dict(one, path=one['path'].replace('/1.tir', '/./1.tir'))):
            with patch.dict(self.assets, {h(2):asset}), self.assertRaises(ValueError):
                self.prepare()
        self.assertFalse(list(self.root.iterdir()))

    def test_another_catalog_is_not_a_tir_and_cannot_be_nested(self):
        pin = self.prepare()
        with patch.dict(self.assets, {h(2):pin}), self.assertRaises(ValueError):
            self.prepare()
        self.assertEqual(list(self.root.iterdir()), [Path(pin['path'])])

    def test_replacement_during_hash_cannot_publish_a_stale_index(self):
        source = Path(self.assets[h(1)]['path'])
        file_digest = models.file_digest

        def replace(stream, algo):
            result = file_digest(stream, algo)
            source.unlink()
            source.write_bytes(b'different')
            return result

        with patch.object(models, 'file_digest', side_effect=replace), self.assertRaises(ValueError):
            self.prepare()
        self.assertFalse(list(self.root.iterdir()))

    def test_quick_mode_still_rejects_missing_empty_linked_and_duplicate_files(self):
        pin = self.prepare()
        path = Path(self.assets[h(1)]['path'])
        alias = self.source/'hardlink'
        alias.hardlink_to(path)
        with self.assertRaises(ValueError):
            self.verify(pin, quick=True)
        alias.unlink()
        path.unlink()
        with self.assertRaises((ValueError, OSError)):
            self.verify(pin, quick=True)
        path.symlink_to(self.assets[h(2)]['path'])
        with self.assertRaises(ValueError):
            self.verify(pin, quick=True)
        path.unlink()
        path.touch()
        with self.assertRaises(ValueError):
            self.verify(pin, quick=True)
        path.write_bytes(b'changed')
        with self.assertRaises(ValueError):
            self.verify(pin)

    def test_noncanonical_or_rewritten_ledger_is_not_evidence(self):
        pin = self.prepare()
        doc = self.verify(pin)
        path = Path(pin['path'])
        raw = path.read_bytes()
        wrong = [raw+b'\n', b'{"version":1,'+raw[1:], models.canonical(dict(doc, version=True)),
                 models.canonical(dict(doc, extra=1)), models.canonical(dict(doc, network=h(19))),
                 models.canonical(dict(doc, models=doc['models'][::-1]))]
        for key, bad in [('inventoryRoot', h(40)), ('sha256', doc['models'][1]['sha256']),
                         ('classId', BASE), ('path', doc['models'][1]['path'])]:
            changed = deepcopy(doc)
            changed['models'][0][key] = bad
            wrong.append(models.canonical(changed))
        for data in wrong:
            other = store(self.root / f'resident-models-v1-{blake2b(data).hexdigest()}.json', data)
            with self.assertRaises(ValueError):
                self.verify(other, quick=True)
        outside = store(self.source / path.name, raw)
        with self.assertRaises(ValueError):
            self.verify(outside, quick=True)
        with self.assertRaises(ValueError):
            self.verify(dict(pin, sha256='c'*64), quick=True)
        path.write_bytes(b'partial')
        with self.assertRaises(ValueError):
            self.verify(pin, quick=True)
        with self.assertRaises(ValueError):
            self.prepare()
        self.assertEqual(path.read_bytes(), b'partial')

    def test_different_session_untrusted_ledger_and_oversize(self):
        pin = self.prepare()
        for target, change in [(self.native, dict(network='testnet-12')), (self.native, dict(genesis=h(99))),
                               (self.service['pin'], dict(genesis=h(8))), (self.roots, {h(2):h(99)})]:
            with patch.dict(target, change), self.assertRaises(ValueError):
                self.verify(pin, quick=True)
        index = Path(pin['path'])
        index.chmod(0o644)
        with self.assertRaises(ValueError):
            self.verify(pin, quick=True)
        index.chmod(0o600)
        data = b' ' * 65537
        oversized = store(self.root / f'resident-models-v1-{blake2b(data).hexdigest()}.json', data)
        with self.assertRaises(ValueError):
            self.verify(oversized, quick=True)
