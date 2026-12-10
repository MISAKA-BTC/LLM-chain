#!/usr/bin/env python3
"""Generic public-envelope routing only. Native Rust verifies all transaction semantics."""
import hashlib
import json
import os
from pathlib import Path
import re
import stat

MAX_PACKET_BYTES=64 << 20
U64_MAX=(1 << 64)-1
RESIDENT_FIELDS={"version","genesis","profile","payerPolicy","groupId","selectedParent",
                 "deadlineExclusive","stage","transactions"}

def need(condition,why):
    if not condition:raise RuntimeError(why)

def hash64(value):
    return isinstance(value,str) and re.fullmatch("[0-9a-f]{128}",value) is not None and int(value,16)!=0

def uint(value):
    return type(value) is int and 0<=value<U64_MAX

def unique_fields(pairs):
    result={}
    for key,value in pairs:
        need(key not in result,"duplicate public JSON field")
        result[key]=value
    return result

def read_public_packet(path):
    """The caller must supply an exact public publisher path from a verified context."""
    path=Path(path)
    need(path.is_absolute() and path.suffix==".json","explicit public JSON packet path required")
    try:fd=os.open(path,os.O_RDONLY|os.O_NOFOLLOW|os.O_NONBLOCK)
    except FileNotFoundError:return None,None
    try:
        before=os.fstat(fd)
        need(stat.S_ISREG(before.st_mode) and 0<before.st_size<=MAX_PACKET_BYTES,
             "public packet is not a bounded regular file")
        with os.fdopen(fd,"rb",closefd=False) as stream:raw=stream.read(MAX_PACKET_BYTES+1)
        after=os.fstat(fd)
        need(len(raw)==before.st_size==after.st_size
             and (before.st_dev,before.st_ino,before.st_mtime_ns)==
                 (after.st_dev,after.st_ino,after.st_mtime_ns),
             "public packet changed during read")
        value=json.loads(raw,object_pairs_hook=unique_fields)
        need(isinstance(value,dict),"public packet must be a JSON object")
        return value,{"path":str(path),"sha256":hashlib.sha256(raw).hexdigest(),"bytes":len(raw)}
    finally:os.close(fd)

def resident_decision(packet,publisher,genesis,sink,daa):
    need(hash64(genesis) and hash64(sink) and uint(daa),"actual native parent/DAA required")
    ordinary={"sink":sink,"daa":daa}
    if packet is None:return {"permit":ordinary,"reason":"no-published-packet"}
    need(set(packet)==RESIDENT_FIELDS and type(packet["version"]) is int and packet["version"]==2,"unknown resident envelope")
    need(packet["genesis"]==genesis and packet["profile"]==publisher["profile"]
         and packet["payerPolicy"]==publisher["configurationId"],
         "published packet changes its installed genesis/profile/authority")
    need(all(hash64(packet[name]) for name in ("groupId","selectedParent","profile","payerPolicy")),
         "resident envelope has an invalid native identity")
    need(uint(packet["deadlineExclusive"]) and packet["deadlineExclusive"]>0,
         "resident packet has an unbounded/invalid deadline")
    need(isinstance(packet["transactions"],list) and packet["transactions"]
         and isinstance(packet["stage"],dict) and isinstance(packet["stage"].get("kind"),str),
         "resident envelope lacks its native group")
    # No stage, fee, signature, Job, certificate, or random-round parser belongs here.
    # The existing LocalMad2::Resident path and native heartbeat preflight decide them.
    if packet["selectedParent"]!=sink:
        return {"permit":ordinary,"reason":"stale-selected-parent","groupId":packet["groupId"]}
    if packet["deadlineExclusive"]<=daa:
        return {"permit":ordinary,"reason":"native-daa-deadline-passed","groupId":packet["groupId"]}
    return {"permit":dict(ordinary,requireLocalPaidPacket=True),"reason":"current-native-publisher-request",
            "groupId":packet["groupId"],"nativeAcceptanceInferred":False}

def bootstrap_packet_conflict(packet,sink,daa):
    """Only declared local envelopes, not all pending Court/Claim state, can hold bootstrap."""
    if packet is None:return False
    need(isinstance(packet,dict) and hash64(sink) and uint(daa),"invalid bootstrap public packet")
    # These are the existing native JSON mining-parent fields. This is only a
    # stale/current routing test; it never validates or constructs a paid packet.
    if "payerPolicy" in packet or "groupId" in packet:
        need(type(packet.get("version")) is int and packet.get("version")==2
             and set(packet)==RESIDENT_FIELDS,"unknown resident bootstrap envelope")
        parent=packet["selectedParent"];deadline=packet["deadlineExclusive"]
    elif "pinned_block" in packet:
        need("source_parent" in packet and "selectedParent" not in packet and "templateParent" not in packet,
             "ambiguous legacy paid envelope")
        parent=packet["pinned_block"];deadline=None
    elif "templateParent" in packet or "selectedParent" in packet:
        need("pinned_block" not in packet,"ambiguous native mining parent")
        parent=packet["templateParent"] if packet.get("templateParent") is not None else packet.get("selectedParent")
        deadline=packet.get("deadlineExclusive")
    else:raise RuntimeError("unknown local envelope; native inspection is required")
    need(hash64(parent),"invalid local mining parent")
    if deadline is not None:need(uint(deadline),"invalid local deadline")
    if parent!=sink:return False
    return deadline is None or daa<deadline
