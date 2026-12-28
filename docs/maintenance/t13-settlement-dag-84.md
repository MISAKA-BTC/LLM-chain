# 統合84　EXECの暫定搬送と別枝再選択

基点 `22484895e3`。対象は [RFC-0014のリアルタイム生成](../rfc/0014-exec-schedule-and-capacity.md) と [RFC-0015の暫定履歴](../rfc/0015-dag-blocks-and-settlement.md#palw-exec-tx-settlement)。通常のEXEC生成・選択受理・撤回を静的に照合した。起動設定、許可枠、署名条件、合意規則、公開発効は変更していない。

## 通常経路

1. [生成者](../../kaspad/src/palw_round_producer.rs)の `produce` は選択親と発行世代、DAA、round、割当を照合し、未署名の候補を作る。[Recent](../../kaspad/src/palw_round_producer/realtime.rs) にはローカルの送信に成功した正規化後の注文を保存する。保持は最大2ラウンド、搬送元ごとに最大4096件。別の親、受付条件や合意インスタンスの変更で古い保留を取り下げる。署名済みラウンドの再使用は許さない。
2. **今回の修正**　搬送元の状態を一部読めないと、同一IDの別署名や別の有効な搬送元を持つ注文まで一律に待機していた。`revalidate_for_body` で署名込みの [取引hash](../../consensus/core/src/hashing/tx.rs) を照合する。別署名は通常の検査を続け、同じ署名と元の保持開始ラウンドを確認できる別の搬送元があればその根拠だけで重複を抑える。依存する取消とその親は一緒に残す。未確認の同一注文、入力参照だけでは判別できない依存関係、除外済みの候補の再利用は保留する。部分読取で保存済みの保留や期限は変更しない。
3. [受理](../../consensus/core/src/palw_state_v2/exec_carrier.rs) は `apply` から `apply_one` に渡し、取込可能な枠、割当、予約、元の公開情報、[権利の有効性](../../consensus/core/src/palw_state_v2/exec_carrier/tx_budget.rs)を確認する。消費時に予約を外し、消費記録を保存する。取込前に失効・取消済みの枠は使用できない。
4. [到着通知](../../protocol/flows/src/flow_context.rs) と [候補構築前の再照合](../../mining/src/manager.rs) は [選択受理履歴](../../mining/src/manager/selected_acceptance.rs) を読み直す。[通常の読取](../../consensus/src/consensus/mod.rs) の基準は選択先端と世代で、[設定解決](../../consensus/core/src/config/params.rs) は公開設定にも対応する。分岐時は旧受理を撤回し、競合する支出と親子関係を再判定する。再搬送する取引は新しい枝の通常受付を通す。
5. [認証済み仕事の履歴](../../consensus/core/src/palw_gc2/credit/history.rs) と [仮想先端の計算](../../consensus/src/pipeline/virtual_processor/processor/gc2_score_history.rs) では独立した正の仕事だけが確認深度・仕事量に寄与する。送信成功、EXEC数、DAAの進行で決済を前倒ししない。[別枝の履歴復元](../../consensus/src/pipeline/virtual_processor/processor/palw_historical_state_v1/recovery.rs) は共通点まで巻き戻してから新しい枝を古い順に適用する。

## 回帰の引継ぎ

新規3件はいずれも生成者の `realtime.rs` に収録。

- `unreadable_carrier_does_not_block_another_witness_or_reinstate_a_withdrawn_hold`　署名変更、手数料の位置、選択親変更後の保留解除。
- `verified_alternate_witness_cannot_clear_an_unreadable_original`　同一ID別署名が元注文の有効性を代替せず、元搬送元の喪失確認後に再選択できる。
- `unreadable_redundant_carrier_keeps_the_original_deadline_and_required_parent`　片方が読取待ちでも確認済みの重複を抑え、取消に必要な親と元の期限を維持。

既存の `candidate_is_not_acceptance_then_competing_spend_and_two_reorgs_restore_same_order`、`archived_fork_replays_only_the_two_suffixes_in_contract_order`、`restored_credit_suffix_preserves_ties_work_depth_and_uncredited_edges` を併せて確認する。今回は構文・差分・参照先の静的確認のみ。型検査、回帰実行、別枝の市場残高・注文・支払を含む全差分の復元実証、実時間性能の測定は未実施。次の隔離会期も[全46項目](../devnet/verification-46.md)を維持する。

GPT APIは合成例のreview 1件が完了。入力152、出力823、計975トークン。採否とハッシュは `../evidence/integrated-operations84/dag/notes.md` に保存した。
