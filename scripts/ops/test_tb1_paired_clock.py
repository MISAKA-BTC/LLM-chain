"""Synthetic clocks only. No filesystem, node, grant, wallet or network fixture."""
import unittest

from testnet12_tb1_edge_worker import paired_clock as h


def block(blue):
    return f'{blue:0128x}'


def case(stage, generation=5):
    offset = (generation-5)*316
    base = 3000 + 632*(generation-5)
    native = dict(network='devnet-1', genesis=block(777), fullDaa=16, recoveryDaa=40,
        shortCourtProfile=False, deferredAwardProfile=False,
        build=dict(privateIntegrationClock=True, privateIntegrationConfig=True, sourceCommit=h.SOURCE),
        tb1Generation=dict(rules=dict(receipt_calendar=True, genesis=block(777),
                                       daa_after_start=[[156,162],[162,170],[284,316]])))
    rounds = {}
    for name, close, lo, hi in [('EXEC',base,1561,1567),('PANEL',base+16,1567,1575),('ROLE',base+294,1689,1721)]:
        rounds[name] = dict(vssAndFreezeBlue=list(range(close-5,close+1)),
                            releaseFromDaa=lo+offset,deadlineExclusiveDaa=hi+offset)
    events = {'EXEC':(0,1558),'ExecCertificate':(6,1561),'Original':(8,1562),'PANEL':(16,1566),
              'ShortFreeze':(20,1567),'Release':(21,1568),'Certificate':(22,1569),
              'G14':(24,1572),'Final':(26,1574)}
    history = {}
    for name,(distance,daa) in events.items():
        if name == stage:
            break
        blue = base+distance
        history[name] = dict(sink=block(blue),blue=blue,daa=daa+offset)
    if stage == h.RECEIPT:
        b = base+27
        point = dict(sink=block(b),parent=block(b-1),blue=b,daa=1575+offset,virtual=1576+offset)
        header = None
    else:
        b = base+distance-1
        now = daa+offset
        selected = now-1
        if history:
            previous = history[next(reversed(history))]
            selected = previous['daa'] if b == previous['blue'] else max(selected,previous['daa'])
        point = dict(sink=block(b),parent=block(b-1),blue=b,daa=selected,virtual=now)
        header = dict(blueScore=b+1,daaScore=now,parentsByLevel=[[point['sink']]])
    reg = dict(slot=generation-5,open_daa=1558+offset,deadline_exclusive_daa=1700+offset,
               gc2_terms=None,deferred_award=None,ticket_qualified_panel=True,
               post_final=dict(last_final_daa=1574+offset,notice_width_daa=10))
    return dict(native=native,clock=dict(notice=26,from_daa=40),post=dict(notice_width_daa=10,from_daa=40),
                generation=generation, rounds=rounds, point=point, header=header, stage=stage,history=history,
                registration=None if stage=='EXEC' else reg,
                hard_end=1600+offset,draw_deadline=1620+offset,reservation_expiry=1700+offset)


def candidate(row, daa, selected=None):
    row['point']['virtual'] = row['header']['daaScore'] = daa
    if selected is not None:
        row['point']['daa'] = selected


def opened(row, daa):
    row['history']['EXEC']['daa'] = row['registration']['open_daa'] = daa
    row['registration']['post_final']['last_final_daa'] = daa+16


