#!/usr/bin/env python3
"""Bounded read-only same-four-node resident observation; never drives the chain.

Uses the pinned repository WsRpc framing implementation. Native acceptance is
reported only by checked native views and selected-chain APIs. Local journal
hashes preserve process provenance; they are not a substitute for native receipts.
No subprocess in this program executes a node/CLI, changes its clock, or submits.
"""
import argparse
import base64
from collections import deque
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import selectors
import shutil
import socket
import stat
import struct
import subprocess
import time
import types

READ_METHODS = frozenset(("getInfo", "getPalwNodeStatus", "getBlockDagInfo", "getBlock",
                         "getPalwForkChoiceOpening", "getPalwFenceSchedule"))
VIEWS = frozenset(("minimal-resident-state-v1", "minimal-resident-cycle-v1", "minimal-resident-claim-v1"))
HEX64 = re.compile(r"[0-9a-f]{128}\Z")
HEX32 = re.compile(r"[0-9a-f]{64}\Z")
COMMIT = re.compile(r"[0-9a-f]{40}\Z")
SETTINGS = frozenset(("fast-cycle-worker-policy-v1.json", "fast-review-randomness-policy-v2.json",
    "minimal-review-worker.json", "autonomous-minimal-review-policy-v2.json", "minimal-review-gateway.json",
    "minimal-miner-worker.json", "autonomous-minimal-owner-policy-v2.json", "minimal-miner-gateway.json",
    "minimal-review-collector-v2.json", "minimal-original-producer-v2.json", "autonomous-minimal-original-policy-v2.json",
    "resident-mining-publication-v2.json", "autonomous-minimal-review-payments-v2.json", "common-fees.json",
    "common-fees-next.json", "autonomous-operation-policy-v1.json", "managed-court-archives-v1.json",
    "resident-cycle-lease-policy-v1.json", "resident-job-template-v2.borsh", "resident-mining-successors-v3.json",
    "resident-duty-key-policy-v1.json",
    "autonomous-minimal-review-payment-successors-v3.json", "minimal-miner-successors-v3.json",
    "autonomous-minimal-original-template-v3.json"))
H = r"[0-9a-f]{128}"
IMMUTABLE_JOURNAL = re.compile(r"(?:fast-cycle-authority|resident-job-template-authority|resident-cycle-lease-authority-v1|"
    r"autonomous-(?:policy|reinvested)-"+H+r"|funded-action-"+H+r"\.(?:intent|signed)|"
    r"autonomous-(?:income|reservation|commit-v1)-"+H+r"-(?:0|[1-9][0-9]*)|"
    r"fast-cycle-(?:round|action)-"+H+r"-[0-9]+|fast-review-round-v2-"+H+r"-[0-9]+|"
    r"fast-review-randomness-authority-v2-"+H+r"|resident-cycle-lease-"+H+r"-[0-9]+\.(?:intent|consent)|"
    r"resident-duty-key-authority-v1|resident-duty-key-"+H+r"-[0-9]+\.(?:intent|packet)|"
    r"resident-cycle-lease-peer-(?:v2|"+H+r")-"+H+r"-[0-3]|resident-job-"+H+r"-[0-9]+\.(?:intent|signed)|"
    r"minimal-production-"+H+r"-duty-[0-9]+|minimal-owner-"+H+r"\.(?:intent|admission)|"
    r"minimal-replay-"+H+r"\.(?:intent|approval))\Z")

class Refusal(RuntimeError):
    """A bound or immutable pin failed; never turn this into successful evidence."""

class Unobserved(RuntimeError):
    """A pending node, unavailable receipt, or legitimate moving-tip read."""

def require(condition, why):
    if not condition:
        raise Refusal(why)

def hash64(value):
    require(isinstance(value, str) and HEX64.fullmatch(value) and int(value, 16), "invalid native full-width ID")
    return value

def hash32(value):
    require(isinstance(value, str) and HEX32.fullmatch(value) and int(value, 16), "invalid fingerprint")
    return value

def integer(value, low=0, high=2**64-1):
    if isinstance(value, str):
        require(re.fullmatch(r"0|[1-9][0-9]*", value) is not None, "noncanonical native counter")
        value = int(value)
    require(type(value) is int and low <= value <= high, "counter outside explicit bound")
    return value

def now():
    return datetime.now(timezone.utc).isoformat()

def canonical(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=True).encode()

def strict_json(raw):
    def object_pairs(pairs):
        out = {}
        for key, value in pairs:
            require(key not in out, "duplicate JSON key")
            out[key] = value
        return out
    return json.loads(raw, object_pairs_hook=object_pairs,
                      parse_constant=lambda x: (_ for _ in ()).throw(Refusal("nonfinite JSON number")))

def read_file(path, maximum, expected=None, collect=False):
    path = Path(path)
    require(path.is_absolute(), "an explicit absolute file path is required")
    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0)
    fd = os.open(path, flags)
    try:
        before = os.fstat(fd)
        require(stat.S_ISREG(before.st_mode) and 0 <= before.st_size <= maximum, "file is not regular or exceeds its bound")
        digest = hashlib.sha256()
        total = 0
        chunks = []
        while True:
            chunk = os.read(fd, 65536)
            if not chunk:
                break
            total += len(chunk)
            require(total <= maximum, "file grew beyond its bound")
            digest.update(chunk)
            if collect:
                chunks.append(chunk)
        after = os.fstat(fd)
        require((before.st_dev, before.st_ino, before.st_size, before.st_mtime_ns) ==
                (after.st_dev, after.st_ino, after.st_size, after.st_mtime_ns), "file changed while read")
        current = path.lstat()
        require(stat.S_ISREG(current.st_mode) and
                (current.st_dev, current.st_ino, current.st_size, current.st_mtime_ns) ==
                (after.st_dev, after.st_ino, after.st_size, after.st_mtime_ns),
                "file path was replaced while its previous inode was being read")
        value = digest.hexdigest()
        if expected is not None:
            require(value == expected, "immutable file hash changed: " + path.name)
        record = dict(path=str(path), sha256=value, bytes=total, device=before.st_dev, inode=before.st_ino)
        return (record, b"".join(chunks)) if collect else record
    finally:
        os.close(fd)

