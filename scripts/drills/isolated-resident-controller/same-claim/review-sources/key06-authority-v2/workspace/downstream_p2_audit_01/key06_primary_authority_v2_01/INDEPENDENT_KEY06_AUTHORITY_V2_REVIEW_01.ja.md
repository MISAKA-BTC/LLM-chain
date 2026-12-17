# KEY06 authority v2 独立レビュー

## 結果

固定された `native_key06_primary_authority_v2.py` に対して、ソース差分確認と禁止 API ガード付きの独立実行を完了した。81 件すべて成功、失敗・エラー・skip・禁止 API 呼出しは 0。入力 5 ファイルの SHA は前後一致した。native CLI、RPC、署名、送信、clock 操作は実行していない。

| 対象 | SHA-256 |
|---|---|
| native_key06_primary_authority_v2.py | e95a9c3ad59e84dafa1769cbff444c1d66eaa662b770cedea2da8187783502fd |
| test_native_key06_primary_authority_v2.py | 4f29ead9896afb89e3ea33f902ee460672ea94e82a72ceed8078c9eda69ad663 |
| independent-offline-boundaries-01.json | 3e621ec15deed26a3843a005633d48755df8e6b973827e540b09e1a0159a8a34 |
| independent-offline-boundaries-01.log | 75c06da21c3f26b60b7d3d3ca57d9590d6a95b45cde9808b07dc48c87d9d3a7d |

## 認証境界

初回 Gen6 の既存証拠は、planner v2 の exact SHA `39ec0762a14f815344587ab15c6b04d99aa457eb3b2832474554bde44b5b182b` と旧 verifier v1 の exact SHA `98fb1db674a76dd144953ba623863a7bc285f1ff2dbd45d37b3ace19e1ece8c0` の組を保持する。新 verifier を使って再検証しても、元の証拠の helper / authorityVerifier を書き換えない。両 canonical E パス、原本 SHA、schema を照合する。

後続 planner v3 の証拠は、canonical E/prepare_native_key06_plan_v3.py の変更されていない参照と、本 v2 verifier の exact 自己参照を必要とする。planner が verifier を pin するため、相互にファイル SHA を hardcode しない。これは後続 planner 自体の実装承認を代替しない。後続 planner の配送・資格確認は別途 exact bytes で必要であり、実際の carrier 認証は従来どおり全 12 command intent/result、4 枚の署名済み packet、4 つの独立した元 fee allocation、scope / source / candidate、全 payload と当該 edge の native 4-peer preview の再検証を通る。

新しい変更は producer_authority と二つの既存固定 SHA 定数、および retained の入口呼出しに限定される。その他すべての関数の AST は承認済み v1 と一致する。原本と新所有者の混同、同一 bytes の別パス、署名済み payload の置換、消費済み seat の再利用、現在の parent / candidate DAA / committed root の不一致を拒否する。

## 検証の限界

テストは明示的な synthetic public command/funding/packet graph と native transport の応答を使用する。実 codec、証拠再生、source guard、typed dispatch、preview 応答検証が実行された。実 KEY06 の native 受理、実資金移動、後続 planner v3 の配送完了を示すものではない。今回の 81 件で、この限定的な所有者 dispatch 変更を妨げる所見は残っていない。
