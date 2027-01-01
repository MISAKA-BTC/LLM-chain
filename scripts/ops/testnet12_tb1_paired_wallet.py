"""One-use wallet CLI for a registered private G5/G6 drive. No independent launch."""
from copy import deepcopy
from hashlib import sha256
import os
from pathlib import Path
import stat
import subprocess
import tempfile
import threading
import time

import testnet12_tb1_edge_payments as pay

from testnet12_tb1_edge_worker.paired_watch import Watch
from testnet12_tb1_edge_worker.paired_parent import Parent, require_profile
from testnet12_tb1_edge_float import sponsor_public
from testnet12_tb1_trial_progress import canonical, decode, document
import testnet12_tb1_trial_local as local
import testnet12_tb1_paired_build as candidate
import testnet12_tb1_edge_lane as lane

audit, f, need = pay.audit, pay.f, pay.need


def _stamp(s):
    return (s.st_dev, s.st_ino, s.st_uid, s.st_mode, s.st_nlink, s.st_size, s.st_mtime_ns, s.st_ctime_ns)


def _binary(path):
    s = path.lstat()
    need(path.resolve(strict=True) == path and stat.S_ISREG(s.st_mode) and not s.st_mode & 0o022
         and os.access(path, os.X_OK), 'untrusted build artifact')
    return _stamp(s)


def _build(cfg, start):
    """Recheck the complete reviewed bundle, then retain file identities for each invocation."""
    build = Path(cfg['build']['directory'])
    need(build.is_absolute() and build.resolve(strict=True)==build and cfg['build']==start['build']
         and start['build']['commit']==pay.gate.COMMIT, 'wrong wallet release')
    before = {build/'bin'/n:_binary(build/'bin'/n) for n in candidate.PAIR|candidate.HELPERS}
    found = local.binaries(build)
    candidate.check(build,found,start['release'])
    candidate.verify_tools(build,found,start['release'])
    need(found==cfg['build'] and all(_binary(p)==stamp for p,stamp in before.items()),
         'wrong, mixed or replaced fixed build')
    return before


def _fresh_treasury(root,origin):
    """Identity/metadata only. Missing birth evidence is not a fresh-session observation."""
    node = root/'node-1'
    for directory in (root, node, node/'keys'):
        pay.private(directory)
    path = node/'keys/treasury.seed'
    s = path.lstat()
    birth = getattr(s, 'st_birthtime_ns', None)
    if birth is None and hasattr(s, 'st_birthtime'):
        birth = int(s.st_birthtime * 1e9)
    need(path.resolve(strict=True) == path and stat.S_ISREG(s.st_mode)
         and s.st_uid == os.geteuid() and stat.S_IMODE(s.st_mode) == 0o600 and s.st_nlink == 1
         and s.st_size == 32 and birth is not None and origin <= birth and origin <= s.st_mtime_ns,
         'missing fresh isolated treasury custody')
    return path, _stamp(s)


def _stdin(root, origin, custody):
    return _private_line(custody, lambda: _fresh_treasury(root,origin))


def _private_line(custody, recheck):
    """Read the exact pinned isolated signer once into the CLI's private pipe."""
    path, expected = custody
    need(recheck() == custody, 'changed custody before key loading')
    data, line = bytearray(32), bytearray(65)
    try:
        with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), 'rb', buffering=0) as src:
            need(_stamp(os.fstat(src.fileno())) == expected and src.readinto(data) == 32 and not src.read(1)
                 and _stamp(os.fstat(src.fileno())) == expected and recheck() == custody,
                 'unstable payment custody')
        digits = b'0123456789abcdef'
        for i, byte in enumerate(data):
            line[2*i], line[2*i+1] = digits[byte >> 4], digits[byte & 15]
        line[-1] = 10
        return line
    except BaseException:
        line[:] = bytes(len(line))
        raise
    finally:
        data[:] = bytes(len(data))