def metadata_command(argv, maximum=262144):
    # Exact whitelisted read-only metadata tools; never a shell or node executable.
    require(argv[0] in ("/usr/sbin/lsof", "/bin/ps", "/usr/bin/git"), "non-observation subprocess refused")
    process = subprocess.Popen(argv, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    output, total = bytearray(), 0
    deadline = time.monotonic() + 5
    try:
        with selectors.DefaultSelector() as selector:
            for stream in (process.stdout, process.stderr):
                os.set_blocking(stream.fileno(), False)
                selector.register(stream, selectors.EVENT_READ)
            while selector.get_map():
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise Unobserved("read-only process metadata timed out")
                for key, _ in selector.select(min(remaining, .25)):
                    data = os.read(key.fd, min(65536, maximum - total + 1))
                    if not data:
                        selector.unregister(key.fileobj)
                        continue
                    total += len(data)
                    require(total <= maximum, "process metadata exceeds output bound")
                    if key.fileobj is process.stdout:
                        output.extend(data)
        if process.wait(timeout=max(.001, deadline-time.monotonic())) != 0:
            raise Unobserved("process metadata is unavailable")
        return output.decode("utf-8", "strict")
    finally:
        if process.poll() is None:
            process.kill()
        process.wait(timeout=1)
        process.stdout.close()
        process.stderr.close()

def json_pointer(document, pointer):
    require(isinstance(pointer, str) and pointer.startswith("/"), "explicit build receipt commit pointer required")
    for part in pointer.split("/")[1:]:
        part = part.replace("~1", "/").replace("~0", "~")
        require(isinstance(document, dict) and part in document, "build receipt lacks exact full commit field")
        document = document[part]
    return document

def load_config(path):
    _, raw = read_file(Path(path).absolute(), 1 << 20, collect=True)
    cfg = strict_json(raw)
    require(cfg.get("version") == 1, "unsupported observer configuration")
    require(len(cfg.get("nodes", [])) == 4, "exactly four configured nodes required")
    net = cfg["network"]
    for field in ("genesis", "minimalActivation"):
        hash64(net[field])
    for field in ("params", "schedule"):
        hash32(net[field])
    require(COMMIT.fullmatch(cfg["source"]["fullCommit"]) is not None, "full source commit required")
    hash32(cfg["source"]["wrpcClientSha256"])
    names, ports, peers, roots = set(), set(), set(), set()
    for node in cfg["nodes"]:
        require(node["name"] not in names and re.fullmatch(r"node[1-4]", node["name"]), "four distinct node names required")
        require(node["host"] == "127.0.0.1", "observer is restricted to the four explicit loopback listeners")
        integer(node["port"], 1024, 65535)
        require(node["port"] not in ports and node["p2pId"] and node["p2pId"] not in peers, "node port or peer identity repeated")
        root = Path(node["custodyRoot"])
        require(root.is_absolute() and root.is_dir() and not root.is_symlink(), "actual custody root required")
        require(str(root) not in roots, "custody roots must be distinct")
        names.add(node["name"]);ports.add(node["port"]);peers.add(node["p2pId"]);roots.add(str(root))
        require(node["binary"]["fullCommit"] == cfg["source"]["fullCommit"], "binary/source full commits differ")
        hash32(node["binary"]["sha256"])
        require(node["serverVersion"], "actual expected server version required")
        require(Path(node["databaseLockFile"]).is_absolute(), "exact DB lock path required")
        pins = node["configPins"]
        require(1 <= len(pins) <= len(SETTINGS), "finite settings pins required")
        require(len({p["name"] for p in pins}) == len(pins), "settings pin repeated")
        for pin in pins:
            require(pin["name"] in SETTINGS, "not a known public worker configuration")
            hash32(pin["sha256"])
        require("fast-cycle-worker-policy-v1.json" in {p["name"] for p in pins}, "ordinary finite worker policy pin is missing")
    require(cfg["singleJobSource"] in names, "one explicit JobSource/Original root required")
    for node in cfg["nodes"]:
        pinned = {p["name"] for p in node["configPins"]}
        expected = node["name"] == cfg["singleJobSource"]
        require(("resident-job-template-v2.borsh" in pinned) == expected, "Job template must be pinned on exactly one root")
        require(("minimal-original-producer-v2.json" in pinned) == expected, "Original producer must be pinned on the same single root")
    b = cfg["bounds"]
    ranges = dict(durationSeconds=(60,172800),pollSeconds=(10,600),maxRounds=(1,10000),timeoutSeconds=(1,30),
        retries=(1,3),maxFrameBytes=(65536,2097152),maxRoundCalls=(32,2048),maxStorageBytes=(1048576,1073741824),
        minFreeBytes=(10737418240,2**63-1),maxDirectoryEntries=(128,32768),maxJournalFiles=(1,16384),
        maxJournalFileBytes=(1024,16777216),maxTrackedLeases=(1,64),maxTrackedCycles=(1,4096),maxTrackedClaims=(1,256),
        cyclesPerRound=(1,8),claimsPerRound=(1,8))
    require(set(b) == set(ranges), "observer bounds must be completely explicit")
    for key,(lo,hi) in ranges.items():
        integer(b[key],lo,hi)
    return cfg, hashlib.sha256(raw).hexdigest()

def client_class(cfg):
    source = Path(cfg["source"]["path"])
    require(source.is_absolute(), "absolute source path required")
    head = metadata_command(["/usr/bin/git", "-C", str(source), "rev-parse", "HEAD"]).strip()
    require(head == cfg["source"]["fullCommit"], "actual source HEAD differs from reviewed final commit")
    path = source / "scripts/drills/misaka_wrpc_json.py"
    _, raw = read_file(path, 65536, cfg["source"]["wrpcClientSha256"], True)
    module = types.ModuleType("pinned_resident_wrpc")
    exec(compile(raw, str(path), "exec"), module.__dict__)
    base = module.WsRpc
    bounds = cfg["bounds"]
    class ReadOnlyRpc(base):
        def __init__(self, node):
            self.deadline = time.monotonic() + bounds["timeoutSeconds"]
            self.sock = socket.create_connection((node["host"],node["port"]), timeout=bounds["timeoutSeconds"])
            self.buf = b""
            self.next_id = 1
            key = base64.b64encode(os.urandom(16)).decode()
            self.sock.sendall((f"GET / HTTP/1.1\r\nHost: {node['host']}:{node['port']}\r\nUpgrade: websocket\r\n"
                f"Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n").encode())
            while b"\r\n\r\n" not in self.buf:
                self._remaining()
                chunk = self.sock.recv(1024)
                if not chunk:
                    raise Unobserved("WebSocket handshake closed")
                self.buf += chunk
                require(len(self.buf) <= 16384, "WebSocket handshake exceeds bound")
            header,self.buf = self.buf.split(b"\r\n\r\n",1)
            require(header.split(b"\r\n")[0].split()[1:2] == [b"101"], "WebSocket upgrade refused")
            headers = {}
            for line in header.split(b"\r\n")[1:]:
                name,sep,value = line.partition(b":")
                require(sep and name.lower() not in headers, "ambiguous handshake headers")
                headers[name.lower()] = value.strip()
            accept = base64.b64encode(hashlib.sha1((key+"258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode()).digest())
            require(headers.get(b"sec-websocket-accept") == accept, "invalid WebSocket server handshake")
        def _remaining(self):
            remaining = self.deadline - time.monotonic()
            if remaining <= 0:
                raise Unobserved("bounded RPC deadline exceeded")
            self.sock.settimeout(remaining)
        def _read(self,n):
            require(0 <= n <= bounds["maxFrameBytes"], "frame allocation exceeds bound")
            while len(self.buf) < n:
                self._remaining()
                chunk = self.sock.recv(min(65536,n-len(self.buf)))
                if not chunk:
                    raise Unobserved("RPC connection closed")
                self.buf += chunk
            out,self.buf = self.buf[:n],self.buf[n:]
            return out
        def _recv_frame(self):
            first,second = self._read(2)
            require(first & 0x80 and not first & 0x70 and not second & 0x80, "fragmented, compressed or masked server frame refused")
            size = second & 127
            if size == 126:
                size = struct.unpack("!H",self._read(2))[0]
            elif size == 127:
                size = struct.unpack("!Q",self._read(8))[0]
            require(size <= bounds["maxFrameBytes"], "RPC response frame exceeds explicit cap")
            return first & 15,self._read(size)
        def call(self,method,params=None):
            require(method in READ_METHODS, "non-read-only RPC refused")
            if method == "getPalwFenceSchedule":
                public_profile_read = (cfg["network"]["name"] == "testnet-12"
                                       and params == {"view": "gc2-profile-v1", "key": ""})
                require(public_profile_read or (params and params.get("view") in VIEWS),
                        "non-observation op227 view refused")
            self.deadline = time.monotonic()+bounds["timeoutSeconds"]
            self._remaining()
            rid = self.next_id
            self.next_id += 1
            self._send_text(canonical(dict(id=rid,method=method,params=params or {})))
            for _ in range(32):
                opcode,payload = self._recv_frame()
                if opcode in (9,10):
                    continue
                if opcode == 8:
                    raise Unobserved("RPC peer closed")
                require(opcode == 1, "nontext RPC response refused")
                msg = strict_json(payload)
                if msg.get("id") != rid:
                    continue
                if msg.get("error") is not None:
                    raise Unobserved(str(msg["error"])[:512])
                value = msg.get("params",msg.get("result"))
                require(isinstance(value,dict), "RPC result is not an object")
                return value
            raise Unobserved("RPC notification/frame bound exceeded")
    return ReadOnlyRpc

class Recorder:
    def __init__(self,path,cfg,config_sha):
        self.path = Path(path).absolute()
        require(not self.path.exists(), "new evidence directory required")
        self.path.mkdir(mode=0o700,parents=False)
        self.bounds = cfg["bounds"]
        self.bytes = 0
        self.previous = "0"*64
        self.fd = os.open(self.path/"observations.jsonl",os.O_WRONLY|os.O_CREAT|os.O_EXCL,0o600)
        self.append(dict(kind="start",configurationSha256=config_sha,configuration=cfg,observedAt=now(),
                         readOnly=True,manualJobSubmissionsByObserver=0,clockWrites=0,permitWrites=0,nodeOperations=0))
    def append(self,value):
        body = dict(previousRecordSha256=self.previous,record=value)
        raw = canonical(body)
        digest = hashlib.sha256(raw).hexdigest()
        line = canonical(dict(recordSha256=digest,**body))+b"\n"
        require(self.bytes+len(line) <= self.bounds["maxStorageBytes"], "evidence storage cap reached")
        require(shutil.disk_usage(self.path).free-len(line) >= self.bounds["minFreeBytes"], "free-space observation floor reached")
        at = 0
        while at < len(line):
            at += os.write(self.fd,line[at:])
        os.fsync(self.fd)
        self.bytes += len(line)
        self.previous = digest
    def close(self):
        os.close(self.fd)


# Journal provenance never substitutes for a checked native receipt.
SCHEMA = "palw-successor-four-observer-v1"
PINS = frozenset(("missingPublicWindow", "publicWindowOpen", "timelyFollowup",
    "unresolvedCaseOrSupply", "unfinishedSplit", "unavailableEvidence", "faultCollection"))
NATIVE_FIELDS = ("selectedBlock", "selectedDaa", "selectedBlue", "nativePostStateRoot",
    "genesis", "consensusParamsId", "consensusScheduleId", "configuredMinimalActivation",
    "nativeMinimalActivation", "rateClockElapsedMs", "rateClockAbsoluteMs")
JOB_NAME = re.compile(r"resident-job-([0-9a-f]{128})-(0|[1-9][0-9]*)[.]signed\Z")

def exact_keys(value, names, why):
    require(isinstance(value, dict) and set(value) == set(names), why)

def reference(value):
    exact_keys(value, ("path", "sha256"), "file reference needs exact path and sha256")
    require(Path(value["path"]).is_absolute(), "absolute reference path required")
    hash32(value["sha256"])
    return value

def load_run_config(path):
    cfg, digest = load_config(path)
    exact_keys(cfg, ("schema", "version", "network", "source", "nodes", "singleJobSource",
                     "bounds", "acceptance", "plannedRestarts"), "unknown or missing observer configuration field")
    require(cfg["schema"] == SCHEMA, "wrong observer schema")
    exact_keys(cfg["network"], ("name", "genesis", "minimalActivation", "params", "schedule"),
               "complete explicit network identity required")
    require(cfg["network"]["name"] == "devnet-1", "observer supports only the existing isolated devnet")
    exact_keys(cfg["source"], ("path", "fullCommit", "wrpcClientSha256", "inputManifest"),
               "exact source, full commit and all-input manifest required")
    reference(cfg["source"]["inputManifest"])
    require(Path(cfg["source"]["path"]).is_absolute(), "absolute source checkout required")
    a = cfg["acceptance"]
    exact_keys(a, ("originClaim", "minimumGenerationTransitions", "requireSynced",
                   "requireMatchingWorkerJournal"), "explicit acceptance contract required")
    if a["originClaim"] is not None:
        hash64(a["originClaim"])
    integer(a["minimumGenerationTransitions"], 1, 16)
    require(a["requireSynced"] is True and a["requireMatchingWorkerJournal"] is True,
            "native sync and resident provenance cannot be disabled")
    validate_restart_config(cfg["plannedRestarts"])
    pids = set()
    for node in cfg["nodes"]:
        exact_keys(node, ("name", "host", "port", "p2pId", "custodyRoot", "binary",
                         "serverVersion", "databaseLockFile", "pid", "configPins"),
                   "unknown or missing node identity field")
        pid = integer(node["pid"], 2, 2**31-1)
        require(pid not in pids, "four different live node processes required")
        pids.add(pid)
        b = node["binary"]
        exact_keys(b, ("path", "sha256", "fullCommit", "receipt", "commitPointer",
                      "sha256Pointer", "manifestSha256Pointer"), "binary provenance is incomplete")
        reference(b["receipt"])
        require(Path(b["path"]).is_absolute(), "absolute executable path required")
        for pointer in ("commitPointer", "sha256Pointer", "manifestSha256Pointer"):
            require(isinstance(b[pointer], str) and b[pointer].startswith("/"), "receipt pointer missing")
        for pin in node["configPins"]:
            exact_keys(pin, ("name", "sha256"), "configuration pin has unknown fields")
        required = {"fast-cycle-worker-policy-v1.json", "resident-cycle-lease-policy-v1.json"}
        require(required <= {p["name"] for p in node["configPins"]},
                "every resident signer needs its fixed worker and lease policies")
    return cfg, digest

def verify_source(cfg):
    source = Path(cfg["source"]["path"])
    head = metadata_command(["/usr/bin/git", "-C", str(source), "rev-parse", "HEAD"]).strip()
    require(head == cfg["source"]["fullCommit"], "source full commit changed")
    ref = cfg["source"]["inputManifest"]
    _, raw = read_file(ref["path"], 8 << 20, ref["sha256"], True)
    manifest = strict_json(raw)
    require(isinstance(manifest, dict) and 1 <= len(manifest) <= 32768,
            "all-input manifest must be a bounded path-to-SHA256 map")
    listed = metadata_command(["/usr/bin/git", "-C", str(source), "ls-files", "-co",
                               "--exclude-standard", "-z"], maximum=4 << 20)
    files = set(p for p in listed.split("\0") if p and (source / p).is_file())
    require(files == set(manifest), "source manifest does not cover the exact Git-visible file set")
    total = 0
    for name, digest in sorted(manifest.items()):
        relative = Path(name)
        require(not relative.is_absolute() and ".." not in relative.parts, "manifest path escapes source")
        hash32(digest)
        total += read_file(source / relative, 256 << 20, digest)["bytes"]
        require(total <= 4 << 30, "source inventory exceeds explicit observation bound")
    return dict(fullCommit=head, inputManifestSha256=ref["sha256"], inputFiles=len(files), sourceBytes=total)

def lsof_records(text):
    rows, current = [], {}
    for line in text.splitlines():
        if line.startswith("f"):
            if current:
                rows.append(current)
            current = {}
        elif line[:1] in ("n", "i"):
            current[line[0]] = line[1:]
    if current:
        rows.append(current)
    return rows

def process_identity(node):
    pids = metadata_command(["/usr/sbin/lsof", "-nP", "-a",
        "-iTCP@127.0.0.1:" + str(node["port"]), "-sTCP:LISTEN", "-t"]).split()
    require(len(set(pids)) == 1 and pids[0].isdigit(), "exact loopback listener must have one process owner")
    pid = pids[0]
    binary = str(Path(node["binary"]["path"]).resolve(strict=True))
    require(binary == node["binary"]["path"], "executable path must be canonical and not a symlink")
    running = metadata_command(["/bin/ps", "-p", pid, "-o", "lstart=,comm="]).strip()
    fields = metadata_command(["/bin/ps", "-p", pid, "-o", "ppid=,pgid=,lstart="]).strip().split(maxsplit=2)
    require(len(fields) == 3 and fields[0].isdigit() and fields[1].isdigit(),
            "actual process parent/group/start metadata unavailable")
    require(running and binary in running, "configured process is not the expected executable")
    binary_stat = Path(binary).stat()
    mapped = lsof_records(metadata_command(["/usr/sbin/lsof", "-nP", "-a", "-p", pid, "-d", "txt", "-F", "nfi"]))
    require(any(r.get("n") == binary and r.get("i") == str(binary_stat.st_ino) for r in mapped),
            "loaded executable path/inode differs from the reviewed binary")
    listener = metadata_command(["/usr/sbin/lsof", "-nP", "-a", "-p", pid,
                                 "-iTCP:" + str(node["port"]), "-sTCP:LISTEN", "-Fn"])
    require("n127.0.0.1:" + str(node["port"]) in listener.splitlines(),
            "node does not own the exact loopback RPC listener")
    lock = Path(node["databaseLockFile"])
    require(lock.is_file() and not lock.is_symlink(), "exact existing DB LOCK file required")
    st = lock.stat()
    opened = lsof_records(metadata_command(["/usr/sbin/lsof", "-nP", "-a", "-p", pid, "-F", "nfi", str(lock)]))
    require(any(r.get("n") == str(lock) and r.get("i") == str(st.st_ino) for r in opened),
            "node does not own the preserved DB lock inode")
    root = Path(node["custodyRoot"])
    rst = root.stat()
    require(root.is_dir() and not root.is_symlink(), "custody root changed")
    require(metadata_command(["/bin/ps", "-p", pid, "-o", "lstart=,comm="]).strip() == running,
            "process restarted during its identity read")
    return dict(pid=int(pid), process=running, binary=binary, executableInode=binary_stat.st_ino,
                executableDevice=binary_stat.st_dev, started=fields[2], parentPid=int(fields[0]), processGroup=int(fields[1]),
                databaseLock=dict(path=str(lock), device=st.st_dev, inode=st.st_ino),
                custody=dict(path=str(root), device=rst.st_dev, inode=rst.st_ino))

def match_worker_journal(offer, provenance, cfg):
    """Compare bytes against the accepted offer's existing native message codec.

    No Borsh fields, signature widths, hash domains or authority construction are
    implemented here. The actual accepted carrier payload is checked separately.
    """
    size = integer(offer["signingMessageBytes"], 1, 1 << 20)
    digest = hash32(offer["signingMessageSha256"])
    matches = []
    total = 0
    for row in provenance.values():
        if row["node"] != cfg["singleJobSource"]:
            continue
        pin, raw = read_file(row["signedFile"], cfg["bounds"]["maxJournalFileBytes"],
                             row["signedSha256"], True)
        require(pin["device"] == row["signedDevice"] and pin["inode"] == row["signedInode"],
                "signed worker journal was replaced after its current inode observation")
        total += len(raw)
        require(total <= 512 << 20, "Job provenance matching exceeds bounded public byte read")
        if len(raw) > size and hashlib.sha256(raw[:size]).hexdigest() == digest:
            require(row["firstSeenRound"] > 0, "matching worker trial predates this observation")
            matches.append(dict(row, nativeOffer=offer["id"], signingMessageBytes=size,
                                signingMessageSha256=digest, signedPacketBytes=pin["bytes"]))
    need(len(matches) > 0, "accepted native Job has no byte-matching usual worker signed journal")
    require(len(matches) == 1, "native Job is ambiguous across multiple resident journal IDs")
    return matches[0]


RESTART_PLAN_FIELDS = frozenset(("schema", "operation", "context", "parent", "operationDirectory",
    "keyReceipt", "keyPlan", "feeStage", "runtimeReview", "boundsEvidence", "beforeBlue", "beforeDaa", "maxReopenSeconds"))

def validate_restart_config(actions):
    require(isinstance(actions, list) and len(actions) <= 16, "finite explicit plannedRestarts list required")
    ids, paths = set(), set()
    for action in actions:
        exact_keys(action, ("actionId", "operationPlan", "operationReview", "helper", "operationReceiptPath"),
                   "restart action must name its exact existing plan/helper/review and future receipt path")
        ident = action["actionId"]
        require(isinstance(ident, str) and re.fullmatch(r"[a-z0-9][a-z0-9_-]{0,63}", ident) and ident not in ids,
                "restart action IDs must be finite and unique")
        for field in ("operationPlan", "operationReview", "helper"):
            reference(action[field])
        path = Path(action["operationReceiptPath"])
        require(path.is_absolute() and path.name == "operation.json" and str(path) not in paths,
                "one exact operation.json destination required for each restart")
        ids.add(ident); paths.add(str(path))

def immutable_file_identity(record):
    return {k: record[k] for k in ("path", "device", "inode", "bytes", "sha256")}

def check_current_immutable(previous, current, label):
    require(immutable_file_identity(previous) == immutable_file_identity(current),
            "immutable bytes/device/inode changed: " + label)
    return current

def current_journal_record(previous, current, round_number):
    if previous is not None:
        check_current_immutable(previous, current, Path(current["path"]).name)
    return dict(current, firstSeenRound=previous["firstSeenRound"] if previous else round_number,
                lastSeenRound=round_number)

class RestartAuthority:
    """Read pinned root-managed execution records; never create or run them.

    Root-managed means the reviewed execution owner's artifacts, not OS UID 0.
    Future receipt hashes and PIDs are deliberately absent from configuration.
    """
    def __init__(self, cfg):
        self.cfg, self.actions, self.pins = cfg, [], {}
        configured = cfg.get("plannedRestarts", [])
        validate_restart_config(configured)
        for action in configured:
            _, plan = self.read_ref(action["operationPlan"])
            self.read_ref(action["helper"], json_value=False)
            _, review = self.read_ref(action["operationReview"])
            exact_keys(plan, RESTART_PLAN_FIELDS, "restart plan differs from the existing helper schema")
            require(plan["schema"] == "same-claim-runtime-context-plan-v1" and plan["operation"] == "reopen" and
                    plan["keyReceipt"] is None and plan["keyPlan"] is None and plan["feeStage"] is None,
                    "observer permits only reviewed same-profile reopen with immutable configuration")
            exact_keys(plan["parent"], ("block", "blue", "daa"), "restart plan needs an actual native parent")
            hash64(plan["parent"]["block"])
            for field, bound in (("blue", "beforeBlue"), ("daa", "beforeDaa")):
                require(integer(plan["parent"][field]) < integer(plan[bound]), "restart plan native bounds are invalid")
            integer(plan["maxReopenSeconds"], 30, 600)
            out = Path(plan["operationDirectory"])
            require(out.is_absolute() and out == out.resolve(strict=False) and not out.exists() and out.parent.is_dir(),
                    "planned restart requires a new canonical operation directory absent at observer start")
            require(Path(action["operationReceiptPath"]) == out / "operation.json",
                    "restart receipt path differs from the pinned helper operation destination")
            require(review["schema"] == "same-claim-runtime-context-review-v1" and
                    review["plan"] == action["operationPlan"] and review["helper"] == action["helper"] and
                    review.get("runtimeOperations") == 0,
                    "restart review is not the actual pinned pre-execution review")
            self.actions.append(dict(config=action, plan=plan, review=review, receipt=None, seen={}))

    def read_ref(self, reference_, json_value=True):
        reference(reference_)
        record, raw = read_file(reference_["path"], 8 << 20, reference_["sha256"], True)
        previous = self.pins.get(record["path"])
        if previous:
            check_current_immutable(previous, record, "restart control artifact")
        self.pins[record["path"]] = record
        return record, strict_json(raw) if json_value else None

    def recheck(self):
        for old in list(self.pins.values()):
            require(Path(old["path"]).is_file(), "previously pinned restart artifact disappeared")
            current = read_file(old["path"], 8 << 20, old["sha256"])
            check_current_immutable(old, current, "restart control artifact")
            self.pins[current["path"]] = current

    @staticmethod
    def rows(document, field):
        rows = document["processes"]["nodes"] if field == "processes" else document["nodes"]
        require(isinstance(rows, list) and len(rows) == 4 and
                {integer(r["node"], 1, 4) for r in rows} == {1, 2, 3, 4}, "operation does not describe the same four nodes")
        return {integer(r["node"], 1, 4): r for r in rows}

    def read_receipt(self, action):
        if action["receipt"] is not None:
            return action["receipt"]
        spec, plan = action["config"], action["plan"]
        path = Path(spec["operationReceiptPath"])
        need(path.exists(), "planned restart receipt is not yet complete; PID change is not authorized by intent/starting")
        # The helper creates operation.json last with open('x'). A bounded read
        # can still race its write; partial bytes never authorize a transition.
        try:
            record, raw = read_file(path, 8 << 20, collect=True)
            receipt = strict_json(raw)
        except (OSError, Refusal, json.JSONDecodeError) as error:
            raise Unobserved("planned operation receipt is not yet a stable complete JSON file") from error
        require(receipt.get("schema") == "same-claim-runtime-context-operation-v1" and
                receipt.get("status") == "PASS" and receipt.get("operation") == "reopen" and
                receipt.get("contextKind") == "same-profile-reopen",
                "restart receipt is not an actual successful same-profile reopen")
        require(receipt["plan"] == spec["operationPlan"] and receipt["review"] == spec["operationReview"] and
                receipt["helper"] == spec["helper"] and receipt["predecessorContext"] == plan["context"],
                "operation receipt is not bound to its configured plan/helper/review/context")
        require(receipt["sourceProvenance"] == action["review"]["sourceProvenance"],
                "restart operation changed its reviewed source provenance")
        for field in ("helperClockWrites", "permitWrites", "helperSignatures", "helperSubmissions",
                      "blocksProduced", "databaseCopies"):
            require(type(receipt.get(field)) is int and receipt[field] == 0, "restart operation contains undeclared work: " + field)
        require(receipt.get("existingSourceBindingsRewritten") is False and receipt.get("files") == [] and
                receipt.get("authorizedAdditions") == {}, "restart changed existing source/configuration/key bindings")
        documents, refs = {}, {}
        for name in ("before", "after", "launch"):
            ref_ = receipt[name]
            require(Path(ref_["path"]) == path.parent / (name + ".json"), "operation child reference leaves its create-new directory")
            pin, documents[name] = self.read_ref(ref_)
            refs[name] = immutable_file_identity(pin)
        before, after, launch = documents["before"], documents["after"], documents["launch"]
        require(before["checkpoint"] == after["checkpoint"] and
                {k: before["checkpoint"][k] for k in ("block", "blue", "daa")} == plan["parent"],
                "restart did not preserve its actual planned native checkpoint")
        require(before["origin"] == after["origin"] and before["clockSha256"] == after["clockSha256"],
                "restart changed retained native clock/origin")
        require(before.get("permitAbsent") is True and after.get("permitAbsent") is True,
                "restart receipt did not preserve parked permit state")
        require(launch["sourceCommit"] == self.cfg["source"]["fullCommit"],
                "restart launcher belongs to another source commit")
        bp, ap = self.rows(before, "processes"), self.rows(after, "processes")
        bn, an = self.rows(before, "nodes"), self.rows(after, "nodes")
        for node in self.cfg["nodes"]:
            n = int(node["name"][4:])
            for r in (bp[n], ap[n]):
                require(r["mappedExecutable"] == node["binary"]["path"] and
                        r["binarySha256"] == node["binary"]["sha256"] and integer(r["port"]) == node["port"],
                        "operation process changes the pinned node binary/listener")
                require(isinstance(r["started"], str) and r["started"], "operation process start identity is missing")
            require(integer(bp[n]["pid"], 2) != integer(ap[n]["pid"], 2), "planned reopen did not restart this node")
            need(an[n].get("isSynced") is True, "planned reopen has no synchronized after-receipt for every node")
            require(bn[n].get("peerId") and an[n].get("peerId"), "operation before/after peer identity missing")
            for stage in (before, after):
                public = stage["protected"].get(node["custodyRoot"])
                require(isinstance(public, dict), "operation does not retain the configured custody root")
                for pin in node["configPins"]:
                    require(public.get(pin["name"], {}).get("sha256") == pin["sha256"],
                            "operation public configuration differs from observer pin")
        # Compare recorded metadata only. No private key file is opened here.
        for root, files in before["protected"].items():
            require(isinstance(files, dict) and root in after["protected"], "operation lost a protected root")
            for name, old in files.items():
                require(after["protected"][root].get(name) == old, "operation rewrote a protected existing file")
        self.pins[record["path"]] = record
        value = dict(record=immutable_file_identity(record), references=refs, before=before, after=after,
                     beforeProcesses=bp, afterProcesses=ap, beforeNodes=bn, afterNodes=an,
                     checkpoint=dict(plan["parent"]))
        action["receipt"] = value
        return value

    def authorize(self, node, previous, current, peer, journals):
        action = next((a for a in self.actions if len(a["seen"]) < 4), None)
        require(action is not None, "unplanned same-root process change; plannedRestarts is empty or exhausted")
        name, n = node["name"], int(node["name"][4:])
        require(name not in action["seen"], "a node restarted twice within one planned cohort action")
        receipt = self.read_receipt(action)
        for actual, recorded in ((previous, receipt["beforeProcesses"][n]), (current, receipt["afterProcesses"][n])):
            require(integer(actual["pid"]) == integer(recorded["pid"]) and actual["started"] == recorded["started"] and
                    integer(actual["parentPid"]) == integer(recorded["ppid"]) and
                    integer(actual["processGroup"]) == integer(recorded["pgid"]),
                    "observed process PID/start/parent/group differs from the actual operation receipt")
        require(peer == receipt["beforeNodes"][n]["peerId"], "restart before P2P UUID differs from observed identity")
        for (journal_node, filename), old in journals.items():
            if journal_node != name:
                continue
            for stage in ("before", "after"):
                row = receipt[stage]["protected"][node["custodyRoot"]].get(filename)
                require(row and row["sha256"] == old["sha256"] and integer(row["bytes"]) == old["bytes"],
                        "operation does not preserve a previously observed immutable public journal")
        authorization = dict(actionId=action["config"]["actionId"], plan=action["config"]["operationPlan"],
            review=action["config"]["operationReview"], helper=action["config"]["helper"],
            operationReceipt=receipt["record"], evidence=receipt["references"],
            expectedAfterPeer=receipt["afterNodes"][n]["peerId"], checkpoint=receipt["checkpoint"])
        action["seen"][name] = dict(before=previous, after=current)
        return authorization

    def require_complete(self):
        pending = [a["config"]["actionId"] for a in self.actions if len(a["seen"]) != 4]
        need(not pending, "planned restart was not actually observed on all four nodes: " + ",".join(pending))
        return [dict(actionId=a["config"]["actionId"], operationReceipt=a["receipt"]["record"],
                     observedNodes=sorted(a["seen"])) for a in self.actions]



class LocalProvenance:
    def __init__(self, cfg):
        self.cfg, self.processes, self.immutable = cfg, {}, {}
        self.job_provenance, self.binary_stats = {}, {}
        self.restarts, self.last_views, self.peers = {}, {}, {}
        self.restart_authority = RestartAuthority(cfg)

    def rpc_identity(self, node, info):
        name = node["name"]
        expected = self.peers.get(name, node["p2pId"])
        events = self.restarts.get(name, [])
        if events and events[-1].get("afterPeer") is None:
            authorization = events[-1].get("authorization")
            require(authorization is not None and info["p2pId"] == authorization["expectedAfterPeer"],
                    "restart P2P UUID differs from its exact root operation receipt")
            events[-1]["afterPeer"] = info["p2pId"]
        else:
            need(info["p2pId"] == expected, "peer identity changed before a planned process transition was authenticated")
        self.peers[name] = info["p2pId"]
        require(info["serverVersion"] == node["serverVersion"], "native server version changed")

    def native_view(self, node, view):
        name = node["name"]
        events = self.restarts.get(name, [])
        if events and events[-1].get("afterView") is None:
            before = events[-1].get("beforeView")
            need(before is not None, "same-root restart lacks a checked preceding native observation")
            require(integer(view["rateClockAbsoluteMs"]) >= integer(before["rateClockAbsoluteMs"]),
                    "native accepted clock regressed across restart")
            checkpoint = events[-1]["authorization"]["checkpoint"]
            require(integer(before["selectedBlue"]) <= integer(checkpoint["blue"]) <= integer(view["selectedBlue"]),
                    "operation receipt checkpoint is outside the actually observed restart endpoints")
            events[-1]["afterView"] = {k: view[k] for k in NATIVE_FIELDS}
        self.last_views[name] = {k: view[k] for k in NATIVE_FIELDS}

    def check(self, round_number, full=False):
        self.round_number = round_number
        cfg, output = self.cfg, {}
        self.restart_authority.recheck()
        for node in cfg["nodes"]:
            name = node["name"]
            identity = process_identity(node)
            if name in self.processes:
                previous = self.processes[name]
                for key in ("binary", "executableInode", "executableDevice", "databaseLock", "custody"):
                    require(identity[key] == previous[key], "same-root process restart changed immutable custody/DB/binary")
                if identity != previous:
                    authorization = self.restart_authority.authorize(node, previous, identity,
                        self.peers.get(name, node["p2pId"]), self.immutable)
                    events = self.restarts.setdefault(name, [])
                    require(len(events) < 16, "restart history exceeds explicit bound")
                    events.append(dict(beforeProcess=previous, afterProcess=identity,
                        beforeView=self.last_views.get(name), afterView=None,
                        beforePeer=self.peers.get(name, node["p2pId"]), afterPeer=None,
                        authorization=authorization, observedAt=now()))
            else:
                require(identity["pid"] == node["pid"], "initial listener PID differs from reviewed deployment")
            self.processes[name] = identity
            binary = Path(node["binary"]["path"])
            bs = binary.stat()
            stat_id = (bs.st_dev, bs.st_ino, bs.st_size, bs.st_mtime_ns)
            if name in self.binary_stats:
                require(stat_id == self.binary_stats[name], "binary changed during observation")
            self.binary_stats[name] = stat_id
            if full:
                read_file(binary, 2 << 30, node["binary"]["sha256"])
                ref = node["binary"]["receipt"]
                _, raw = read_file(ref["path"], 8 << 20, ref["sha256"], True)
                receipt = strict_json(raw)
                checks = (("commitPointer", cfg["source"]["fullCommit"]),
                          ("sha256Pointer", node["binary"]["sha256"]),
                          ("manifestSha256Pointer", cfg["source"]["inputManifest"]["sha256"]))
                for pointer, expected in checks:
                    require(json_pointer(receipt, node["binary"][pointer]) == expected,
                            "binary build receipt changes the exact full commit, binary or source overlay")
            root = Path(node["custodyRoot"])
            for pin in node["configPins"]:
                read_file(root / pin["name"], 16 << 20, pin["sha256"])
            if name != cfg["singleJobSource"]:
                require(not (root / "resident-job-template-v1.borsh").exists() and
                        not (root / "resident-job-template-v2.borsh").exists() and
                        not (root / "minimal-original-producer-v2.json").exists(),
                        "a second root gained Job or Original production configuration")
            entries = []
            with os.scandir(root) as iterator:
                for entry in iterator:
                    entries.append(entry.name)
                    require(len(entries) <= cfg["bounds"]["maxDirectoryEntries"], "custody enumeration bound exceeded")
            actual_settings = set(entries) & SETTINGS
            require(actual_settings == {p["name"] for p in node["configPins"]},
                    "usual worker configuration set differs from the explicit immutable pins")
            names = sorted(n for n in entries if IMMUTABLE_JOURNAL.fullmatch(n))
            require(len(names) <= cfg["bounds"]["maxJournalFiles"], "journal file bound exceeded")
            observed, added, total = {}, [], 0
            for filename in names:
                rec = read_file(root / filename, cfg["bounds"]["maxJournalFileBytes"])
                total += rec["bytes"]
                require(total <= 512 << 20, "public journal observation exceeds 512 MiB per node")
                key = (name, filename)
                old = self.immutable.get(key)
                current = current_journal_record(old, rec, round_number)
                self.immutable[key] = current
                if old is None:
                    added.append(dict(current, name=filename))
                observed[filename] = current
            for old_node, filename in self.immutable:
                if old_node == name:
                    require(filename in observed, "observed immutable journal disappeared: " + filename)
            if name == cfg["singleJobSource"]:
                for filename in names:
                    match = JOB_NAME.fullmatch(filename)
                    if not match:
                        continue
                    template, number = match.groups()
                    ordinal = integer(number)
                    intent_name = filename[:-6] + "intent"
                    require(intent_name in observed, "signed resident Job lacks immutable intent")
                    row = dict(journalId=filename[:-7], templateId=template, ordinal=ordinal,
                               node=name, signedSha256=observed[filename]["sha256"],
                               intentSha256=observed[intent_name]["sha256"],
                               signedDevice=observed[filename]["device"], signedInode=observed[filename]["inode"],
                               intentDevice=observed[intent_name]["device"], intentInode=observed[intent_name]["inode"],
                               firstSeenRound=observed[filename]["firstSeenRound"],
                               signedFile=str(root / filename), intentFile=str(root / intent_name))
                    old = self.job_provenance.get(row["journalId"])
                    require(old is None or old == row, "resident journal identity changed")
                    self.job_provenance[row["journalId"]] = row
            output[name] = dict(identity=identity, newlyObservedJournals=added,
                                preservedJournalCount=len(observed), publicJournalBytes=total,
                                currentImmutableJournals={filename: {
                                    k: record[k] for k in ("device", "inode", "bytes", "sha256", "firstSeenRound", "lastSeenRound")}
                                    for filename, record in observed.items()},
                                restarts=self.restarts.get(name, []), journalContentsDecoded=False)
        return output

    def require_restart_complete(self):
        return self.restart_authority.require_complete()

def checked_view(response, kind, tip, cfg):
    require(isinstance(response, dict) and response.get("available") is True,
            "required native observation RPC schema is not available")
    raw = response.get("viewJson")
    require(isinstance(raw, str) and len(raw.encode()) <= 512 << 10, "bounded native viewJson missing")
    value = strict_json(raw)
    income = kind == "resident-service-income-v2"
    version = 2 if income else 1
    require(isinstance(value, dict) and type(value.get("version")) is int and value["version"] == version
            and value.get("kind") == kind, "required minimal-resident native view schema is missing or different")
    if income:
        require(len(raw.encode()) <= 128 << 10 and value.get("spendingAuthorized") is False
                and "walletReview" not in value and value.get("network", "devnet-1") == "devnet-1",
                "expected read-only Devnet service income")
        require(isinstance(value.get("virtualGeneration"), str), "missing native payment generation")
        integer(value["virtualGeneration"])
    require(value.get("readOnly") is True, "unexpected observation capability")
    require(value.get("selectedBlock") == tip, "native view belongs to another selected block")
    for field in ("selectedBlock", "nativePostStateRoot"):
        hash64(value[field])
    for field in ("selectedDaa", "selectedBlue", "importEpoch", "acceptedTimestampMs",
                  "rateClockElapsedMs", "rateClockAbsoluteMs"):
        integer(value[field])
    require(integer(response["nowDaa"]) == integer(value["selectedDaa"]), "outer and native clock disagree")
    net = cfg["network"]
    checks = (("genesis", net["genesis"]), ("consensusParamsId", net["params"]),
              ("consensusScheduleId", net["schedule"]), ("configuredMinimalActivation", net["minimalActivation"]),
              ("nativeMinimalActivation", net["minimalActivation"]))
    for field, expected in checks:
        require(value.get(field) == expected, "native view lacks the exact active profile: " + field)
    require(type(value.get("found")) is bool and response.get("found") == value["found"],
            "outer and native found flags disagree")
    require((isinstance(value.get("state"), dict)) == value["found"], "native receipt presence is ambiguous")
    return value

def common_view(views):
    require(len(views) == 4, "native acceptance requires four node responses")
    compatible_views(views)
    # This helper is for discovery only. Success compares semantic receipts and
    # a covering common accepted checkpoint, not four simultaneous live heads.
    first = min(views, key=lambda v: integer(v["selectedBlue"]))
    need(all(v["found"] for v in views), "native subject has not appeared on all four nodes")
    return first

def compatible_views(views):
    by_block = {}
    identity = None
    fields = ("genesis", "consensusParamsId", "consensusScheduleId",
              "configuredMinimalActivation", "nativeMinimalActivation")
    for view in views:
        current = {k: view[k] for k in fields}
        require(identity is None or identity == current, "native receipt views belong to different networks/profiles")
        identity = current
        point = {k: view[k] for k in NATIVE_FIELDS}
        previous = by_block.get(view["selectedBlock"])
        require(previous is None or previous == point, "same selected block has conflicting checked native roots/clocks")
        by_block[view["selectedBlock"]] = point

def same_receipts(values, why):
    require(values and all(value == values[0] for value in values[1:]), why)
    return values[0]

def role_identity(role):
    require(isinstance(role, dict), "native ROLE/key authorization is not available")
    for key in ("assignment", "authority", "activatedAt"):
        hash64(role[key])
    integer(role["epoch"])
    keys, blocks = role["operationalKeyIds"], role["keyAcceptanceBlocks"]
    commitments = role["operationalKeyCommitments"]
    require(isinstance(commitments, list) and len(commitments) == 4 and len(set(commitments)) == 4,
            "native ROLE view lacks four purpose-specific lease key commitments")
    require(isinstance(keys, list) and len(keys) == 4 and len(set(keys)) == 4,
            "ROLE requires four distinct authenticated operational keys")
    require(isinstance(blocks, list) and len(blocks) == 4, "ROLE key acceptance receipts missing")
    for value in keys + blocks + commitments:
        hash64(value)
    return {k: role[k] for k in ("epoch", "assignment", "authority", "activatedAt",
                                "operationalKeyIds", "operationalKeyCommitments", "keyAcceptanceBlocks", "capacityPolicy")}

def validate_handover(old, new, handover):
    old, new = role_identity(old), role_identity(new)
    require(integer(new["epoch"]) == integer(old["epoch"]) + 1, "unobserved or nonconsecutive ROLE generation")
    require(new["assignment"] != old["assignment"] and new["authority"] != old["authority"],
            "successor reused predecessor assignment or authority")
    require(isinstance(handover, dict), "native successor handover is missing")
    require(role_identity(handover["predecessor"]) == old, "handover predecessor differs from observed ROLE")
    require(handover["assignment"] == new["assignment"] and integer(handover["epoch"]) == integer(new["epoch"]),
            "handover changed successor identity")
    edge = handover["nativeSuccessorEdge"]
    require(isinstance(edge, list) and len(edge) == 3 and edge[:2] == [new["assignment"], new["authority"]],
            "native authority successor edge is absent")
    for value in [handover["round"], handover["block"], handover["parent"], handover["sourceRound"], edge[2]]:
        hash64(value)
    require(handover["block"] == new["activatedAt"], "ROLE activation and handover receipts differ")
    return dict(predecessor=old, successor=new, handover=handover)


def need(condition, why):
    if not condition:
        raise Unobserved(why)

def weight(value):
    hash64(value)
    result = int.from_bytes(bytes.fromhex(value), "little")
    require(result > 0, "certified Work must have positive native weight")
    return result

def lease_identity(lease):
    require(isinstance(lease, dict), "native lease missing")
    for key in ("id", "profile", "sourceAnchor", "roleAssignment", "acceptedBlock",
                "fundingIntent", "capacityReservation"):
        hash64(lease[key])
    first, end = integer(lease["firstSequence"]), integer(lease["endSequenceExclusive"])
    require(first < end and integer(lease["cycleMs"]) == 600000, "lease changes finite extent or 600-second start cycle")
    require(len(lease["operationalKeys"]) == 4 and len(set(lease["operationalKeys"])) == 4,
            "native lease has no four-key authority")
    for key in lease["operationalKeys"]:
        hash64(key)
    return {k: lease[k] for k in ("id", "profile", "sourceAnchor", "roleAssignment", "roleEpoch",
            "firstSequence", "endSequenceExclusive", "acceptedBlock", "acceptedDaa", "acceptedClockMs",
            "coverageUntilMs", "operationalKeys", "fundingIntent", "capacityReservation",
            "maxJobsPerCycle", "originMs", "cycleMs")}

def checked_claim(body, expected, absolute_clock):
    require(isinstance(body, dict) and body.get("claim") == expected, "Claim view owner differs")
    require(body.get("failedReview") is None and body.get("workFaultId") is None,
            "failed review or work fault cannot establish a successful Claim")
    need(body.get("ownerWorkAdmissionPending") is False, "owner Work facts have not been admitted")
    offer, lease, original = body["offer"], body["lease"], body["original"]
    lease_identity(lease)
    require(offer["version"] == 2 and offer["minimalReview"] is True, "legacy offer cannot satisfy minimal acceptance")
    require(offer["lease"] == lease["id"] and offer["profile"] == lease["profile"],
            "Claim offer belongs to another lease/profile")
    seq = integer(offer["sequence"])
    require(integer(lease["firstSequence"]) <= seq < integer(lease["endSequenceExclusive"]),
            "Claim cycle leaves the native lease")
    phase = offer["phase"]
    require(phase["kind"] == "exec-bound" and phase["close"] == original["executionAnchor"] and
            integer(phase["slot"]) == integer(original["execSlot"]) and
            phase["reservation"] == original["reservation"],
            "Claim lost its exact accepted EXEC slot or reward reservation")
    need(body.get("ownerWorkAdmissionPending") is False, "owner Work facts have not been admitted")
    need(body.get("candidateSet") is not None, "native review candidates not yet frozen")
    candidate_set = body["candidateSet"]["id"]
    hash64(candidate_set)
    need(body.get("dualApproval") is not None, "independent native replay approvals pending")
    approval = body["dualApproval"]
    require(approval["work"] == original["work"], "dual replay approval changes Original Work")
    require(len(approval["operators"]) == 3 and approval["operators"][0] == original["minerOperator"],
            "dual approval must bind producer, G14 and GateC operators in native order")
    require(len(approval["allocations"]) == len(approval["approvalIds"]) == 2,
            "dual approval does not contain exactly two native replay receipts")
    rows = body.get("reviews")
    require(isinstance(rows, list) and len(rows) == 2 and {r["role"] for r in rows} == {"G14", "GateC"},
            "exact independent G14 and GateC native views required")
    rows = sorted(rows, key=lambda r: {"G14": 0, "GateC": 1}[r["role"]])
    operators, groups, rounds, certificates = [], [], [], []
    for i, row in enumerate(rows):
        need(row.get("acceptedReplayRowPresent") is True and row.get("allocation") is not None and
             row.get("randomness") is not None and row.get("selectedReviewer") is not None,
             "selected independent replay has not been natively accepted")
        allocation, random, reviewer = row["allocation"], row["randomness"], row["selectedReviewer"]
        require(random["role"] == row["role"] and random["candidateSet"] == candidate_set and
                allocation["candidateSet"] == candidate_set and allocation["randomness"] == random,
                "replay randomness changes role or fixed candidate set")
        require(allocation["id"] == approval["allocations"][i] and
                reviewer["operator"] == approval["operators"][i + 1] and
                reviewer["panel"] == allocation["selectedCandidate"],
                "dual approval differs from actual allocated reviewer")
        for field in ("round", "certificate", "commitment"):
            hash64(random[field])
        operators.append(hash64(reviewer["operator"]))
        groups.append(hash64(reviewer["controlGroup"]))
        rounds.append(random["round"]); certificates.append(random["certificate"])
    require(len(set(operators)) == len(set(groups)) == len(set(rounds)) == len(set(certificates)) == 2,
            "review seats reuse an operator, control group or independent randomness")
    require(original["minerOperator"] not in operators, "producer is counted as its own reviewer")
    need(body.get("publicWindow") is not None, "authenticated supply/public window pending")
    window = body["publicWindow"]
    require(window["claim"] == expected and window["originalBlock"] == original["block"] and
            window["approval"] == approval["id"], "public window changes its Original or approval")
    hash64(window["supply"])
    opened, closed = integer(window["openedMs"]), integer(window["closedMs"])
    require(closed - opened == 21600000, "native public-refutation window is not six hours")
    need(absolute_clock >= closed, "original six-hour public window is still open")
    terminal = body.get("courtTerminal")
    need(terminal is not None, "Court terminal receipt pending")
    require(terminal["version"] == 2 and terminal["claim"] == expected and terminal["profile"] == lease["profile"],
            "Court terminal owner/profile differs")
    need(terminal["kind"] == "ClosedVerified", "Court is not verified closed")
    require(integer(terminal["closedMs"]) >= closed, "Court terminal predates the public window")
    pins = body.get("payloadPins")
    need(isinstance(pins, dict), "native payload/Court pins unavailable")
    exact_keys(pins, PINS, "native payload pin schema differs")
    need(all(value is False for value in pins.values()), "timely Court or supply obligations remain")
    final = body.get("nativeFinal")
    cert = body.get("ownCertification")
    need(final is not None and cert is not None, "native Final or Court-confirmed Work pending")
    require(final["claim"] == cert["original"] == expected and final["work"] == original["work"] and
            cert["executionAnchor"] == original["executionAnchor"] and cert["originalBlock"] == original["block"],
            "native certified Work owner differs")
    need(offer.get("originalFeePaid") is not None, "Original fee receipt pending")
    hash64(offer["originalFeePaid"])
    for field in ("attempt", "selection", "certificate", "originalBlock", "acceptedBlock"):
        hash64(cert[field])
    need(body.get("feeFinalization") is not None, "actual native review fee finalization pending")
    fee = body["feeFinalization"]
    require(fee["offer"] == offer["id"] and fee["lease"] == lease["id"], "fee finalization changes offer or lease")
    hash64(fee["id"]); hash64(fee["point"]["block"])
    weight(cert["weightLittleEndianHex"])
    return body

def offer_identity(offer):
    # Post-acceptance payment/release fields can advance independently of a read.
    require("signingMessageBytes" in offer and "signingMessageSha256" in offer,
            "required native Job signing-message fingerprint schema is missing")
    integer(offer["signingMessageBytes"], 1, 1 << 20)
    hash32(offer["signingMessageSha256"])
    return {key: offer[key] for key in ("id", "version", "lease", "sequence", "profile",
        "sourceAnchor", "job", "model", "class", "ownerKeyId", "minimalReview", "accepted",
        "acceptedClockMs", "rewardReservation", "reservedRewardSompi", "feePayer", "phase",
        "signingMessageBytes", "signingMessageSha256")}

def certification_identity(cert, work):
    return dict(work=work, **{k: cert[k] for k in ("original", "originalBlock", "acceptedBlock",
        "attempt", "selection", "certificate", "executionAnchor", "weightLittleEndianHex")})

def claim_identity(body):
    # Only accepted identities and immutable proof data; no Court current-clock
    # rendering, moving payload pins or unrelated later settlement is compared.
    return dict(claim=body["claim"], offer=offer_identity(body["offer"]), lease=lease_identity(body["lease"]),
        original=body["original"], candidateSet=body["candidateSet"], reviews=body["reviews"],
        dualApproval=body["dualApproval"], publicWindow=body["publicWindow"],
        courtTerminal=body["courtTerminal"], nativeFinal=body["nativeFinal"],
        feeFinalization=body["feeFinalization"],
        ownCertification=certification_identity(body["ownCertification"], body["original"]["work"]))

def checked_cycle(cycle, claim):
    require(isinstance(cycle, dict), "native successor cycle missing")
    offer, lease, original = claim["offer"], claim["lease"], claim["original"]
    require(lease_identity(cycle["lease"]) == lease_identity(lease) and
            integer(cycle["sequence"]) == integer(offer["sequence"]), "successor cycle owner differs")
    require(cycle["offersComplete"] is True and isinstance(cycle["offers"], list), "cycle offer enumeration is incomplete")
    matches = [r for r in cycle["offers"] if r["id"] == offer["id"]]
    require(len(matches) == 1 and offer_identity(matches[0]) == offer_identity(offer),
            "Claim differs from the actual accepted cycle offer")
    need(cycle.get("queue") is not None and cycle.get("preparation") is not None and
         cycle.get("ready") is not None and cycle.get("exec") is not None,
         "successor queue, native preparation, Ready or EXEC is pending")
    queue, ready, execution = cycle["queue"], cycle["ready"], cycle["exec"]
    require(offer["id"] in queue["offers"], "successor frozen queue excludes its accepted Job")
    require(execution["accepted"]["block"] == original["executionAnchor"] and execution["ready"] == ready["id"],
            "Original does not use this cycle's actual EXEC/Ready")
    slots = [s for s in execution["slots"] if integer(s["slot"]) == integer(original["execSlot"])]
    require(len(slots) == 1 and slots[0]["offer"] == offer["id"] and slots[0]["claim"] == claim["claim"],
            "actual EXEC slot does not contain the successor Original")
    certificates = cycle["certificates"]
    require(isinstance(certificates, list) and len(certificates) <= 2, "cycle certificate extent differs")
    purposes = [integer(c["purposeIndex"], 0, 1) for c in certificates]
    require(len(set(purposes)) == len(purposes), "EXEC/PANEL purpose certificate repeated")
    by_purpose = {integer(c["purposeIndex"]): c for c in certificates}
    need(0 in by_purpose, "native EXEC release certificate pending")
    require(by_purpose[0]["round"] == execution["round"] and by_purpose[0]["freeze"] == execution["freeze"],
            "EXEC does not use its native randomness certificate")
    ready_rounds = ready["rounds"]
    require(len(ready_rounds) == 2 and len({r["round"] for r in ready_rounds}) == 2 and
            execution["round"] in {r["round"] for r in ready_rounds}, "Ready does not bind independent EXEC/PANEL preparation")
    for c in certificates:
        require(c["round"] in {r["round"] for r in ready_rounds}, "cycle certificate leaves its actual Ready rounds")
    require(by_purpose[0]["close"] == execution["accepted"]["block"] and
            integer(by_purpose[0]["accepted"]["blue"]) > integer(execution["accepted"]["blue"]),
            "native EXEC release certificate must follow its exact accepted close")
    for c in certificates:
        for field in ("round", "close", "freeze", "parent", "releaseRoot"):
            hash64(c[field])
    return cycle

def cycle_identity(cycle, claim):
    execution = {k: v for k, v in cycle["exec"].items() if k != "slots"}
    execution["subjectSlot"] = next(s for s in cycle["exec"]["slots"] if s.get("claim") == claim["claim"])
    return dict(lease=lease_identity(cycle["lease"]), sequence=cycle["sequence"], cycle=cycle["cycle"],
        queue=cycle["queue"], ready=cycle["ready"], execution=execution,
        execCertificate=next(c for c in cycle["certificates"] if integer(c["purposeIndex"]) == 0))

def evaluate_pair(baseline, transitions, views, origin_id, successor_id, provenance, cfg):
    # Each view is internally checked by its native owner. Moving live heads
    # are allowed; immutable joins and a selected checkpoint prove agreement.
    state_view, origin_view, successor_view, cycle_view = views
    compatible_views(views)
    need(all(v["found"] for v in views), "native acceptance subject is not yet present")
    need(len(transitions) >= cfg["acceptance"]["minimumGenerationTransitions"], "observed successor generation pending")
    origin = checked_claim(origin_view["state"], origin_id, integer(origin_view["rateClockAbsoluteMs"]))
    successor = checked_claim(successor_view["state"], successor_id, integer(successor_view["rateClockAbsoluteMs"]))
    require(origin_id != successor_id and origin["original"]["work"] != successor["original"]["work"],
            "the original cannot confirm itself")
    origin_epoch, successor_epoch = integer(origin["lease"]["roleEpoch"]), integer(successor["lease"]["roleEpoch"])
    need(successor_epoch >= integer(baseline["role"]["epoch"]) + cfg["acceptance"]["minimumGenerationTransitions"] and successor_epoch > origin_epoch,
         "confirmation Work did not cross to an observed successor ROLE")
    transition = next((t for t in transitions if integer(t["successor"]["epoch"]) == successor_epoch), None)
    need(transition is not None, "successor authority/key handover was not observed")
    role = transition["successor"]
    lease = successor["lease"]
    require(lease["roleAssignment"] == role["assignment"] and lease["operationalKeys"] == role["operationalKeyCommitments"],
            "successor lease differs from authenticated ROLE assignment or keys")
    require(integer(lease["acceptedDaa"]) >= integer(baseline["daa"]) and lease["id"] not in baseline["leases"],
            "successor reused a lease that predates observation")
    offer = successor["offer"]
    require(integer(offer["accepted"]["blue"]) > integer(baseline["blue"]),
            "successor Job was already accepted before observation")
    require(integer(successor["original"]["accepted"]["blue"]) > integer(origin["original"]["accepted"]["blue"]),
            "confirmation Original is not later than its source Original")
    cycle = checked_cycle(cycle_view["state"], successor)
    journal = provenance.get(offer["id"])
    need(journal is not None, "successor Job has no native-codec matched usual resident signed journal")
    require(journal["node"] == cfg["singleJobSource"] and journal["firstSeenRound"] > 0,
            "successor Job is pre-existing or belongs to another source process")
    require(journal["nativeOffer"] == offer["id"] and journal["signingMessageSha256"] == offer["signingMessageSha256"] and
            integer(journal["signingMessageBytes"]) == integer(offer["signingMessageBytes"]),
            "worker public packet bytes do not bind this exact native offer")
    proof = origin.get("retainedSourceConfirmation")
    issuance = origin.get("actualIssuance")
    need(proof is not None and issuance is not None, "original source has not retained native successor confirmation")
    require(proof["version"] == 1 and proof["complete"] is True and proof["claim"] == origin_id and
            proof.get("monetaryConsumptionChecked") is True,
            "confirmation proof is absent, partial or belongs to another Claim")
    require(integer(issuance["quote"]["issued_sompi"], 1) > 0, "zero issuance cannot substitute for positive confirmation")
    own, final = origin["ownCertification"], origin["nativeFinal"]
    require(proof["ownWork"] == origin["original"]["work"] == issuance["work"] and
            proof["ownCertificate"] == own["certificate"] and proof["finalId"] == final["id"] and
            proof["finalBlock"] == final["block"] and proof["finalSubject"] == final["subject"] and
            proof["selectedParent"] == issuance["source"], "confirmation proof changes original Final/Work/source")
    confirmations = proof["confirmations"]
    require(isinstance(confirmations, list) and 1 <= len(confirmations) <= 64 and
            integer(proof["count"]) == len(confirmations), "confirmation proof extent differs")
    require(len({r["work"] for r in confirmations}) == len(confirmations) and
            len({r["attempt"] for r in confirmations}) == len(confirmations), "confirmation repeats a Work or Attempt")
    require(all(r["work"] != proof["ownWork"] for r in confirmations), "confirmation counted source Work")
    for row in confirmations:
        for field in ("originalBlock", "acceptedBlock", "executionAnchor"):
            need(row.get(field) is not None, "retained confirming Work lacks an actual acceptance point")
            hash64(row[field])
        need(row.get("acceptedDaa") is not None, "retained confirming Work has no dated native receipt")
        integer(row["acceptedDaa"])
    total = sum(weight(r["weightLittleEndianHex"]) for r in confirmations)
    require(total < 2**512 and total == weight(proof["totalWorkLittleEndianHex"]) and
            integer(proof["depth"]) == len({r["executionAnchor"] for r in confirmations}),
            "confirmation weight or distinct EXEC depth differs")
    selected = [r for r in confirmations if r["work"] == successor["original"]["work"]]
    require(len(selected) == 1, "original proof does not actually count the successor Work")
    expected = certification_identity(successor["ownCertification"], successor["original"]["work"])
    require(certification_identity(selected[0], selected[0]["work"]) == expected,
            "retained confirmation differs from successor's native certification")
    require(integer(selected[0]["acceptedDaa"]) <= integer(proof["issuanceDaa"]) <= integer(origin_view["selectedDaa"]),
            "confirmation issuance or Work acceptance is in the future")
    return dict(originClaim=origin_id, successorClaim=successor_id, successorEpoch=successor_epoch,
                successorLease=lease["id"], successorOffer=offer["id"], successorCycle=cycle["cycle"],
                sourceWork=proof["ownWork"], confirmingWork=selected[0]["work"],
                confirmingCertificate=selected[0]["certificate"], confirmationDepth=proof["depth"],
                totalWorkLittleEndianHex=proof["totalWorkLittleEndianHex"], issuanceBlock=issuance["block"],
                workerProvenance=journal,
                immutableProof=dict(origin=claim_identity(origin), successor=claim_identity(successor),
                                    cycle=cycle_identity(cycle, successor),
                                    issuance=issuance, sourceConfirmation=proof))


class RpcRound:
    """Bounded independently checked reads; never asks the chain to stop."""
    def __init__(self, cfg, rpc_class, local=None, deadline=None):
        self.cfg, self.rpc_class, self.local = cfg, rpc_class, local
        self.clients, self.calls, self.nodes = [], 0, []
        self.states, self.last_views, self.start_epochs = [], {}, {}
        self.deadline = deadline

    def __enter__(self):
        try:
            for node in self.cfg["nodes"]:
                client = self.rpc_class.__new__(self.rpc_class)
                try:
                    self.rpc_class.__init__(client, node)
                except BaseException:
                    sock = getattr(client, "sock", None)
                    if sock is not None:
                        sock.close()
                    raise
                self.clients.append(client)
            for node, client in zip(self.cfg["nodes"], self.clients):
                info, status = self.identity(node, client)
                self.start_epochs[node["name"]] = integer(status["importSessionEpoch"])
                self.nodes.append(dict(name=node["name"], info=info, status=status))
            self.states = self.view_many("minimal-resident-state-v1")
            return self
        except BaseException:
            self.close()
            raise

    def close(self):
        for client in self.clients:
            client.close()
        self.clients = []

    def __exit__(self, *unused):
        self.close()

    def call(self, client, method, params=None):
        need(self.deadline is None or time.monotonic() < self.deadline, "observation duration ended")
        need(self.calls < self.cfg["bounds"]["maxRoundCalls"], "bounded read-only RPC round budget exhausted")
        require(method in READ_METHODS, "non-read-only RPC refused")
        self.calls += 1
        return client.call(method, params)

    def identity(self, node, client):
        info = self.call(client, "getInfo")
        if self.local:
            self.local.rpc_identity(node, info)
        else:
            require(info["p2pId"] == node["p2pId"] and info["serverVersion"] == node["serverVersion"],
                    "live node identity/version differs from reviewed deployment")
        need(info.get("isSynced") is True, "getInfo.isSynced is false; no clock-based exception is inferred")
        return info, self.status(client)

    def status(self, client):
        status = self.call(client, "getPalwNodeStatus")
        net = self.cfg["network"]
        require(status["genesisHash"] == net["genesis"] and status["consensusParamsId"] == net["params"] and
                status["consensusScheduleId"] == net["schedule"], "live native network/params/schedule changed")
        need(status.get("importSessionAvailable") is True and status.get("pruningImportStable") is True and
             status.get("importSessionPhase") in ("legacy-stable", "idle"),
             "native import owner is not stable and idle")
        integer(status["importSessionEpoch"])
        return status

    def view_one(self, node, client, kind, suffix):
        errors = []
        for _ in range(self.cfg["bounds"]["retries"]):
            try:
                _, before = self.identity(node, client)
                dag = self.call(client, "getBlockDagInfo")
                require(dag["network"] == self.cfg["network"]["name"], "selected DAG belongs to another network")
                tip = hash64(dag["sink"])
                response = self.call(client, "getPalwFenceSchedule", {"view": kind, "key": tip + suffix})
                value = checked_view(response, kind, tip, self.cfg)
                after = self.status(client)
                epoch = integer(before["importSessionEpoch"])
                need(integer(value["importEpoch"]) == epoch == integer(after["importSessionEpoch"]),
                     "native import owner changed around one view")
                need(epoch == self.start_epochs[node["name"]], "native import generation changed during round")
                self.last_views[node["name"]] = value
                if self.local:
                    self.local.native_view(node, value)
                return value
            except (Unobserved, TimeoutError, OSError) as error:
                errors.append(str(error)[:512])
        raise Unobserved("; ".join(errors)[-1536:])

    def view_many(self, kind, suffix=""):
        result = [self.view_one(n, c, kind, suffix) for n, c in zip(self.cfg["nodes"], self.clients)]
        compatible_views(result)
        return result

    def claim(self, claim):
        return self.view_many("minimal-resident-claim-v1", "/" + hash64(claim))

    def cycle(self, lease, sequence):
        return self.view_many("minimal-resident-cycle-v1", "/" + hash64(lease) + "/" + str(integer(sequence)))

    def selected_one(self, client, block):
        block = hash64(block)
        value = self.call(client, "getBlock", {"hash": block, "includeTransactions": False})["block"]
        verbose, header = value["verboseData"], value["header"]
        need(verbose.get("isChainBlock") is True, "proof event is absent from an actual selected ancestry")
        require(verbose.get("isHeaderOnly") is False and header["hash"] == verbose["hash"] == block,
                "proof event is not the actual full accepted block")
        return dict(header=header, selectedParent=hash64(verbose["selectedParentHash"]))

    def selected_blocks(self, blocks):
        require(len(blocks) <= 96, "native witness set exceeds the explicit 96-block bound")
        result = {}
        for block in sorted(blocks):
            values = [self.selected_one(c, block) for c in self.clients]
            result[block] = same_receipts(values, "four nodes disagree on an accepted proof-event header")
        return result

    def openings(self, block, expected_inner):
        entries = []
        for client in self.clients:
            response = self.call(client, "getPalwForkChoiceOpening",
                                 {"blockHashes": [hash64(block)], "registryBonds": []})
            rows = response.get("entries", [])
            need(response.get("available") is True and len(rows) == 1 and rows[0].get("available") is True,
                 "common accepted native post-state opening unavailable")
            row = rows[0]
            require(row["blockHash"] == block and row["header"]["hash"] == block,
                    "opening changes exact accepted block owner")
            require(row["innerRoot"] == expected_inner,
                    "native inner root differs from checked post-state/source confirmation")
            hash64(row["committedRoot"])
            entries.append(row)
        same_receipts(entries, "four nodes disagree on the common accepted native opening")
        return entries

    def accepted_packet(self, offer, journal):
        # Full signed public packet equality, without decoding any Borsh field.
        result = []
        for client in self.clients:
            block = self.call(client, "getBlock",
                {"hash": offer["accepted"]["block"], "includeTransactions": True})["block"]
            require(block["header"]["hash"] == offer["accepted"]["block"], "Job carrier owner block changed")
            need(block["verboseData"].get("isChainBlock") is True and
                 block["verboseData"].get("isHeaderOnly") is False, "actual Job carrier no longer selected")
            matches = []
            for tx in block["transactions"]:
                payload = tx["payload"]
                require(isinstance(payload, str) and len(payload) <= 2 * self.cfg["bounds"]["maxFrameBytes"] and
                        re.fullmatch(r"(?:[0-9a-fA-F]{2})*", payload) is not None,
                        "actual transaction payload is not bounded RPC hex bytes")
                raw = bytes.fromhex(payload)
                if len(raw) == journal["signedPacketBytes"] and hashlib.sha256(raw).hexdigest() == journal["signedSha256"]:
                    require(hashlib.sha256(raw[:journal["signingMessageBytes"]]).hexdigest() ==
                            offer["signingMessageSha256"], "accepted signed packet changes native offer message")
                    matches.append(dict(payloadSha256=journal["signedSha256"], bytes=len(raw)))
            require(len(matches) == 1, "signed worker journal is not uniquely present in actual accepted Job block")
            result.append(dict(block=offer["accepted"]["block"], **matches[0]))
        same_receipts(result, "four nodes disagree on the actual signed Job carrier payload")
        return result

    def finish(self):
        for node, client, observed in zip(self.cfg["nodes"], self.clients, self.nodes):
            info, status = self.identity(node, client)
            need(integer(status["importSessionEpoch"]) == self.start_epochs[node["name"]],
                 "native import generation changed around observation")
            observed["afterInfo"], observed["afterStatus"] = info, status
            # Moving heads are recorded honestly; equality is neither required
            # nor obtained by suspending, retiming or driving any worker.
            observed["afterDag"] = self.call(client, "getBlockDagInfo")
        return dict(stateViews=self.states, lastCheckedViews=self.last_views, nodes=self.nodes, rpcCalls=self.calls)



class Discovery:
    def __init__(self, cfg):
        self.cfg, self.baseline, self.last_role = cfg, None, None
        self.transitions, self.leases, self.cycles, self.claims = [], {}, {}, {}
        self.cycle_queue, self.claim_queue = deque(), deque()
        self.known_cycles, self.known_claims = set(), set()
        self.role_history = {}
        if cfg["acceptance"]["originClaim"]:
            self.add_claim(cfg["acceptance"]["originClaim"])

    def add_claim(self, claim):
        hash64(claim)
        if claim not in self.known_claims:
            require(len(self.known_claims) < self.cfg["bounds"]["maxTrackedClaims"], "Claim discovery bound reached")
            self.known_claims.add(claim)
            self.claim_queue.append(claim)

    def ingest_states(self, views):
        require(len(views) == 4, "ROLE observation requires the same four native owners")
        compatible_views(views)
        for node, view in zip(self.cfg["nodes"], views):
            need(view["found"], "native resident state has not appeared on every node")
            body = view["state"]
            require(body["activeLeasesComplete"] is True and body["historicalLeasesEnumerated"] is False,
                    "native active lease enumeration is incomplete")
            role = role_identity(body["currentRole"])
            history = self.role_history.setdefault(node["name"], {})
            previous = history.get(role["assignment"])
            if previous:
                require(role_identity(previous["state"]["currentRole"]) == role,
                        "immutable ROLE/key identity changed on a native owner")
            history[role["assignment"]] = view
            require(len(history) <= 64, "per-node ROLE observation history exceeds bound")
        if self.baseline is None:
            roles = [role_identity(v["state"]["currentRole"]) for v in views]
            need(all(r == roles[0] for r in roles[1:]), "initial four-node ROLE generation has not converged")
            newest = max(views, key=lambda v: integer(v["selectedBlue"]))
            self.ingest_state(newest)
            self.baseline["leases"] = sorted({l["id"] for v in views for l in v["state"]["activeLeases"]})
            self.baseline["fourObservedPoints"] = [
                dict(node=n["name"], **{k: v[k] for k in NATIVE_FIELDS})
                for n, v in zip(self.cfg["nodes"], views)]
        names = [n["name"] for n in self.cfg["nodes"]]
        common = set.intersection(*(set(self.role_history[n]) for n in names))
        candidates = sorted(common, key=lambda a: integer(self.role_history[names[0]][a]["state"]["currentRole"]["epoch"]))
        for assignment in candidates:
            documents = [self.role_history[n][assignment] for n in names]
            roles = [role_identity(v["state"]["currentRole"]) for v in documents]
            role = same_receipts(roles, "four native owners disagree on an accepted ROLE/key identity")
            if integer(role["epoch"]) <= integer(self.last_role["epoch"]):
                continue
            handovers = [v["state"]["currentHandover"] for v in documents]
            same_receipts(handovers, "four native owners disagree on actual ROLE successor edge")
            selected = max(documents, key=lambda v: integer(v["selectedBlue"]))
            self.ingest_state(selected)
        # Any current native view may nominate lease/cycle IDs. A nomination
        # cannot produce success: every accepted subject is re-read on all four.
        for view in views:
            for lease in view["state"]["activeLeases"]:
                identity = lease_identity(lease)
                prior = self.leases.get(lease["id"])
                require(prior is None or prior == identity, "native lease changed immutable accepted terms")
                if prior is None:
                    require(len(self.leases) < self.cfg["bounds"]["maxTrackedLeases"], "lease discovery bound reached")
                    self.leases[lease["id"]] = identity
        newest = max(views, key=lambda v: integer(v["rateClockAbsoluteMs"]))
        synthetic = dict(newest, state=dict(newest["state"], currentRole=self.last_role, currentHandover=None,
                                           activeLeases=list(self.leases.values())))
        self.ingest_state(synthetic)

    def ingest_state(self, view):
        require(view["found"] is True, "required native state view not found")
        state = view["state"]
        require(state["activeLeasesComplete"] is True and state["historicalLeasesEnumerated"] is False,
                "active lease enumeration schema is incomplete")
        role = role_identity(state["currentRole"])
        if self.baseline is None:
            self.baseline = dict(block=view["selectedBlock"], daa=view["selectedDaa"], blue=view["selectedBlue"],
                                 nativePostStateRoot=view["nativePostStateRoot"], role=role,
                                 leases=[l["id"] for l in state["activeLeases"]])
        elif role != self.last_role:
            transition = validate_handover(self.last_role, role, state["currentHandover"])
            require(len(self.transitions) < 64, "observed ROLE history exceeds the bound")
            transition.update(observedAtBlock=view["selectedBlock"], nativePostStateRoot=view["nativePostStateRoot"])
            self.transitions.append(transition)
        self.last_role = role
        clock = integer(view["rateClockAbsoluteMs"])
        for lease in state["activeLeases"]:
            identity = lease_identity(lease)
            old = self.leases.get(lease["id"])
            require(old is None or old == identity, "native lease changed immutable accepted terms")
            if old is None:
                require(len(self.leases) < self.cfg["bounds"]["maxTrackedLeases"], "native lease discovery bound reached")
                self.leases[lease["id"]] = identity
        for lease_id, lease in self.leases.items():
            first, end = integer(lease["firstSequence"]), integer(lease["endSequenceExclusive"])
            # Discovery hints only. A native view must still verify every cycle.
            current = max(-1, (clock - integer(lease["originMs"])) // 600000)
            high = min(end, current + 4)
            for sequence in range(first, max(first, high)):
                key = (lease_id, sequence)
                if key not in self.known_cycles:
                    require(len(self.known_cycles) < self.cfg["bounds"]["maxTrackedCycles"], "cycle discovery bound reached")
                    self.known_cycles.add(key); self.cycle_queue.append(key)

    def cycle_queries(self):
        result = []
        for _ in range(min(self.cfg["bounds"]["cyclesPerRound"], len(self.cycle_queue))):
            key = self.cycle_queue.popleft(); self.cycle_queue.append(key); result.append(key)
        return result

    def claim_queries(self):
        result = []
        explicit = self.cfg["acceptance"]["originClaim"]
        if explicit:
            result.append(explicit)
        for _ in range(min(self.cfg["bounds"]["claimsPerRound"], len(self.claim_queue))):
            claim = self.claim_queue.popleft(); self.claim_queue.append(claim)
            if claim not in result:
                result.append(claim)
        return result

    def ingest_cycle(self, key, view):
        if not view["found"]:
            return
        body = view["state"]
        require(body["lease"]["id"] == key[0] and integer(body["sequence"]) == key[1], "cycle discovery response owner differs")
        self.cycles[key] = view
        if body.get("exec"):
            for slot in body["exec"]["slots"]:
                if slot.get("claim") is not None:
                    self.add_claim(slot["claim"])

    def ingest_claim(self, claim, view):
        if not view["found"]:
            return
        require(view["state"]["claim"] == claim, "Claim discovery response owner differs")
        self.claims[claim] = view
        proof = view["state"].get("retainedSourceConfirmation")
        if proof:
            for row in proof["confirmations"]:
                self.add_claim(row["original"])

    def candidate(self):
        if self.baseline is None or len(self.transitions) < self.cfg["acceptance"]["minimumGenerationTransitions"]:
            return None
        for origin, view in self.claims.items():
            chosen = self.cfg["acceptance"]["originClaim"]
            if chosen and origin != chosen:
                continue
            body = view["state"]
            proof = body.get("retainedSourceConfirmation")
            if not proof:
                continue
            for row in proof["confirmations"]:
                successor = row["original"]
                if successor not in self.claims:
                    continue
                other = self.claims[successor]["state"]
                if integer(other["lease"]["roleEpoch"]) > max(integer(body["lease"]["roleEpoch"]),
                                                               integer(self.baseline["role"]["epoch"])):
                    return origin, successor
        return None

def witness_blocks(baseline, transitions, origin, successor, cycle, restarts=None):
    events = {}
    def add(label, block, daa=None, blue=None):
        block = hash64(block)
        entry = events.setdefault(block, dict(labels=[], expectedDaa=None, expectedBlue=None))
        entry["labels"].append(label)
        for name, value in (("expectedDaa", daa), ("expectedBlue", blue)):
            if value is not None:
                value = integer(value)
                require(entry[name] is None or entry[name] == value, "native witness points disagree on one block")
                entry[name] = value
    def point(label, p):
        add(label, p["block"], p["daa"], p["blue"])
    add("observation baseline", baseline["block"], baseline["daa"], baseline["blue"])
    for p in baseline.get("fourObservedPoints", []):
        add(p["node"] + " baseline", p["selectedBlock"], p["selectedDaa"], p["selectedBlue"])
    used = [t for t in transitions if integer(t["successor"]["epoch"]) <= integer(successor["lease"]["roleEpoch"])]
    for role in [baseline["role"]] + [t["successor"] for t in used]:
        add("ROLE activation", role["activatedAt"])
        for block in role["keyAcceptanceBlocks"]:
            add("ROLE operational key", block)
    for transition in used:
        h = transition["handover"]
        for label, block in (("checked ROLE observation", transition["observedAtBlock"]),
            ("ROLE handover", h["block"]), ("ROLE handover parent", h["parent"]),
            ("native ROLE successor authority", h["nativeSuccessorEdge"][2])):
            add(label, block)
    for body in (origin, successor):
        claim = body["claim"]
        add("native lease " + claim, body["lease"]["acceptedBlock"], body["lease"]["acceptedDaa"])
        point("accepted Job " + claim, body["offer"]["accepted"])
        add("natural Original " + claim, body["original"]["block"])
        point("owner Work facts " + claim, body["original"]["accepted"])
        add("Original EXEC anchor " + claim, body["original"]["executionAnchor"])
        point("dual replay approval " + claim, body["dualApproval"]["accepted"])
        point("public supply/opening " + claim, body["publicWindow"]["opened"])
        add("Court terminal " + claim, body["courtTerminal"]["block"])
        add("native Final " + claim, body["nativeFinal"]["block"])
        point("actual fee finalization " + claim, body["feeFinalization"]["point"])
        add("own confirmed Work " + claim, body["ownCertification"]["acceptedBlock"])
        for review in body["reviews"]:
            point(review["role"] + " randomness " + claim, review["randomness"]["accepted"])
            point(review["role"] + " allocation " + claim, review["allocation"]["accepted"])
    source = origin["retainedSourceConfirmation"]
    add("actual positive issuance", origin["actualIssuance"]["block"], source["issuanceDaa"])
    add("confirmed source parent", source["selectedParent"])
    for item in source["confirmations"]:
        add("confirming Work Original", item["originalBlock"])
        add("confirming Work acceptance", item["acceptedBlock"], item["acceptedDaa"])
        add("confirming Work EXEC anchor", item["executionAnchor"])
    add("frozen cycle queue", cycle["queue"]["acceptedBlock"])
    for item in [cycle["preparation"]["initialized"]] + cycle["preparation"].get("cuts", []):
        if item:
            point("native preparation", item)
    point("native Ready", cycle["ready"]["accepted"])
    point("native EXEC close", cycle["exec"]["accepted"])
    for certificate in cycle["certificates"]:
        point("cycle release certificate", certificate["accepted"])
    for name, records in (restarts or {}).items():
        for restart in records:
            cp = restart["authorization"]["checkpoint"]
            add(name + " planned restart checkpoint", cp["block"], cp["daa"], cp["blue"])
            for which in ("beforeView", "afterView"):
                need(restart.get(which) is not None, "restart continuity has an unobserved native endpoint")
                p = restart[which]
                add(name + " restart " + which, p["selectedBlock"], p["selectedDaa"], p["selectedBlue"])
    require(len(events) <= 96, "actual acceptance event set exceeds the 96-block complete-proof bound")
    return events


def capture_round(cfg, rpc_class, discovery, local=None, deadline=None):
    cycles, claims = {}, {}
    processes = canonical(local.processes) if local else None
    with RpcRound(cfg, rpc_class, local, deadline) as run:
        for key in discovery.cycle_queries():
            cycles[key] = run.cycle(*key)
        for claim in discovery.claim_queries():
            claims[claim] = run.claim(claim)
        record = run.finish()
    if local:
        record["afterProvenance"] = local.check(getattr(local, "round_number", 0))
        need(canonical(local.processes) == processes, "same-root process restarted during the bounded round; reread")
    discovery.ingest_states(record["stateViews"])
    for key, views in cycles.items():
        present = [v for v in views if v["found"]]
        if present:
            discovery.ingest_cycle(key, min(present, key=lambda v: integer(v["selectedBlue"])))
    for claim, views in claims.items():
        present = [v for v in views if v["found"]]
        if present:
            discovery.ingest_claim(claim, min(present, key=lambda v: integer(v["selectedBlue"])))
    record.update(cycles=[dict(lease=k[0], sequence=k[1], nativeViews=v) for k, v in cycles.items()], claims=claims)
    return record


def acceptance_round(cfg, rpc_class, discovery, provenance, pair, deadline=None):
    origin_id, successor_id = pair
    processes = canonical(provenance.processes)
    with RpcRound(cfg, rpc_class, provenance, deadline) as run:
        origin_views, successor_views = run.claim(origin_id), run.claim(successor_id)
        need(all(v["found"] for v in origin_views + successor_views), "native Claim receipt not present on every owner")
        offers = [v["state"]["offer"] for v in successor_views]
        same_receipts([offer_identity(o) for o in offers], "four owners disagree on immutable successor Job")
        offer = offers[0]
        cycles = run.cycle(offer["lease"], integer(offer["sequence"]))
        journal = match_worker_journal(offer, provenance.job_provenance, cfg)
        joins = []
        for i in range(4):
            joins.append(evaluate_pair(discovery.baseline, discovery.transitions,
                [run.states[i], origin_views[i], successor_views[i], cycles[i]],
                origin_id, successor_id, {offer["id"]: journal}, cfg))
        result = same_receipts(joins, "four nodes disagree on immutable native acceptance receipts")
        completed_restarts = provenance.require_restart_complete()
        events = witness_blocks(discovery.baseline, discovery.transitions,
            origin_views[0]["state"], successor_views[0]["state"], cycles[0]["state"], provenance.restarts)
        # Every event is checked before and after openings; a hard bound is
        # explicit instead of silently dropping an expensive confirmation.
        required = len(events) * 8 + 44
        need(run.calls + required <= cfg["bounds"]["maxRoundCalls"],
             "complete proof exceeds remaining explicit round RPC budget")
        headers = run.selected_blocks(events)
        for block, expected in events.items():
            h = headers[block]["header"]
            for name, key in (("expectedDaa", "daaScore"), ("expectedBlue", "blueScore")):
                require(expected[name] is None or expected[name] == integer(h[key]),
                        "actual acceptance block disagrees with native receipt point")
        highest = max(integer(v["header"]["blueScore"]) for v in headers.values())
        checked = [v for v in run.last_views.values() if integer(v["selectedBlue"]) >= highest]
        need(checked, "checked native views do not yet cover every actual proof-event block")
        checkpoint = min(checked, key=lambda v: integer(v["selectedBlue"]))
        checkpoint_header = run.selected_blocks({checkpoint["selectedBlock"]})
        require(integer(checkpoint_header[checkpoint["selectedBlock"]]["header"]["blueScore"]) >= highest,
                "common accepted checkpoint precedes a proof event")
        openings = run.openings(checkpoint["selectedBlock"], checkpoint["nativePostStateRoot"])
        proof = origin_views[0]["state"]["retainedSourceConfirmation"]
        parent_openings = run.openings(proof["selectedParent"], proof["parentRoot"])
        carriers = run.accepted_packet(offer, journal)
        repeated = run.selected_blocks(events)
        require(repeated == headers, "selected proof-event headers changed around the common opening")
        require(run.selected_blocks({checkpoint["selectedBlock"]}) == checkpoint_header,
                "covering selected checkpoint changed around observation")
        # Restarts are permitted only for preserved custody/DB/binary and leave
        # native endpoints in the event set. At least one new worker acceptance
        # must follow the first checked post-restart point for each restarted node.
        worker_blocks = [b for b, e in events.items()
            if any(label.startswith(("accepted Job", "natural Original", "owner Work facts",
                                     "own confirmed Work", "confirming Work acceptance")) for label in e["labels"])]
        for name, restarts in provenance.restarts.items():
            for restart in restarts:
                after = restart["afterView"]
                need(any(integer(headers[b]["header"]["blueScore"]) > integer(after["selectedBlue"]) for b in worker_blocks),
                     name + " has no actual worker acceptance after its checked restart endpoint")
        record = run.finish()
    record["afterProvenance"] = provenance.check(getattr(provenance, "round_number", 0), full=True)
    need(canonical(provenance.processes) == processes, "process restarted during acceptance proof; fresh proof required")
    result["commonCheckpoint"] = dict(block=checkpoint["selectedBlock"],
        nativePostStateRoot=checkpoint["nativePostStateRoot"], selectedBlue=checkpoint["selectedBlue"],
        coversEveryProofEvent=True)
    result["actualAcceptedWorkerPackets"] = carriers
    result["restarts"] = provenance.restarts
    result["completedPlannedRestarts"] = completed_restarts
    record.update(originViews=origin_views, successorViews=successor_views, successorCycleViews=cycles,
        selectedProofEvents=events, selectedWitnessHeaders=headers,
        fourCommonNativeOpenings=openings, confirmationParentOpenings=parent_openings, nativeAcceptance=result)
    return record


def result_record(status, why, discovery=None, acceptance=None):
    return dict(schema=SCHEMA, status=status, reason=why, observedAt=now(),
                readOnly=True, manualJobSubmissionsByObserver=0, clockWrites=0, permitWrites=0,
                nodeOperations=0, keyReads=0, signingOperations=0,
                nativeAcceptance=acceptance,
                baseline=discovery.baseline if discovery else None,
                observedTransitions=discovery.transitions if discovery else [],
                plannedRestartActions=[a["actionId"] for a in discovery.cfg.get("plannedRestarts", [])] if discovery else [],
                externalInterventionExcluded=False,
                provenanceScope=("The accepted offer's existing native codec supplies signing-message length/SHA256. "
                                 "The corresponding immutable public signed journal and actual accepted carrier "
                                 "payload bytes must match. No Python Borsh or consensus authority is constructed. "
                                 "Native receipts prove acceptance. A read-only observer cannot exclude a separate "
                                 "out-of-band writer or manual submission of those same bytes by another program."))

def save_summary(recorder, result):
    recorder.append(dict(kind="result", result=result))
    document = dict(result, finalEvidenceSha256=recorder.previous, evidenceBytes=recorder.bytes)
    raw = canonical(document) + b"\n"
    require(recorder.bytes + len(raw) <= recorder.bounds["maxStorageBytes"], "summary exceeds evidence storage cap")
    fd = os.open(recorder.path / "summary.json", os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    try:
        at = 0
        while at < len(raw):
            at += os.write(fd, raw[at:])
        os.fsync(fd)
    finally:
        os.close(fd)
    directory = os.open(recorder.path, os.O_RDONLY)
    try:
        os.fsync(directory)
    finally:
        os.close(directory)
    return document

def main(argv=None):
    import sys
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("preflight", "observe"))
    parser.add_argument("--config", required=True, help="Explicit reviewed four-node source/binary/authority pins")
    parser.add_argument("--out", required=True, help="New evidence directory; never a node or custody directory")
    args = parser.parse_args(argv)
    recorder, discovery, code, result = None, None, 2, None
    try:
        cfg, config_hash = load_run_config(args.config)
        out = Path(args.out).resolve(strict=False)
        source = Path(cfg["source"]["path"]).resolve(strict=True)
        forbidden = [source] + [Path(n["custodyRoot"]).resolve(strict=True) for n in cfg["nodes"]]
        forbidden += [Path(n["databaseLockFile"]).resolve(strict=True).parent for n in cfg["nodes"]]
        require(all(not out.is_relative_to(p) for p in forbidden), "evidence destination cannot modify source, custody or DB")
        require(out.parent.is_dir() and not out.exists(), "new evidence directory under an existing parent required")
        recorder = Recorder(out, cfg, config_hash)
        source_pin = verify_source(cfg)
        local = LocalProvenance(cfg)
        provenance = local.check(0, full=True)
        rpc_class = client_class(cfg)
        discovery = Discovery(cfg)
        first = None
        last_error = None
        for attempt in range(cfg["bounds"]["retries"]):
            try:
                first = capture_round(cfg, rpc_class, discovery, local)
                break
            except (Unobserved, TimeoutError, OSError) as error:
                last_error = str(error)
                recorder.append(dict(kind="preflight-unobserved", attempt=attempt + 1, reason=last_error, observedAt=now()))
        require(first is not None, "native schema/cohort preflight failed: " + str(last_error))
        recorder.append(dict(kind="preflight", source=source_pin, provenance=provenance, native=first))
        if args.mode == "preflight":
            result = result_record("PREFLIGHT_PASSED", "Only observer prerequisites checked; no successor acceptance claimed", discovery)
            code = 0
        else:
            deadline = time.monotonic() + cfg["bounds"]["durationSeconds"]
            final = None
            round_number = 0
            while round_number < cfg["bounds"]["maxRounds"] and time.monotonic() < deadline:
                round_number += 1
                try:
                    provenance = local.check(round_number)
                    record = capture_round(cfg, rpc_class, discovery, local, deadline)
                    recorder.append(dict(kind="round", number=round_number, observedAt=now(),
                                         provenance=provenance, native=record))
                    pair = discovery.candidate()
                    if pair:
                        # Old cached data only nominate a pair. Success always re-reads
                        # all subjects and their selected witness blocks on all nodes.
                        verify_source(cfg)
                        local.check(round_number, full=True)
                        final = acceptance_round(cfg, rpc_class, discovery, local, pair, deadline)
                        recorder.append(dict(kind="acceptance", number=round_number, observedAt=now(), native=final))
                        break
                except (Unobserved, TimeoutError, OSError) as error:
                    recorder.append(dict(kind="unobserved", number=round_number, observedAt=now(), reason=str(error)[:2048]))
                remaining = min(cfg["bounds"]["pollSeconds"], max(0, deadline - time.monotonic()))
                # Sleep in short pieces so SIGINT and resource stops remain prompt.
                until = time.monotonic() + remaining
                while time.monotonic() < until:
                    time.sleep(min(1, until - time.monotonic()))
            if final:
                result = result_record("NATIVE_SUCCESSOR_ACCEPTANCE_PASSED",
                    "The same pinned four custody/DB identities accepted a post-handover resident Job and Court-confirmed "
                    "successor Work actually counted by the earlier Claim's retained native confirmation proof.",
                    discovery, final["nativeAcceptance"])
                code = 0
            else:
                result = result_record("INCOMPLETE", "Observation time/round bound ended before the complete native witness", discovery)
                code = 3
    except KeyboardInterrupt:
        result = result_record("STOPPED", "Observer interrupted; no acceptance inferred", discovery)
        code = 130
    except (Refusal, KeyError, TypeError, ValueError, OverflowError, OSError, Unobserved) as error:
        result = result_record("REFUSED", type(error).__name__ + ": " + str(error)[:2048], discovery)
        code = 2
    finally:
        if result is None:
            result = result_record("REFUSED", "Observer exited without a completed verdict", discovery)
        if recorder is not None:
            try:
                result = save_summary(recorder, result)
            except BaseException as error:
                result = result_record("REFUSED", "Evidence persistence failed: " + str(error)[:512], discovery)
                code = 2
            finally:
                recorder.close()
        print(json.dumps(result, sort_keys=True))
    return code

if __name__ == "__main__":
    raise SystemExit(main())
