from pathlib import Path
import hashlib
import json

root = Path(__file__).parent
original = (root / 'original/retirement_source_preflight.py').read_text()
assert hashlib.sha256(original.encode()).hexdigest() == '66f2d207a1f2854f80d5c636c9f3d995bf63a8420e526e3a86420a37719d3069'
helper = '''def common_retirement_wallet_selection(views, owner):
    """Preserve native local reservations while proving the same native largest choice.
    wallet.rs Funding::selectable and bond.rs retire are the pinned native authority.
    Raw per-node views remain unchanged and are rechecked by run_retire before signing.
    """
    import re
    need(type(views) is list and len(views)==4,"four complete native wallet views required")
    fields={"ok","address","total","mature","immature","bonded","reserved",
            "settlementAvailable","vesting","recent"}
    coin_fields={"outpoint","blockDaaScore","sompi","coinbase","mature","bonded","reserved","settlement"}
    categories=("bonded","reserved","mature","immature")
    common=[];selected=[];per_node=[];reserved_union=set()
    for number,view in enumerate(views,1):
        need(type(view) is dict and set(view)==fields and view["ok"] is True
             and view["address"]==owner and type(view["settlementAvailable"]) is bool,
             "native wallet envelope differs")
        need(type(view["total"]) is int and 0<=view["total"]<=10000
             and type(view["recent"]) is list and len(view["recent"])==view["total"],
             "native wallet inventory truncated or malformed")
        rows=sorted(view["recent"],key=lambda x:x["outpoint"])
        points=[];chain_rows=[];reserved=[]
        totals={name:dict(count=0,sompi=0) for name in categories}
        for coin in rows:
            need(type(coin) is dict and coin_fields<=set(coin)
                 and set(coin)<=coin_fields|{"heldByVesting"},"native wallet coin fields differ")
            point=coin["outpoint"]
            need(type(point) is str and re.fullmatch(r"[0-9a-f]{128}:(0|[1-9][0-9]*)",point)
                 and int(point.rsplit(":",1)[1])<=0xffffffff,"native wallet outpoint malformed")
            need(all(type(coin[k]) is bool for k in ("coinbase","mature","bonded","reserved"))
                 and ("heldByVesting" not in coin or type(coin["heldByVesting"]) is bool),
                 "native wallet flags must be exact booleans")
            need(all(type(coin[k]) is int and 0<=coin[k]<=0xffffffffffffffff
                     for k in ("blockDaaScore","sompi")),"native wallet amount/DAA malformed")
            points.append(point)
            category=next((name for name in categories[:-1] if coin[name]),"immature")
            totals[category]["count"]+=1;totals[category]["sompi"]+=coin["sompi"]
            if coin["reserved"]:reserved.append(point);reserved_union.add(point)
            chain_rows.append({k:v for k,v in coin.items() if k!="reserved"})
        need(len(set(points))==len(points),"native wallet repeated an outpoint")
        for name in categories:
            actual=view[name]
            need(type(actual) is dict and set(actual)=={"count","sompi"}
                 and all(type(actual[k]) is int and actual[k]>=0 for k in actual)
                 and actual==totals[name],"native wallet totals disagree with complete native rows")
        common.append(dict(envelope={k:v for k,v in view.items() if k not in (*categories,"recent")},
                           rows=chain_rows))
        available=sorted((coin for coin in rows if coin["mature"] and not coin["bonded"]
                          and not coin["reserved"]),key=lambda coin:(-coin["sompi"],coin["outpoint"]))
        need(available and (len(available)==1 or available[0]["sompi"]>available[1]["sompi"]),
             "retirement largest selectable input is absent or tied on a native node")
        selected.append(available[0])
        per_node.append(dict(node=number,selectedOutpoint=available[0]["outpoint"],reservedOutpoints=reserved,
                             nativeTotals=totals))
    same(common,"four native wallet chain rows or nonlocal metadata differ")
    choice=same(selected,"four native wallets select different retirement inputs")
    need(choice["outpoint"] not in reserved_union,"retirement input is locally reserved on a native node")
    return choice,dict(schema="same-claim-native-retirement-common-selection-v1",
        selectedOutpoint=choice["outpoint"],perNode=per_node,reservedOutpointsUnion=sorted(reserved_union),
        allNativeRowsAndTotalsVerified=True,rawPerNodeReservationsPreserved=True,
        selectedCoinUnreservedOnAllFour=True,nativeSelectabilityRule="mature && !bonded && !reserved",
        selectionRule="same unique largest selectable input on every native node",
        nativeSignaturesCreated=0,nativeTransactionsSubmitted=0)

'''
old = '''        view=same(views,"four wallet selectability views differ")
        need(view["ok"] and view["address"]==owner and len(view["recent"])==view["total"],"wallet inventory truncated")
        available=[c for c in view["recent"] if c["mature"] and not c["bonded"] and not c["reserved"]]
        available.sort(key=lambda c:(-c["sompi"],c["outpoint"]))
        need(available and (len(available)==1 or available[0]["sompi"]!=available[1]["sompi"]),
             "retirement largest selectable input is absent or tied")
        selected=available[0]
'''
new = '''        selected,wallet_selection=common_retirement_wallet_selection(views,owner)
'''
assert original.count(old) == 1
text = original.replace('def unsigned_quote(', helper + 'def unsigned_quote(', 1).replace(old, new)
tail_old = '        walletViews=views,nativeQuotes=quotes,commandSuffix=identity["identity"]["nativeCommandSuffix"],'
tail_new = '        walletViews=views,walletSelection=wallet_selection,walletPreflightProducer=ref(Path(__file__).resolve()),\n        nativeQuotes=quotes,commandSuffix=identity["identity"]["nativeCommandSuffix"],'
assert text.count(tail_old) == 1
text = text.replace(tail_old, tail_new)
assert text.replace(helper, '').replace(new, old).replace(tail_new, tail_old) == original
target = root / 'retirement_source_preflight_v2.py'
with target.open('x') as file:
    file.write(text)
with (root / 'change-fragments.json').open('x') as file:
    json.dump(dict(helper=helper, old=old, new=new, tailOld=tail_old, tailNew=tail_new), file, indent=2)
print(json.dumps({'path': str(target), 'sha256': hashlib.sha256(target.read_bytes()).hexdigest()}))
