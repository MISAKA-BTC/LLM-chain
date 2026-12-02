"""Pre-sign checks for Reservation::admits_public_carriers on stock testnet-12."""

from tb1_recovery_request import TESTNET12_BLOCK_MASS, carrier_load, public_capacity_review


def check_public_carriers(profile, proposal):
    """Require each signed slice to fit its indivisible funded control transactions."""
    if any(limit > TESTNET12_BLOCK_MASS for limit in profile['partition'][:2]):
        raise ValueError('TB1 partition exceeds stock testnet-12 block Mass')

    phases = profile['phases']

    def check(purpose, phase, name, records, payload):
        load = carrier_load(records, payload)
        compute, transient = phases[purpose][phase][:2]
        if compute < load['computeMass'] or transient < load['transientMass']:
            raise ValueError(f'{purpose} {name} must fit {records} complete carrier(s) in its block slice '
                             f"(compute {load['computeMass']}, transient {load['transientMass']})")

        if profile.get('publicationPolicy') == 'TB1HCR01' and phases[purpose][phase][4] < records * payload:
            raise ValueError(f'{purpose} {name} requires {records * payload} public payload bytes per block')

    rounds = proposal['rounds']
    for purpose in phases:
        cuts = rounds[purpose]['vssAndFreezeBlue']
        if len(cuts) != 6 or any(a >= b for a, b in zip(cuts, cuts[1:])):
            raise ValueError(f'{purpose} VSS phases require increasing blue-score cuts')
    public = public_capacity_review(rounds, signature_bytes=4627)
    index = {'complaint': 1, 'correction': 2, 'consistent': 3, 'ready': 4}
    for window in public['publicVssStageEnvelopes']:
        width = window['throughBlue'] - window['afterBlue']
        # At most one selected block per unit of blue score. Round the required
        # transaction count up before multiplying by either Mass dimension.
        records = (window['maxDistinctRecords'] + width - 1) // width
        name = window['stage']
        check(window['purpose'], index[name], name, records, window['payloadBytesPerRecord'])

    for purpose in phases:
        # DAA windows do not guarantee any particular number of selected blocks.
        check(purpose, 6, 'release', 1, public['execOrPanelReleaseBatchPayloadBytes']['fourHoldersFourDealers'])
        check(purpose, 7, 'certificate', 1, public['certificateReferencePayloadBytes'])
    check('EXEC', 5, 'joint Ready', 1, 8 + 64)
    check('ROLE', 5, 'candidate freeze', 1, 8 + 64 + 2 * 64 + 4 * 8 + 4)
