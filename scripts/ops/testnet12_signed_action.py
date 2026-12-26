"""RFC-0019 §5.1. One-shot Testnet12 operations, under the caller's fee/issuer lock.

Existing purpose-specific requests remain the on-disk contract. An acknowledgement
never attests to acceptance. Observation records have no path back into dispatch.
"""
from hashlib import sha256
import os
import stat

from testnet12_mad2_handoff import same
from testnet12_mad2_payments import canonical, document, private_directory, require, sync_directory


class SigningStateUncertain(FileNotFoundError):
    """Custodian evidence is required. Do not regenerate an original."""


def read_record(path):
    with os.fdopen(os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK), "rb") as stream:
        meta = os.fstat(stream.fileno())
        require(stat.S_ISREG(meta.st_mode) and meta.st_uid == os.geteuid() and meta.st_nlink == 1
                and not meta.st_mode & 0o077 and 0 < meta.st_size <= 1 << 20, "unsafe model fee record")
        raw = stream.read(meta.st_size+1)
        require(len(raw) == meta.st_size, "model record changed")
    return document(raw)


def exclusive(path, value):
    """A partial record blocks all retries, including after loss of the remote reply."""
    data = canonical(value)
    require(0 < len(data) <= 1 << 20, "action record too large")
    with os.fdopen(os.open(path, os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_WRONLY, 0o600), "wb") as stream:
        stream.write(data)
        stream.flush()
        os.fsync(stream.fileno())
    sync_directory(path.parent)


def signing(root, intent, before_sign, *, recover, mismatch):
    if recover:
        try:
            private_directory(root)
            require(same(read_record(root/"intent.json"), intent), mismatch)
            done = read_record(root/"completed.json")
            require(isinstance(done, dict) and done, "invalid signing completion")
            return done
        except FileNotFoundError as error:
            raise SigningStateUncertain("SigningStateUncertain") from error
    before_sign()
    root.mkdir(mode=0o700)
    sync_directory(root.parent)
    private_directory(root)
    exclusive(root/"intent.json", intent)
    require(same(read_record(root/"intent.json"), intent), mismatch)
    return None


def handoff(path, intent, send, expected, message, *, response=None):
    """Spend the sole attempt before invoking any transport. Keep legacy receipt formats."""
    sidecar = response or path.with_name(path.name+".ack.json")
    require(not os.path.lexists(sidecar), "prior response requires reconciliation")
    exclusive(path, intent)
    require(same(read_record(path), intent), "uncertain delivery reservation")
    reply = send()
    require(same(reply, expected) and same(read_record(path), intent), message)
    value = reply if response else dict(intentSha256=sha256(canonical(intent)).hexdigest(), reply=reply)
    exclusive(sidecar, value)
    require(same(read_record(sidecar), value), message)
    return reply


def observe_group(peer, start, sink, members, *, verify=None):
    """Rebuild from this selected branch, including after reorg. Never top up a group."""
    from testnet12_selected_carrier import receipt
    members = tuple(members)
    verify = verify or receipt
    require(members and len({txid for txid, _ in members}) == len(members), "empty or duplicate signed group")
    rows = [verify(peer, start, sink, txid, signed_hash) for txid, signed_hash in members]
    present = [row for row in rows if row is not None]
    if not present:
        phase = "AcceptanceUnknown"
    elif len(present) != len(rows):
        phase = "PartialAcceptance"
    else:
        phase = "SelectedAcceptance"
    return dict(original=start, sink=sink, members=members, receipts=rows, phase=phase, resendAuthorized=False)


def checkpoint(directory, readings):
    """Append verified four-node observations outside the immutable payment journal.

    Call under the controller lock. There is no 'latest' pointer to reuse on
    another branch. Reconcile the whole group at the requested sink again.
    """
    from testnet12_public_fence_preflight import digest64, uint
    private_directory(directory)
    require(len(readings) == 4 and len({peer["peer"] for peer, _ in readings}) == 4
            and all(peer["peer"] and uint(peer["importEpoch"]) for peer, _ in readings),
            "missing independent signed-group readers")
    peer, report = readings[0]
    identity = {k:peer[k] for k in ("genesis","params","schedule")}
    require(all(same(report, row) and all(who[k] == v for k,v in identity.items()) for who,row in readings)
            and digest64(report["original"]) and digest64(report["sink"]) and report["resendAuthorized"] is False,
            "inconsistent signed action observations")
    members = report["members"]
    require(members and all(digest64(txid) and digest64(h) for txid,h in members)
            and len({txid for txid,_ in members}) == len(members), "invalid signed group")
    operation = dict(identity, original=report["original"], transactionIds=[txid for txid,_ in members])
    key = sha256(canonical(operation)).hexdigest()
    from testnet12_mad2_payments import retained
    retained(directory/(key+".members.json"), canonical(dict(operation, members=members)))
    for (txid, h), row in zip(members, report["receipts"], strict=True):
        require(row is None or (row["transactionId"], row["signedHash"]) == (txid, h),
                "different signed receipt")
    retained(directory/(key+"."+report["sink"]+".json"), canonical(report))
    return key
