# T13 常駐支払の共有予約と復旧　Codex②

基点は codex/t13-integrated の a450582c8f895d425b3190c9a8d2f35f25f5eb1e。3f6d0659c9 を含む。専用ブランチ codex/t13-resident-recovery。実装前の分担を以下に固定する。

| 担当 | 変更先 | 照合範囲 |
| --- | --- | --- |
| 主担当 | kaspad/src/palw_tb1_holder/fee_scope/debits、successor_exchange/funding/autonomy_policy、minimal_payment、必要な通常接続、PLANS.mdと本文 | 支払原本と共有予約間の中断復旧、認可と支払の再照合、統合 |
| wallet | wallet/input-reservations/src/shared と必要な同crateの接続 | 共有台帳の移行境界、列挙、固定、排他と加入検査 |
| cli | misaka/apps/cli/src/paid_submission/grant_book の加入処理だけ | 通常・最小レビュー原本の加入前検査、対象の固定 |
| signing | successor_exchange/funding/action_journal とその配下 | 署名中断、送信結果不明と再開条件 |

[担当仕様](t13-resident-reservations-goal.md) に従い、実動と公開操作は行わない。各担当が構文・差分を確認し、回帰定義とともにローカルに記録する。

## ①への引継ぎと初回移行

実装末尾は `f3665c9e987c1dc3fcb87878897c71a604fc5a84`。この後は本文と PLANS のみ。専用 worktree は `/Users/wata/.codex/worktrees/llmarket-t13-resident-recovery/LLMarket`。①はこのブランチの文書を含む先端までを一緒に統合する。wallet の加入形式、CLI の照合、worker の復元は一組で使う。選出・通信・EXEC・市場・外部RPC・Genesis・公開設定は従来の担当を維持する。採掘から再投資までは[前回の引継ぎ](t13-mining-cycle-handoff.md)を併読。

[原則](../PRINCIPLES.md)、[RFC](../rfc/README.md)・[ADR](../adr/README.md) の 0006、0012、0015、0016、0018〜0020 と元契約を基準とする。共有予約は支払元のローカルな使用制限に限る。合意受付、資産保護、署名者・定足数、支払先、手数料・サービス料・件数・入力総額・署名バイト上限、満期、原期限、発効条件は変更しない。

1. 初回だけ全参加ホームの旧writerを停止し、台帳・原本を保全する。従来と同じ UID、所有者専用の保存先、ホスト間で有効な flock、hard link、原子的 rename とファイル・ディレクトリの fsync を要する。別マシンのローカルロックだけでは共有できない。未参加ホスト、ブラウザ、未登録の旧保管先には同一入力・署名権・認可・予算を与えない。保存先間で鍵を複製しない。
2. 各ホームで `misaka palw payment-book status` を確認する。`standalone` は未加入、`legacy` は旧加入、`joining` は加入中、`ready` は全枠照合済み。証跡不足や領域異常は `missing` とエラー。旧加入では同じ台帳・ホーム・枠で全員が再加入する。新規台帳だけ `palw payment-book initialize --directory DIR --homes N` で個数を固定し、返る book を相互照合する。
3. 全ホームで `palw payment-book join --directory DIR --book ID --slot N --resident-directory ABSOLUTE_DIRECTORY`。slot は 0 始まりでホームごとに一意。通常、追加の後継、スポンサー、Ready・Court、最小レビューの原本を持つ**全ディレクトリ**を空の認可も含めて繰り返し指定する。常駐原本のないホームはこの引数を省く。既定外の `--wallet-directory`、旧 `--payout-journal` も列挙。旧版が記録していない別の場所は自動発見できない。単独運転の新版は `resident-root-v1-*` と照合用リンクで登録し、加入時に列挙漏れを拒否する。
4. 加入前に通常の署名済み認可、元の fee plan と追加条件、Ready 原文と Court の組、子委任、KEY の将来枠、最小レビューの各行、署名原本、入力順、既存予算を照合する。支払行に至らない旧 `tb1-source-v1-*` は移行前に当該旧原本から通常処理で完結させる。新版の中断記録が残れば当該workerで先に復元する。署名・原本の欠落は原本の回復が必要。旧複数入力行で個別の金額がない場合は総額、順序、鍵、署名形式までを加入時に検査し、個別UTXOに依存する署名の検査は通常workerで行う。
5. 加入者と原本の組、ディレクトリの dev/ino、Genesis・認可、初期の順序付き予約列を `resident-inventory-v1.json` と各 `resident-shared-inputs-v1-*` に固定する。共有側の `resident-enrollment-v1`、`resident-freeze-*`、`resident-owners-*`、`resident-enrolled-*` を全枠で照合して `resident-ready-v1` を確定する。中断時は同一引数で再開する。全員の ready と通常起動時の各原本の照合を待って新規支払を許す。加入・リンク修復だけで再送や再署名を認めない。加入後の原本・共有領域の差し替え、全証跡の同時喪失、台帳全体の過去への巻戻しは自動で安全に補えない。独立保管した原本と選択履歴を照合するまで該当権限は停止する。

