"""Summarize eight-peer market observations. No inference about missing ticks or issuance."""
from devnet_verification import RATE_PERIOD_MS, require
from protected_claim_observation import hash64, unsigned


class MarketWindow:
    """One pass, bounded memory. Track the longest observed run, never sum separate runs."""
    def __init__(self, header):
        self.models = frozenset(map(hash64, header['models']))
        require(self.models and len(self.models) == len(header['models']), 'invalid trace models')
        self.first = self.last = self.epoch = self.tip = None
        self.samples = self.gaps = self.rollbacks = self.imports = 0
        self.best = None

    def observe(self, sample):
        values = sample.get('values', {})
        if 'listing' not in values:
            return
        row = values['listing']
        require(hash64(row['model']) in self.models, 'foreign listing model')
        # listing_status reads the state at current - start, and its per-model
        # elapsed is observed - opened. MDC uses the same batch_elapsed_ms.
        now = unsigned(unsigned(row['openedMs']) + unsigned(row['elapsedMs']))
        tip = hash64(values['tip'])
        epoch = sorted((n['peer'], unsigned(n['importEpoch'])) for n in sample['observers'])
        self.samples += 1
        if self.last is None:
            self.first = now
        elif epoch != self.epoch:
            self.imports += 1
            self.first = now
        elif tip == self.tip:
            require(now == self.last, 'inconsistent market clock at one tip')
        elif now < self.last:
            self.rollbacks += 1
            self.first = now
        elif now // RATE_PERIOD_MS > self.last // RATE_PERIOD_MS + 1:
            self.gaps += 1
            self.first = now
        self.last, self.tip, self.epoch = now, tip, epoch
        duration = now - self.first
        if self.best is None or duration > self.best['durationMs']:
            self.best = dict(startMs=self.first, endMs=now, durationMs=duration,
                             observedBoundaries=now//RATE_PERIOD_MS - self.first//RATE_PERIOD_MS,
                             fullPeriods=duration//RATE_PERIOD_MS)

    def report(self):
        return dict(clock='RateClock', samples=self.samples, longest=self.best, gaps=self.gaps,
                    rollbacks=self.rollbacks, importChanges=self.imports, qualification=False)
