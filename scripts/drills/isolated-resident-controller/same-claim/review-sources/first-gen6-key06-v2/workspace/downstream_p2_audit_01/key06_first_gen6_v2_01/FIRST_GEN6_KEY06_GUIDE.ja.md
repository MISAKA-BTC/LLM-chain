# 最初の Gen6 KEY06: 固定済み pre-capacity 経路

## 配送した入口

運用原本は `/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210/prepare_native_key06_plan_v2.py`、SHA-256 は `39ec0762a14f815344587ab15c6b04d99aa457eb3b2832474554bde44b5b182b`。今回の配送はソースと検証証跡のみであり、planner main、署名、送信、native CLI、RPC、clock、fleet 操作を実行しない。

この入口は、既存 Gen5 から native 選出された最初の Gen6 と、完了済み61物理feeの原点を固定する。後続世代、capacity採用後、GC2 installed context をこの入口へ読み替えない。全 operational dependency は確定 SHA で、PENDING は含まない。

| 接続 | 固定原本 | SHA-256 |
|---|---|---|
| tail funding | prepare_key06_tail_funding_v1.py | e19c3a7f04dd422f52601d29fb3d908368cec030a01f2da2e611bfa674c5e809 |
| current runtime reader | restart_same_claim_cohort_locks_v6.py | 522fa73e3ef744c0b398ba0700958f5847a850ffb2bdb674840a535a5f7cfc86 |
| future scope | prepare_native_worker_scope_future_v4.py | ecb8a5b2603e92c94ca4be9644a20f065a802aff6be49583c5b56b32a481d0cf |
| future worker | advance_same_claim_workers_future_v6.py | 2c59eebe65e0d5cbe68dde09d150e6687b523a60f07b2c819ef52b597972e9f3 |
| current KEY06 authority | native_key06_primary_authority_v1.py | 98fb1db674a76dd144953ba623863a7bc285f1ff2dbd45d37b3ace19e1ece8c0 |

すべて上記運用ディレクトリの原本を参照する。検証アーカイブ内のコピーを代替実行原本にしない。

## 実 source と準備の順序

原 physical receipt `continuation-cohort6-physical-fees-v4-01.json` (`40d61f38…`) と、原 plan `continuation-cohort6-physical-fees-v7-01.plan.json` (`5a5acf14…`) を保持する。後者の initial runtime は original owner recovery `93a742b1…`、runtime helper は v6 である。後続の fee executor 名で原 producer や履歴を書き換えない。

root は現在の native ROLE 選出と unsigned successor を確認した後、同じ実 held source に対して次を連結する。source の具体的な block/blue/DAA、exclusive upper bounds、現在の cohort config、出力名は root の実記録から選び、ここでは固定値を作らない。

1. 元 `prepare_key06_tail_funding_v1.py` で完成済み61 physical allocation の四つの残余 grant を検証する。current runtime が original v6 の正規 descendant であることを確認する。
2. 元 `same_claim_role_preparation.py prepare-key06 --config <actual-cohort-config> --funding <tail-funding.json>` が出す12 command manifest を使う。署名・送信は root の既存 executor が担当し、原4 packet を保存する。
3. future scope v4 を actual current runtime/config と native exclusive bounds で準備する。
4. 本 planner v2 を保存済み commands/funding/scope の exact path+SHA で実行し、その出力 plan を future worker v6 の review/execute に渡す。

scope v4 の引数は `--runtime-context PATH --runtime-context-sha256 SHA --cohort-config PATH --before-blue INT --before-daa INT --out NEW_E_DIRECTORY`。

planner v2 の引数は `--cohort-config PATH --commands PATH --commands-sha256 SHA --funding PATH --funding-sha256 SHA --worker-scope PATH --worker-scope-sha256 SHA --maximum-children INT --max-wall-seconds INT --out NEW_E_DIRECTORY`。最大 children は3..16で、source + budget は scope の排他的上限未満である必要がある。

この planner は source が動いた後の原4 packet 再作成を許可しない。途中で一部が受理された場合、残る原 packet の現在親に対する4台 native preview は worker 内の authority98fb が行う。元 signed bytes、proposal、funding、command結果、intent を変更しない。

## 検証範囲

author と独立 reviewer がそれぞれ49/49を確認した。内訳は保存済み4台 native mempool と real wire の原19ケース、および first-path/source の30境界である。禁止 process/network API の試行は0、入力ファイル SHA は前後不変。

runtime-v6 `current_context` の実認証処理への接続を要求するが、unit fixture 内の returned context は明示した観測境界である。現在の実全履歴や native KEY06 受理を49 testsで代用しない。現物の原 physical/plan/config/owner は独立に read-only SHA・schema 照合済み。authority 自体の58ケースと実 worker-hook26ケースは別の既承認証跡である。

アーカイブの再現用 workspace は sibling relative layout を保持している。`workspace/downstream_p2_audit_01/key06_first_gen6_v2_01/test_first_gen6_key06_plan_v2.py --out <NEW_REPORT_JSON>` を `python3 -B` で実行できる。テストの `SHAPE` は保存した原23-case suiteから19ケースを選ぶ。元一般版用の未確定 pin 検査をこの first-path へ流用しない。

実際の native 選択受理、cohort6 KEY06の完成、後続Work、MOE3/POSITIONはこのソース配送時点では未成立として扱う。4台の鍵を同一利用者が管理している事実も変えない。