def _execute(root, cli, args, cwd, guard, secret, *, original=False):
    # Keep replies outside stdout logs. Never launch a shell or inherit credentials.
    # secret is a callable only for the exact-input payment, never for a quote.
    with tempfile.TemporaryFile(dir=root/'runtime') as out:
        guard()
        line = None if secret is None else secret()
        proc = None
        try:
            need(line is None if secret is None else type(line) is bytearray and len(line)==65
                 and line[-1]==10 and all(b in b'0123456789abcdef' for b in memoryview(line)[:-1]), 'bad input pipe')
            guard()
            proc = subprocess.Popen([str(cli), *args], cwd=cwd, close_fds=True,
                env=dict(HOME=str(root), PATH=os.defpath, RUST_MIN_STACK='67108864', RAYON_NUM_THREADS='2'),
                stdin=subprocess.DEVNULL if line is None else subprocess.PIPE, stdout=out,
                stderr=subprocess.DEVNULL, start_new_session=True)
            if line is not None:
                try:
                    with proc.stdin:
                        guard()
                        need(proc.stdin.write(line) == 65, 'incomplete private pipe')
                finally:
                    line[:] = bytes(len(line))
            while True:
                guard()
                need(os.fstat(out.fileno()).st_size <= 1<<20, 'unexpected wallet output')
                try:
                    code = proc.wait(timeout=.2)
                    break
                except subprocess.TimeoutExpired:
                    pass
            guard()
            need(code == 0, 'wallet CLI failed, reconcile original before any further action')
            out.seek(0)
            reply = out.read((1<<20)+1)
            need(0 < len(reply) <= 1<<20, 'missing or oversized CLI response')
            return reply if original else f.json_bytes(reply)
        finally:
            if type(line) is bytearray:
                line[:] = bytes(len(line))
            if proc is not None and proc.poll() is None:
                proc.kill()
                proc.wait()


def _peer_claims(peer, point, source=None):
    locks = peer.call('getPalwProducerFacts', dict(classId='', bondTransactionId='', bondIndex=0, withBond=False))
    entries = peer.call('getMempoolEntries', dict(includeOrphanPool=True, filterTransactionPool=False))['mempoolEntries']
    need(locks['available'] is True and locks['chainPoint'] == point['sink']
         and f.tb.uint(locks['daaScore']) == point['virtual'] and type(entries) is list
         and type(locks['lockedBondOutpoints']) is list, 'detached reservation or incomplete pool')
    claims = {f.point(pay.gate._parse(t)) for t in locks['lockedBondOutpoints']}
    for item in entries:
        tx = item['transaction']
        need(type(tx['inputs']) is list and tx['inputs'], 'missing pending input list')
        claims.update(f.point(e['previousOutpoint']) for e in tx['inputs'])
    if source is not None:
        token = pay.gate._token(source['outpoint'])
        reads = peer.call('getPalwAcceptanceReads', dict(reserveBlocks=[], outpoints=[token]))
        stake = peer.call('getStakeBond', dict(bondOutpoint=token))
        pay.gate._reads(dict(reads=reads, stakes={token:stake}), point, [source])
        need(f.point(source['outpoint']) not in claims and not entries, 'occupied fee source or competing duty')
    return claims


