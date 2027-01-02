"""Synthetic registration references for W15 scope checks. No authorities or network access."""
from paid_genesis_models import _sources


def catalog():
    rows = []
    for i, src in enumerate(_sources().values(), 1):
        model, root = src["model"], src["artifact"]
        if src["convert"]:
            model, root = f"{i+100:0128x}", f"{i+200:0128x}"
        rows.append(dict(model=model, artifact=root, acceptedModel=f"{i+300:0128x}",
                         descriptor=f"{i+400:0128x}", container=f"{i+500:0128x}", registrationRef=f"{i+600:0128x}",
                         sourceModel=src["model"], sourceDigest=src.get("digest",src["artifact"]), maxContext=src["context"]))
    from t12_paid_replay import CANDIDATE
    import json
    first = json.loads(CANDIDATE.read_bytes())["classId"]
    return sorted(rows, key=lambda m: (m["model"] != first, m["model"]))