class Bounds(unittest.TestCase):
    def test_limits_and_observing_edges_both_jobs(self):
        for generation in (5,6):
            for stage, remaining in [('EXEC',26), ('ExecCertificate',20), ('Original',18), ('PANEL',10),
                                     ('ShortFreeze',6), ('Release',5), ('Certificate',4), ('G14',2), ('Final',0)]:
                with self.subTest(stage=stage,generation=generation):
                    row = case(stage,generation)
                    result = h.review(**row)
                    self.assertEqual(result.status,'final-clock-fits' if stage=='Final' else 'pending')
                    self.assertEqual(result.remaining_edges,remaining)
                    self.assertEqual(result.final_blue_floor,row['header']['blueScore']+remaining)
                    self.assertEqual(result.receipt_blue_floor,result.final_blue_floor+1)
                    self.assertEqual(result.last_final_daa,1574+316*(generation-5))

    def test_opening_boundaries(self):
        for closing,expected in [(1550,'candidate-rejected'),(1551,'pending'),
                                 (1560,'pending'),(1561,'candidate-rejected')]:
            row = case('EXEC')
            candidate(row,closing,closing-1)
            result = h.review(**row)
            self.assertEqual(result.status,expected)
            self.assertEqual(result.last_final_daa,closing+16)

    def test_late_certificate_within_panel_service(self):
        row = case('Certificate')
        opened(row,1552)
        self.assertEqual(h.review(**row).status,'candidate-rejected')
        self.assertEqual(h.review(**row).last_final_daa,1568)

    def test_late_g14_not_late_for_duty(self):
        row = case('G14')
        opened(row,1553)
        self.assertLess(row['header']['daaScore'],min(row['hard_end'],row['draw_deadline']))
        self.assertEqual(h.review(**row).status,'parent-exhausted')

    def test_flat_daa_can_leave_two_edges(self):
        row = case('G14')
        candidate(row,1574,1574)
        result = h.review(**row)
        self.assertEqual((result.status,result.remaining_edges,result.final_daa_floor),('pending',2,1574))

    def test_final_inclusive_and_candidate_only_jump(self):
        row = case('Final')
        self.assertEqual(h.review(**row).status,'final-clock-fits')
        candidate(row,1575,1574)
        self.assertEqual(h.review(**row).status,'candidate-rejected')
        candidate(row,1575,1575)
        self.assertEqual(h.review(**row).status,'parent-exhausted')

    def test_receipt_does_not_move_the_inclusion_clock(self):
        row = case(h.RECEIPT)
        self.assertEqual(h.review(**row).status,'receipt-clock-fits')
        row['history']['Final']['daa'] = 1575
        with self.assertRaises(ValueError):
            h.review(**row)

    def test_missing_observing_child(self):
        for stage, previous in [('G14','Certificate'),('Final','G14')]:
            row = case(stage)
            last = row['history'][previous]
            b = last['blue']
            row['point'].update(sink=last['sink'],blue=b,parent=block(b-1),daa=last['daa'])
            row['header'].update(blueScore=b+1,parentsByLevel=[[last['sink']]])
            self.assertEqual(h.review(**row).status,'candidate-rejected')

    def test_original_one_edge_too_late(self):
        row = case('Original')
        row['point'].update(sink=block(3014),parent=block(3013),blue=3014)
        row['header'].update(blueScore=3015,parentsByLevel=[[block(3014)]])
        self.assertEqual(h.review(**row).status,'candidate-rejected')

    def test_g14_and_packet_exclusive(self):
        for name in ('draw_deadline','hard_end','packet_deadline'):
            row = case('G14')
            row[name] = row['point']['virtual']
            self.assertEqual(h.review(**row).status,'candidate-rejected')

    def test_approved_before_hard_end_final_later(self):
        row = case('Final')
        row['hard_end'] = 1573
        self.assertEqual(h.review(**row).status,'final-clock-fits')
        row['hard_end'] = 1572
        with self.assertRaises(ValueError):
            h.review(**row)

    def test_reservation_and_packet_exclusive(self):
        for name in ('reservation_expiry','packet_deadline'):
            row = case('Final')
            row[name] = 1574
            self.assertEqual(h.review(**row).status,'candidate-rejected')

    def test_panel_close_and_certificate_upper_limits(self):
        for stage, deadline in [('PANEL',1567),('Certificate',1575)]:
            row = case(stage)
            candidate(row,deadline)
            self.assertEqual(h.review(**row).status,'candidate-rejected')

    def test_no_foreign_clock_or_slot(self):
        for update in (dict(slot=1), dict(slot=False), dict(gc2_terms={}),dict(deferred_award={}),dict(fast_final={}),
                       dict(open_daa=1559),dict(ticket_qualified_panel=False)):
            row = case('Final')
            row['registration'].update(update)
            with self.assertRaises(ValueError):
                h.review(**row)

    def test_reject_stale_or_ambiguous_template(self):
        for update in (dict(parentsByLevel=[[block(7)]]),dict(blueScore=3002),
                       dict(daaScore=1559),dict(daaScore=True),dict(daaScore=1<<64)):
            row = case('EXEC')
            row['header'].update(update)
            with self.assertRaises(ValueError):
                h.review(**row)

    def test_missing_or_mismatched_evidence(self):
        for field in ('hard_end','draw_deadline','registration','reservation_expiry'):
            row = case('Final')
            row[field] = None
            with self.assertRaises(ValueError):
                h.review(**row)
        row = case('Final')
        del row['history']['PANEL']
        with self.assertRaises(ValueError):
            h.review(**row)
        row = case('Final')
        row['history']['G14']['sink'] = block(11)
        with self.assertRaises(ValueError):
            h.review(**row)

    def test_signed_open_instead_of_latest_or_accepted_daa(self):
        row = case('Final')
        row['registration']['open_daa'] = 1557
        with self.assertRaises(ValueError):
            h.review(**row)
        row['registration']['post_final']['last_final_daa'] = 1573
        self.assertEqual(h.review(**row).status,'candidate-rejected')
        row = case('EXEC')
        row['registration'] = case('Final')['registration']
        candidate(row,1557,1556)
        with self.assertRaises(ValueError):
            h.review(**row)

    def test_last_daa_for_panel_certificate_still_needs_four_edges(self):
        row = case('Certificate')
        candidate(row,1574)
        result = h.review(**row)
        self.assertEqual((result.status,result.remaining_edges),('pending',4))
        row['draw_deadline'] = 1574
        self.assertEqual(h.review(**row).status,'candidate-rejected')

    def test_selected_clock_cannot_regress(self):
        row = case('Final')
        row['history']['G14']['daa'] = 1568
        with self.assertRaises(ValueError):
            h.review(**row)
        row = case(h.RECEIPT)
        row['point']['parent'] = block(201)
        with self.assertRaises(ValueError):
            h.review(**row)

    def test_wrong_contract(self):
        for field in ('deferredAwardProfile','shortCourtProfile'):
            row = case('EXEC')
            row['native'][field] = True
            with self.assertRaises(ValueError):
                h.review(**row)
        row = case('EXEC')
        row['clock']['notice'] += 1
        with self.assertRaises(ValueError):
            h.review(**row)
