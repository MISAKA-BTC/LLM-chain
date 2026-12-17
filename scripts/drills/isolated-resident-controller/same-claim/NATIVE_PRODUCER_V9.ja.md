# Gen5 の native proposal と実採掘本文の照合

## 対象と現物

この修正は、稼働中 a614342e3e1f9f6b894407ab6ae8c76de5f4040a の既存 P2、Gen5、ROLE blue 5750 より前の有限操作に限定する。4台と Miner / Panel の鍵は同じ利用者の所有であり、独立した運営主体の実証ではない。Minimal の bootstrap lease / canonical setup は前提に追加しない。

`E=/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210`。

既存 fee round010 の4取引は、held blue 5604 / header DAA 2801 から一度ずつ署名・送信された。旧 v8 の review は成功したが、execute の最初の観測で `four native template transaction bytes/order differ` により停止した。execute の出力ディレクトリ、miner intent、edge は作られていない。元の送信・review・失敗記録は変更しない。

| 現物 | SHA-256 |
|---|---|
| `ordinary-fee-coins/runs/cohort-0006-prep-000/round-010/submitted.json` | `ec98c1d74bc1b60616f90421771ee2bc9c7d54bf909a8476d1e5ae2e135ff5fa` |
| `continuation-cohort6-fees-v3-01-first/round-00/pacing-plan.json` | `651a3c81d3fee48080277d90dcfc5bb2271e9ae9b781019e91c689fa8331a103` |
| `continuation-cohort6-fees-v3-01-first-round-00-pace-review/review.json` | `851e3cff31eacf11a2b1f3527982fca515585f2cfb2934a49198e12859d5ea13` |
| `continuation-cohort6-fees-v3-01-first/round-00/execute-result.json` | `b2eacad9154179c182d786614400da88516ad50608f4142ce67375c6ef06cdb4` |
| `continuation-fees-held5604-pending4-readonly-02/readback.json` | `5e387980af887603e18e7b5f5ab3732e9c1e24ff12f886a98e68812504f5879a` |

最後の保存済み readback では全4台が同じ親と4取引の pending bytes を持ち、4つの proposal はたまたま同じ3取引を選んだ。この一回の一致を、常に一致する保証として使わない。

## 原因と変更

native MiningManager の cache は各ノードのローカル状態で、既定の寿命は1000ms。weighted selector は `thread_rng()` を使う。さらに native heartbeat miner は transactionId 付き permit を受けると cache を破棄し、template を再取得する。Node1 の事前 proposal も実採掘本文を固定しない。

根拠は live source の `kaspad/src/palw_heartbeat_miner.rs::mine_one`（permit / cache clear / required transaction / native submit）、`mining/src/cache.rs`、`mining/src/manager.rs`、`mining/src/block_template/selector.rs`。正確な source pin、行・関数と既存 Metal の責務は同梱 `NATIVE_TEMPLATE_PRODUCER_BOUNDARY.ja.md` に示す。Metal は native が出した nonce work を解くだけで、本文の選択を行わない。

新しい `advance_same_claim_workers_locks_v9.py` は各台の raw proposal を保存し、その一致を合意条件にしない。全4台の selected parent、next blue / DAA、pending wire / fee、native/public UTXO、process identity、profile、clock / origin の一致は従来の検査を維持する。

各 edge 前に、全 pending transaction を通常送信の元 intent / UTXO、または既存 worker journal / packet / current-turn native eligibility に照合する。旧 v8 が未選択 worker に置いていた `None` は、今回の許可 pool に認めない。保留中 worker が現在の turn で適格でない場合は停止する。この追加条件は Gen5 の範囲内であり、future / GC2 の適格性を推測して拡張しない。

Node1 の proposal から既存と同じ transaction anchor を選び、1辺の通常 native permit に渡す。edge intent には許可した全 ID → wire / fee / authority と raw proposal を保持する。実際の4台共通 selected body を取り直し、次を確認する。

- 先頭に native coinbase が1個だけある。
- 非 coinbase の ID を元 bytes から再計算し、重複・既に included の ID・未知の ID を拒否する。
- 全非 coinbase が事前の許可 pool の完全な部分集合で、wire が一致する。
- required transaction を実本文が含む。空 pool の proof edge は coinbase のみ。
- 元の直近親から1辺だけ進み、事前に確認した next blue / DAA に一致する。

本文の順序は実際の selected body から記録する。inclusion index、後続2 child、native acceptance history、input 消費、output 金額/script の証明も実本文を起点にする。最後と closing 再観測の両方で pool が空であることを要求する。proposal との一致を記録する補助 flag は wire と順序の両方を比較する。

これは Python の観測契約の修正であり、native selector、Mass、台帳検証、permit、署名対象、clock writer、責任資金や報酬を変更しない。外部から template を強制する処理はない。

## Node1 producer の環境検査

保存済み argv は Node1 だけに heartbeat miner address がある。ただし native CLI は `KASPAD_PALW_HEARTBEAT_MINER_ADDRESS` も受け付ける。既存 driver の公開環境 filter は `KASPA_` を含むが `KASPAD_` を含まず、古い記録でこの名が無いだけでは不存在を証明できなかった。

v9 は pin 済み `native_stack_runtime_v2.py::process_environment/public_environment` を再利用し、一時的な allowlist view にこの正確な公開名だけを追加する。全4台でこの override の存在を拒否し、残る公開環境を元の認証済み record と比較する。最後に PID / start / argv / mapped binary を含む元の process_set を再照合する。既存 module や歴史上の expected environment は書き換えない。新たな環境値を receipt に記録しない。

## 凍結した新しい実行ファイル

