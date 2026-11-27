"""Iterate one record at a time in current and legacy PALW worker reports."""
import hashlib
import json


def record_digest(record):
    # Include every field of the decoded record, independent of JSON whitespace and key order.
    return hashlib.sha256(json.dumps(record, sort_keys=True, separators=(",", ":")).encode()).digest()


def _unique_fields(pairs):
    fields = {}
    for name, value in pairs:
        if name in fields:
            raise ValueError(f"duplicate field {name}")
        fields[name] = value
    return fields


class _JSONStream:
    def __init__(self, source):
        self.source = source
        self.buffer = ""
        self.offset = 0
        self.decoder = json.JSONDecoder(object_pairs_hook=_unique_fields)

    def refill(self):
        remaining = self.buffer[self.offset:]
        chunk = self.source.read(max(64 << 10, len(remaining)))
        self.buffer = remaining + chunk
        self.offset = 0
        return bool(chunk)

    def peek(self):
        while True:
            while self.offset < len(self.buffer):
                ch = self.buffer[self.offset]
                if ch not in " \t\r\n":
                    return ch
                self.offset += 1
            if not self.refill():
                return None

    def expect(self, token):
        if self.peek() != token:
            raise ValueError(f"expected {token!r} in decoder report")
        self.offset += 1

    def value(self):
        first = self.peek()
        if first is None:
            raise ValueError("truncated decoder report")
        # raw_decode can accept a numeric prefix at a chunk boundary (e.g. 12e-3).
        if first in "-0123456789":
            start = self.offset
            while True:
                while self.offset < len(self.buffer) and self.buffer[self.offset] in "-+.eE0123456789":
                    self.offset += 1
                if self.offset < len(self.buffer):
                    return json.loads(self.buffer[start:self.offset])
                seen = self.offset - start
                self.offset = start
                more = self.refill()
                start, self.offset = 0, seen
                if not more:
                    return json.loads(self.buffer)
        while True:
            try:
                value, self.offset = self.decoder.raw_decode(self.buffer, self.offset)
                return value
            except json.JSONDecodeError:
                if not self.refill():
                    raise


class DecoderReport:
    def __init__(self, path):
        self.path = path
        self.metadata = None

    def records(self, *, require_records=True):
        self.metadata = None
        with self.path.open(encoding="utf-8") as source:
            stream = _JSONStream(source)
            stream.expect("{")
            metadata = {}
            saw_records = False
            if stream.peek() != "}":
                while True:
                    if stream.peek() != '"':
                        raise ValueError("expected report field name")
                    name = stream.value()
                    stream.expect(":")
                    if name == "records":
                        if saw_records:
                            raise ValueError("duplicate records array")
                        saw_records = True
                        stream.expect("[")
                        if stream.peek() != "]":
                            while True:
                                if stream.peek() != "{":
                                    raise ValueError("expected a record object")
                                yield stream.value()
                                if stream.peek() == "]":
                                    break
                                stream.expect(",")
                        stream.expect("]")
                    else:
                        if name in metadata:
                            raise ValueError(f"duplicate field {name}")
                        metadata[name] = stream.value()
                    if stream.peek() == "}":
                        break
                    stream.expect(",")
            stream.expect("}")
            if stream.peek() is not None or (require_records and not saw_records):
                raise ValueError("invalid report ending or missing records")
            self.metadata = metadata

    def read_metadata(self):
        for _ in self.records(require_records=False):
            pass
        return self.metadata


def selected_report(path, index, *, answer_lengths=None):
    """Keep original batch coordinates while retaining the trace of only the disputed job."""
    if index < 0:
        raise ValueError("unknown record")
    reader = DecoderReport(path)
    records = []
    for number, record in enumerate(reader.records()):
        records.append(record if number == index else None)
        if answer_lengths is not None:
            # The raw Readout concatenates the jobs in report order.
            answer_lengths.append(len(record["generated"]))
    if index >= len(records):
        raise ValueError("unknown record")
    return dict(reader.metadata, records=records)


def panel_report(path, index, *, assigned=False, answer_lengths=None):
    """Map a separately replayed singleton panel report to the original claim's batch coordinate."""
    if not assigned:
        return selected_report(path, index, answer_lengths=answer_lengths)
    reader = DecoderReport(path)
    records = reader.records()
    record = next(records, None)
    if record is None or next(records, None) is not None or index < 0:
        raise ValueError("assigned Panel report must contain one record")
    report = dict(reader.metadata, records=[record])
    # The local batch index addresses report data. The authenticated attempt and Ticket
    # stay intact and are checked by the caller before any opening is used.
    openings = list(report.get("trace_openings", []))
    if "trace_opening" in report:
        openings.append(report["trace_opening"])
    for opening in openings:
        if type(opening["record"]) is not int or opening["record"] != 0:
            raise ValueError("unexpected assigned Panel opening record")
        opening["record"] = index
    report["records"][:0] = [None] * index
    if answer_lengths is not None:
        answer_lengths.extend([0] * index)
        answer_lengths.append(len(record["generated"]))
    return report
