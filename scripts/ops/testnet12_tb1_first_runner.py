"""Initial-window private heartbeat and one initial paid drive. No paired drive or new grant."""
from pathlib import Path
from testnet12_tb1_edge_worker.scope import FIRST_TURNS
from testnet12_public_fence_preflight import require
from testnet12_tb1_edge_worker.first_authority import FirstAuthority, require_first_profile
from testnet12_tb1_paired_runner import _Phases, SOURCE

DRIVER = Path(__file__).resolve()


class FirstRunner(_Phases):
    _driver = DRIVER
    _turns = FIRST_TURNS
    _authority = FirstAuthority
    _profile = staticmethod(require_first_profile)

    def _ledger(self, a, genesis):
        require(a.artifacts['commit'] == SOURCE, 'different first binary revision')
        return a.ledger(genesis)

    def run(self, watch, resources, *, extra_base, funded, duties):
        from testnet12_tb1_paired_runner import edge, metal, room
        from testnet12_tb1_first_setup import FirstResources
        from testnet12_tb1_edge_worker.paired_horizon import FirstHorizon
        a = self._guard(watch)
        require(not self.used and tuple(self.completed)==metal.PHASES[:4]
                and type(resources) is FirstResources and resources.watch is watch,
                'incomplete first setup or duplicate drive')
        result = edge.supervise(a.root, commit=SOURCE, genesis=self.genesis, extra_base=extra_base,
                funded_sha256=funded, duties_sha256=duties, watch=watch,
                worker_context=lambda drive,end:self.heartbeat(watch,drive=drive,deadline=end),
                register=self.register, room=room, horizon_factory=FirstHorizon, first_resources=resources)
        require(self.used and self.worker is None and tuple(self.completed)==metal.PHASES
                and result['firstObservationComplete'] is True and result['sessionComplete'] is False,
                'incomplete first observation')
        return result
