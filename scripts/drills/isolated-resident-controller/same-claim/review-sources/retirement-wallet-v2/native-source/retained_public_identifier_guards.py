# Exact h64/token from same_claim_orchestrator.py SHA-256 b657d89da8139ed1b88f4dc42df9e7c795297d33376c6e521e3aa654b6cb41e8

def h64(value):
    need(isinstance(value, str) and len(value) == 128 and value == value.lower()
         and all(c in "0123456789abcdef" for c in value) and int(value,16) != 0, "invalid Hash64")
    return value

def token(p):
    h64(p["transactionId"])
    need(type(p["index"]) is int and 0 <= p["index"] < 2**32, "invalid outpoint")
    return p["transactionId"]+":"+str(p["index"])
