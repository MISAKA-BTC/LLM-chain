"""Bounded isolated DAA crossing. Reuse the original four-DB heartbeat permit and acceptance checks."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack, closing
import json
import os
from pathlib import Path
import sys
import time

from protected_claim_observation import require, unsigned

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "ops"))
try:
    import testnet12_tb1_trial_progress as progress
finally:
    sys.path.pop(0)


def fence(peer, virtual, activation):
    reply = peer.call("getPalwFenceSchedule", dict(view="fence-schedule", key=""))
    require(reply["available"] is True and reply["found"] is True, "missing fence schedule")
    doc = json.loads(reply["viewJson"])
    require(doc["kind"] == "palwFenceSchedule" and doc["network"] == "devnet-1"
            and unsigned(doc["nowDaa"]) == unsigned(virtual), "unexpected fence schedule or virtual score")
    rows = [f for f in doc["fences"] if f["name"] == "native_pq_v1"]
    require(len(rows) == 1 and unsigned(rows[0]["activationDaa"]) == activation
            and rows[0]["scheduled"] is True and rows[0]["armed"] is (virtual >= activation),
            "unexpected native PQ activation")
    return dict(virtualDaa=virtual, activationDaa=activation, armed=rows[0]["armed"])


def check_terminal(rows, activation, terminal):
    point = rows["checkpoint"]
    require(point["block"] == terminal["sink"] and unsigned(point["daa"]) == unsigned(terminal["daa"])
            and unsigned(activation) <= unsigned(point["parentDaa"]) <= point["daa"] <= unsigned(terminal["virtual"])
            and len(rows["nodes"]) == 4 and all(unsigned(n["virtualDaa"]) == terminal["virtual"]
            and unsigned(n["selectedDaa"]) == terminal["daa"] for n in rows["nodes"]),
            "restart does not match final selected and virtual scores")


def observe_reopen(connect, rows, activation, terminal):
    check_terminal(rows, activation, terminal)
    point = rows["checkpoint"]
    for i, node in enumerate(rows["nodes"]):
        with closing(connect(i)) as peer:
            node["nativeFence"] = fence(peer, node["virtualDaa"], activation)
            current = peer.call("getBlockDagInfo")
            require(node["nativeFence"]["armed"] and peer.call("getInfo")["p2pId"] == node["peer"]
                    and current["sink"] == point["block"] and current["virtualDaaScore"] == node["virtualDaa"],
                    "tip or peer changed at restart")


class Crossing(progress.Progress):
    """Use the parent class's live checks, import barriers and coinbase-only beat."""
    def __init__(self, root, manifest, timeout, space):
        self.root, self.after, self.space = root, manifest, space
        self.directory = root / "crossing"
        self.directory.mkdir(mode=0o700)
        self.origin = self.stamp = time.time_ns() // 1_000_000
        self.path = self.directory / "heartbeat-permit.json"
        self.clock = self.directory / "clock"
        self.deadline = time.monotonic() + timeout
        self.activation = unsigned(manifest["nativePqTrial"]["activationDaa"])
        require(manifest["build"]["privateIntegrationClock"] is True and
                40 == manifest["recoveryDaa"] < self.activation <= 128, "unsupported crossing profile")
        with self.clock.open("xb") as stream:
            stream.write(self.command(self.stamp))
        self.epochs = None
        self.log_paths = {}

    def environment(self, index, log, mine):
        self.log_paths[index] = log
        env = dict(KASPA_TEST_CLOCK_ISOLATED="1", MISAKA_PAID_DEVNET_CLOCK=str(self.clock),
                   MISAKA_PAID_DEVNET_CLOCK_FROM_MS=str(self.origin))
        if mine:
            require(index == 0, "expected exactly one private miner")
            env["MISAKA_PRIVATE_HEARTBEAT_PERMIT"] = str(self.path)
        return env

    def check(self):
        self.space(self.root)
        if time.monotonic() >= self.deadline or (self.root / "STOP").exists():
            raise TimeoutError("private clock stopped or deadline reached")
        require(len(self.active) == 4 and all(proc.poll() is None for proc in self.active.values()),
                "private node stopped during crossing")
        require(progress.read(self.clock, private=True) == self.command(self.stamp), "clock changed externally")

    def observe_fences(self, point):
        values = list(self.pool.map(lambda peer: fence(peer, point["virtual"], self.activation), self.peers))
        require(all(row == values[0] for row in values) and self.fleet() == point, "inconsistent fence sample")
        self.record(point=point, fences=values, importEpochs=self.epochs)

    def run(self, connected, active, connect, snapshot):
        self.active = active
        self.connected = dict(peers=[r["peer"] for r in connected])
        with ExitStack() as stack:
            self.logs = [progress.ClockLog(stack, self.log_paths[i]) for i in range(4)]
            self.peers = [stack.enter_context(closing(connect(i))) for i in range(4)]
            self.pool = stack.enter_context(ThreadPoolExecutor(4))
            self.stream = stack.enter_context((self.directory/"progress.jsonl").open("xb"))
            self.barrier()
            point = self.fleet()
            require(point["sink"] == self.after["genesis"] and point["daa"] == 0, "expected fresh genesis")
            self.record(genesis=self.after["genesis"], peers=self.connected["peers"], originMs=self.origin,
                        nativeActivation=self.activation, recovery=self.after["recoveryDaa"], privateClock=True)
            self.observe_fences(point)
            treasury = None
            for count in range(1, 3*self.activation+9):
                before = point
                point = self.beat(before, 60)
                self.observe_fences(point)
                if count == 1 or any(before["daa"] < cut <= point["daa"] for cut in
                                     (39, 40, 41, self.activation-1, self.activation, self.activation+1)) or before["daa"] >= self.activation:
                    require(self.fleet(synced=True) == point, "changed boundary selection")
                    report = snapshot(f"boundary-{count:03d}")
                    require(report["checkpoint"]["block"] == point["sink"] and
                            report["checkpoint"]["parentDaa"] == before["daa"], "boundary checkpoint moved")
                    if treasury is None:
                        treasury = report["money"]
                    require(report["money"] == treasury, "treasury changed at native boundary")
                if before["daa"] >= self.activation and point["daa"] > self.activation:
                    require(not os.path.lexists(self.path), "outstanding heartbeat permit")
                    self.record(stoppedAt=point, count=count, privateClock=True, publicMeasurement=False)
                    return point, treasury
            raise TimeoutError("bounded heartbeat count exhausted")