| 新しい E 直下ファイル | SHA-256 |
|---|---|
| `advance_same_claim_workers_locks_v9.py` | `de26009d496b56076d970d58d8ea1305bd09e08148e419b06e752e72d2929845` |
| `ordinary_fee_coordinator_v4.py` | `3d38825044a1ad128dd629807080c21ecd8a108ec2ebc13f45d17913413e9b6f` |
| `normal_replacement_batch_locks_v9.py` | `3e302ff282c14cafde25ebff9ab4f61a017080f284dfe4a28d0a6bdf7404b484` |

coordinator v4 は v3 の worker path / SHA と正しい版名の文言だけを更新した。`check_plan`、元 action / rolling input、署名・送信、`pacing_plan`、`accept_round`、physical / bind は同じ処理である。replacement batch v9 は PACER の basename 1箇所だけを更新し、準備時に実 SHA を受け取る既存の厳密な guard を維持する。財務・順序・元の completed prefix・partial intent の扱いは変更しない。

## root の再開順序

現在の round010 は再署名・再送信しない。元の pacing-plan を使い、**新しい v9 の review を作ってから execute** する。旧 v8 の review は新しい helper の review として使えない。

1. `python3 -B E/advance_same_claim_workers_locks_v9.py review --plan E/continuation-cohort6-fees-v3-01-first/round-00/pacing-plan.json --plan-sha256 651a3c81d3fee48080277d90dcfc5bb2271e9ae9b781019e91c689fa8331a103 --out E/continuation-cohort6-fee-round010-v9-review-01`
2. 同じ helper の `execute` に同じ `--plan` / `--plan-sha256`、新しい `--review .../review.json` と実測 SHA、`--out E/continuation-cohort6-fee-round010-v9-operation-01` を渡す。
3. PASS 後、`ordinary_fee_coordinator_v4.py --cohort-config E/continuation-replacement-config-v6-01.json accept-round` に、元 physical plan `continuation-cohort6-physical-fees-v7-01.plan.json` / SHA `5a5acf14e8830461fc4da29d275461709c1c84fd4a1ca74bf13f48e00aed9ee9`、元 `round-010/submitted.json` / SHA `ec98c1d74bc1b60616f90421771ee2bc9c7d54bf909a8476d1e5ae2e135ff5fa`、新しい `--pacing .../operation.json` と実測 SHA を渡す。

上記の `E/` はこの文書冒頭の絶対パスへ展開する。`accept-round` の元 CLI option は `--submission` / `--submission-sha256` / `--pacing` / `--pacing-sha256`。成功時の出力は元 `round-010/accepted.json`、`round-010/selected-four-nodes.json`、当該 round の `ordinary-fee-coins/allocated/` receipt である。

pacer は validation → fleet の2 lock を自分で取得する。coordinator の `execute` / replacement batch を同じ lock を継承した外側から包まない。accept-only は子 pacer を起動せず、root が既存の両 lock と writer 排他を保持して実行できる。元の round010 が selected acceptance で閉じるまで、新しい coordinator `execute` に入らない。

以降の未署名 round は v4 `execute --pacing-helper E/advance_same_claim_workers_locks_v9.py --pacing-helper-sha256 de26009d496b56076d970d58d8ea1305bd09e08148e419b06e752e72d2929845 --scope-helper E/prepare_native_worker_scope_locks_v6.py --scope-helper-sha256 f5cb7f28d6b8a8c0cedde234b3c8c904fd4647a30624ea5ed7ab0ec7e64bc61e` を使う。元 plan と明示した有限 round 数を保持し、新しい evidence directory を指定する。

## 検証と残る制約

focused offline suite は作者・独立 reviewer とも65/65 PASS。同一 report SHA は `c2bbe467c53db391dbc644d2a470244b59dd1c345ec08c51a612a9ee4abd35bb`。テスト `review_native_producer_v9.py` の SHA は `07e63671b21c007ec2c61736053262fde5e2222da4fd2893931406288c652aa0`。実行方法は `python3 -B review_native_producer_v9.py --out NEW_REPORT.json`。既存の report は上書きしない。

実保存データは4台の raw pending bytes、4 proposal、元 plan / submission、旧 v8 の認証済み before からの明示した projection。異なる proposal set / order、再選択された実本文形、acceptance / UTXO の後続応答、OS の NUL 環境 buffer は明示した synthetic transport で試験した。新 observe が呼ぶ変更のない base.observe は、旧 review で検証された保存結果を境界入力として与える。scope ancestor reply もテスト用 transport であり、この suite で新たな native admission や選択を実証したとは扱わない。native / process / network / sysctl / signing / clock の実呼出しは0。

初回 report01 は64/65で、`stopAtDaa` を正しく拒否した既存処理のエラー文言をテスト側が誤って想定した1件。ログを残した。report02 で実際の拒否文言に合わせた。独立レビューの指摘で proposal-match の補助 flag に順序比較を加えた前後の source pin も保存する。

元 physical plan は65取引・61 leaf・通常 fee 合計16,250,000 sompi、各候補 Mass は native 500,000 の半分以下、最大4独立支払元のままである。各 round は最大16 child、blue <5750 / DAA <2957、元の wall 上限を維持する。16 は余裕の保証ではなく上限であり、native weighted selection やサービス搬送による実詰込みを実測する必要がある。

未知の取引が観測後に本文へ入った、worker が今の turn で不適格、source / process / clock が変わった、proof tail や期限が足りない場合は HOLD。すでに native child ができた場合も証拠を残し、その edge を自動でやり直さない。本書と offline approval は実採掘・受理・MOE3 決済・POSITION 成立を示さない。それらは root の新しい実測 receipt で判定する。
