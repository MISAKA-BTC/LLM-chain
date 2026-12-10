#!/usr/bin/env python3
"""Bind the unchanged clock-ack parser to the current four native processes and logs."""
import hashlib
import os
from pathlib import Path
import re
import stat
import subprocess
from resident_permit_v1 import need,uint

def normalized_start(value):
    need(isinstance(value,str) and re.fullmatch(
        r"[A-Za-z]{3}\s+[A-Za-z]{3}\s+\d{1,2}\s+\d{2}:\d{2}:\d{2}\s+\d{4}",value.strip()),
        "actual public ps lstart value required")
    return " ".join(value.split())

def validate_ack_projection(value):
    need(isinstance(value,dict) and set(value)=={"launchReceipt","nodes"},
         "actual launch and four-log clock acknowledgement projection required")
    ref=value["launchReceipt"]
    need(isinstance(ref,dict) and set(ref)=={"path","sha256"} and Path(ref["path"]).is_absolute()
         and isinstance(ref["sha256"],str) and re.fullmatch("[0-9a-f]{64}",ref["sha256"]),
         "exact public launch receipt reference required")
    rows=value["nodes"]
    need(isinstance(rows,list) and len(rows)==4 and [r["seat"] for r in rows]==[1,2,3,4],
         "ordered current four native clock logs required")
    need(len({r["pid"] for r in rows})==4 and len({r["logPath"] for r in rows})==4
         and len({(r["device"],r["inode"]) for r in rows})==4,"clock processes/log identities are not distinct")
    for r in rows:
        need({"seat","pid","logPath","device","inode","startOffset","processStart","nativeStartupFence"}<=set(r),
             "current native launch provenance is incomplete")
        need(type(r["pid"]) is int and 0<r["pid"]<(1<<31)
             and uint(r["device"]) and uint(r["inode"]) and r["inode"]>0 and uint(r["startOffset"]),
             "invalid current native process/log identity")
        path=Path(r["logPath"])
        need(path.is_absolute() and path.parent.resolve(strict=True)==path.parent,"noncanonical native public log path")
        normalized_start(r["processStart"])
        fence=r["nativeStartupFence"]
        need(isinstance(fence,dict) and set(fence)=={"offsetEnd","lineSha256","kind"}
             and uint(fence["offsetEnd"]) and fence["offsetEnd"]>r["startOffset"]
             and isinstance(fence["lineSha256"],str) and re.fullmatch("[0-9a-f]{64}",fence["lineSha256"])
             and fence["kind"] in ("clock-start","clock-ack"),"actual complete startup clock line required")
    return value

def current_processes(rows):
    """Targeted public process identity only: no argv, environment, keys, or process mutation."""
    pids=",".join(str(r["pid"]) for r in rows)
    result=subprocess.run(["/bin/ps","-p",pids,"-o","pid=,lstart="],capture_output=True,text=True,
                          env={"PATH":"/usr/bin:/bin","LC_ALL":"C"},timeout=5)
    need(result.returncode==0,"a current native clock process is absent")
    found={}
    for line in result.stdout.splitlines():
        parts=line.strip().split(None,1)
        need(len(parts)==2 and parts[0].isdigit(),"unexpected public process observation")
        pid=int(parts[0]);need(pid not in found,"duplicate process observation")
        found[pid]=normalized_start(parts[1])
    need(set(found)=={r["pid"] for r in rows},"current native PID set differs from launch")
    for r in rows:need(found[r["pid"]]==normalized_start(r["processStart"]),"native PID was replaced or restarted")
    return [{"seat":r["seat"],"pid":r["pid"],"processStart":found[r["pid"]]} for r in rows]

class PinnedLog:
    """Minimal Path interface used by the retained ClockAcknowledgements.read."""
    def __init__(self,row):self.row=row;self.path=Path(row["logPath"]);self.minimum=row["startOffset"]
    def open(self,mode):
        need(mode=="rb","clock log adapter supports read-only bytes")
        fd=os.open(self.path,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK)
        try:
            s=os.fstat(fd)
            need(stat.S_ISREG(s.st_mode) and (s.st_dev,s.st_ino)==(self.row["device"],self.row["inode"])
                 and s.st_size>=self.minimum,"native clock log was replaced/truncated")
            return os.fdopen(fd,"rb")
        except BaseException:
            os.close(fd);raise
    def exists(self):
        with self.open("rb"):pass
        return True
    def check(self,minimum):
        self.minimum=minimum
        with self.open("rb"):pass
    def startup_fence(self,start_re,ack_re):
        r=self.row;f=r["nativeStartupFence"];end=f["offsetEnd"]
        with self.open("rb") as stream:
            begin=max(r["startOffset"],end-65536);stream.seek(begin);raw=stream.read(end-begin)
        need(len(raw)==end-begin and raw.endswith(b"\n"),"native startup clock fence is incomplete")
        split=raw.rfind(b"\n",0,len(raw)-1)
        need(split>=0 or begin==r["startOffset"],"native startup line exceeds the retained read bound")
        line=raw[split+1:]
        need(hashlib.sha256(line).hexdigest()==f["lineSha256"],"native startup clock line changed")
        if f["kind"]=="clock-start":need(start_re.search(line) is not None,"startup fence is not a native clock-start line")
        else:
            match=ack_re.search(line)
            need(match is not None and int(match[2])>=int(match[1]),"startup fence is not a completed native clock acknowledgement")
        return {"seat":r["seat"],"logPath":r["logPath"],"device":r["device"],"inode":r["inode"],
                "startOffset":r["startOffset"],"nativeStartupFence":f}

class BoundClockAcknowledgements:
    def __init__(self,parser_module,projection):
        self.projection=validate_ack_projection(projection)
        self.rows=projection["nodes"];self.logs=[PinnedLog(r) for r in self.rows]
        self.inner=parser_module.ClockAcknowledgements(Path("/unused-default-clock-root"))
        self.inner.paths=self.logs
        self.inner.offsets=[r["startOffset"] for r in self.rows]
        self.inner.last=[None]*4;self.inner.interrupted=[False]*4
        self.fences=[log.startup_fence(parser_module.START,parser_module.ACK) for log in self.logs]
        self.last_evidence=None
        self.assert_current()
    def assert_current(self):
        processes=current_processes(self.rows)
        for log,offset in zip(self.logs,self.inner.offsets):log.check(offset)
        return processes
    def at(self,timestamp):
        need(uint(timestamp),"finite native clock command required")
        self.assert_current()
        result=self.inner.at(timestamp)
        processes=self.assert_current()
        self.last_evidence={"schema":"same-four-current-process-clock-ack-v1",
            "launchReceipt":self.projection["launchReceipt"],"requestedMs":timestamp,
            "fourCurrentProcesses":processes,"startupFences":self.fences,
            "readOffsets":self.inner.offsets.copy(),"lastAcknowledged":self.inner.last.copy(),
            "allFourAcknowledged":result,"readOnly":True}
        return result
