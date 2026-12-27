"""One paid G1 setup using the same 49 original allocations, CLI and model receipts."""
import testnet12_tb1_first_inventory as inventory
import testnet12_tb1_paired_resources as resources
import testnet12_tb1_paired_setup as setup
import testnet12_tb1_paired_wallet as wallet
from testnet12_public_fence_preflight import require
from testnet12_tb1_edge_worker.first_authority import FirstWatch, require_first_profile
from testnet12_tb1_edge_worker.first_parent import FirstParent, controller
from testnet12_tb1_edge_worker.scope import FIRST_TURNS, ONE, layout


class FirstResources(resources._Resources):
    jobs, generation, _turns = 1, 1, FIRST_TURNS
    _grant = 'approve_first'
    _profile = staticmethod(require_first_profile)
    _parent = staticmethod(controller)

    def _inventory(self, parent, item, root):
        parent.check_plan()
        require(type(self.watch) is FirstWatch and self.watch is parent.watch and layout(item.plan) == ONE,
                'wrong first inventory owner or shape')
        raw = parent.pins.read(root/inventory.inventory.FIRST_RECORD)
        expected = inventory._snapshot(item, parent.active['verification'])
        return raw == inventory.canonical(expected)


class FirstWallet(wallet._Wallet):
    _marker = 'first-start.json'
    _turns = FIRST_TURNS
    _watch_type, _parent_type = FirstWatch, FirstParent
    _profile = staticmethod(require_first_profile)
    _parent = staticmethod(controller)


class FirstPreparation(setup._Preparation):
    _turns = FIRST_TURNS
    _parent_type = FirstParent
    _wallet = FirstWallet
    _profile = staticmethod(require_first_profile)
    _parent = staticmethod(controller)

    def _plan(self, resources):
        return type(resources) is FirstResources and layout(resources.plan) == ONE

    def _send(self, point, stage, bundle):
        require(self._parent(self.drive) is self.parent and self._plan(self.resources),
                'first model dispatch requires the original parent')
        setup._submit(self, point, stage, bundle, turns=FIRST_TURNS)

    def attach(self, point):
        require(self._parent(self.drive) is self.parent and not self.failed and not self.bound
                and self.drive.prep is self, 'inactive first preparation')
        return self.parent.attach(point, self)
