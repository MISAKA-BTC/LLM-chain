"""Single-use transport for a held candidate. No miner installation or signing."""
from hashlib import sha256
from io import BytesIO
from pathlib import Path
import subprocess
import sys
import zipfile

import testnet12_enrollment_handover as handover
import testnet12_mad2_transport as transport
from testnet12_mad2_service_reader import IntegratedReview
from testnet12_mad2_payments import canonical, document, require
from testnet12_mad2_handoff import same

reader = handover.reader
audit = handover.audit
d = handover.d
HOST = "IBM"
UNIT = d.UNITS[HOST]
ENTRY = b"from testnet12_enrollment_transport import main\nmain()\n"
LIMIT = 65536


def dispatch(policy, message):
    action = policy["action"]
    require(policy["host"] == HOST and action in ("probe", "preview", "retain", "inspect")
            and 0 < len(message) <= LIMIT and sha256(message).hexdigest() == policy["messageSha256"],
            "wrong held candidate route or payload")
    stage, expected, pins = policy["stage"], policy["services"][UNIT], policy["pins"]
    require(expected["unit"] == UNIT, "wrong issuer service")
    if action == "probe":
        require(message == b"{}" and policy["custody"] is None, "invalid issuer probe")
        service = IntegratedReview(UNIT, **pins)
        require(same(service.first, expected), "issuer service changed")
        with d.issuer_lock() as base:
            request = d.read_record(base/d.DISPATCH)["request"]
            require(handover.digest(request) == policy["requestSha256"], "different original request")
            seal = audit.installed(stage, expected, request)
            require(same(service.verify(), expected) and same(audit.installed(stage, expected, request),seal),
                    "changed issuer probe")
            return canonical(dict(serviceSha256=handover.digest(expected), sealSha256=handover.digest(seal),
                                  requestSha256=policy["requestSha256"], readOnly=True))
    custody = policy["custody"]
    require(custody["withdrawal"]["withdrawn"] is True, "missing completed withdrawal")
    if action == "inspect":
        key = message.decode("ascii")
        require(len(key) == 64 and bytes.fromhex(key).hex() == key, "invalid receipt digest")
        return handover.inspect_receipt(HOST, stage, custody, key)
    raw = bytes.fromhex(policy["receipt"])
    require(len(raw) <= LIMIT and sha256(raw).hexdigest() == policy["pin"], "wrong pinned review")
    return handover.receive(HOST, message, stage, policy["services"], {UNIT:pins}, policy["models"], custody,
                            bytes.fromhex(policy["before"]), raw=raw, pin=policy["pin"], retain=action=="retain")


def main():
    with zipfile.ZipFile(sys.argv[0]) as source:
        policy = document(source.read("route.json"))
    sys.stdout.buffer.write(dispatch(policy,sys.stdin.buffer.read(LIMIT+1)))


def sources(operations, auditor):
    # Retain the deployed runtime imports. Only the additional controller/reader
    # modules come from the separately verified audit checkout.
    data = reader.archive(operations, auditor, review_candidate=True)
    with zipfile.ZipFile(BytesIO(data)) as source:
        files = {k:source.read(k) for k in source.namelist() if k != "__main__.py"}
    for module in (reader, handover, sys.modules[__name__], transport):
        name = module.__name__+".py"
        path = Path(module.__file__).resolve()
        revision = operations if module is transport else auditor
        expected = subprocess.check_output(["git","show",revision+":scripts/ops/"+name],cwd=transport.ROOT)
        require(path == transport.ROOT/"scripts/ops"/name and path.read_bytes() == expected
                and files.get(name, expected) == expected, "different held candidate module")
        files[name] = expected
    return files


def pack(files, policy, message):
    require(type(message) is bytes and 0 < len(message) <= LIMIT, "invalid held request")
    out = BytesIO()
    require(not {"__main__.py","route.json"}.intersection(files), "duplicate route")
    with zipfile.ZipFile(out,"w") as target:
        entries = dict(files, **{"__main__.py":ENTRY, "route.json":canonical(dict(
            policy,messageSha256=sha256(message).hexdigest()))})
        for name, data in sorted(entries.items()):
            target.writestr(zipfile.ZipInfo(name),data,compress_type=zipfile.ZIP_DEFLATED)
    return out.getvalue()


class Channel:
    """Use preverified SSH argv and fleet pins. No transport retry on an ambiguous reply."""
    def __init__(self, sessions, policies, services, stage, *, operations, auditor):
        require(set(sessions)==set(reader.HOSTS) and all(sessions.values())
                and len({s[-1] for s in sessions.values()})==4, "need four authenticated destinations")
        self.session = tuple(sessions[HOST])
        self.policy = document(canonical(dict(host=HOST,pins=policies[UNIT],services=services,stage=stage)))
        self.files = sources(operations,auditor)

    def _call(self, action, payload, **options):
        archive = pack(self.files,dict(self.policy,action=action,**options),payload)
        result = subprocess.run([*self.session,transport.command(archive)],input=archive+payload,
                                capture_output=True,timeout=150)
        require(result.returncode == 0 and 0 < len(result.stdout) <= LIMIT,
                "issuer outcome unknown, inspect original records")
        return result.stdout

    def probe(self, req, seal):
        expected = self.policy["services"][UNIT]
        key = handover.digest(req)
        result = document(self._call("probe",b"{}",custody=None,requestSha256=key))
        require(same(result,dict(serviceSha256=handover.digest(expected),sealSha256=handover.digest(seal),
                                 requestSha256=key,readOnly=True)), "unexpected issuer identity or seal")
        return result

    def transfer(self, db, packet, point, custody, *, models, before, raw, pin):
        require(sha256(raw).hexdigest()==pin and len(raw)<=LIMIT and audit.prior_tips(before),
                "different candidate inputs")
        options = document(canonical(dict(models=models,before=before.hex(),receipt=raw.hex(),pin=pin,custody=custody)))
        def call(action,host,message):
            require(host==HOST, "wrong issuer")
            return self._call(action,message,**options)
        return handover.transfer(db,self.policy["stage"],self.policy["services"],packet,point,custody,raw=raw,pin=pin,
                                 preview=lambda host,msg:call("preview",host,msg),
                                 invoke=lambda host,msg:call("retain",host,msg))

    def recover(self, db, packet, point, custody, *, raw, pin):
        def fetch(host,key):
            require(host==HOST, "wrong receipt host")
            return self._call("inspect",key.encode("ascii"),custody=custody)
        return handover.recover(db,self.policy["stage"],self.policy["services"],packet,point,custody,
                                raw=raw,pin=pin,fetch=fetch)
