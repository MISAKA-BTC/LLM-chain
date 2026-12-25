"""One immutable launch shape per approved private plan. No implicit downgrade."""
from dataclasses import dataclass
from testnet12_public_fence_preflight import require

SINGLE = 'isolated-first-final-v1'
FIRST = 'isolated-first-exec-v1'


@dataclass(frozen=True)
class Layout:
    jobs: int

    def __post_init__(self):
        require(type(self.jobs) is int and self.jobs in (1,2), 'invalid paid Job count')

    @property
    def workers(self):
        return 1 + 5 * self.jobs  # miner + (3 eligible, Final, award) per Job

    @property
    def order(self):
        return (self.workers, *range(1, self.workers), 0)  # provider first

    @property
    def fees(self):
        return 20 * self.jobs

    @property
    def inputs(self):
        return self.fees + self.jobs

    def amount(self, money):
        if self == ONE:
            require(money['job40'] == 34_998_500_000, 'different treasury envelope')
            return 17_499_250_000
        return money['job40']


ONE = Layout(1)
PAIR = Layout(2)


def layout(plan):
    if 'observation' in plan:
        require(plan['observation'] in (FIRST, SINGLE), 'unknown paid observation')
    if plan.get('observation') != SINGLE:
        return PAIR
    jobs = plan['jobs']
    require(len(jobs) == 1 and all(type(jobs[0][k]) is int and jobs[0][k] == v
                                   for k,v in (('slot',0),('producer',6),('supplier',4)))
            and set(plan['roles']['originalWindowBounds']) == {'generation0'},
            'single Final needs the approved first Job only')
    return ONE


# These are payer addresses for the pre-existing 49-output setup wallet.
# There is no second Job, invitation, nonce, quote or worker in this map.
SETUP_PAYERS = ((6, 4), (7, 5))
