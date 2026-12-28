"""Single-use edge devnet-1 wallet funding. All external operations belong to the parent."""
from copy import deepcopy
from hashlib import sha256
import os
from pathlib import Path
import stat
import testnet12_tb1_edge_capture as audit
from testnet12_tb1_edge_worker.paid_runtime import private, exclusive

gate = audit.gate
f = gate.f
need = gate.require
ECONOMICS = '39f25c9bc93e95f19d72d73a8f60f15d62b25a7493fac40ae09bed70bf6522f9'
NATIVE = {'scope.json': 4096, 'wallet-send.intent.json': 65536, 'wallet-send.completed.json': 131072}

DELIVERED = {**NATIVE, **dict.fromkeys(f.HANDOFF, 8192)}


def _native(directory, *, live=False):
    names = _names(directory)
    # Old three-file records remain readable, never sufficient for fresh delivery.
    layout = DELIVERED if live or names != NATIVE.keys() else NATIVE
    need(names == layout.keys(), "missing or extra native signing record")
    return {k:_read(directory/k, n) for k,n in layout.items()}


def _mkdir(path):
    private(path.parent)
    path.mkdir(mode=0o700)
    private(path)
    fd = os.open(path.parent, os.O_DIRECTORY | os.O_RDONLY | os.O_NOFOLLOW)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def _bytes(path, limit=1 << 20):
    private(path.parent)
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), 'rb') as src:
        s = os.fstat(src.fileno())
        need(stat.S_ISREG(s.st_mode) and s.st_uid == os.geteuid() and s.st_nlink == 1
             and not s.st_mode & 0o077 and 0 < s.st_size <= limit, 'unsafe or oversized retained input')
        raw = src.read(limit+1)
        need(len(raw) == s.st_size and os.path.samestat(s, path.lstat())
             and os.fstat(src.fileno()).st_mtime_ns == s.st_mtime_ns, 'changed retained input')
        return raw


def _read(path, limit=1 << 20):
    return f.json_bytes(_bytes(path, limit))


def _save(path, obj):
    private(path.parent)
    raw = f.encoded(obj) + b'\n'
    exclusive(path, raw)
    need(_bytes(path) == raw, 'changed wallet record')


def _same(a, b):
    return f.encoded(a) == f.encoded(b)


def _names(directory):
    private(directory)
    return {p.name for p in directory.iterdir()}


def _profile(capture, cfg):
    plan, installed = capture.plan, capture.native
    net, wire, pin, econ = cfg['profile']
    flag, rules, generation = cfg['extra']
    session = Path(wire).parent
    need(net == installed['network'] == plan['identity']['network'] == 'devnet-1'
         and installed['genesis'] == plan['identity']['genesis'] != f.tb.GENESIS
         and cfg['build']['commit'] == installed['build']['sourceCommit'] == gate.COMMIT
         and installed['build']['privateIntegrationClock'] is True
         and installed['build']['privateIntegrationConfig'] is True
         and cfg['heartbeatAddress'] == plan['payer'] and flag == '--tb1-generation-rules'
         and [wire, econ, rules] == [str(session / x) for x in
                                   ('paid-genesis-v2.borsh', 'economics.json', 'generation.json')]
         and sha256(_bytes(Path(wire), 16 << 20)).hexdigest() == pin == installed['manifestSha256'] == plan['manifestSha256']
         and sha256(_bytes(Path(econ))).hexdigest() == ECONOMICS
         and sha256(_bytes(Path(rules))).hexdigest() == generation == installed['tb1Generation']['inputSha256'],
         'different isolated CLI or candidate profile')
    port = f.tb.uint(cfg['ports'][0][1], 16)
    need(port > 0, 'missing hub Borsh port')
    return ['--network', net, '--rpc', f'127.0.0.1:{port}', '--paid-devnet-profile', wire, pin, econ,
            flag, rules, generation, '--output', 'json']


def _send(fields):
    return ['wallet', 'send', '--key-stdin', '--to', fields['to'], '--amount', fields['amount'],
            '--outpoint', fields['outpoint'], '--quote', fields['quote'],
            '--signing-journal', fields['signingJournal'], '--yes']


def _quote(folder, reply):
    q = _read(folder / 'quote.json')
    expected = dict(ok=True, unsigned=True, withinLimits=True, quote=q,
                    out='/'.join((folder.parent.name, folder.name, 'quote.json')),
                    privateKeysRead=0, signaturesCreated=0, transactionsSubmitted=0)
    need(_same(reply, expected), 'quote output and immutable file differ')
    return q


