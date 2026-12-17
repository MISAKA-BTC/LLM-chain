# 通常登録の資金修復後に残り9処理を継続する

`normal_replacement_batch_locks_v11.py` は v10 から3箇所の参照名だけを `normal_owner_replacement_v2` へ変更した後継である。元 v10 のソース、失敗した実行、受理済み送金は保持する。参照名を逆変換すると元 v10 の SHA-256 `d30e90be6513f966a9f5ec5109c402bbeb757638bf774870a5d8c64400ca04f2` に一致する。

新しいバッチの SHA-256 は `6a73c181b748d42042e2af3ed22c6de8ff2cee70403e0b2a8ef163c5674d87e2`。この文書作成時点で新 v2 lifecycle helper と実資金修復は未完了であり、機械的な差分レビューを実登録の証拠として扱わない。

## 実行順序

root が、原 owner0 funding と新しい通常 topup の実受理を確認し、通常CLIによる2入力 self-send、修復後の未署名登録見積り、通常登録、4ノードの選択受理を完了する。各段階は別の本物の receipt を保持する。原 funding receipt の入力・出力・source を修復後の取引へ書き換えない。

その後、既存 owner0 funding の実 acceptance と、新しい owner0 registration の実 acceptance の2件を、この順序で `--prior-accepted` に指定する。`--stage registrations --count 9` で残りを準備する。続く処理は owners 1・2・3 それぞれの funding、registration、capability の9件である。

```text
normal_replacement_batch_locks_v11.py prepare
  --cohort-config ACTUAL_CONFIG
  --stage registrations
  --keys ACTUAL_EXISTING_KEY_RECEIPT
  --prior-accepted ORIGINAL_OWNER0_FUNDING_ACCEPTANCE ACTUAL_OWNER0_REGISTRATION_ACCEPTANCE
  --count 9
  --worker-helper-sha256 de26009d496b56076d970d58d8ea1305bd09e08148e419b06e752e72d2929845
  --scope-helper-sha256 f5cb7f28d6b8a8c0cedde234b3c8c904fd4647a30624ea5ed7ab0ec7e64bc61e
  --run-directory NEW_EVIDENCE_DIRECTORY
  --out NEW_BATCH_PLAN
```

実 plan の context、全 dependency、keys、親、元 calendar、2件の prefix と9件の処理順を照合してから、通常の `execute --batch PATH --batch-sha256 SHA --execute` を使う。whole-run の外側で同じ native/fleet lock を保持しない。個々の通常操作と self-locking pacer を root が直列に所有する。

## 保持する条件

元の `beforeBlue=5750`、元 ROLE release DAA、1処理あたりの最小3 childと最大16 child、残件分の署名前 reserve、同じ selected parent、全4ノード受理、元 fee ceiling、候補8件上限を保持する。必要 reserve は完了保証ではなく、実 native packing と時計は各段階で再確認する。

鍵の再生成、受理済み送金の再送、元失敗バッチの成功への書き換え、署名の自動再試行、旧担保の引出しを行わない。新 v2 の登録資金は返却可能な ordinary float と手数料上限を分けて示す。担保額と既存責任は元420P計画で固定したままである。

4ノードと全鍵の実管理者は1人である。この運転は既存隔離P2の機能・会計検証であり、独立管理者の参加証拠にはならない。
