# 同一 Claim GC2 運用ソースの統合

2026-12-10 / Asia/Tokyo

## 保存範囲と実行場所

このディレクトリは、既存隔離 P2 の同一 Claim を通常の native 経路で継続するためにレビューした運用ソースを保存する。今回の対象は元の GC2 11ファイル、親担当の cohort config 準備1ファイル、mempool 修正の後継10ファイル、offline reviewer 1ファイルの計23 Pythonファイルである。既存の他ファイルと元版は保持する。

実行の正本は `/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210`。各 helper はこのディレクトリ内の exact path/SHA と実 receipt の owner を pin している。repository 側のコピーは byte-identical なソース保存用であり、実行先を移したものではない。運転には正本の該当 helper と、その版・SHA・現時点に対応する新たな review/plan を使う。旧 helper が作った review や operation を新 helper の証跡へ付け替えない。

全コピーの source/destination/SHA-256/bytes、元 manifest、後継関係、レビュー参照は `GC2_SOURCE_PROVENANCE_20261210.json` に記録する。コピー時の検査記録は `/Users/wata/Downloads/palw-testnet-work/rdc-c462-completion-evidence-20261210/continuation-gc2-integration-01` に保存する。

## native の適用範囲

これらの GC2 helper は既存の隔離 P2 candidate `a614342e3e1f9f6b894407ab6ae8c76de5f4040a` と元の profile、現在の runtime lineage を保持する。通常の signed Job/opening、PLAN6/DEAL2、3 Panel opening、元の有限 funding/fee/期限と、4台の同一状態・native proof を検査する。GC2 install は同一 binary/profile の管理された再起動に限定され、新候補への binary switch や Minimal adoption を含まない。

別途資格確認した native 候補 `a243b386b100a4d3d029e5e0b0182f351bcaacff` のソース commit と artifact SHA は、この Python ソース統合では変更しない。既存 P2 の決済継続と、その後に実入力をそろえる Minimal cold adoption / lease / setup は別工程である。P2 の前提へ新 Minimal bootstrap lease や canonical setup を追加しない。

ユーザーは4 Node / Miner / Panel の鍵を一人で管理していると確認した。複数鍵・Panel・ノードの機能/会計検証を、第三者の実管理独立性の証明として扱わない。Minimal の positive resident gate に必要な非 Miner の独立 control group を作ったことにはならない。

## 実RPCの mempool 形式に対する後継版

親担当の実観測では、native mempool entry の必須 boolean は `is_orphan` である。旧 reader の `isOrphan` 参照が review で停止したため、新しい版で正規キーを参照する。`is False` の条件、欠落/別型の拒否、transaction ID・wire encode・fee・重複・4台一致・安定した selected point の条件は維持する。alias fallback や既定値は追加しない。

| 系統 | 元版（保存） | 後継の実行/準備入口 |
| --- | --- | --- |
| Gen5 worker pace | advance_same_claim_workers_locks_v6.py | advance_same_claim_workers_locks_v7.py |
| Gen5 ordinary batch | normal_replacement_batch_locks_v6.py | normal_replacement_batch_locks_v7.py |
| future worker pace | advance_same_claim_workers_future_v2.py | advance_same_claim_workers_future_v3.py |
| future paid group | advance_same_claim_paid_groups_v3.py | advance_same_claim_paid_groups_v4.py |
| future paid plan | prepare_native_paid_group_plan_v2.py | prepare_native_paid_group_plan_v3.py |
| future empty plan | prepare_future_empty_plan_v1.py | prepare_future_empty_plan_v2.py |
| GC2 worker pace | advance_same_claim_workers_gc2_v1.py | advance_same_claim_workers_gc2_v2.py |
| GC2 paid group | advance_same_claim_paid_groups_gc2_v1.py | advance_same_claim_paid_groups_gc2_v2.py |
| GC2 paid plan | prepare_native_paid_group_plan_gc2_v1.py | prepare_native_paid_group_plan_gc2_v2.py |
| GC2 empty plan | prepare_gc2_empty_plan_v1.py | prepare_gc2_empty_plan_v2.py |

表の元版は正本で保存される。repository に以前から存在する元版も変更しない。今回初めて保存する GC2 v1 の4後継対象も、原本の SHA のまま残す。v7/v3/v2 と consumer の exact helper pin をそろえ、更新した3 worker reader だけを後続の mempool 検証に使う。future_v3 の余分な末尾空行1行の除去も、最終 source hash とレビューに含まれる。配備後の追加整形は行わない。

`advance_same_claim_current_gc2_v1.py`、`restart_same_claim_gc2_v1.py`、native install / scope / runtime preparation、cohort config、既存の ordinary fee coordinator は、この mempool キー修正のために変更しない。手数料の支払元・元本・上限、期限、署名権、通常の受理経路を拡大しない。

## 依存と検証

正本の依存には、元の `restart_same_claim_cohort_locks_v6.py`、owner recovery、`native_stack_runtime_v2.py`、`same_claim_orchestrator.py`、`same_claim_cohorts.py`、native wire/worker/GC2 packet reader、typed runtime/scope、公開 topology と保護された設定・journal がある。これらは各 source 内の exact pin で検査する。正本の原本や履歴を repository コピーへ読み替える connector は追加しない。

元 GC2 境界は runtime 105件、controller 36件の offline 検査を完了している。mempool 後継版は、保存した4台の実RPC応答を使う3系統の production `pool_state` と79境界ケースを、transport だけを置き換えて検査した。wire encoder と ID 検証は実装を使い、最終79件は独立レビューでも成功した。最終結果は正本の `independent-native-mempool-shape-review-02.json`（SHA-256 `df9e1e287d03e659502d6edc6f892271b44c098fc9ed8be067781c50eab8bfd1`）。元の失敗 log、4台の raw response、元 plan/scope/submitted receipt、レビュー01も保存する。

既存 process guard の静的確認では、後継と coordinator の basename は元の拒否集合に該当しなかった。`scan_operators`、二重 lock、実 launcher/node identity の条件を維持する。この検査で live process scan や native 操作は行っていない。

このソース保存で native build、署名、送信、clock/permit 書換え、fleet restart、DB 操作は行わない。コピー後は source/destination SHA、既存ファイル不変、差分・空白を確認し、同一 bytes の全 offline suite を重複実行しない。実 GC2 受理、選択枝上の paid effect、同一 Claim の Final/Ticket、後続確認 Work、MOE3 決済、4台の POSITION 残高は、それぞれの実 operation/proof で判定する。