def _packet(q, journal):
    # Only the witness comes from an opaque field. funding.wallet_packet reconstructs
    # the complete Borsh body and its cached ID before returning it.
    packet = f.wallet_packet(q, journal)
    need(packet is not None, 'incomplete wallet journal')
    tid, native = packet
    tx = dict(version=0, inputs=[dict(previousOutpoint=deepcopy(q['exactOutpoint']),
              signatureScript=native[78:78+7226].hex(), sequence=f.MAX, sigOpCount=1)],
              outputs=[dict(value=q['amountSompi'], scriptPublicKey=f.script(q['to'])),
                       dict(value=q['changeSompi'], scriptPublicKey=f.script(q['from']))],
              lockTime=0, subnetworkId='00'*20, gas=0, payload='', mass=q['storageMass'])
    need(f.packet_bytes(tx) == native and f.transaction_hash(tx, identifier=True) == tid,
         'wallet packet serialization differs')
    return tx


def _load(folder, plan, pin, *, recovery=False):
    files = _names(folder)
    expected = {'quote.json', 'quote-reply.json', 'handoff.json', 'dispatch.json', 'native'}
    need(expected <= files <= expected | {'reply.json', 'receipt.json'}
         and ('reply.json' in files or recovery), 'unexpected or unfinished wallet attempt')
    prefix = _read(folder / 'handoff.json')
    record = deepcopy(prefix['reservation'])
    q = _quote(folder, _read(folder / 'quote-reply.json'))
    need(_same(record['quote'], q) and folder.name == gate._token(q['exactOutpoint']).replace(':', '-')
         and folder.parent.name == plan['identity']['genesis'] and _same(_read(folder / 'dispatch.json'),
         dict(handoffSha256=f.pin(prefix), journalId=record['journalId'], planSha256=pin,
              quoteFileSha256=sha256(_bytes(folder/'quote.json')).hexdigest())),
         'different original payment or retained intent')
    record['journal'] = _native(folder / 'native')
    if 'reply.json' in files:
        record['reply'] = _read(folder / 'reply.json')
        need(record['reply']['alreadyInMempool'] is False, 'unexpected preexisting wallet packet')
    tx = _packet(q, record['journal'])
    verbose = dict(transactionId=f.transaction_hash(tx, identifier=True), hash=f.transaction_hash(tx))
    gate.wallet_match(plan, pin, prefix, record, dict(tx, verboseData=verbose))
    receipt = _read(folder / 'receipt.json') if 'receipt.json' in files else None
    return record, receipt, tx


def _snapshot(state, point, inventory, plan_pin):
    data = deepcopy(state(deepcopy(point)))
    need(set(data) == {'holder_originals', 'reservations', 'reservation_pin'}, 'incomplete parent evidence')
    book = data['reservations']
    need(f.digest(data['reservation_pin'], 64) == f.pin(book) and book['block'] == point['sink']
         and book['planSha256'] == plan_pin and book['inventory'] == inventory,
         'different parent inventory or selected tip')
    return data


class DispatchLog:
    """Optional parent-side append-only inventory. It does not replace holder or external reservations."""
    def __init__(self, root, plan, plan_pin):
        need(plan_pin == f.pin(plan), 'different dispatch plan')
        self.root, self.plan, self.pin = Path(root), deepcopy(plan), plan_pin
        _mkdir(self.root)
        _save(self.root / 'plan.json', plan)
        self.retained = []

    @staticmethod
    def inspect(root, plan, pin, *, pins=None):
        root = Path(root)
        names = _names(root)
        count = len(names) - 1
        need(0 <= count <= 49 and names == {'plan.json', *(f'{i:02}.json' for i in range(count))}
             and pin == f.pin(plan) == f.pin(_read(root / 'plan.json')), 'dispatch ledger gap')
        inventory = []
        need(pins is None or len(pins) == count, 'changed dispatch count')
        for i in range(count):
            r = _read(root / f'{i:02}.json')
            need(pins is None or f.pin(r) == pins[i], 'changed dispatch original')
            DispatchLog._validate(plan, pin, inventory, r)
            inventory.append(r['journalId'])
        return inventory

    @staticmethod
    def _validate(plan, pin, inventory, r):
        i = len(inventory)
        need(i < 49 and r['journal'] == {} and r['planSha256'] == pin
             and r['quoteSha256'] == f.pin(r['quote']), 'different dispatch reservation')
        q = r['quote']
        row = plan['chain']['requirements'][i]
        source, = q['inputs']
        f.check_quote(plan, row, source, q)
        need((i > 0 and source['outpoint']['index'] == 1 or i == 0 and _same(source, plan['root']))
             and r['journalId'] == f.terms(plan, row, source)['journalId']
             and r['journalId'] not in inventory and r['label'] == row['label'],
             'wrong or reused dispatch source')

    def inventory(self):
        return self.inspect(self.root, self.plan, self.pin, pins=self.retained)

    def reserve(self, reservation):
        ids = self.inventory()
        self._validate(self.plan, self.pin, ids, reservation)
        _save(self.root / f'{len(ids):02}.json', reservation)
        self.retained.append(f.pin(reservation))


