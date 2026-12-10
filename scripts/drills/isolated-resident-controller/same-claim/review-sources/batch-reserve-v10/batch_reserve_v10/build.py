from pathlib import Path
import hashlib

root = Path(__file__).parent
old = root.parent / 'gc2_audit/producer_template_01/normal_replacement_batch_locks_v9.py'
assert hashlib.sha256(old.read_bytes()).hexdigest() == '3e302ff282c14cafde25ebff9ab4f61a017080f284dfe4a28d0a6bdf7404b484'
source = old.read_text()
helper = '''def remaining_replacement_reserve(head,stage,ordinal,before_blue,before_daa):
    """A necessary finite minimum, checked before this step creates an intent/signature.
    Actual native packing/clock is not promised. Existing per-edge bounds still apply.
    """
    need(stage in ("retirements","registrations"),"unknown replacement stage")
    sequence=steps(stage)
    need(type(ordinal) is int and 1<=ordinal<=len(sequence),"exact next replacement ordinal required")
    need(type(head.get("blue")) is int and head["blue"]>=0
         and type(head.get("daa")) is int and head["daa"]>=0,"actual integral native checkpoint required")
    need(type(before_blue) is int and before_blue==5750
         and type(before_daa) is int and before_daa>0,"original replacement clock bounds required")
    remaining=len(sequence)-ordinal+1+(len(steps("registrations")) if stage=="retirements" else 0)
    projected_last_source=head["blue"]+3*(remaining-1)
    need(head["blue"]+16<before_blue and projected_last_source+16<before_blue,
         "remaining replacement minimum plus final native reserve does not fit; no new signature")
    need(head["daa"]<before_daa,"original ROLE release DAA reached; no new signature")
    return dict(schema="same-claim-replacement-before-signature-reserve-v1",stage=stage,nextOrdinal=ordinal,
        sourceBlue=head["blue"],sourceDaa=head["daa"],remainingOperations=remaining,
        normalMinimumChildrenPerRemainingOperation=3,maximumChildrenPerCarrier=16,
        projectedLastSourceBlue=projected_last_source,exclusiveBlue=before_blue,exclusiveDaa=before_daa,
        minimumProjectionOnly=True,completionGuaranteed=False,nativeClockConversion=False,
        currentStepSignaturesCreated=0,currentStepTransactionsSubmitted=0)
'''
needle = 'def receipt_identity(v):\n'
assert source.count(needle) == 1
source = source.replace(needle, helper + needle)
needle = '        label=run.name+f"-{ordinal:02d}-"+step["kind"]+"-"+str(step["index"])\n'
gate = '''        try:
            reserve=remaining_replacement_reserve(head,p["stage"],ordinal,p["beforeBlue"],
                p["initialCalendar"]["rounds"][2]["releaseFromDaa"])
        except BaseException as error:
            put(run/f"step-{ordinal:02d}-before-signature-hold.json",dict(step=step,source=head,
                phase="before-signature-reserve",errorType=type(error).__name__,message=str(error),
                currentStepSignaturesCreated=0,currentStepTransactionsSubmitted=0,
                nativeClockChangedByThisGuard=False,automaticRetry=False))
            raise
        put(run/f"step-{ordinal:02d}-remaining-reserve.json",reserve)
'''
assert source.count(needle) == 1
source = source.replace(needle, gate + needle)
result = root / 'normal_replacement_batch_locks_v10.py'
with result.open('x') as f:
    f.write(source)
assert source.replace(helper, '').replace(gate, '') == old.read_text()
(root / 'change-fragments.json').write_text(__import__('json').dumps({'helper': helper, 'gate': gate}, indent=2) + '\n')
print(hashlib.sha256(result.read_bytes()).hexdigest())
