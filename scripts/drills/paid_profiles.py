"""Private paid genesis profiles available to the isolated three-peer runner."""

PAID_V9 = 'fow1-paid-qf1-v1'
PAID_FAST = 'fow1-paid-qf1-fast-v1'
PAID_PROFILES = (PAID_V9, PAID_FAST)


def paid_profile(job):
    profile = job.get('profile', PAID_V9)
    if profile not in PAID_PROFILES:
        raise ValueError('unknown private paid profile')
    if profile == PAID_FAST and (job.get('legacy_duties') or 'legacy_market_seed_cap_sompi' in job):
        raise ValueError('fast paid genesis requires the native G14 and MOE3 paths')
    return profile
