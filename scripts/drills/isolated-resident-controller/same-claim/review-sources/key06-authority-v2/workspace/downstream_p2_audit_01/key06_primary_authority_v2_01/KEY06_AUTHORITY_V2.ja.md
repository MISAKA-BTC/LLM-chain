# KEY06 current authority v2 のproducer区分

`native_key06_primary_authority_v2.py` は、4枚の原KEY06 packetと元command/funding/seat/Bond/proposalを再検証し、現在親・candidate DAA・candidate committed rootに対する4台native previewを要求する既承認v1の後続版である。追加は次のproducer/authority対応だけで、その他の全function本文はAST比較で元v1と一致する。

| 原pending proofのproducer | 原pending proofのauthorityVerifier | v2での扱い |
|---|---|---|
| E/prepare_native_key06_plan_v2.py、exact39ec0762… | E/native_key06_primary_authority_v1.py、exact98fb1db6… | 原2つのpath/SHAを固定し、元metadataを保存したまま現在のv2で全証拠を再検証 |
| E/prepare_native_key06_plan_v3.py、保存済みimmutable ref | 実行中のexact v2 file ref | 後続のtyped producerとして全証拠を再検証 |
| その他、上記pairの交差、別path、欠落・改変 | 任意 | 拒否 |

Eは `/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210`。元v1とfirst planner v2は変更しない。現在の検証結果はv2自身を指すが、保存済みpending proofの元producerと元authorityをv2へ書き換えない。

後続planner v3自身がverifier v2をpinするため、verifier側にplanner v3のdigestまで埋めると循環SHAになる。v3はcanonical path・immutable path/SHAを検査し、別途その実plannerの固定ソースレビューを必要とする。path/SHAやPASS文字列をnative admission証明に使わず、全12command/intent、全4原packet、34,436 byte payload、元tail/61葉、実現在4peer pool/full-payload native previewを省略しない。

APIは `verify(c, observed, tx, intent, wire, callbacks)` のまま。返却schema、once-only actualIncluded、旧checkpoint9/10区分、selected parent DAAとcandidate DAAの区別、native previewのexact4 reply shape、元proposalの継続規則、unknown lifecycle拒否は変更しない。

author/独立レビューは81/81 PASS。元58ケースを新pairで再生し、元pairの全4packet/current preview、交差拒否、別path、SHA変更、symlink、元authorityの欠落、current preview異常、selected済みpacket、source本文同一性など23ケースを追加した。fixtureのkey/signature/receiptは明示したsynthetic public dataで、native暗号検証・実受理を主張しない。native/process/networkの外部呼出し、署名、送信、clockは0。

運用接続は別の新 `native_worker_producer_policy_v2.py` と、そのexact historical worker tupleに限定する。既配送policy v1とsame-cohort13は保存する。後続planner v3/future fee/tail/歴史scopeの最終tuple資格と、実4台native観測は別のgateである。
