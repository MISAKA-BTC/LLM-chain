# 統合83　DAG受理と受賞の接続

[原則](../PRINCIPLES.md)・[RFC-0015](../rfc/0015-dag-blocks-and-settlement.md)・[ADR-0015](../adr/0015-dag-awards-and-settlement.md)を参照。統合元 `41125a0d82`、T13新規Genesis。受理、選択、受賞、UTXO、決済を独立に扱う。[決済台帳](t13-settlement-closure-matrix.md)の同じIDへの補足であり、新しい義務に数えない。

## §3　通常受理・再送の実装

[常駐producer](../../kaspad/src/palw_producer.rs)の通常送信・保留済み原本の再送と[RPC](../../rpc/service/src/service.rs)の `submit_block_call` は[共通送信処理](../../protocol/flows/src/flow_context.rs)の `submit_rpc_block` を通る。内部生成は送信時に取引IDを再計算する。[P2P](../../protocol/flows/src/v7/blockrelay/flow.rs)の直接受信と親補完後の再提出も[通常の合意入口](../../consensus/src/consensus/mod.rs)の `validate_and_insert_block` から `BlockTask::Ordinary` を使う。送信元ごとのIBD・中継制限を維持し、双方で検証後に `palw_lane_relay_admits`、仮想状態処理へ進む。

- [依存処理](../../consensus/src/pipeline/deps_manager.rs)は同一hashのタスクを順に処理する。[本体受付](../../consensus/src/pipeline/body_processor/processor.rs)はその内側で状態を読む。初回のDB書込み後はデバッグ記録 `[dag-body] event=stored` を出し、BlockAddedと本体件数を一度更新する。ヘッダーだけの行は通常の本体検査へ進む。
- 本体保持済みの場合も[再送の照合](../../consensus/src/pipeline/body_processor/body_validation_in_isolation.rs)でトランザクションのMerkle rootとEVMの搬送条件を確認してから `event=repeat` を記録する。内容が一致しなければ新しい配送を拒否し、元の本体・状態を維持する。再送を受理しても元の仮想状態処理の機会を維持する。旧来の送信経路別のログには再送も含まれるため、初回格納数には `body_counts` を使う。pruning後に再格納した本体は再び格納記録を持ち得る。
- [回帰定義](../../consensus/src/pipeline/body_processor/br1_payload_delivery_tests.rs)の `concurrent_ordinary_deliveries_commit_one_body_and_retry_remains_idempotent` は2件を連続投入後に両結果を待ち、再提出を含む件数を確認する。`retained_delivery_rechecks_native_and_evm_bodies_without_replacing_the_original` は保持済みの本体との不一致、元の再提出を確認する。EVM有効時の既存回帰にも再送ケースを追加。Rust構文・差分のみ確認。実際の複数peerによる伝播は未実証。

## 受賞と適用版の照合

| ID | 通常経路・回帰定義 | 残る確認 |
|---|---|---|
| 0015/1/DAG権限 | [T13の起動](../../consensus/core/src/config/params/t13.rs)は旧DNSゲートの持込みを拒否。[DAG選択](../../consensus/src/pipeline/virtual_processor/processor/dns.rs)は現任sinkのDAAで旧投票の退役を判定し、退役後は旧anchorへ戻さない。[回帰](../../consensus/src/pipeline/virtual_processor/tests.rs)は `rfc0012_retirement_uses_incumbent_and_ignores_opposed_dns_anchor`。 | 旧reader以外の全生成入口の除去は別途照合。 |
| 0015/2/当選権利 | [最小版](../../consensus/core/src/palw_fast_worker_v1/minimal_review/award.rs)が元Final、予約、元の期限、開示と仕事を再読。[元の経済値](../../consensus/core/src/palw_state_v2/natural_target.rs)と[Ticket](../../consensus/core/src/palw_minimal_economics_v1.rs)は `target_equality_loses_and_signed_snapshot_cannot_be_retargeted`。[通常受付](../../consensus/core/src/palw_tb1/qf1_work_carrier.rs)は公開原本と正規の仕事所有者を確認。 | 原契約ごとの全target分岐と報酬先の比較を継続。 |
| 0015/4/一回性 | [適用処理](../../consensus/core/src/palw_state_v2/moe3_award.rs)は親の原資、同一ブロック内の利用状況、Claim・Work・原資・消費済み予約を照合。[GC2の所有者](../../consensus/core/src/palw_state_v2/gc2_original_receipt/consumed_owner.rs)で元の全幅Attemptを照合。`gc2_consumption_is_full_width_single_use_and_journaled`。 | RED、mergeset、別親への同一仕事の再掲の全経路は未網羅。 |
| 0015/11.1/受賞境界 | [状態遷移](../../consensus/core/src/palw_state_v2.rs)は `fold_terminal_court` 後に `moe3_award::apply`。元契約の `qf1_deferred_award_ready` を親と適用中の状態で比較。[Courtの回帰](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs)は `post_final_receipt_opens_award_and_later_refutation_preserves_receipt`。 | 全旧契約の入口と保持責任の照合を継続。 |
| 0015/11.3/発効 | [常駐役務](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining/award.rs)は候補DAAで `public_source_active` を要求。新規Genesisでは[契約選択](../../consensus/core/src/config/params.rs)がモデル設定を要求。`public_source_requires_the_candidate_admission_profile`。 | 実際の境界・4台比較と公開承認は別判定。 |

次の[全46項目](../devnet/verification-46.md)で§8の3peer照合、§11.3の4台照合を同一候補で記録する。選択枝から外れた受賞、後発反証、再取得と同期後の原本を含める。再送数やローカルの本体件数から自然受賞・決済を推定しない。
