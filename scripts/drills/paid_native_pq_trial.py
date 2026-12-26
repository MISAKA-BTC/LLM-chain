"""Fresh paid-devnet NativePqV1 trial, limited to pre-activation observations."""
import os
import re
import subprocess

from mac_paid_devnet_genesis import check_genesis_openssl
from protected_claim_observation import require

# SubjectPublicKeyInfo, SLH-DSA-SHAKE-256s, no parameters, 64-byte public key.
SPKI = bytes.fromhex("3050300b060960864801650304031e034100")


def recovery_public(executable, store):
    path = store / "keys" / "native-recovery.pem"
    with os.fdopen(os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600), "wb") as stream:
        subprocess.run([executable, "genpkey", "-algorithm", "SLH-DSA-SHAKE-256s"],
                       stdout=stream, check=True, timeout=30)
        os.fsync(stream.fileno())
    public = subprocess.check_output([executable, "pkey", "-in", path, "-pubout", "-outform", "DER"],
                                     stdin=subprocess.DEVNULL, timeout=30)
    require(len(public) == len(SPKI)+64 and public.startswith(SPKI), "unexpected recovery key format")
    return public[len(SPKI):].hex()


def trial_input(base, activation, stores):
    require(type(activation) is int and 0 < base["recoveryDaa"] <= activation < 2**64-1,
            "activation must be finite and at or after recovery")
    require(len(stores) == 4, "expected four recovery seats")
    executable = check_genesis_openssl()
    roster = [recovery_public(executable, store) for store in stores]
    require(len(set(roster)) == 4 and all(re.fullmatch("[a-f0-9]{128}", key) and int(key, 16)
                                          for key in roster), "invalid recovery roster")
    return dict(version=1, genesis=base["genesis"], prior_params_id=base["consensusParamsId"],
                prior_schedule_id=base["consensusScheduleId"], activation_daa=activation,
                recovery_generation=1, recovery_roster=roster)


def verify_summary(base, manifest, activation, pin):
    require("falconTrial" not in manifest and all(base[k] == manifest[k] for k in
            ("network", "genesis", "manifestSha256", "utxoCommitment", "premineTxid", "build")),
            "native trial changed genesis or build")
    for k in ("consensusParamsId", "consensusScheduleId"):
        require(re.fullmatch("[a-f0-9]{64}", manifest[k]) and manifest[k] != base[k], "unbound "+k)
    expected = dict(inputSha256=pin, genesis=base["genesis"], priorParamsId=base["consensusParamsId"],
                    priorScheduleId=base["consensusScheduleId"], activationDaa=activation,
                    recoverySeats=4, recoveryGeneration=1, paramsId=manifest["consensusParamsId"],
                    scheduleId=manifest["consensusScheduleId"], nativePqVersion=1,
                    evmPq=False, publicDeployment=False)
    trial = manifest["nativePqTrial"]
    require(all(type(trial.get(k)) is type(v) and trial[k] == v for k, v in expected.items()),
            "wrong native PQ trial or pin")


def verify_pre_activation(rows, activation):
    point = rows["checkpoint"]
    require(len(rows["nodes"]) == 4 and all(type(n["selectedDaa"]) is int
            and 0 <= point["parentDaa"] <= point["daa"] <= n["selectedDaa"] < activation
            for n in rows["nodes"]), "trial left the pre-activation window")
