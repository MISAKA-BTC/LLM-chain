"""A separately approved G1 parent. Only the original observer may publish its result."""
from testnet12_public_fence_preflight import require
from testnet12_tb1_trial_pair import SingleJobSession
from . import paired_parent as shared, receipts
from .first_authority import FirstAuthority, FirstWatch, require_first_profile
from .scope import ONE, FIRST_TURNS, first_active, layout


class FirstParent(shared._Parent):
    _shape = ONE
    _profile = staticmethod(require_first_profile)

    def _observers(self, active):
        return (type(self.watch) is FirstWatch and type(self.watch.authority) is FirstAuthority
                and first_active(active)
                and self.drive.fleet.source_turns is FIRST_TURNS and not hasattr(self.drive,'paired_parent'))

    def check_plan(self):
        self._profile()
        a = self.watch.authority
        require(self._observers(self.active) and self.reg['driver'] == a.driver and a.root == self.root
                and self.reg['source'] == a.artifacts['commit']
                and shared.same(self.active['verification'], a._binding(a.target,self.root,
                            self.reg['genesis'],self.reg['source'])), 'changed first verification plan')

    def _inputs(self, prep, point):
        self.check_plan()
        require(prep.parent is self.drive.first_parent is self and self.drive.rounds.generation['generation'] == 1
                and layout(prep.resources.plan) == ONE, 'wrong initial setup owner')
        return shared._inputs(prep,self.drive,self.watch,point,turns=FIRST_TURNS)

    def _accepts(self, rt):
        return (layout(rt.approved_plan) == ONE and rt.owner.generation == 1
                and rt.owner.single_job is True and self.drive.fleet.source_turns is FIRST_TURNS)

    def _completion(self):
        return dict(firstObservationComplete=True,sessionComplete=False)

    def _observe(self, rt, session, row, view):
        require(type(session) is SingleJobSession and session.first == 1
                and self.drive.horizon.receipts_complete(), 'missing initial clock reconciliation')
        snap = receipts.finish(rt,session,row,view)
        drive = self.drive.path
        require(shared.same(shared.parse(self.pins.read(drive/'first-final-receipt.json')),
                            dict(snap['firstReceipt'],genesis=self.reg['genesis']))
                and shared.digest(self.pins.read(drive/'first-job-Final.json')) == snap['checkpointSha256'],
                'first evidence differs from live owner')
        if FIRST_TURNS:
            from testnet12_tb1_first_delivery import follow
            snap['serviceDelivery'] = follow(self.drive, snap, read_raw=self.pins.read)
        return snap


def controller(drive):
    """Avoid giving a paired parent any authority over an initial-window drive."""
    parent = drive.first_parent
    require(type(parent) is FirstParent and parent.drive is drive and parent._observers(parent.active),
            'wrong first parent')
    return parent