## 通常入口、保存と復元後の観測

| 段階 | 入口と不変条件 | 中断・再編後の判定と観測点 |
| --- | --- | --- |
| 起動・Preflight | `Fees::open_in`、`FundingJournal::bind`、`Policy::mount`、最小レビュー `Policy::open`、`Debits::connect`。認可、保存先、初期列、全既存予約と末尾の次枠を照合。`job_preflight` で Job 入力と支払候補の競合、選択・virtual UTXO、先端・取込・読取世代を検査 | 役務選出・将来の支払成立は保証しない。撤回・分岐不明・IBD・ロック・世代変更では古い候補を使わず、次の通常 poll で再評価。失敗した入力を別用途に横流ししない |
| 予約単位 | `reserve_one`、`reserve_group`、最小レビュー `reserve` → `Debits::book_group` → `Membership::commit_resident`。Genesis 別の wallet と共通の outpoint、認可別の行番号・action をまとめ、認可自体の所有を一意にする。物理行の順序と内容は元バイト列の digest で拘束する | 最大64入力と各 action・行の合計最大192キー。複数入力の1支払は1件。KEY 予算は将来分を確保して実行時に重ねて加算しない。通常の wallet の件数上限は不変。別原資の別 Job は独立した権限と余力で続行する |
| ROLE owner 待ち | `pin_role_input` で `resident-source-held-v1-*` を先に保存し入力と専用枠を共有確保、`tb1-source-v1-*` と一致後に owner へ進む | owner 直前・直後の停止でも同じ入力・金額・action だけが継続できる。最終支払で入力分を重複請求せず、以後も両方の保留を検査 |
| 共有確定の前後 | shard 排他下で pending の全リンクを準備し、非公開の `resident-prepared-v1-{policy}` に版・Genesis・member・認可・開始行・原文・子委任・収入証跡を保存。共有 pending → held の rename が確定点。索引を同期する | `Image::resume` は元の codec で再導出。完全な準備または確定済みの同じ組だけを続行。確定直後の索引中断も復元。確定前に別の組が勝ったことが証明でき、ローカル確定行もない場合だけ未確定画像を破棄する。判定不能なら保持し、時間では解放しない |
| ローカル追記 | `resume_append` と `minimal_payment/recovery`。通常 `autonomous-reservation-*` と `autonomous-commit-v1-*`、レビュー `minimal-payment-reservation-*` と `minimal-payment-commit-v1-*`。子委任・収入証跡は元の順序で一致する不足分のみ補う | 行数・連番・金額・残枠と共有原本を照合後に準備記録を消す。応答不明、部分追記、追記直後の停止は起動時と `reload_if_pending` で復元。追加の後継支払・最小レビューの保留を個別に処理。欠落・別名・異なる原本を新しい認可として使わない |
| 署名 | `verify_held` または `verify_row` と現在の役務・原期限を再検査。`action_journal` の `funded-action-{action}.intent`、`.guard`、`.witness`、`.signed` と送信用原本を照合。GC2 は確定済み入力順を継承。将来の consistency 役務は `resident-consistency-v1-*` で予約と実フレームを対応付ける | 未署名は同じ予約・条件でのみ署名に進む。意図だけが残った場合、署名器が返した後で完全な保存前に止まった場合は再署名禁止。完全な署名原本があれば検証して同じ送信用データを復元する。署名済み入力は受理済みでも予約から消さない |
| 送信 | `check_shared_send`、`reserve_send_at`、`reserve_group_at` を Ready、ROLE・KEY、スポンサー、再接続、Final 冗長化・mailbox に接続。`funded-member-*`、`funded-dispatch-*`、従来の `funded-send-*`、別保管先の `funded-forward-*` を照合 | 送信前の試行予約で消費を確定する。外部公開前の停止、部分送信、応答消失も回数を戻さない。親・宛先・順序・同一署名列を追跡し、選択状態と元契約が許す場合に限り同じ原本を既存の待機・上限内で再送。通信の厳密な一回配送は前提にしない |
| 決済・再投資 | 採掘・G14・Final・自然受賞・報酬拘束・成熟・UTXO 決済は既存経路。`change`、`income`、`observe_job_payment` で支払枝、受理子、権限、成熟、残存 UTXO と使用済み予約を再確認 | 現行最小検証の直接再投資は元契約で認可され決済された適格 BFT 役務収入のみ。支払だけ撤回された場合も Job を再観測し、再決済まで候補から外す。未成熟報酬や POSITION を支出可能額に加えない。旧負債は受付時契約を保持 |