def check_intents(log,cwd,book,plan,report,scope):
    """Independently rebuild every command from its ordered, accepted change. No signer or RPC."""
    pin=f.pin(plan)
    # scope.started is a monotonic timestamp. Keep the integer-only payment decoder for amounts.
    need(pay._bytes(log/'scope.json')==f.encoded(scope)+b'\n' and scope['planSha256']==pin
         and scope['genesis']==plan['identity']['genesis'] and scope['sourceCommit']==plan['identity']['sourceCommit']
         and report['planSha256']==pin and report['status']=='CONFIRMED', 'wrong wallet session')
    ids=pay.DispatchLog.inspect(book,plan,pin)
    names={'scope.json',*(f'{i:02}.{phase}.json' for i in range(49) for phase in ('QUOTE','SEND'))}
    need(len(ids)==49 and pay._names(log) in (names,names|{'finished.json'}), 'missing or extra wallet intent')
    source=dict(plan['root'],address=plan['payer'])
    seen=set()
    fees=0
    for i,(tag,row,accepted) in enumerate(zip(ids,plan['chain']['requirements'],report['receipts'],strict=True)):
        terms=f.terms(plan,row,source)
        need(tag==terms['journalId'], 'different wallet journal path')
        entry,receipt,tx=pay._load(cwd/tag,plan,pin)
        quote=entry['quote']
        f.check_quote(plan,row,source,quote)
        tid=f.transaction_hash(tx,identifier=True)
        need(pay._same(receipt,accepted) and tid not in seen and tid==receipt['transactionId']
             and receipt['signedHash']==f.transaction_hash(tx) and receipt['label']==row['label']
             and receipt['quoteSha256']==f.pin(quote) and receipt['journalSha256']==f.pin(entry['journal']),
             'changed wallet transaction or receipt')
        marker=dict(origin=scope['origin'],stage=row['label'],source=source['outpoint'],
                    block=quote['checkpoint'],planSha256=pin)
        unsigned=dict(marker,signing=False,argv=scope['argv']+terms['quoteArgs'])
        sent=dict(marker,signing=True,argv=scope['argv']+pay._send(terms['walletFields']),
                  dispatch=pay._read(cwd/tag/'dispatch.json'))
        original=dict(entry,journal={})
        original.pop('reply',None)
        need(pay._same(pay._read(log/f'{i:02}.QUOTE.json'),unsigned)
             and pay._same(pay._read(log/f'{i:02}.SEND.json'),sent)
             and pay._same(pay._read(book/f'{i:02}.json'),original),
             'changed wallet command or reservation')
        source=f.coin(tid,1,quote['changeSompi'],plan['payer'],receipt['acceptingDaa'])
        fees+=quote['feeSompi']
        seen.add(tid)
    need(pay._same(source,report['remaining']) and fees==report['feeSompi']<=plan['chain']['maximumSplitFeeSompi'],
         'different retained split fee or change')
    return seen


