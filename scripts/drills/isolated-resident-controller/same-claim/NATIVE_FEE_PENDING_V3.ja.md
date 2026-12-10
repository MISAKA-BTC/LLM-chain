# 同一 ordinary fee 計画を複数の選択子で処理する v3

## 対象と現在の停止点

元の `continuation-cohort6-physical-fees-v7-01.plan.json` SHA-256 `5a5acf14e8830461fc4da29d275461709c1c84fd4a1ca74bf13f48e00aed9ee9` を保持する。総数65取引、61個の物理leaf、ordinary fee上限16,250,000 sompi、beforeBlue=5750 / beforeDaa=2957、各mixed-worker操作の最大16子を変更しない。

親セッションは round-009 の受理・allocated保存後、次の未署名境界で元coordinatorだけを停止した。停止点は blue5604 / DAA2801、受理済み10取引は4 pool + holder1 leaf6個。停止receiptは `continuation-cohort6-fees-v2-boundary-stop-01.json` SHA `b0f2da677e328dcb0998271ff7b293e187e82ccca63e6ff594b72cda16979c46`、最後の受理SHAは `ff6ba1c7f729785051cf26d5f18da172b0426fe046ee772f999cc272acdd0736`。未解決intentはないとの親の実読戻しを前提とし、実行前に親が新しい公開状態を照合する。元の未署名reviewも保存し、新しいreview番号を使う。

## 変更する範囲

`ordinary_fee_coordinator_v3.py` は cohort + workers の場合だけ、最大4つの別payer・別input・別labelを同じheld親でpendingにできる。各取引のcompute/transient/storageはいずれもnative block上限500,000の半分250,000以下でなければならない。合計massはpending全体の値として明記し、単一blockへの包含権限にはしない。

元のnative quoteはsource、payer、payee、amount、fee、rolling inputを照合する。新しいsend前にも、元の `progress` / `next_actions` から未処理actionと入力を再構成し、reviewと完全一致することを要求する。新reviewの実v3 producer、選択したaction集合、mass policyを照合する。古いv2のreviewをv3送信へ転用せず、同じintentを再署名しない。

新executeは `advance_same_claim_workers_locks_v8.py` SHA `65bde0df18c474acb08f3591eefe4ae9f3c4c61e32dbfc7ec868a6e06762320b` と `prepare_native_worker_scope_locks_v6.py` SHA `f5cb7f28d6b8a8c0cedde234b3c8c904fd4647a30624ea5ed7ab0ec7e64bc61e` を厳密に要求する。v8の各native template/subset、worker資格・保護fee点、完全な本文、全primary受理、包含後2子、final/closing両方の空pool条件を変更しない。nativeのblock mass、選択順序、署名本文、手数料、worker優先規則を変更しない。

review/send/executeの来歴とpending選択以外の関数はv2と同じASTである。native quote、元計画の依存source検査、progress、pacing-plan、厳密な9/10 checkpoint比較、4ノード受理・UTXO検査は元のものを保持する。cohort以外とordinary modeには従来の合計half-block方針を保持する。

## 実測が必要な残り予算

保存済みround-004の4候補は各storage約160k、合計640,301であり、4件を単一blockには収められない。残りleafは holder1=10、holder2=13、holder3=16、holder4=16 の合計55、最大4候補の16roundとなる。現在のquote成分が続き、3 ordinaryが入る子も成立するなら58子、最大2 ordinary/子の実packingなら61子が条件付きの最短となる。22 replacement操作を各3子と置くと合計124〜127子、最終blue5728〜5731、exclusive5750までの追加余裕は18〜21子である。

1 ordinary/子が続く場合は、55包含子 + 16round×2 proof子 + 22×3 replacement子 = 153子でblue5757となり、間に合わない。native service-turn/H1優先やweighted selectionにより一定throughputは保証されない。最初は必ず1roundだけ進めて実packingと実child数を読む。worker追加・proof不足・残り入力の新quoteによる変化を含め、その都度見通しを更新する。sourceBlue+16<5750 と実際のnext DAA<2957は維持し、blueからDAAを換算しない。

## 親セッションが行う最初の1round

以下は新しい出力先の例であり、既存同名出力があれば再実行しない。v3 source SHAは別manifestで照合する。coordinator全体にvalidation/fleetの外側ロックを持たせると、子scope/pacerの自己ロックと衝突する。親が他writer不在とheld状態を確認した後、単独で開始する。

```sh
RDC_E=/Users/wata/Downloads/palw-testnet-work/rdc-same-claim-settlement-20261210
/opt/homebrew/bin/python3 -B "$RDC_E/ordinary_fee_coordinator_v3.py" \
  --cohort-config "$RDC_E/continuation-replacement-config-v6-01.json" execute \
  --plan "$RDC_E/continuation-cohort6-physical-fees-v7-01.plan.json" \
  --plan-sha256 5a5acf14e8830461fc4da29d275461709c1c84fd4a1ca74bf13f48e00aed9ee9 \
  --rounds 1 --pacing-mode workers --execute \
  --pacing-helper "$RDC_E/advance_same_claim_workers_locks_v8.py" \
  --pacing-helper-sha256 65bde0df18c474acb08f3591eefe4ae9f3c4c61e32dbfc7ec868a6e06762320b \
  --scope-helper "$RDC_E/prepare_native_worker_scope_locks_v6.py" \
  --scope-helper-sha256 f5cb7f28d6b8a8c0cedde234b3c8c904fd4647a30624ea5ed7ab0ec7e64bc61e \
  --out "$RDC_E/continuation-cohort6-fees-v3-01-first"
```

出力は新batchの `intent.json`、`round-00/pacing-plan.json`、scope/pace-review/pace各別directory、元runの次の新しいround番号のreview/submitted/accepted、最後の `completed.json` である。`completed.json.physicalComplete` がfalseでも1roundの完了はあり得る。61leaf全体の完了と混同しない。partially submitted、HELD_INCOMPLETE、未受理が出た場合は、その元submissionを保持して公開状態から再評価し、再署名しない。

## 検証の意味

実際の16 native quoteファイルと4 pool受理prefixを使い、元progress/next_actionsおよび新selection/review再検証を純offlineで確認した。既存v8の完全なacceptance_proofを、明示した合成selected-history/UTXO応答で2+2・3+1・1+1+1+1の包含分割として通し、欠落・重複受理、別の受理子、spent output、未消費input、reorgを拒否させた。合成応答を実native受理の証明として扱わない。native process/network/RPC/署名/clock/fleet操作はこの検証では0である。

Rustのmass合算とnative優先規則の出典は `NATIVE_PENDING_SELECTION_BOUNDARY.ja.md`、正確なsource/test/reportのSHAはmanifestに保存する。
