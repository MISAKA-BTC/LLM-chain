"""Iterate records in a managed PALW report. Metadata becomes available after the last record."""
import json


class DecoderReport:
    def __init__(self, path):
        self.path = path
        self.metadata = None

    def records(self):
        prefix = '{"records":['
        decoder = json.JSONDecoder()
        with self.path.open(encoding="utf-8") as source:
            if source.read(len(prefix)) != prefix:
                # Older pretty-printed and external reports may put records anywhere.
                source.seek(0)
                document = json.load(source)
                yield from document.pop("records")
                self.metadata = document
                return
            pending = ""
            first = True
            while True:
                while not pending:
                    chunk = source.read(64 << 10)
                    if not chunk:
                        raise ValueError("truncated record array")
                    pending = chunk.lstrip(" \t\r\n")
                if pending[0] == "]":
                    tail = (pending[1:] + source.read()).lstrip(" \t\r\n")
                    if tail.startswith(","):
                        metadata = json.loads("{" + tail[1:])
                        if not metadata or "records" in metadata:
                            raise ValueError("invalid report metadata")
                    elif tail.rstrip(" \t\r\n") == "}":
                        metadata = {}
                    else:
                        raise ValueError("invalid report ending")
                    self.metadata = metadata
                    return
                if not first:
                    if pending[0] != ",":
                        raise ValueError("missing record separator")
                    pending = pending[1:].lstrip(" \t\r\n")
                first = False
                while True:
                    if pending and pending[0] != "{":
                        raise ValueError("expected a record object")
                    try:
                        record, end = decoder.raw_decode(pending)
                    except json.JSONDecodeError:
                        chunk = source.read(max(64 << 10, len(pending)))
                        if not chunk:
                            raise
                        pending = (pending + chunk).lstrip(" \t\r\n")
                        continue
                    pending = pending[end:].lstrip(" \t\r\n")
                    yield record
                    break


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
