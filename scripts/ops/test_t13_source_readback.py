import unittest

from t13_source_readback import canonical, check_publication, grants, interval, pressure, sha, summarize


class SourceReadback(unittest.TestCase):
    def setUp(self):
        self.point = dict(sink='11'*64, parent='22'*64, daa=12)
        self.proof = dict(genesis='33'*64, claim='44'*64, reservation='55'*64)
        self.ref = bytes.fromhex(self.proof['claim']+'66'*104+self.proof['reservation'])
        self.event = dict(sink=self.point['sink'], stateAt=self.point['parent'], headerDaa=12,
                          claim=self.proof['claim'], reservation=self.proof['reservation'],
                          outcome='source_request_published')
        self.packet = canonical(dict(parent=self.point['sink'], extraData='MOE3SRC1'+self.proof['genesis']+
                                     (b'MOE2REF1'+self.ref).hex()))

    def test_grants(self):
        names = [grants(self.point['sink'], self.proof['genesis'], self.ref, i) for i in range(3)]
        self.assertEqual(len({g for row in names for g in row}), 7)
        for bad in [True, -1, 3]:
            with self.assertRaises(ValueError):
                grants(self.point['sink'], self.proof['genesis'], self.ref, bad)

    def test_publication(self):
        def check(files, **changes):
            check_publication(self.packet, files, dict(self.event, **changes), self.point, self.proof, self.ref)
        check([self.packet]*3)
        for files in [[self.packet]*2, [self.packet]*2+[self.packet+b' ']]:
            with self.assertRaises(ValueError):
                check(files)
        for key in self.event:
            with self.assertRaises(ValueError):
                check([self.packet]*3, **{key: False})

    def phase(self, phase, bucket='None'):
        return ('[palw-producer] award_source phase='+phase+' parent='+self.point['sink']+
                ' claim='+self.proof['claim']+' reservation='+self.proof['reservation']+
                ' contract=Legacy bucket='+bucket+' block=None\n').encode()

    def test_pre_draw_only(self):
        pre = self.phase('read') + self.phase('funding_checked')
        counts, observed = summarize(self.event, pre*3)
        self.assertEqual((counts['funding_checked'], observed), (3, 0))
        self.assertEqual(summarize(self.event, b'')[1], 0)
        for phase in ('class_lost', 'network_check_error', 'network_lost', 'draw_won'):
            counts, observed = summarize(self.event, pre+self.phase(phase, 'Some(5)'))
            self.assertEqual((counts[phase], observed), (1, 1))

    def test_foreign_or_invalid(self):
        line = self.phase('read')
        for bad in [line.replace(b'11'*64, b'99'*64), line.replace(b'Legacy', b'Expiry'),
                    self.phase('funding_checked'), line[:-4], line.strip()+line]:
            with self.assertRaises(ValueError):
                summarize(self.event, bad)

    def test_interval(self):
        warning = (b'2026-12-29 09:27:12.123+09:00 [WARN ] [palw-producer] holding before inference: class='+
                   b'a'*128+b' retention_quote=90: retention volume insufficient: free=9000000000 '
                   b'pending_including_attempt=95 reserve=9000000000\n')
        lines = warning+warning.replace(b'WARN', b'INFO')
        log = b'x\n'+lines+b'y\n'
        end = dict(scope='producerLog', jobAttributed=False, qualification=False,
                   coverage='complete', offset=2, length=len(lines), sha256=sha(lines),
                   reservationWarnings=1, stoppingLines=1, peak=dict(pressure(warning), offset=2), rejectedLines=0)
        def check(data=log, start=2, previous=0, **changes):
            return interval(data, dict(offset=start), dict(end, **changes), previous)
        self.assertEqual(check(), (lines, len(lines)+2))
        for change in [dict(previous=3), dict(start=True), dict(data=log[:-4]), dict(reservationWarnings=True),
                       dict(sha256='0'*64), dict(jobAttributed=True), dict(coverage='partial'), dict(peak=None)]:
            with self.assertRaises(ValueError):
                check(**change)

    def test_terminal_anchor_rejects_simultaneous_truncation(self):
        from t13_source_readback import verify_end
        turns = [dict(parent=str(i)*128, blue=i) for i in (1, 2, 3)]
        report = dict(published=3, turns=turns)
        expected = sha(canonical(report))

        def check(count, **changes):
            last = turns[count-1]
            prior = dict(sink=last['parent'], blue=count, virtual=9)
            child = dict(parent=prior['sink'], parents=[prior['sink']], sink='ab'*64,
                         daa=9, blue=count+1, algo=8, transactions=1)
            closing = canonical(dict(row=dict(child, **changes)))
            verify_end(dict(published=count, turns=turns[:count]), expected, closing, sha(closing), prior)
        check(3)
        with self.assertRaisesRegex(ValueError, 'changed source observations'):
            check(2)
        for bad in [dict(parent='0'*128), dict(algo=6), dict(blue=5), dict(daa=10), dict(transactions=True), dict(transactions=2)]:
            with self.assertRaisesRegex(ValueError, 'single-parent'):
                check(3, **bad)