class ReservationBook:
    """Separate dispatch ledger and actual holder mandates, under the parent's progress lock."""
    def __init__(self, root, capture, plan_pin, originals, *, competing):
        need(type(capture) is audit.Capture and capture.expected == plan_pin == f.pin(capture.plan)
             and callable(competing), 'missing authenticated capture or other reservation reader')
        self.capture, self.originals, self.competing = capture, originals, competing
        self.pin = plan_pin
        self.protected = self._mandates()
        self.log = DispatchLog(root, capture.plan, plan_pin)
        self.last = None

    def _mandates(self):
        plan = self.capture.plan
        need(f.pin(plan) == self.pin and set(self.originals.expected) == set(range(8)),
             'different plan or incomplete holder mandates')
        expected = self.capture.args[0]['plan']['candidates']
        protected = []
        for i in range(8):
            terms, policy, _ = self.originals.expected[i]
            packet = expected[i]['split']['transaction']
            tid = f.transaction_hash(packet, identifier=True)
            entries = sorted(map(f.point, policy['authorized_sources']))
            need(terms['genesis'] == policy['genesis'] == plan['identity']['genesis']
                 and entries == [(tid, j) for j in range(16)], 'wrong holder authority or split owner')
            protected.extend(entries)
            # First 16 belong to the resident. The sponsor grants cover
            # the next 10 or 13. Bond 4 output 26 has zero debit authority.
            end = (16,16,16,16,26,26,29,29)[i]
            need(len(packet['outputs'])==end+int(i==4),'different source reservation')
            protected.extend((tid,j) for j in range(16,end))
        need(len(set(protected)) == 174 and sorted(protected) == sorted(map(tuple, plan['protected'])),
             'missing or shared holder origin')
        return [f.out(*key) for key in protected]

    def state(self, point):
        originals = deepcopy(self.originals.check())
        extra = self.competing(deepcopy(point))
        need(type(extra) is list and _same(self._mandates(), self.protected),
             'missing competing reservations or changed holder mandate')
        held = {f.point(item) for item in extra}
        held.update((f.digest(tid), 0) for tid in originals)
        book = dict(planSha256=self.pin, block=f.digest(point['sink']), inventory=self.log.inventory(),
                    protected=deepcopy(self.protected), reserved=[f.out(*k) for k in sorted(held)])
        self.last = deepcopy((point, book))
        return dict(reservations=book, reservation_pin=f.pin(book), holder_originals=originals)

    def reserve(self, reservation):
        need(self.last is not None, 'no observed dispatch cut')
        point, book = self.last
        now = self.state(point)['reservations']
        q = reservation['quote']
        need(_same(now, book) and q['checkpoint'] == book['block'] and q['virtualDaaScore'] == point['virtual']
             and f.point(q['exactOutpoint']) not in set(map(f.point, book['reserved'] + book['protected'])),
             'changed cut, reused holder or competing dispatch source')
        self.last = None
        self.log.reserve(reservation)