## 変更ファイル

基点から `f3665c9e98` までの Rust 50ファイルを以下のディレクトリ別に示す。文書は本書と `PLANS.md`。

- `kaspad/src/palw_tb1_holder.rs` および `kaspad/src/palw_tb1_holder/` 以下の `fee_scope.rs`、`fee_scope/debits.rs`、`fee_scope/debits/{recovery,shared,source}.rs`、`operation.rs`、`ready_fees.rs`、`reconnect.rs`、`successor_exchange.rs`。
- 同 `successor_exchange/` 以下の `duty_keys/key_relay.rs`、`resident_mining.rs`、`funding.rs`。
- 同 `successor_exchange/funding/` 以下の `action_journal.rs`、`action_journal/{dispatch,original,relay,tests/recovery}.rs`、`autonomy_policy.rs`、`autonomy_policy/{continuation,cycle,recovery}.rs`、`change.rs`、`edge_booking.rs`、`edge_booking/sponsor.rs`、`income.rs`、`job_preflight.rs`、`minimal_payment.rs`、`minimal_payment/recovery.rs`、`reservation_limits.rs`、`role.rs`、`role/enrollment.rs`。
- `misaka/apps/cli/src/paid_submission/grant_book/` 以下の `shared.rs`、`shared/resident.rs`、`shared/resident/{authority,evidence,ordinary,ready,tests}.rs`。
- `wallet/input-reservations/src/` 以下の `index.rs`、`lib.rs`、`payment_store.rs`、`shared.rs`、`shared/resident.rs`、`shared/resident/{commit,source}.rs`、`shared/roster.rs`、`shared/roster/{sealed,tests}.rs`、`wallet.rs`。


## 確認範囲と検証担当の手順

変更 Rust 全50ファイルを `rustfmt --edition 2024 --config skip_children=true --emit stdout` で個別に構文解析し、`git diff --check`、呼出元・保存先・復元先の静的照合を実施。追加の `#[test]` は40件。統合先 `883f7171db` と実装末尾の `git merge-tree --write-tree` で競合なし。型検査、ビルド、回帰・実動試験、実DB操作、署名、資金操作、公開発効、配備、push、統合は行っていない。今回の支払範囲で静的に特定した実装残件はない。**B04 の担保・検証量・資料保管・収録枠と支払入力の一括確保は未接続**で、別担当範囲。型・動作・障害時の実測、独立監査、公開可否は未判定。

検証担当は固定した統合版で以下を確認する。新規回帰は wallet の `shared/roster/tests` と `shared/resident/commit`、CLI の `shared/resident/tests`・`ordinary`・`evidence`、kaspad の `fee_scope/debits` と `funding` 配下。実ホームから隔離する。単体試験内の常駐登録先は一時 root 配下、複数ホーム回帰では専用の明示先を使う。既存の採掘・報酬・再投資、Ready、ROLE、KEY、GC2、再接続の回帰も維持する。

- 初回移行では旧・空・既存の通常/レビュー/Ready を混在させる。先行ホームの加入中に他ホームの wallet、CLI、worker の競合を試し、途中停止、同じ一覧での再開、欠落、順序変更、共有先交換、リンク消失を確認する。`last_member_checks_earlier_shared_inputs_before_any_client_may_spend` と `ordinary_and_review_inputs_are_protected_before_the_second_slot_is_ready` が入口。
- 予約では同一入力・同一認可枠・重複予算と独立入力を同時に提示。owner 前後、準備リンク直後、held 直後、索引前、収入証跡の途中、支払行と確定印の間、印の直後で停止・I/O エラーを入れる。`shared_commit_before_payer_append_only_resumes_the_exact_group`、`prepared_income_recovers_only_the_exact_unwritten_suffix`、`interrupted_minimal_payment_yields_to_an_independent_job_on_next_poll` で、原文・残枠・採用数・別 Job の進行を比較する。
- 署名と送信では intent・署名器戻り・原本保存・送信用コピー・グループの一部・送信直後で停止し再起動。`torn_intent_never_calls_signer_again_or_blocks_an_independent_input`、`unknown_group_attempt_survives_partial_timestamp_and_only_exact_order_retries`、`separate_sponsor_cannot_refund_a_lost_holder_attempt`、再投資の `selected_jobs_remain_observable_across_payment_only_reorg_and_restart` を含む。異なる原文、失われた証跡、分岐不明、期限外で新規署名・新規送信・予算復活がないことを確認する。

