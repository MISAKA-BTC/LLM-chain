"""Bind only fresh isolated unsigned supplier requests to the selected BMR1 sequence."""


def stage_authority(source, filename):
    if filename == 'miner-worker-preparation/prepare.py':
        # Keep the initial structural check. The inspected source can advance
        # on a separate ROLE duty before this Job is selected.
        needle = "lot=lot, principal=20165333013,"
        replacement = "lot='next_selected', principal=20165333013,"
    elif filename == 'prepare_eight_workers.py':
        needle = "need(supplier['bond']['index'] == supplier_index and supplier['principal']"
        replacement = "need(supplier['lot'] == 'next_selected' and supplier['bond']['index'] == supplier_index and supplier['principal']"
    else:
        return source
    if source.count(needle) != 1:
        raise ValueError("unexpected fresh supplier authority template")
    result = source.replace(needle, replacement)
    compile(result, filename, 'exec')
    return result