class Payments:
    """One new, exclusive directory and one parent-owned dispatch ledger per trial."""
    def __init__(self, capture, root, *, cfg, plan_pin, invoke, state, reserve, guard):
        self.phase = 'STOP'
        self.guard, self.invoke, self.reserve, self.state = guard, invoke, reserve, state
        self.guard()
        self.capture, self.cfg = capture, deepcopy(cfg)
        self.plan, self.pin = deepcopy(capture.plan), f.digest(plan_pin, 64)
        need(type(capture) is audit.Capture and capture.expected == self.pin == f.pin(self.plan)
             and len(self.plan['chain']['requirements']) == 49
             and self.plan['chain']['maximumSplitFeeSompi'] == 49*f.CAP
             and self.plan['chain']['maximumAllocationSompi'] == 38_341_500_000,
             'unreviewed allocation or private capture')
        self.root = Path(root)
        self.prefix = _profile(capture, self.cfg)
        self.base = self.root / self.plan['identity']['genesis']
        _mkdir(self.root)
        _mkdir(self.base)
        _save(self.root / 'plan.json', self.plan)
        self.inventory, self.records, self.sealed = [], [], []
        self.phase = 'READY'

    def _check(self):
        self.guard()
        need(self.capture.expected == self.pin == f.pin(self.capture.plan) == f.pin(self.plan)
             and _profile(self.capture, self.cfg) == self.prefix
             and _names(self.root) == {'plan.json', self.base.name}
             and _same(_read(self.root / 'plan.json'), self.plan)
             and _names(self.base) == {t.split('/')[1] for t in self.inventory},
             'changed candidate, profile, plan or journal inventory')
        for i, journal in enumerate(self.inventory):
            record, receipt, _ = _load(self.root / journal, self.plan, self.pin)
            need(_same(record, self.records[i]) and _same(receipt, self.sealed[i] if i < len(self.sealed) else None),
                 'previous wallet original or child receipt changed')

    def _review(self, point, *, quote=None):
        data = _snapshot(self.state, point, self.inventory, self.pin)
        self.guard()
        result = self.capture.review(point, records=self.records, inventory=self.inventory,
                    sealed=self.sealed, quote=quote, **data)
        self.guard()
        need(result['block'] == point['sink'] and result['planSha256'] == self.pin
             and all(result[k] is False for k in f.SAFE), 'wrong wallet review response')
        return result, data

    def issue(self, point):
        """Return exactly one packet already dispatched by the parent callback. Never submit it again."""
        need(self.phase == 'READY' and len(self.sealed) == len(self.inventory) < 49, 'wallet issue unavailable')
        self.phase = 'STOP'
        self._check()
        point = deepcopy(point)
        need(point['transactions'] == 1 and f.tb.uint(point['virtual']) < 732,
             'unsettled carrier or expired setup cut')
        report, _ = self._review(point)
        row = self.plan['chain']['requirements'][len(self.sealed)]
        stage = row['label']
        terms = f.terms(self.plan, row, report['remaining'])
        need(report['status'] == 'QUOTE_REQUIRED' and report['label'] == stage
             and terms['quoteArgs'] == report['quoteArgs'] and terms['journalId'] not in self.inventory,
             'missing or repeated quote source')
        directory = self.root / terms['journalId']
        _mkdir(directory)
        self.guard()
        reply = self.invoke(self.prefix + terms['quoteArgs'], cwd=self.root, stage=stage, signing=False)
        quote = _quote(directory, reply)
        _save(directory / 'quote-reply.json', reply)
        quote_file = sha256(_bytes(directory / 'quote.json')).hexdigest()
        handoff, data = self._review(point, quote=quote)
        reservation = handoff['reservation']
        need(handoff['status'] == 'UNSIGNED_HANDOFF' and handoff['walletFields'] == terms['walletFields']
             and reservation['journalId'] == terms['journalId'] and reservation['label'] == stage
             and _same(handoff['remaining'], report['remaining'])
             and handoff['feeSompi'] + quote['feeSompi'] <= self.plan['chain']['maximumSplitFeeSompi'],
             'stale wallet handoff or excessive total')
        _save(directory / 'handoff.json', handoff)
        self.guard()
        self.reserve(deepcopy(reservation))
        self.inventory.append(reservation['journalId'])
        current = _snapshot(self.state, point, self.inventory, self.pin)
        need(_same(current['reservations'], dict(data['reservations'], inventory=self.inventory))
             and _same(current['holder_originals'], data['holder_originals']),
             'another reservation or holder payment changed during dispatch')
        dispatch = dict(handoffSha256=f.pin(handoff), journalId=reservation['journalId'],
                        planSha256=self.pin, quoteFileSha256=quote_file)
        _save(directory / 'dispatch.json', dispatch)
        self.guard()
        need(_profile(self.capture, self.cfg) == self.prefix and self.capture.fleet.fleet(synced=True) == point
             and _names(directory) == {'quote.json', 'quote-reply.json', 'handoff.json', 'dispatch.json'}
             and _same(_quote(directory, _read(directory / 'quote-reply.json')), quote)
             and _same(_read(directory / 'handoff.json'), handoff)
             and _same(_read(directory / 'dispatch.json'), dispatch)
             and sha256(_bytes(directory / 'quote.json')).hexdigest() == quote_file, 'wallet changed before dispatch')
        self.guard()
        reply = self.invoke(self.prefix + _send(terms['walletFields']), cwd=self.root, stage=stage, signing=True)
        need(type(reply) is dict, 'no wallet acknowledgement, reconcile only')
        _save(directory / 'reply.json', reply)
        record, receipt, tx = _load(directory, self.plan, self.pin)
        need(receipt is None and _same(record['quote'], quote)
             and _same(_read(directory / 'dispatch.json'), dispatch)
             and _same(_read(directory / 'handoff.json'), handoff), 'changed dispatched request')
        self.records.append(record)
        self.parent = point
        self.guard()
        self.phase = 'AWAIT_CHILD'
        return dict(kind='wallet', stage=stage, packets=[tx])

    def accept(self, point):
        """The parent supplies the actual stable accepting cut, never a projected child."""
        need(self.phase == 'AWAIT_CHILD' and len(self.sealed)+1 == len(self.records), 'no pending packet')
        self.phase = 'STOP'
        self._check()
        report, _ = self._review(deepcopy(point))
        need(report['status'] == 'SEAL_RECEIPT' and len(report['receipts']) == len(self.records)
             and _same(report['receipts'][:-1], self.sealed), 'payment not selected and accepted')
        receipt = report['receipts'][-1]
        need(point['transactions'] == 1 and point['blue'] == self.parent['blue'] + 2
             and point['parent'] == receipt['includedBlock'] and point['sink'] == receipt['acceptingBlock']
             and point['daa'] == receipt['acceptingDaa'] < 732, 'not the immediate setup receiving child')
        _save(self.root / self.inventory[-1] / 'receipt.json', receipt)
        self.sealed.append(deepcopy(receipt))
        self.guard()
        self.phase = 'READY'
        return deepcopy(receipt)

    def finish(self, point):
        need(self.phase == 'READY' and len(self.sealed) == 49, 'funding incomplete')
        self.phase = 'STOP'
        self._check()
        report, _ = self._review(deepcopy(point))
        need(report['status'] == 'CONFIRMED' and _same(report['receipts'], self.sealed),
             'final acceptance missing')
        _save(self.root / 'confirmed.json', report)
        self.phase = 'DONE'
        return deepcopy(report)


