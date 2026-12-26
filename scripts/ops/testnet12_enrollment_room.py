"""Read-only scheduling hint before starting a fresh MAD2 enrollment.

Only before the first owner request. Never use this to retry a signature,
reservation or dispatch. A free sample still requires all checks in enroll().
"""
from testnet12_mad2_tip import ADDRESS, boundary
from testnet12_mad2_room import check
from testnet12_public_fence_preflight import require


def sample(peer):
    before = boundary(peer)
    reply = peer.call("getBlockTemplate", dict(payAddress=ADDRESS, extraData=[]))
    require(reply["isSynced"] is True, "unsynced enrollment reader")
    block = reply["block"]
    header = block["header"]
    parents = sorted(header["parentsByLevel"][0])
    if (before != boundary(peer) or parents != before["parents"] or before["sink"] not in parents
            or type(header["daaScore"]) is not int or header["daaScore"] != before["virtualDaa"]):
        return "moved"
    try:
        check(block)
    except ValueError as exc:
        if str(exc) == "competing specialized transaction in heartbeat template":
            return "occupied"
        raise
    return "start_preflight"