class _Wallet:
    """Use only as a member of the parent's resources object, never as a standalone signer."""
    def __init__(self, watch, *, plan_pin, other_reservations):
        self.watch, self.pin = watch, f.digest(plan_pin, 64)
        need(callable(other_reservations), 'missing independent reservation observer')
        self.others = other_reservations
        self.phase = 'NEW'
        self.bound = False
        self.ids, self.sealed, self.fees = [], [], 0

    def preflight(self, drive, capture, started):
        need(self.phase == 'NEW', 'repeated wallet binding')
        self.phase = 'STOP'
        self._profile()
        w, parent = self.watch,self._parent(drive)
        root = drive.root
        need(type(w) is self._watch_type and type(parent) is self._parent_type and parent.watch is w and parent.drive is drive
             and w.root == parent.root == root and not parent.used and type(capture) is audit.Capture
             and drive.fleet is capture.fleet and drive.fleet.source_turns is self._turns
             and drive.fleet.after == capture.native and local.HOST == '127.0.0.1'
             and started == parent.started == w.authority.started == w.started
             and parent.deadline == started+7155 and parent.active['end']==started+7200
             and drive.rounds.point == parent.reg['initial'] == document(root/'standby/accepted-7.json')['child']
             and drive.fleet.fleet(synced=True) == drive.rounds.point, 'foreign wallet supervisor')
        parent.live()
        parent.check_plan()
        self.drive, self.capture, self.started = drive, capture, started
        self.parent,self.root = parent,root
        self.owner = (os.getpid(),threading.get_ident())
        self.plan = deepcopy(capture.plan)
        self.peers = tuple(drive.fleet.peers)
        native = capture.native
        chain = self.plan['chain']
        need(f.pin(self.plan)==capture.expected==self.pin and len(chain['requirements'])==49
             and len(set(chain['purposes']))==49 and chain['maximumAllocationSompi']==38_341_500_000
             and chain['maximumSplitFeeSompi']==24_500_000 and f.CAP==500_000
             and drive.cfg['profile'][1]==str(root/'paid-genesis-v2.borsh')
             and drive.cfg['extra'][1]==str(root/'generation.json')
             and self.plan['payer']==drive.cfg['heartbeatAddress']
             and self.plan['identity']['genesis']==native['genesis']==parent.reg['genesis']
             and self.plan['identity']['sourceCommit']==parent.reg['source']==pay.gate.COMMIT
             and native['manifestSha256']==sha256(drive.session.manifest).hexdigest()
             and self.plan['peers']==list(drive.fleet.ids)==parent.reg['peers']
             and len(set(drive.fleet.ids))==len(self.peers)==len(set(map(id,self.peers)))==8,
             'unapproved allocation, treasury or network')
        self.marker = Path(parent.active['verification']['path']).parent/self._marker
        raw = w.opening.read(self.marker)
        self.origin = sha256(raw).hexdigest()
        self.birth = self.marker.lstat().st_mtime_ns
        need(self.origin==w.opening_sha256 and raw==canonical(decode(raw)), 'different private start')
        self.stamps = _build(drive.cfg,decode(raw))
        self.cli = Path(drive.cfg['build']['directory'])/'bin/misaka'
        self.argv = pay._profile(capture, drive.cfg)
        self.custody = _fresh_treasury(root,self.birth)
        need(w.guard() and w.authority.check_setup()
             and local.dev_address(sponsor_public(self.custody[0]))==self.plan['payer']
             and self.custody==_fresh_treasury(root,self.birth), 'wrong initial treasury owner')
        logs = root/'runtime'
        self.cwd,self.book,self.log=(logs/x for x in ('setup-wallet','setup-reservations','setup-cli'))
        self.source = dict(self.plan['root'], address=self.plan['payer'])
        self.bound = True
        self._guard()
        need(not any(os.path.lexists(p) for p in (self.cwd,self.book,logs/'setup-model')),
             'existing wallet or model state')
        pay._mkdir(self.log)
        self.scope=dict(started=started,origin=self.origin,planSha256=self.pin,
                  cliSha256=drive.cfg['build']['outputs']['misaka']['sha256'],registration=parent.registration,
                  sourceCommit=pay.gate.COMMIT,genesis=native['genesis'],argv=list(self.argv))
        pay._save(self.log/'scope.json',self.scope)
        self.phase='QUOTE'
        return True

    def _guard(self):
        w,d = self.watch,self.drive
        need(self.bound and self.owner==(os.getpid(),threading.get_ident()) and self.parent is self._parent(d)
             and self.parent.drive is d and self.parent.watch is w and not self.parent.used
             and w.root==self.root==d.root and w.thread.is_alive() and not w.stopping.is_set()
             and not w.done.is_set() and not w.closing.is_set() and w.ready is None
             and w.authority.started==self.started==w.started==self.parent.started
             and w.guard() and w.authority.check_setup() and self.started<=time.monotonic()<self.started+3000
             and not os.path.lexists(d.permit) and not os.path.lexists(self.root/'paid-worker-runtime')
             and self.capture.fleet is d.fleet and not self.capture.failed and d.fleet.after==self.capture.native
             and self.cli==Path(d.cfg['build']['directory'])/'bin/misaka' and self.cli in self.stamps
             and all(_binary(p)==stamp for p,stamp in self.stamps.items())
             and self.origin==w.opening_sha256==sha256(w.opening.read(self.marker)).hexdigest()
             and self.custody==_fresh_treasury(self.root,self.birth), 'lost setup drive or wallet authority')
        self.parent.live()

    def _selected(self):
        f=self.drive.fleet
        need(list(f.epochs)==[0]*8 and list(f.ids)==self.plan['peers']
             and len(f.peers)==8 and all(p is q for p,q in zip(f.peers,self.peers,strict=True))
             and self.drive.rounds.point==f.fleet(synced=True), 'foreign or moving wallet fleet')
        return self.drive.rounds.point

    def _observe(self, point, source=None):
        self._guard()
        fleet = self.drive.fleet
        need(self._selected() == point and f.pin(self.capture.plan) == self.capture.expected == self.pin,
             'wrong selection or plan')
        external = self.others(deepcopy(point))
        need(type(external) is list, 'other reservations unknown')
        occupied = set(map(f.point, external))
        replies = fleet._all(lambda peer:(id(peer),_peer_claims(peer, point, source)))
        need([i for i,_ in replies]==list(map(id,self.peers)) and list(fleet.epochs) == [0]*8 and self._selected() == point,
             'mixed reservation snapshot')
        for _,reply in replies:
            occupied.update(reply)
        if source is not None:
            need(pay._same(external,self.others(deepcopy(point))), 'changed competing reservations')
            need(f.point(source['outpoint']) not in occupied, 'competing source')
        self._guard()
        return [f.out(*key) for key in sorted(occupied)]

    def competing(self, point):
        need(self.phase in ('QUOTE','SEND','LAST','FINISHED'), 'unavailable or ambiguous wallet')
        try:
            return self._observe(point)
        except BaseException:
            self.phase = 'STOP'
            raise

    def _previous(self):
        if len(self.ids) == len(self.sealed):
            return
        need(len(self.ids) == len(self.sealed)+1, 'unsealed wallet gap')
        record, receipt, tx = pay._load(self.cwd/self.ids[-1], self.plan, self.pin)
        need(receipt is not None and receipt['transactionId'] == f.transaction_hash(tx, identifier=True)
             and receipt['signedHash'] == f.transaction_hash(tx) and receipt['label'] == record['label']
             and receipt['quoteSha256'] == record['quoteSha256'] and receipt['journalSha256'] == f.pin(record['journal']),
             'missing or changed accepting child')
        history = self.capture.history
        group = [v for v in history['acceptedTransactionIds'] if v['acceptingBlockHash'] == receipt['acceptingBlock']]
        block = [v for v in history['blocks'] if v['header']['hash'] == receipt['acceptingBlock']]
        need(len(block) == len(group) == 1 and group[0]['acceptedTransactionIds'].count(receipt['transactionId'])==1
             and block[0]['verboseData']['selectedParentHash'] == receipt['includedBlock']
             and block[0]['header']['acceptedIdMerkleRoot'] == receipt['acceptedRoot']
             and block[0]['header']['daaScore'] == receipt['acceptingDaa'], 'off-branch payment')
        self.source = f.coin(receipt['transactionId'], 1, record['quote']['changeSompi'],
                             self.plan['payer'], receipt['acceptingDaa'])
        self.sealed.append(receipt)

    def invoke(self, argv, *, cwd, stage, signing):
        phase = self.phase
        self.phase = 'STOP'
        need(type(signing) is bool and phase == ('SEND' if signing else 'QUOTE') and len(self.ids) < 49,
             'unpaired, repeated or late wallet invocation')
        self._guard()
        self._previous()
        i = len(self.ids)
        row = self.plan['chain']['requirements'][i]
        terms = f.terms(self.plan, row, self.source)
        tag = terms['journalId']
        point = deepcopy(self.drive.rounds.point)
        args = self.argv + (pay._send(terms['walletFields']) if signing else terms['quoteArgs'])
        directory = self.cwd/tag
        need(type(argv) is list and argv == args and cwd == self.cwd and row['label'] == stage
             and self.argv == pay._profile(self.capture, self.drive.cfg)
             and self.capture.history['blocks'][-1]['header']['hash'] == point['sink']
             and lane.room(point, self.drive.rounds)
             and point['transactions'] == 1 and point['virtual'] < 732
             and not os.path.lexists(self.root/'runtime'/'setup-model')
             and pay._same(pay._read(cwd/'plan.json'), self.plan)
             and pay.DispatchLog.inspect(self.book, self.plan, self.pin) == self.ids + ([tag] if signing else []),
             'wallet argv, timing, plan or independent ledger differs')
        secret = None
        if signing:
            need(self.pending == (tag, point) and pay._names(directory) ==
                 {'quote.json','quote-reply.json','handoff.json','dispatch.json'}, 'stale quote or prior signature')
            q = pay._quote(directory, pay._read(directory/'quote-reply.json'))
            f.check_quote(self.plan, row, self.source, q)
            handoff = pay._read(directory/'handoff.json')
            r = dict(label=stage, planSha256=self.pin, journalId=tag, quote=q, quoteSha256=f.pin(q), journal={})
            dispatch = dict(handoffSha256=f.pin(handoff), journalId=tag, planSha256=self.pin,
                            quoteFileSha256=sha256(pay._bytes(directory/'quote.json')).hexdigest())
            need(q['checkpoint'] == point['sink'] and q['virtualDaaScore'] == point['virtual']
                 and self.quote_file == dispatch['quoteFileSha256'] and handoff['planSha256'] == self.pin
                 and handoff['status'] == 'UNSIGNED_HANDOFF' and handoff['block'] == point['sink']
                 and pay._same(handoff['receipts'], self.sealed) and handoff['feeSompi'] == self.fees
                 and all(handoff[k] is False for k in f.SAFE) and handoff['walletFields'] == terms['walletFields']
                 and pay._same(handoff['remaining'], self.source) and pay._same(handoff['reservation'], r)
                 and pay._same(pay._read(self.book/f'{i:02}.json'), r)
                 and pay._same(pay._read(directory/'dispatch.json'), dispatch)
                 and self.fees+q['feeSompi'] <= self.plan['chain']['maximumSplitFeeSompi'],
                 'wrong native quote, handoff, reservation or accounting')
            secret = lambda:_stdin(self.root,self.birth,self.custody)
        else:
            need(not pay._names(directory), 'quote directory already used')
        self._observe(point, self.source)
        marker = dict(origin=self.origin, stage=stage, signing=signing, source=self.source['outpoint'],
                      planSha256=self.pin, block=point['sink'], argv=args)
        if signing:
            marker['dispatch'] = dispatch
        pay._save(self.log/f'{i:02}.{phase}.json', marker)
        reply = _execute(self.root, self.cli, args, cwd, self._guard, secret)
        if signing:
            # payments._load independently checks this reply and the original before issuing the bundle.
            journal = pay._native(directory/'native', live=True)
            tid, body = f.wallet_packet(q, journal)
            f.check_delivery(q, journal, body, endpoint='ws://' + self.argv[self.argv.index('--rpc')+1],
                             header=self.capture.history['blocks'][-1]['header'])
            f.check_reply(q, journal, tid, reply)
            self.ids.append(tag)
            self.fees += q['feeSompi']
            self.phase = 'LAST' if len(self.ids) == 49 else 'QUOTE'
        else:
            q = pay._quote(directory, reply)
            f.check_quote(self.plan, row, self.source, q)
            need(q['checkpoint'] == point['sink'] and q['virtualDaaScore'] == point['virtual'],
                 'quote outside the selected cut')
            self.pending = tag, point
            self.quote_file = sha256(pay._bytes(directory/'quote.json')).hexdigest()
            self.phase = 'SEND'
        return reply

    def finish(self,report):
        """Seal the last change even though there is no subsequent quote."""
        need(self.phase=='LAST','missing or reused final wallet checkpoint')
        self.phase='STOP'
        self._guard()
        self._previous()
        need(len(self.ids)==len(self.sealed)==49 and report['status']=='CONFIRMED'
             and report['planSha256']==self.pin and pay._same(report['receipts'],self.sealed)
             and pay._same(report['remaining'],self.source) and self.fees==report['feeSompi']
             and self.ids==pay.DispatchLog.inspect(self.book,self.plan,self.pin)
             and pay._same(pay._read(self.cwd/'confirmed.json'),report),
             'incomplete wallet or changed selected payment')
        self._guard()
        check_intents(self.log,self.cwd,self.book,self.plan,report,self.scope)
        self._guard()
        pay._save(self.log/'finished.json',dict(plan=self.pin,report=f.pin(report),fees=self.fees,
                  selected=self._selected()['sink'],change=self.source['outpoint']))
        self.phase='FINISHED'


class Wallet(_Wallet):
    _marker = 'paired-start.json'
    _turns = True
    _watch_type, _parent_type = Watch, Parent

    def _profile(self):
        require_profile()

    def _parent(self, drive):
        need(not hasattr(drive,'first_parent'), 'unexpected first owner')
        return drive.paired_parent