今回の作業で Devnet 会期は開始していない。今後の新規・再開・短時間・自動の各会期は[全46項目の正本](../devnet/verification-46.md)に従う。開始前に A01〜A13、B01〜B15、C01〜C07、D01〜D11 の46行を計画・実施・結果台帳に用意し、会期ID、commit・成果物、profile・契約・発効条件、入口、方法、証跡先を固定する。各行で観測・合否、未実施・部分・失敗・前提不足の理由と再開条件を記録し中断時も全行を照合する。全6有償モデル、6交代と第7世代、BFT全席停止、並列 Job、障害、経済・市場・同時負荷を含める。初回Final、自然受賞、拘束・成熟、UTXO決済、再投資、無人後続 Job、全体完成、公開再現は別判定。別会期や人手介入の結果を無人合格に合算しない。公開・署名・支出の承認条件を維持する。

| 同一会期の重点行 | 同じ Job・契約・受理子・選択親・世代・元期限に結ぶ証跡 |
| --- | --- |
| B04 | ホスト・worker・book/member・認可・入力・組・手数料・釣銭、確定前後と復元後の残枠。非支払資源も独立に照合できるまで行全体は保留 |
| B05 | 一方の原資枯渇・係争・中断中に他方の選択、支払、受理を時系列で記録。先行 Final・成熟・決済待ちがないこと |
| B08 | 署名者切替、署名・送信回数、原本の digest、宛先、RPC応答消失、再起動・再編で支払だけが残る場合と撤回される場合 |
| C03 | 要求、拘束、アンカー、成熟、解放、支払先 UTXO と frontier、重複・未成熟の拒否 |
| C04 | 元契約の Miner・Panel・BFT、MOE3 内部購入・POSITION・手数料・Burn・未払債務の最小単位の差分 |
| C05 | 決済済み適格 BFT 収入から次 Job への実使用、撤回・再決済、低活動時と最後の Job 後の独立原資での再開 |
| D10 | 通常CLIでの加入・status と wallet、Studio、WASM、外部RPCの切断復帰、受付・選出・Claim・Final・残高表示を同じ履歴で突合 |
| D11 | Devnet・Testnet・Mainnet の共通コードと設定・時計差、同じ履歴での受理/拒否根拠、予約・期限・資産差分。公開再現は別承認 |

## GPT API と分担の記録

主担当と子3担当が各自で公開可能な合成例を点検し、Agent Graph の共通予算・利用台帳でプレビューと送信時の入力ハッシュを照合した。GPT-6.3 Astra の implement は xhigh、別会話の review は high。各行完了。推論は出力の内数。合計は8件、入力1,262、出力79,489（推論49,037）、3.189656 USD。再計上なし。回答の自動実行なし。下表は採用した観点であり、実装・回帰定義・静的照合は各担当が手元で行った。独立監査は別判定。

| 担当・工程 | 入力ハッシュ | 入力 / 出力（推論） | USD | 採用した観点 |
| --- | --- | --- | --- | --- |
| 主 implement | `c4d76cdc8aa599e268dedd8130967c5ad295c4fd262b0e73d16dd934d55fc5e7` | 116 / 26782 (15798) | 1.072208 | 共有確定前の変更不可な準備記録、収入証跡・元の順番 |
| 主 review | `e9ed018985cb5fc21250c3455a71eddb37eef6a63b37a857e922c5086fc54815` | 159 / 1706 (290) | 0.069512 | I/O 結果不明と再編時の冪等性、期限による解放を禁止 |
| wallet implement | `8eafd3bf81162490e2be30b9e8ed1a62b98062595db1e96b1666be714858c9af` | 146 / 11685 (9523) | 0.468568 | 初期件数と順序付き予約列の固定 |
| wallet review | `02259c6b382f0727e1fcb3ec96f2a0f9a24ee7af6f8ab0f168881dca06634469` | 195 / 2874 (452) | 0.116520 | 未列挙の登録先と移行中の writer 排他 |
| CLI implement | `b2a5b4efab617289ba1f2e67ade795ac89dbbb56189e1e5c2126f2ba10734b95` | 117 / 17632 (12661) | 0.706216 | 十進連番の正規形・原文一致、欠番と別名の拒否 |
| CLI review | `e49c3d3392005eab88a42a68ccbf8b8bc5610d581fc8833b26ea2c04b1f6071c` | 165 / 849 (100) | 0.035280 | KEY 将来枠と実支払の重複排除、部分記録の検査 |
| signing implement | `60c54f4ad8fdf639b91eaa32bd319fb2e430b272df3c2c70bd7d885adfa13e2b` | 152 / 15208 (9895) | 0.609536 | 署名意図と独立した原本照合記録 |
| signing review | `36a99b7e34d3e2e515e59c10509030d91ffe305dc1bc238095b089c82e848e4f` | 212 / 2753 (318) | 0.111816 | 組内順序、送信記録、有限の試行枠 |