def reconcile(capture, root, point, *, plan_pin, state, guard):
    """Read-only replay, including a lost reply. Never grants a retry or creates a missing seal."""
    guard()
    root = Path(root)
    plan = _read(root / 'plan.json')
    need(type(capture) is audit.Capture and f.pin(plan) == capture.expected == plan_pin == f.pin(capture.plan),
         'different plan on reconciliation')
    base = root / f.digest(plan['identity']['genesis'])
    data = deepcopy(state(deepcopy(point)))
    inventory = data['reservations']['inventory']
    need(type(inventory) is list and len(inventory) == len(set(inventory)) <= 49
         and _names(root) in ({'plan.json', base.name}, {'plan.json', base.name, 'confirmed.json'})
         and sorted(base.name + '/' + k for k in _names(base)) == sorted(inventory), 'unaccounted wallet journal')
    records, sealed = [], []
    for i, tag in enumerate(inventory):
        guard()
        record, receipt, _ = _load(root / tag, plan, plan_pin, recovery=True)
        need(record['journalId'] == tag and i == len(sealed), 'non-sequential recovery')
        records.append(record)
        if receipt is not None:
            sealed.append(receipt)
    report = capture.review(point, records=records, inventory=inventory, sealed=sealed, **data)
    guard()
    if 'confirmed.json' in _names(root):
        need(_same(_read(root / 'confirmed.json'), report), 'changed final report')
    return dict(status='AUDIT_ONLY', observed=report['status'], block=report['block'],
                receipts=report['receipts'], **f.SAFE)
