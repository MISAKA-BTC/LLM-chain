# T13 現行20 RFC・ADRと通常実装の対応

## 2026-12-29　Codex③　clients81

RFC 0004・0008・0011・0015・0016・0019のClaim別3台照合、再投資の受付点、取消競合と遅延応答を追記。 LLMarket 4f53ea8bb3、Studio a7e3840、手順c24bfdd。[通常経路・回帰と再開](t13-client-claim-payments-and-cancels.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-29　Codex③　clients80

RFC 0001・0015・0016・0019の旧資産再受理、親の凍結状態、外部履行原本と市場の保存順を照合。新たな支出権限・発効条件は追加しない。 LLMarket de5ee24035、Studio 671207b、手順64c1bca。[通常経路・回帰と再開](t13-client-journal-and-migration.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-29　Codex③　clients79

RFC-0004・0007・0008・0011・0015・0016・0019の市場通番、モデル候補、支払・役務の受理元と復元を追加。新規発効なし。 LLMarket 4b6e4fdb71、Studio f2b3835、手順32cb7c1。[通常経路・回帰と再開](t13-client-locations-and-classes.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-29　Codex③　clients78

RFC-0001・0004・0008・0011・0015・0016・0019の支払、役務再開、受領の再確認を追加。独立復旧と外部履行の現在照合は②待ち。 LLMarket 98b55c4827、Studio 4d5dac5、手順b37ee1c。[実装・回帰と再開](t13-client-dispatch-and-payment-path.md)。型検査・ビルド・試験実行は別担当。

## 2026-12-29　Codex③　clients77

RFC-0001・0004・0008・0011・0015・0016・0019の通常受領、送信記録、混在注文、後続Jobを更新。合意・発効条件に変更なし。 LLMarket bae54a6271、Studio 8fee2dc、手順8b0394a。[実装・回帰と再開](t13-client-pool-and-handoff.md)。型検査・ビルド・試験実行は別担当。

## 2026-12-29　Codex③　clients76

RFC-0007・0008〜0011・0015・0016・0019の通常読取を更新。clients75の規則更新の分類を訂正。初期Mainnetの新規モデル決議は追加と停止に限定し、MODEL_RULE_UPDATEは初期対象外。GC2CRT03は未発効。 LLMarket b78576121b、Studio df45e9a、手順c46ba11。[実装・回帰と再開](t13-client-authority-and-receipts.md)。型検査・ビルド・試験実行は別担当。

## 2026-12-28　Codex③　clients75

RFC-0004・0006〜0011・0014〜0016・0018〜0019 のクライアント照合を追補。モデル別数値規則の更新は未完。 LLMarket 667732ccba、Studio 724d99c。[実装・回帰と再開](t13-client-selected-envelope.md)。型検査と実行は別担当。

## 2026-12-28　Codex③　clients74

RFC-0001・0016・0019・0020の支払原本、取消再読と認可見積もりを接続。適用版と公開条件を維持。 LLMarket 06fb2c9d8c、Studio 6f77a61。[変更・回帰・再開手順と残件](t13-client-intent-escrow.md)。型検査・ビルド・実測は別担当。

## 2026-12-28　Codex③　clients73

LLMarket eee119ed44、Studio dbd4e40、手順722ffc4。0001・0004・0008・0010・0011・0014〜0016・0019・0020の操作別に追補。統合85の追加契約に旧版を自動昇格させず、選択履歴の不足と公開未発効を区別。[実装・回帰・再開手順と残件](t13-client-delivery-usage.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-28　Codex③　clients72

0001・0004・0008・0010・0011・0015・0016・0019・0020のクライアント入口を追補。運用上の事前検査、選択受理、支払と再開の証跡を区別。合意・公開条件の変更なし。 LLMarket f29b2f7487、Studio 3b10ab9、手順2fc16b1。[変更箇所と再現手順、未接続と検証範囲](t13-client-service-recovery.md)。型検査・ビルド・回帰実行は別担当。

## 2026-12-28　Codex③　clients71

0019 §§5・6・11と0020 §11.2の05〜08・29・32を追補。旧EOAとシャード署名の撤去、選択されたEXECと保存したJobの再読、混在注文の明細、受領記録比較を実装。 LLMarket 627472dc6a、Studio 623ced0。[操作別の実装、回帰、未接続と検証手順](t13-client-certified-attempts.md)。ビルド・型検査・実測は未実施。

## 2026-12-28　Codex③　clients70

RFC-0019の履歴・支払・§11を0001〜0005、0007、0008、0011、0014〜0017と照合。承認世代、数値規則、実行能力、原期限を別に判断する。 LLMarket 3286a9d725、Studio 0e696e6。[実装表、引継ぎと未実行回帰](t13-client-execution-contracts.md)。型検査・実動は未実施。


**2026-12-28 [clients51 の実装と引継ぎ](t13-client-completion.md)**　20組の入口・復元・検証担当への受入表を更新。新しい供給側は選択市場受理とPQ資産の読取に限定。合意・公開条件の変更なし。 実行検証は別担当。以下の旧記録は各対象版の時点を示す。

**最新の統合版**　[統合状況と残件](t13-integration-status.md)に、採用コミット、20 RFCの現在地、優先課題、実行担当への引継ぎを整理した。過去の件数・発効状況は記録時点のもの。

2026-12-26。基点は `56909e71efc5052f6462d2f4ecb2be73b00ad9a4`。調査時の作業差分を含むため、固定候補を作る際に各入口と有効条件を再照合する。[原則](../PRINCIPLES.md)を優先し、基点の祖先にない `78980b8305224fc28e2f04964f6cb43ae03e1ad5` の [常駐役務](../rfc/0006-tb1-randomness-and-release.md#resident-service)・[受付と性能検査](../rfc/0014-exec-schedule-and-capacity.md#resident-latency)も反映した。両節と対応するADRは調査時の作業ツリーにある。

**判定範囲は静的照合。** 「入口」は読んだ処理、「制限」はコード上の拒否・必須条件、「未確認」は通常経路全体の成立をまだ判定できない箇所を指す。未確認箇所は担当箇所を追跡し、不足がある場合に実装する。未発効の採択事項は新しい受付契約で扱い、提案・未決定値を既定値にしない。実装確認、候補での試験、公開発効、公開再現を個別に管理する。

### 2026-12-28　復元追補49

[通常起動・世代回収・同期表示・DAA照会の追加条件](t13-gc2-pruned-recovery.md#recovery49)をRFC-0018・0019・0020の引継ぎに追加。`327c43d29e` でCodex②の3コミットを統合。`d5c120170c` と `39a4c73312` で指摘4件と資料CLIのページ連結に対応。旧版との互換は従来の受付契約・読取・RPC形式で維持する。管理DB昇格後の旧版起動は許可しない。静的照合のみ。

レビュー基準 `a4277cbb4c`。下表の4件は実装・静的照合済み。[回帰名と定義元](t13-gc2-regressions.md)と[停止位置と外部観測](t13-gc2-pruned-recovery.md#recovery49)を参照。契約、発効条件、台帳、RPC成功形式は維持する。

| 指摘 | RFC・ADR | 通常経路と保持・再開条件 | 参照回帰 |
|---|---|---|---|
| P0 退役 | 0010・0018・0020 | 通常IBDの切替と同じ管理更新で旧DBの退役を記録。起動時と容量回収で登録行、退役記録、DB識別子、最終利用者の解放を照合。未登録の旧世代と未確認の資産を保持 | N166、R82・N240 |
| P0 起動 | 0001・0018・0020 | daemon・直接Factoryが現用ディレクトリと完全なGenesisヘッダを読取専用で検査。拒否時は旧版と原本のまま停止。成功後にv11を同期 | N243〜244、既存pq_db_compatibility |
| P1 同期表示 | 0011・0018・0019 | GC2有効時の安定した仮想状態を検査。必須sidecar欠落は両モードでinvalidDataHold。修復・再検証まで保留 | N241〜242 |
| P1 返金先 | 0015・0016・0019 | getUtxoReturnAddressは応答直前にConsensusManagerの現用と比較。交代時は成功・未検出・失敗を破棄しGenerationChanged。利用側は選択履歴から再照会 | N230、N245〜246 |

### 2026-12-28　復元追補48

[担当別の実装と再開条件](t13-gc2-recovery-48.md)は `79663c7f69` から `989d22156a`、`733ca7ba7b` までの差分。[保存・復元30項目](#t13-recovery-cases)は上からの順で照合。次表と[回帰索引](t13-gc2-regressions.md)は静的確認。すべて実行前。

| 復元項目 | 通常経路と再開 | 外部観測・回帰 | 引継ぎ |
|---|---|---|---|
| 1〜7 | daemon・Factoryの版同期、起動目録、コピー、再open、現用化。別所有者・途中世代の流用を拒否 | 起動観測、N06〜11、N159〜161、N198、N202〜208、N217〜220 | 実証担当が移行前後と旧版拒否を確認 |
| 8〜14 | UTXO移行、認証済み履歴と選択子、分割再生、GCと同期境界を照合 | 保持点、MuHash、選択枝、N123〜144、N179〜191、N201、N210〜215、N222〜228 | 同一枝でArchivalと比較 |
| 15〜20 | 後継役務の元委任、独立回、元期限、署名・曝露原本と未決責任の復元 | 回単位のcarrierと拘束、R01〜14、N113〜120、N210〜211 | 本体担当が新規TB1・EXECを受理履歴と照合 |
| 21〜24 | 未決の旧契約を補充、GC2の必須native欠落は拒否。資料、供給責任、bondを照合 | materialRecoveryと資料ページ、N15〜22、N93〜110、N199〜200 | 回収前後の所有者・残存参照を確認 |
| 25〜28 | 報酬の受理子、成熟・UTXO、外部決済と市場・MDCの履歴復元 | R15〜27、N85〜91、N170〜178、N183、N209〜216 | 本体・利用側は未確認時の再送を禁止し原本を維持 |
| 29〜30 | 受理V1/V2・同期RPC・CLI。選択変更後の成否を破棄 | N64〜65、N191〜197、N208、N221、N229〜230 | [同一会期の実証](t13-gc2-pruned-recovery.md#recovery48)と公開判定を分離 |

### 2026-12-27　復元追補47

[20組の追補管理表、通常処理、保管・再開、観測とAPI採否](t13-gc2-recovery-47.md)。[回帰索引](t13-gc2-regressions.md)はN123〜190を追加し、既存R79〜81を含め271件。定義照合のみ。過去の30項目に加えて以下を扱う。

| 対象 | 実装と再開点 | 引継ぎと判定 |
|---|---|---|
| 0004・0006・0011・0014–16 | Consensusの履歴分類、枝差分、状態再生、支払直後の子、旧CERT、再投資元の巡回 | N123–129、N134–144、N170–178、N183。未確認を未払いと扱わない |
| 0001・0009–12・0015–18 | 起動時の保存点、資源回復、選択子、元資料、配信用状態、管理DB v11と同期結果不明時の停止 | N130–131、N145–165、N168–169、N179–182、R79–81。切替前後に同一所有者を検査 |
| 0011・0015・0018–20 | 起点の同期書込み、仮想状態の再読、UTXO分割取込、預入索引の再構築、状態とMuHashの一括書込み | N184–190。応答喪失、資源待ち、コピー後の全行比較。公開前の完了印を検査 |
| 0018–20 | 圧縮再開、世代回収、起動中の理由と履歴再生状況 | N66、N132–133、N153、N166–167。[実測と両ノード照合](t13-gc2-pruned-recovery.md#recovery47)は検証担当へ |

### 2026-12-27　保存・復元の引継ぎ（追補46時点）

[保存・復元30件](#t13-recovery-cases)は25件を今回の変更で接続し、5件は既存経路を照合した。[回帰200件](t13-gc2-regressions.md)は定義・テスト属性・packageを静的に確認した。対象差分145ファイルについてRust 138ファイルの構文読取り、設定とPythonの構文、差分の空白を点検。ビルド、型検査、回帰、実ノード、長期物理容量、公開再現、独立監査の結果は含まない。

**初回起動前に更新前の停止世代を保全する。** 管理DBは全モードでv11へ進む。以前のバイナリには更新前の保全世代を用い、署名・曝露原本は最新状態を独立に照合する。保管先とバックアップ全体の巻戻しは同じ記録だけでは検出できない。Prunedも採択済み起点以降の再検証に必要な情報を保持する。容量上限では保留し、経過時間だけで消さない。同期保留、旧形式、再編、複数GC周期と同一会期の46項目は[統合検証手順](t13-gc2-pruned-recovery.md)に従う。

## 共通経路の変更と残る制限

| 経路 | 現時点の条件 | 実装の接続先と不変条件 |
|---|---|---|
| 有償役務 → 独立回 → Job | [委任の受付](../../consensus/core/src/palw_state_v2/fast_cycle.rs)と[Job受付](../../consensus/core/src/palw_state_v2/fast_jobs.rs)が[同一の契約版判定](../../consensus/core/src/config/params/fast_final600.rs)を使用。V2は有償Devnet限定。新設V3は全プリセットで無効。委任版、署名ドメイン、規則の識別、用途別の文脈を分け、Jobのwire版2は維持する。 | [V3の受付](../../consensus/core/src/palw_fast_final600/cycle.rs)はEXEC開始30秒前、V2は60秒前で締め切る。V3は比較用で公開値未定。旧契約の精算、発効境界、未決義務、1通番1件、先行Ready、容量、競合、再編を確認する。[観測器](../../scripts/ops/t13_resident_latency.py)を使用。全網の認証済み設定、継続運転と性能は未確認。 |
| EXEC割当 → 生成 | 基点でT12初回復旧か有償Devnetを要求していた箇所を、[共通の役務条件](../../consensus/core/src/config/params.rs)に変更。候補、選択、許可読取がT12のFence、隔離manifest、[Mainnetの有償TB1設定](../../consensus/core/src/palw_tb1/paid_profile.rs)をそれぞれ参照する。[履歴予約](../../consensus/core/src/palw_state_v2/exec_carrier/history.rs)には当該網のTB1容量を渡す。 | [境界回帰](../../consensus/core/src/config/params/current_protocol_config_tests.rs)を追加。設定値と発効点は変更していない。[生成器](../../kaspad/src/palw_round_producer.rs)での署名権、選択先端、保護slot、未使用許可、実測は未確認。 |
| EXEC_TX → 板 → 外部決済 | [Mainnet市場条件](../../consensus/core/src/palw_gc2/mainnet_market.rs)をCourt v3で固定。P2以後の[板照会](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/view.rs)と注文搬送には同じ契約を使い、外部払出にはさらにPublic Minimalを要求。 | T12、旧Court、隔離用の権限を相互に流用しない。新規の公開設定は未採択。実際の注文・決済・再編は未確認。 |
| GC2 → Pruned IBD | [IBD](../../protocol/flows/src/ibd/gc2_bootstrap.rs)と[起点照合](../../consensus/src/pipeline/virtual_processor/processor/gc2_pruned_bootstrap_v1.rs)は発効前の採択済み起点を使う。共通履歴があれば通常同期を優先。peerが提示した発効済みsnapshotの直接採用を拒否する。発効後は[独立に採択した論理世代の起動時復元](t13-gc2-pruned-recovery.md)を追加。通常の起動・再編は実機未検証。 | 4台の前身DBを含むローカル監査と、その後の再実行に必要な資料を要求する。実際のPruned再起動・IBD、長期の保存量と未決義務を検査する。 |

## 20件の入口と残作業

右端は実装後に[隔離会期の46項目](../devnet/verification-46.md)で照合する観測先。複数RFCをまたぐ項目がある。表の記号は試験結果を表さない。

| 仕様・決定 | 静的に確認した入口 | 制限・未確認事項と次の実装先 | 観測先 |
|---|---|---|---|
| [0001 原則・認可](../rfc/0001-principles-and-governance.md)・[ADR](../adr/0001-principles-and-authority.md) | [権限と発効規則](../../consensus/core/src/pq_accounts.rs)、[Falcon登録行](../../consensus/core/src/pq_accounts/falcon.rs)、[EVM認可](../../crypto/pq-auth/src/evm.rs) | [用途別の移行表](t13-pq.md)に沿い、登録・通常支出・独立復旧の世代を認可、送信、選択、復元で揃える。T12専用Fenceと新規Account・EVMの切替を分ける。並列処理時の直列同値性は未確認。 | B14、D07、D11 |
| [0002 規範実行](../rfc/0002-tensor-ir-kernels-and-runtime.md)・[ADR](../adr/0002-deterministic-kernels-and-runtime.md) | [有償実行](../../misaka/palw/remote/src/tb1_exposure/minimal_producer/execution.rs)はTIRの[位置別Trace](../../misaka/palw/tir/exec/src/node/decoder_trace.rs)・[Readout](../../misaka/palw/tir/exec/src/readout.rs)を利用。 | 実行・再実行・Courtに同じ規範版と入力を渡す箇所を全有償モデルで追跡。版更新、資源超過、再編時に旧キャッシュの再利用を防ぐ。 | A03、B01、B14 |
| [0003 Job・入力](../rfc/0003-jobs-tokenizers-and-generation.md)・[ADR](../adr/0003-jobs-and-tokenizer-contract.md) | [オフライン入力検査](../../misaka/apps/cli/src/paid_submission/input_inspection.rs)、[tokenizer](../../misaka/palw/base0/src/tokenizer.rs)、[GC2入力のderive_terms](../../consensus/core/src/palw_gc2/runtime.rs) | tokenizerの版、入力、位置、停止理由、支払上限を実受理時と再開時にも元のJobで確認。旧HEX64とGC2の入力復号を混ぜない。 | A02、A03、B01 |
| [0004 FOW1](../rfc/0004-fow1-execution-and-ticket.md)・[ADR](../adr/0004-execution-bound-ticket-and-work-identity.md) | [4種のRootとTicket](../../misaka/palw/tir/exec/src/node/decoder_work.rs)、[Original](../../consensus/core/src/palw_gc2/original.rs)、[自然選出](../../consensus/core/src/palw_state_v2/minimal_selection.rs) | 元の試行・Ticket・Workを[Final所有者](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs)から受賞まで対応付ける。同時当選・別枝からの再収録でも一回だけ消費することは未確認。 | A03、C01、C02、C06 |
| [0005 QF1](../rfc/0005-qf1-qwen3-execution-profile.md)・[ADR](../adr/0005-qwen3-execution-and-readout.md) | [lowering](../../misaka/palw/tir/lower/src/qf1.rs)、[位置別再実行](../../misaka/palw/tir/exec/src/node/qf1.rs)、[instance記述](../../consensus/core/src/palw_qf1.rs) | 登録された不変instanceに対し、全位置、EOS終端、Readout、局所反証まで追跡する。隔離入力と公開資格を区別し、[REVIEW_HOLD](../../consensus/core/src/palw_state_v2/bmr1/review_hold.rs)を維持する。 | A03、A04、B01、B10 |
| [0006 TB1](../rfc/0006-tb1-randomness-and-release.md)・[ADR](../adr/0006-threshold-randomness-and-custody.md) | [常駐Holder](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle.rs)、[用途別VSS](../../consensus/core/src/palw_state_v2/fast_vss.rs)、[共同Readyと受付](../../consensus/core/src/palw_state_v2/fast_jobs.rs) | 独立回に冒頭の制限。初回・交代で同じ新規契約を使い、失効した回だけを止め、未処理の資料と署名責任を旧委員ごとに復元する。 | A01〜A12、B05〜B08、B12 |
| [0007 BFT採択](../rfc/0007-bft-model-admission.md)・[ADR](../adr/0007-bft-only-model-admission.md) | [MAD2定足数](../../consensus/core/src/palw_tb1/mad2_quorum.rs)、[決議](../../consensus/core/src/palw_tb1/mad2_admission.rs)、[登録](../../consensus/core/src/palw_state_v2/common_admission.rs) | MainnetでBFTによる追加・停止後、既認可モデルの日常処理に再投票や委員常時稼働を要求する依存が残らないか確認。[任意画像の承認](../../consensus/core/src/palw_tb1/mad2_admission/metadata.rs)から配布・失効まで追う。 | B01、B06、D09 |
| [0008 G14](../rfc/0008-g14-panel-and-verification.md)・[ADR](../adr/0008-one-panel-independent-reexecution.md) | [選出席の追跡と再実行](../../misaka/apps/cli/src/paid_submission/selected_replay.rs)、[最小検証の候補規則](../../consensus/core/src/palw_minimal_review_v1.rs) | 版に応じた対象凍結、PANEL公開、生成者除外、一席の完全再実行を接続。事前ロード中の権限付与を禁じ、予備順位は元契約で許された場合だけ使う。 | A04、B09、B11 |
| [0009 Court・Final](../rfc/0009-court-and-claim-final.md)・[ADR](../adr/0009-bounded-court-and-verification-gated-final.md) | [Finalの受理記録と事後反証](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs)、[6時間契約](../../consensus/core/src/palw_state_v2/court6h.rs) | Final提出者の停止時に正規原本で中継し、選択受理を再照会する経路を追う。公開要求、反証、裁定、回収の原期限と旧事件の終端を保持する。 | A04、A05、B09、B10、D08 |
| [0010 資料供給](../rfc/0010-materials-and-funded-delivery.md)・[ADR](../adr/0010-public-materials-and-funded-service.md) | [供給条件](../../consensus/core/src/palw_tb1/material_supplier.rs)、[分割配送](../../misaka/palw/remote/src/tb1_exposure/exec_input/provider_archive_exchange.rs)、[応答期限](../../consensus/core/src/palw_state_v2/court6h_material.rs) | 未回答、遅着、同一資料の共有、後発参加時に供給義務・原資・保管予約を契約別に復元する。転送完了と期限内の選択受理の区別を確認する。 | A12、B10、C07 |
| [0011 合意credit](../rfc/0011-gate-c-and-consensus-credit.md)・[ADR](../adr/0011-independent-gate-c-certification.md) | [GC2認証](../../consensus/core/src/palw_state_v2/gc2_certification.rs)、[最小検証の認証](../../consensus/core/src/palw_state_v2/gc2_certification/minimal.rs) | 標準G14、旧契約、GC2/P2、最小検証GC2ごとに必要な承認と効果時点を元の履歴から復元する。最小検証の独立席要件を他契約に移さず、Finalだけで認証・決済を進めない。 | B11〜B13、C01、C03 |
| [0012 担保・予算](../rfc/0012-bonds-budgets-and-slashing.md)・[ADR](../adr/0012-role-bonds-budgets-and-slashing.md) | [初回配賦の事前判定](../../consensus/core/src/palw_bond_budget_v1/preflight.rs)、[Jobの予約](../../consensus/core/src/palw_state_v2/fast_jobs.rs)、[Court枠](../../consensus/core/src/palw_state_v2/court6h_job_capacity.rs) | 最後の一枠で競合したとき資金・手数料・役務・搬送・検証・保管が一括で成功か不成立になる経路を追う。期越えと再編で初回枠を重複取得せず、用途ごとに一度だけ解放する。 | B02〜B05、C07 |
| [0013 仕事量](../rfc/0013-model-work-accounting.md)・[ADR](../adr/0013-model-work-accounting.md) | [CCUの登録・履歴照合](../../consensus/core/src/palw_state_v2/canonical_ccu.rs)、[自然当選target](../../consensus/core/src/palw_state_v2/natural_target.rs) | MWA1本体は提案。§10の最小検証GC2ではモデル別targetの世代とJob固有の報酬原資を受理時に固定し、当選後・再編後に同じ条件を復元できるか確認する。 | B01、B15、C01、C04 |
| [0014 EXEC・時計](../rfc/0014-exec-schedule-and-capacity.md)・[ADR](../adr/0014-exec-capacity-and-consensus-clock.md) | [実時間生成](../../kaspad/src/palw_round_producer/realtime.rs)、[Heartbeat](../../kaspad/src/palw_heartbeat_miner/ordinary.rs)、[発効・割当](../../consensus/core/src/config/params.rs) | 共通化した`palw_schedule_candidate_valid` は64枠すべてEXECのmaskを拒否する。保護枠を残して自然当選間の供給を評価し、同一先端で重複収録を抑え、再編時には再評価する。起床周期から毎秒の選択受理を推定しない。 | A07、A08、B14、B15、D04、D11 |
| [0015 受賞・決済](../rfc/0015-dag-blocks-and-settlement.md)・[ADR](../adr/0015-dag-awards-and-settlement.md) | [受賞追跡](../../misaka/apps/cli/src/paid_submission/selected_award.rs)、[成熟時のUTXO・MuHash更新](../../consensus/core/src/palw_state_v2/moe3_award/maturity.rs)、[GC2支払記録](../../consensus/core/src/palw_state_v2/moe3_award/gc2_settlement.rs) | 同一Claimで自然受賞、拘束、成熟、解放、支払先UTXOを追う。[後続Jobの受付判定](../../misaka/apps/cli/src/paid_submission/follow_on.rs)は署名・資金調達を行わないため、通常workerが記録する役務収入の再投資と、独立原資による再開を分けて追う。 | C01〜C07、B05 |
| [0016 MOE3・市場](../rfc/0016-position-market-and-rewards.md)・[ADR](../adr/0016-position-economics-and-permanent-liquidity.md) | [共通の上場・板](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue.rs)、[注文の予約](../../consensus/core/src/palw_state_v2/moe3_order/batch/reservations.rs)、[MDC会計](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc.rs) | §11のMainnet候補は市場付きCourtを使用。未発効。上場から15合意分×40回、連続板、取消・約定・返金、POSITION入出金、内部購入の順に接続。高速化8項目と同時負荷を追う。[MDC-24](../rfc/0016-position-market-and-rewards.md#mdc24-mainnet-v4)の経済値は固定。旧発行表からの移行は別判定。 | C04、C06、D01〜D06 |
| [0017 停止・廃止](../rfc/0017-model-stop-and-retirement.md)・[ADR](../adr/0017-model-control-and-retirement.md) | [共通モデル制御](../../consensus/core/src/palw_tb1/mad2_admission/control.rs)、[恒久廃止の台帳](../../consensus/core/src/palw_state_v2/bmr1.rs)、[CourtSplit](../../consensus/core/src/palw_bmr1.rs) | Mainnet P2 v4の発効点以後の新規責任に40/60を固定。公開未発効。元契約の49/51を保ち、端数・分割回収・再編を照合。個別Court、可逆停止、BMR1の対象資産と保護対象を分ける。 | B01、B10、D08 |
| [0018 保存・IBD](../rfc/0018-storage-pruning-and-ibd.md)・[ADR](../adr/0018-bounded-storage-pruning-and-ibd.md) | [保存世代](../../consensus/src/model/stores/pruning_meta.rs)、[履歴](../../consensus/src/model/stores/palw_prefix_history_v1.rs)、[import判定](../../consensus/src/pipeline/virtual_processor/processor.rs) | 冒頭のGC2制限。共有blobを参照する各責任の終端まで保護し、複数GC周期後の空DB同期で状態root・原期限・決済位置を照合。提案段階の認証state mapを前提にしない。 | A13、B12、B13、C06、C07 |
| [0019 クライアント](../rfc/0019-clients-rpc-and-diagnostics.md)・[ADR](../adr/0019-clients-and-cause-preserving-diagnostics.md) | [RPCの役務観測](../../rpc/service/src/resident_observation.rs)、[署名journal](../../misaka/apps/cli/src/paid_submission/signing_journal.rs)、[有限の採掘系列](../../misaka/apps/cli/src/paid_submission/miner_series.rs) | 署名原本、未送信、選択受理、再編による撤回を区別。CLI、Studio、Wallet、WASM、外部RPCで同じ原因、再開条件、約定状態と支出可能額が見えるか追跡する。 | B08、B12、D09、D10 |
| [0020 移行・運用](../rfc/0020-devnet-release-and-migration.md)・[ADR](../adr/0020-devnet-activation-and-document-governance.md) | [規則設定](../../consensus/core/src/config/params.rs)、[通常ノード](../../kaspad/src/daemon.rs)、[台帳作成](../../scripts/drills/devnet_verification.py) | 旧33経路の[01〜11](t13-routes-01-11.md)・[12〜22](t13-routes-12-22.md)・[23〜33](t13-routes-23-33.md)は過去の調査。候補版で新規生成・受理、旧読取、未決債務、復元の必要性を再判定する。[網間の差](../devnet/network-parity.md)を同じ候補で記録する。 | A01〜A13、B01〜B15、C01〜C07、D01〜D11 |

## 今回の統合差分と残る確認

| RFC | 通常処理への接続 | 完了前に残る事項 |
|---|---|---|
| 0002、0005、0008 | [事前ロード](../../misaka/palw/remote/src/tb1_exposure/minimal_review_vote/preload.rs)をV3の受理済みJobに限定。既存の空き枠1件を使う。選出済み再実行は準備を中断できる。モデル、委任、設定、用途、import epochの一致を再検査し、完全再実行を維持。 | 7モデルの資格と6有償モデルの実行、入替時の資源上限、異議・Courtとの同一性。 |
| 0006、0014 | [Holderの巡回](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/turns.rs)を委任と用途別に分離。既存の公開義務を優先しながら先行準備を進める。後継委任と新規Job受付は別の処理で進める。 | 同じ周期の終端では通信待ちが残る。複数Jobや役務遅延下の待ち時間、同じ鍵の二重使用防止、長期再起動。 |
| 0016 | [市場起動検査](../../consensus/core/src/palw_state_v2/moe3_order/activation.rs)を候補と外部支払の検査に共有。[予約差分](../../consensus/core/src/palw_state_v2/moe3_order/batch/reservations.rs)の集約と[上場予想価格](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/indication.rs)の期限検査を追加。 | 公開用の時刻条件・締切乱数・価格帯の採択、同時負荷、決済と再編。 |
| 0018、0019 | [復元検査](../../consensus/core/src/palw_state_v2/fast_cycle/intake_restore.rs)を起動、状態取込、RPC検証に接続。終了済み委任も調べ、委任とJobの各受理時点で版を検査。[RPC](../../rpc/service/src/resident_observation.rs)の委任版と締切から観測対象を識別。 | 最小GC2のPruned同期には引き続き制限がある。対象版の実データによる取込と再編を確認する。 |

## 常駐役務の実装順と観測

1. [有限委任](../../consensus/core/src/palw_state_v2/fast_cycle.rs)と[先行準備](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle.rs)を新しい受付契約で結ぶ。委員交代は並行して準備し、新規担当の切替境界と旧担当の未決責任を別に保存する。委任・資産・通信・保管の上限を超える先読みをしない。
2. [fast_job_window](../../consensus/core/src/palw_state_v2/fast_jobs.rs)は既に独立回の規定通番、先行する共同Ready、両用途のround ID、受付締切を検査する。これを新契約でも維持し、同じ選択親で全予約を確定する。最初の組が不足なら保留し、公開済み乱数を見て次の組を選ばない。別原資・別容量のJobを先行Jobの成熟待ちにしない。
3. [選出席の処理](../../misaka/apps/cli/src/paid_submission/selected_replay.rs)でモデル版と資源を再確認する。凍結前にPANELを公開せず、選出前の先読みはモデル準備まで。元契約に沿った独立再実行、承認、未決義務、最初の適格位置でのFinal提出と選択受理を追跡する。通常運転でBFT再承認を追加しない。
4. 再起動・再編時は親子、用途、通番、予約、送達履歴を突合し、署名履歴を保全する。足りない義務に依存する処理だけを保留。閾値喪失時に必要な事前認証がなければ当該処理を停止する。
5. 同一ノードの単調時計で、Job予約受理→EXEC受理、Original・Claim受理→PANEL受理、Job予約受理→同一ClaimのFinal受理を別々に測る。順に30〜60秒、30〜60秒、5〜15分が開発目標。初回準備、受付前待機、4台一致、自然当選、成熟、決済も別記する。600秒の開始周期、平均当選目標、DAA、Heartbeat、1秒のEXEC搬送枠を換算し合わない。未受付、未完了、期限切れ、再編による撤回を記録し、確定した同一履歴で件数・中央値・p95・最大と資源消費を比較する。

この表の作成時点で新しい試験会期は開始していない。実装・事前検査が揃った候補で各会期の全46行を作成し、未実施・部分・失敗・前提不足は原因と再開条件を記録する。別版・別会期の成功を合算しない。

## RFC-0007の節別照合とBFT停止時の境界

[Mainnetの優先規則](../PRINCIPLES.md#palw-independence)・[RFC-0007](../rfc/0007-bft-model-admission.md)・[ADR-0007](../adr/0007-bft-only-model-admission.md)を適用する。選択台帳に保持された既存決定の読取と、現在の委員による新規署名を区別する。

| 節 | 通常経路と判定 | 残る確認・制限 |
|---|---|---|
| §1、§2 | [提案・投票・登録の台帳](../../consensus/core/src/palw_state_v2/common_admission.rs)の `record_opening`、`record_decision`、`apply_registration` を確認。初回予算計画は `first_lead_testnet12` の版と発効点を検査する。 | Genesisの登録と、追加提案の技術準備・YES・実効登録・初回採掘を別々に追う。Mainnetでの上場と同時の初回枠確保は未確認。 |
| §2.1 | [選択状態と表示情報](../../consensus/core/src/palw_tb1/mad2_admission/metadata.rs)に署名者と画像を検査する入口がある。 | 画像未供給・委員交代・再編時にID、数値、採掘権を保つ表示を各クライアントで確認する。 |
| §3、§4 | [技術互換](../../consensus/core/src/palw_tb1/mad2_admission/registration.rs)の `compatible_base` が新規TIRと登録済みHEX64の開示を分ける。[提案](../../consensus/core/src/palw_tb1/mad2_admission.rs)には任意の測定参照がある。 | 技術拒否を投票で免除せず、資料なしを測定合格に変えない。各モデルの登録時と再実行時の規範版は未実測。 |
| §5、§6 | [定足数](../../consensus/core/src/palw_tb1/mad2_quorum.rs)、[署名記録](../../misaka/palw/remote/src/tb1_exposure/mad2_ballot.rs)、[選択された有効YES](../../consensus/core/src/palw_state_v2/common_admission.rs)を確認。 | 自律Mainnetの追加提案とYES作成前に `preflight_model_addition` を追加。[新規TIR](../../misaka/apps/cli/src/paid_hex64/fresh.rs)、[登録済みHEX64](../../misaka/apps/cli/src/paid_hex64.rs)、[YES署名・集約](../../misaka/apps/cli/src/mad2_vote.rs)に適用する。既認可、停止、移行処理中の市場を再提案しない。同じ判定を外部の提案・YESの検証と[選択台帳への適用](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs)に接続。NO、反対票による矛盾の証拠、旧契約は維持する。実際の署名済み提案による再編・復元を含む実行結果は未確認。 |
| §7 | [停止対象と世代](../../consensus/core/src/palw_tb1/mad2_admission/control.rs)と[制限付き権限の判定](../../consensus/core/src/palw_state_v2/common_admission.rs)を確認。自律MainnetではBFTの停止解除を許可しない。 | T12の元契約での解除は別経路。停止対象の既受理義務、別名での再提案、他モデルの継続を同じ履歴で照合する。 |
| §8、§9 | [有償Winnerの受付](../../consensus/core/src/palw_tb1/qf1_original_carrier.rs)は有効な決定ブロック・記述子と生産者bondを参照する。処理時の委員署名を要求しない。[受賞時の役務持分](../../consensus/core/src/palw_state_v2/moe3_award.rs)は自律契約で委員・配分計画の双方が不在なら未配分を扱える。 | [回帰入口](../../consensus/core/src/palw_state_v2/tests/mad2_conflict.rs)に、委員不在でも元YESと正しい記述子で受付できること、停止後も原決定が残ること、Genesisの認可行だけで他の決定を流用できないことを追加。実際のBFT全席停止、G14、Court、Final、報酬、次Jobは未実測。 |
| §10〜§15 | §10の規定により、§11の世代、§12の更新決議、§13の試行選択、§14の切替、§15の受入条件は将来案件の再審査対象。 | 初回Mainnetに実行規則の変更投票や旧Claimの再認可を持ち込まない。 |
| §16、§16.1 | [委員交代](../../consensus/core/src/palw_tb1/mad2_rotation.rs)、[T12限定初回登録](../../consensus/core/src/palw_tb1/mad2_first.rs)、[世代別の担保・責任](../../consensus/core/src/palw_state_v2/bmr1/model_service.rs)は各契約で区別する。 | [TB1の後継権限](../../consensus/core/src/palw_tb1/common_role/handover/authorization.rs)は役務の責任。[世代設定](../../consensus/core/src/palw_tb1/common_role/handover/generation.rs)の前提に[自律Mainnet有償Genesis](../../consensus/core/src/palw_tb1/paid_profile.rs)を追加。T12は従来の初回登録、隔離網は元の専用条件を維持する。委員全席停止時の実動は未確認。 |
| 末尾のモデル別難易度・CCU | [仕事量の採択](../../consensus/core/src/palw_canonical_ccu_v1/admission.rs)と[元の決定と開示の再取得](../../consensus/core/src/palw_state_v2/canonical_ccu.rs)は、対象、meter、規範実行を結合する。 | [Genesisの作業条件](../../consensus/core/src/palw_state_v2/canonical_ccu/genesis.rs)を通常のJob、EXEC、Original、履歴検査に接続。Genesisを委員のYESに変換しない。起動可能なMainnet設定と新規TIRの初回提案の開示準備が残る。下記の発効条件を参照。 |

### RFC-0006 §9.2、RFC-0007 §16 の世代交代と役務鍵

- **設定**　Mainnetでは `MAD2MP02`、Genesisの有償TB1契約、復旧の署名対象、共通役務・採択の発効を照合する。後継規則はGenesis、直前のparams・schedule、発効順序、VSS容量を検査し、初回復旧の署名対象を変更しない。選択枝のROLEと委員会の存続期間を分離する。
- **委任**　[ローカル委任v5・v6](../../misaka/palw/remote/src/tb1_exposure/resident_authority/duty_keys.rs)はMainnet専用。v5はKEY02に限定する。KEY06はv6でP2の発効IDも固定する。所有者と作業者が自網のGenesis、容量ID、両指紋、期限、既存鍵、回数と資源上限に署名する。[CLI](../../misaka/apps/cli/src/minimal_services/authority.rs)と[Holder](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys.rs)は設定を照合する。後継鍵の登録と次世代開始の際は、選択されたROLE、受理ブロック、前任割当、規則ID、予約成立を再照合する。旧版の権限・隔離用支払枠を継承しない。
- **未発効**　公開設定・発効値・KEY02の合意形式は変更していない。Mainnetの初回から後継にわたる[選択辺の別版](../rfc/0006-tb1-randomness-and-release.md#tb1-progress)は署名対象・公開日程等の別途採択が必要。診断用の選択辺と隔離用FOLLOWの公開設定は引き続き拒否する。[境界回帰](../../consensus/core/src/config/params/current_protocol_config_tests.rs)と[署名委任の回帰](../../misaka/palw/remote/src/tb1_exposure/resident_authority/duty_keys/tests.rs)は作成済み。実行と無人交代の判定は別途記録する。

### RFC-0007・0013・0014　Genesisの作業条件と複数モデル

2026-12-26 の候補差分。公開プリセットにはモデル一覧も新しい役務設定も入っていない。採掘を開始できるという判定は保留する。

| 段階 | 通常の処理 | 拒否・保留条件と確認方法 |
|---|---|---|
| 設定と発効 | [初期一覧](../../consensus/core/src/palw_state_v2/canonical_ccu/genesis.rs)の順序、認証済みGenesisのTIR・artifact・登録者なしの条件、カーネル、tokenizer、プログラム、meterと容量を照合。発効点をまたぐ最初の選択遷移に保存する。 | 登録外クラス、重複、開示や作業量の差異は拒否。市場移行と容器の登録完了までは新規Jobを保留する。旧契約で異なる容器に束縛済みのクラスを上書きしない。 |
| 見積と受付 | [選択先端のRPC](../../rpc/service/src/resident_observation.rs)が発効後の参照を返す。[CLI](../../misaka/apps/cli/src/canonical_meter_quote.rs)は開示を照合し、Genesisと追加モデルの認可元を区別する。[通常受付](../../consensus/core/src/palw_state_v2/fast_jobs.rs)は署名された元の選択親と現在の両方を照合する。 | 参照の取得だけでは認可しない。採掘停止、退役、担保不足、原資不足、容量不足、期限超過は従来どおり検査。BFTの架空票・委員報酬・登録者を作らない。 |
| 複数モデル | [FastFinalのクラス条件](../../consensus/core/src/palw_fast_final600.rs)に、発効と同時にV3を使う新規設定の明示的な選択肢を追加。クラス欄をゼロにした設定全体から専用の識別子を計算する。固定クラスの既存設定は単一モデルのまま。 | この識別子をモデルIDとして受け付けない。JobとEXECは実際のクラスIDを保持する。設定だけで個々のモデルを認可しない。既存の発効値は変えていない。 |
| 再編・復元 | [差分検査](../../consensus/core/src/palw_state_v2/canonical_ccu.rs)が初回の発効点通過を要求。[通常の履歴読取と起動時](../../consensus/src/pipeline/virtual_processor/processor/minimal_gc2_activation_history_v1.rs)と[carriage読取](../../consensus/core/src/palw_state_carriage_rpc_v1.rs)が設定の全件と照合する。 | 未登録行、欠落、後付け、上書き、誤った容器を拒否。受付時のJobと現在の採掘権限を分けて検証する。実際のreorg・Pruned IBDは未確認。 |

#### Mainnet向けの通常経路と残る条件（2026-12-27）

[設定検査](../../consensus/core/src/config/params/validation.rs)は起動時に発効順と直前の設定を照合する。公開値のない配布版ではこの経路を有効にできない。以下の版はT13の実装候補であり、公開発効は未承認。契約の範囲は[RFC-0008](../rfc/0008-g14-panel-and-verification.md)等の採択済み要件に従う。

| 段階 | 通常経路 | 拒否条件と残件 |
|---|---|---|
| 初期モデル | [Mainnet用TIR登録](../../consensus/core/src/config/params/mainnet_tir.rs)は基底のモデル、原資、カタログ、初期クラスの登録内容を固定し、通常の型・費用審査に渡す。P2の作業条件とモデル、artifact、tokenizer、容器の発効点を照合する。 | 配布用のartifact rootと登録資料、実行上限、役務供給量は未設定。1ブロックの初期TIR登録上限は1件のまま。後続モデルの通常登録を要する。初回のPALWART3登録時に採択済みの根と照合する。 |
| 有償Genesisから世代交代 | [CLI](../../misaka/apps/cli/src/public_gc2.rs)と[ノード・ウォレット共通読込](../../consensus/core/src/config/params/mainnet_activation.rs)が有償契約と自律統治を要求し、世代交代とその後の各段階を照合する。 | 未設定のGenesis、T12用の共通役務、任意の上書き、試験用構成を拒否。別置所有者には[事前立候補・KEY06の公開資料中継](#roleintent20)を追加。T12専用中継は従来のKEY02に限る。 |
| Court v2 → P2 v3 → Minimal v2 | [Court](../../consensus/core/src/palw_gc2/public_court_activation_v1.rs)の復旧規則と初回容量、[P2](../../consensus/core/src/palw_gc2/public_activation.rs)の供給量と選択親、[Minimal](../../consensus/core/src/palw_gc2/public_minimal_activation_v1.rs)の直前の発効IDを分けて確認。[履歴読取](../../consensus/core/src/palw_state_v2/gc2_protocol_profile.rs)はMainnetのP2に対応するCourtを要求する。 | T12の従来版や隔離用設定で代替しない。[版・ネットワークの回帰](../../consensus/core/src/palw_gc2/mainnet_contract_tests.rs)は合成データによる型検査まで。配布設定での起動、4拠点DBの照合、再編・IBDは未実証。 |
| 市場と決済 | [注文候補](../../consensus/core/src/palw_state_v2/moe3_order/provisional.rs)と[収録候補](../../consensus/src/pipeline/virtual_processor/processor/template/market_window.rs)で選択枝の時計を参照。後述の市場付きCourtを経た場合に限り新しい発効条件を適用。 | 公開値、旧台帳からの移行と実際の時刻境界は未確認。下記参照。 |

#### 市場の発効と役務報酬の再投資（2026-12-27）

[RFC-0014](../rfc/0014-exec-schedule-and-capacity.md)と[RFC-0016 §11](../rfc/0016-position-market-and-rewards.md#batch-auction)の実装候補。以下の版は未発効。Mainnet用のGenesis、発効点、容量、価格帯、役務鍵、出金先を配布設定に追加していない。

| 選択履歴 | 受理・保存と復元 | 拒否・検証条件 |
|---|---|---|
| Courtのみ | [Court v3](../../consensus/core/src/palw_gc2/public_court_activation_v1.rs)は上場条件、EXEC_TX、時計、任意のV2払出条件を記録する。[保存形式](../../consensus/core/src/palw_state_v2/gc2_state_rows.rs)は最初の2版にフィールドを追加しない。 | 設定だけで発注・出金を許可しない。旧帳簿・既存の手数料条件の暗黙移行、網違い、資源不足、期限不一致、隔離MDC試行を拒否する。 |
| P2以降 | [発効処理](../../consensus/core/src/config/params.rs)はCourtが指定した同一の予定表、売買条件、burn、入金処理を設定。署名前、RPC、台帳、テンプレートで適用時点の契約を使う。 | 後発のMinimal以前は外部払出不可。再編時は元の契約で再判定。新規の市場と旧市場を混同しない。 |
| Minimal以降 | [会計](../../consensus/core/src/palw_state_v2/external_payout.rs)で選択済みのCourt、P2、Minimalと元の払出条件を照合。[RPC](../../rpc/service/src/resident_observation/payout.rs)・[CLI](../../misaka/apps/cli/src/market_payout.rs)・[SDK](../../misaka/palw/sdk/src/external_fulfillment/payout.rs)は最新と保護済みの履歴を確認する。 | 確定側が未発効なら保留。公開V2の観測4台、署名者、原資、手数料、nonce、送信記録と再編時の停止条件を維持。旧V1の受付範囲は変更しない。 |
| 役務収入から再投資 | [支払順の読取](../../consensus/core/src/palw_autonomous_income/drain.rs)と[RPC](../../rpc/service/src/resident_observation/reuse.rs)は元の支払要求が選択枝で途切れず、先頭8件に入った直後に正規順で支払われたことを確認する。[資金選択](../../kaspad/src/palw_tb1_holder/successor_exchange/funding.rs)は予約済みの原資を維持する。 | 支払先や額の変更、混合出力、履歴欠損、再編は未立証。走査上限は128辺と契約上限の小さい方。未予約時に独立した資金を使う場合と、役務収入を後続Jobで実際に使用する場合を区別。 |

[発効境界の回帰](../../consensus/core/src/palw_state_v2/moe3_order/activation.rs)と[支払履歴の回帰](../../consensus/core/src/palw_autonomous_income/drain/tests.rs)は型検査済み。Rust試験実行と稼働証跡は未取得。[RFC-0020](../rfc/0020-devnet-release-and-migration.md)に従い、MDC-24、旧債務の移行、上場40回から連続板、8項目の性能、同じ4台での履歴復元と再編、自然受賞から再投資・後続Jobまでを別々に判定する。

#### 初回公開5項目の実装境界（2026-12-27）

[RFC-0020 初回公開条件](../rfc/0020-devnet-release-and-migration.md)と[初回公開計画](mainnet-initial-1220.md)の対応。公開網の設定・発効と実動の判定は保留中。

| 項目 | 通常の入口と保持する条件 | 未確認・再開条件 |
|---|---|---|
| 初回配賦 | [初回Lead](../../consensus/core/src/palw_bond_budget_v1/first_lead_policy.rs)で新規Genesisの通常Lead先行利用を記録する。[署名前](../../consensus/core/src/palw_bond_budget_v1/preflight.rs)にも期の更新と失効を反映。T12の既存契約と初回EXEC専用の規則を維持。 | 初回枠の同時取得、期越え、二重取得拒否、復元後の台帳照合。 |
| 低活動時の報酬回復 | [後続Jobの見積り](../../consensus/core/src/palw_state_v2/moe3_award/gc2_confirmation/follow_on.rs)で元契約の仕事量、独立したアンカーの深度、資料枠を検査。[発注前](../../misaka/apps/cli/src/paid_submission/follow_on.rs)に進行中の仕事で足りる場合と探索未完了の場合は追加署名を保留し、選択枝更新で再評価。見積りから認証や成熟を付与しない。 | 最終有償Job後に独立原資を使って再開し、正規認証、拘束解除、決済と再投資を確認。 |
| Falcon | [初回設定](../../consensus/core/src/config/params/pq_fence/mainnet.rs)でGenesis、EVM開始、登録・支出条件、世代交代前の識別子を固定し、起動、復元、[CLI](../../misaka/apps/cli/src/paid_submission/falcon.rs)で照合。 | 承認済み設定は未指定。旧EVMの移行、緊急復旧の費用・権限、実支出の確認が必要。 |
| 上場市場 | [Court](../../consensus/core/src/palw_gc2/public_court_activation_v1.rs)のv3は従来の市場、v4は長期会計付き。v4の[市場条件](../../consensus/core/src/palw_gc2/mainnet_market.rs)は対象網と完全一致する審査済みの版に限定し、移行に必要な容量を先に予約する。 | v4の経済値は固定。実網の設定と履歴は未承認。15分×40回、連続板への切替、注文取消・約定・資産反映、同時負荷を計測。 |
| MDC-24 | [P2 v4](../../consensus/core/src/palw_gc2/public_activation.rs)で既存の資金条件と[移行履歴](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/history.rs)の識別子を結合。網、直前の選択親、状態root、発効DAA、板の全条件と既存の支払・債務を照合。窓から外れた発行済みIDを保持し、切替時に合意時計を検査する。 | 経済値は採択済み。直前履歴の承認は未了。発効時の親・時計、同じ履歴での二重払い防止、再編、Pruned IBDを照合。 |

[オフラインCLI](../../misaka/apps/cli/src/public_gc2.rs)の `mdc-funding` は過去のCourt設定と `--manifest`、`--rules`、`--parent-carriage` を照合する。照会時だけゼロの `funding_calendar_id` を指定できる。承認済みの移行履歴がなければ失敗する。`prepare` には取得した正確な値を明示する。照会は設定ファイルの作成、署名、送信を行わない。v4は実装候補であり、旧版とTestnet12の保存形式は維持する。

#### 再起動後の採掘・Final中継・資料保管（2026-12-27）

| 工程 | 通常実装と照合点 | 実動の合格条件 |
|---|---|---|
| RFC-0006 常駐役務 | [用途別期限](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/round_window.rs)で保管だけの旧世代、失効回、公開済みの回を除外。私信交換後は元の担当記録を要する。[公開](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/publication.rs)では保存済みの票と元の予約を確認する。 | 前世代の証拠を保持したまま再起動。EXECとPANELの一方が失効しても他の準備と次世代に必要な枠を維持できること。 |
| RFC-0003・0004・0015 Originalと受賞 | [登録スロットの再開](../../misaka/apps/cli/src/paid_submission/registration_resume.rs)で署名済み原本と落選を保存し、出力名を変更しても両予約を確認。[署名記録](../../misaka/apps/cli/src/paid_hex64_packet_journal.rs)でFinalと受賞の3取引を別々に保管。[受賞](../../misaka/apps/cli/src/paid_submission/selected_award.rs)は初回照合点と選択枝を追う。 | 保存の前後で停止させ、別名再開、原資変更、再編を比較。Intentだけが残った場合に再署名しない。落選後の再抽選や受賞の二重計上がないこと。 |
| [RFC-0009 §7.1](../rfc/0009-court-and-claim-final.md#final-relay) | [提出者](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining.rs)が保存後に署名済みの同じ3件を複製。[中継者](../../kaspad/src/palw_heartbeat_miner/local_mad2/final_relay.rs)は自分の選択枝で[対象・承認・元契約](../../consensus/core/src/palw_fast_worker_v1/minimal_review.rs)を再構成し、手数料入力、期限、同じ本文と選択親を再検査。 | 複製後に提出者を停止。受理済み、入力消費済み、撤回、未決Court、期限切れ、再編での再評価を個別に確認。署名前停止を代理署名で補わない。 |
| RFC-0010 資料の復元 | [FastCourtの予約](../../consensus/core/src/palw_state_v2/court6h_material_reservation.rs)と[共有保管](../../consensus/core/src/palw_state_v2/qf1_terminal_court/shared_openings.rs)で原期限、要求ごとの費用、未回答件数と重複排除した保管量を照合。 | 後発参加者の原期限、遅着、直接公開、同時要求、保管量不足を含め、通常処理と復元・差分再生の結果が一致すること。 |

##### MinimalのFinal中継設定

中継は明示した場合にのみ動作する。既存の常駐提出者と通常のHeartbeatノードを使う。保管先は管理者が事前に用意した正規化済み絶対パスとする。下記の識別子は実際の承認済み設定から取る。配置例は公開設定を提供しない。

| 場所 | JSONの必須フィールド |
|---|---|
| 提出者の役務ディレクトリ直下 `resident-final-replicas-v1.json` | `version` は1、`genesis`、`profile`、`payerPolicy`、`directories` は異なる2〜8個の宛先。各宛先に同じ署名原本を上書き禁止で保存する。 |
| 各中継ノードの環境変数 `MISAKA_HEARTBEAT_FINAL_RELAY` が指す設定ファイル | `version` は1、同じ `genesis`、`profile`、`payerPolicy`、手数料入力3件のML-DSA-87支払者の公開アドレスペイロード `payer`、受信先 `inbox`、独立した送信記録の保管先 `journal`、中継者ごとの送信上限 `maxSends` は1〜5。 |

`profile` はFastFinal600のID、`payerPolicy` は常駐発行設定のID。各JSONは16 KiBまで。複製先は提出者から書けて中継者から読める領域に限る。別ホストへの配送やストレージの権限設定は環境側で必要。各中継ノードは自分の記録だけを書き、提出者の署名鍵は受け取らない。複製失敗は警告して他の宛先と元の提出を継続する。複製前に提出者が停止した場合に他ノードへ未配送分が自動で届く保証はない。

同一網・Claimの送信記録を維持し、同じ親への再送を止める。上限は各中継者に静的に割り当て、全体では同じ案件について各上限の合計まで。元の提出者の発行上限は別途維持。上限変更、原本変更、部分記録、記録の穴は再送を許さない。中継権限の撤回は設定ファイルまたは対象原本を取り下げて行う。再起動時に元の送信記録を破棄・置換しない。送信の記録、取引の収録、手数料消費、選択枝でのFinal、自然受賞はそれぞれ別に確認する。

現時点の自動複製対象は常駐MinimalのFinal。旧契約のCLIは署名済み原本の復元まで。別拠点への配送、停止中の中継、再編後の復元、実台帳による再送抑制と性能は未実測。

### RFC-0014・0015・0016・0019　注文と約定の決済照会（order01）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と作業差分。採択済みの市場、取引、GC2の各設定を使う。公開網での発効点は変更しない。

| 遷移 | 実装と確認事項 |
|---|---|
| 候補選択 → 署名 | [通常のEXEC_TX](../../kaspad/src/palw_round_producer/realtime.rs)で保留中の指値と依存取引を区別する。枝変更・IBD復帰後に候補を確認し、未署名の空候補は同じ秒内に再照会できる。署名枠の再利用は許可しない。非annexでは署名可能時刻と後続ブロックでの取込可能時刻が異なる。毎秒搬送は未実証。 |
| 予約 → 最新残高 | [注文予約](../../consensus/core/src/palw_state_v2/moe3_order/provisional.rs)で未発効の注文、旧POSITIONの請求元と受取人、払出枠不足を検査する。[SDK](../../misaka/palw/sdk/src/moe3_position.rs)で親・root・保護点と残高の対応を調べる。売り注文の予約を二度控除しない。外部POSITION償還は未発効。 |
| 受付 → 取消・約定 | [上場時](../../consensus/core/src/palw_state_v2/moe3_order/batch/status.rs)と[連続板](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/view.rs)の履歴を同一注文IDで読む。上場時の売り手手数料は所有者・回ごとに確定する。単一注文から割り当てられない額や取消後に保存されない数量・期限には null を返す。 |
| 保護点 → 照会 | [保護点の検査](../../consensus/src/pipeline/virtual_processor/processor/gc2_virtual_v1/market_safety.rs)と[注文照会](../../rpc/service/src/resident_observation/order.rs)で公開世代・選択ブロック・保護ブロックを読取りの前後で照合する。外部支払の受領証は発行しない。 |
| 再起動・再編 → 再照会 | [CLI](../../misaka/apps/cli/src/palw_position.rs)は前回の座標を指定できる。過去のブロック、状態root、今回の選択枝との関係を検査する。前回の選択や取引が失われた原因を申告だけで確定しない。 |

`palw order-settlement --order <ID>` に前回の `latest.block` と `latest.root` を `--previous-block` と `--previous-root` で併記できる。RPCは `GetPalwFenceSchedule` の `moe3-order-settlement-v1`。キーは `TIP/ORDER[/PREVIOUS_BLOCK/PREVIOUS_ROOT]` で、各値はゼロ以外の128桁の小文字16進数。数量・金額・DAA・連番は10進文字列。状態のrootは各ブロック処理後のPALW状態を示す。

- 最新状態は `latest`、保護点は `safe`、その点の注文履歴は `settled`。保護点に残る未完了注文の個別約定でも、同一の約定記録は決済済みとする。注文全体は終端状態と全履歴の一致が必要。取消成立時は未約定分を区別する。
- 各状態で最大64件の約定を表示する。履歴が切れた場合は `fillsTruncated` を返す。取得した部分を全履歴や先頭からの連続範囲とみなさない。保護済み履歴に欠落の可能性がある個別約定は `unknown`。表示上限を超えた注文は全体の決済判定を保留する。
- `comparison.removedFillIndices` は前回の表示配列を0から数えた位置。旧枝の履歴が読めない場合は `previous-unavailable`。最新状態で未観測なら `not-observed`。どちらも取消成立を表さない。保護点の未取得・更新競合は保留または再照会、整合違反は保全停止または照会エラーとして扱う。
- 標準の市場契約であっても、照会結果から外部出金権限を発行しない。取引送信・条件不成立の理由は元の受付記録、外部送金済みの判定は外部受領証を別途照合する。Studio・Wallet・WASMでの同等表示、実台帳の再編と復元、毎秒生成と売買遅延の測定は残る。

### RFC-0014・0015・0016・0019　市場容量、搬送数と利用者側の検査（order02）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と order01 後の作業差分。既存の市場・GC2・EXEC_TXの有効条件を使用する。今回の読み取りでは権限、DB形式、合意処理の受理条件、発効値を変更しない。

| 入口 | 参照と判定 |
|---|---|
| [署名前の許可選択](../../consensus/src/pipeline/virtual_processor/processor/palw.rs)と[通常のproducer](../../kaspad/src/palw_round_producer.rs) | 通常版は物理anchorと取込先で許可の有効期間と後続制御枠を照合してから永続予約する。annexは同一親で当秒の署名を許す。署名済み枠を枝変更で再使用しない。旧版に当秒の取込資格を追加しない。 |
| [未決済区間の再生](../../consensus/src/pipeline/virtual_processor/processor/template/market_window.rs)と[計数](../../consensus/core/src/palw_state_v2/moe3_order/provisional.rs) | 保護点を除き、選択先端を含むSecurityParent上の受理記録と状態差分を再生する。全ブロック数と市場更新ブロック数を区別する。観測は最終枠まで可能。候補生成時の1枠確保は維持する。再生上限超過・取得不能は集計不能とする。 |
| [消費と時計](../../consensus/core/src/palw_state_v2/exec_carrier/throughput.rs) | 使用済み行の仕事、用途、取込先、搬送元、slotを連続した時計更新に照合し、受理済みEXEC_TX・EXEC_SLICEと制御用carrierを区別する。PALW・Heartbeat・BASE・その他制御は制御用carrierの内訳。二重に足さない。 |
| [RPC](../../rpc/service/src/resident_observation/capacity.rs)と[応答の検査](../../rpc/core/src/market_capacity.rs) | 現在の合意インスタンス、import世代、選択先端、GC2公開世代・保護点を再確認する。指定されたClaimだけを同一時点で読む。発行数と予約・消費・無効化・期限切れ・未予約の合計を照合する。 |
| [SDK](../../misaka/palw/sdk/src/moe3_settlement.rs)と[CLI](../../misaka/apps/cli/src/palw_position.rs) | 注文照会はSDKで契約・先端・前回座標・個々の約定・手数料・清算を検査する。保護点での照合に必要な約定が応答に収まらないときは不明とする。上場注文と未観測には連続板用の約定列を付けない。 |
| [Native POSITION画面](../../web/misaka-options/position-read.js) | 送金や署名を行わず、残高・取消・決済、再編前の座標との比較と容量を表示する。表示上の大きな整数は文字列で受け取り、比率は整数演算で再計算する。選択先端の変化、フォーム編集、再送信、画面遷移で古い表示を破棄する。 |

#### 市場容量の照会

`palw market-capacity [--claim <ID>]` または `GetPalwFenceSchedule` の `moe3-market-capacity-v1` を使う。キーは `TIP[/CLAIM]`。各IDはゼロ以外の小文字16進数128桁で、応答の上限は16 KiB。CLIは応答内容から残容量と比率を再構成し、選択中の設定・先端と照合する。

- `status` が `observed` の場合だけ `sample` がある。`pending` は未取得・再生不能・競合、`safety-stop` は整合違反。照会エラーも含めて空きなし・残高ゼロ・決済済みの根拠にしない。空区間の観測と履歴欠落を分ける。
- `suffixBlocks` は市場取引の有無を問わず数える。`marketBlocks` は市場更新を伴う数。各次元の `remaining` は有効な上限から履歴の使用量を引いた値。アカウント・モデルの最大値は衝突を含む保守的な区分の最大使用量で、特定の注文者の残量には使えない。
- `nextTemplateGlobalOrderCeiling` は次の候補での全体上限。注文数、ブロック枠、注文ごとのバイトと変更キーの留保、ディスク上限を反映する。資産、口座・市場ごとの枠、支払、Mass、個別の許可、同時の候補予約などは提出時に再検査する。
- `acceptedRate` は合意時計上の区間集計。旧時計、接続できない時計、空区間では null。時間差ゼロの場合は速度のみ null。`acceptedMicroBps` と `execTxMicroBps` は1秒あたり本数の100万倍の整数部。`heartbeatPpm` の分母は全受理carrier数。`emptySlots` は時計のslot差から実際の受理本数を差し引く。候補生成、配信、当選、保護の進行は別に測定する。
- `claimBudget` は指定したClaimの許可在庫。未指定と該当記録なしは要求の `claim` で区別する。発行総数や予約数を毎秒生成の保証に使わない。
- 復旧の発動理由、実際の停止時間、確認Workと深度、別端末への通知、履歴の長い再編・再起動、毎秒生成と注文反映の実測は残る。ブラウザのオフライン試験は模擬RPCを使い、実際のノードとの結合は未確認。

#### 検査範囲

order02では通常・テスト構成の型検査、T13 Python回帰107件、Web回帰25件を実施。Webのうち2件はChromeで画面を確認した。Rustのテストは実行していない。全46項目を含む後続の隔離会期で、同一枝の実受理、再編時の再集計、保護点の更新、署名前の予約、毎秒搬送を照合する。

### RFC-0004・0006・0014・0015・0016・0019　役務交代と収入出力の再利用（continuity01）

| 対象 | 通常経路と復元時の判定 |
|---|---|
| 役務と後続Job | [Job選択](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs)はV3の新規・保留・署名済みの通番を共通に求める。別の任期が先に埋めた枠や報酬担保を失ったJobを保留し、元の拘束を維持する。[役務交代](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/leases/native.rs)は選択中のROLE原本と8署名を使い、期限後の新しい交換を止める。 |
| 受賞から成熟 | [CLIの受賞観測](../../misaka/apps/cli/src/paid_submission/reward_observation.rs)は選択されたClaimについて拘束・成熟・借方・残高・失効・没収を分ける。[再編後](../../misaka/apps/cli/src/paid_submission/follow_on.rs)に後続Jobが外れたら元の参照を残して保留し、対象受賞が変わったときは新しい署名を止める。 |
| 支払いの追跡 | [割当差分](../../consensus/core/src/palw_state_v2/moe3_award/service_delta.rs)は選択点・事後状態root・成熟と役務借方の挿入を照合する。差分がない場合だけ、当該状態で最大4,096行を走査する。[収入読取](../../consensus/core/src/palw_autonomous_income.rs)は同じ割当・受取人の最大64件を一つの出力に結び、合計と支払順を照合する。異なる割当の混合や一部しか開けない履歴では再利用を確認できない。 |
| 出金 | [台帳の復元と差分再生](../../consensus/core/src/palw_state_v2/external_payout.rs)は複数要求で同じ取引や手数料原資を再利用できないようにする。[出金RPC](../../rpc/service/src/resident_observation/payout.rs)・[CLI](../../misaka/apps/cli/src/market_payout.rs)は原資、エスクロー、受取先と観測者を照合する。入力が見つからない場合とDBの読取失敗を区別し、途中で仮想世代が変われば再照会する。 |

#### 収入照会の使い方と限界

`palw service-income --claim CLAIM --recipient RECIPIENT` は、成熟済みで使用可能な役務収入を読む。`--successor OFFER` を加えると同じクラスの後続Jobへの直接支出を調べる。[RPC](../../rpc/service/src/resident_observation/reuse.rs)の `resident-service-income-v2` は `TIP/CLAIM/RECIPIENT[/job/OFFER]` を受け付ける。各IDは小文字16進128桁。旧版の単独Claimと費用返還の照会は引き続き有償Devnet限定。

- [共通の応答検査](../../rpc/core/src/service_income.rs)は有効なV3と対象網で採択済みのMinimal契約を要求する。公開版はMainnetまたはTestnet12の正規契約と照合する。公開設定や発効点の変更はない。
- `serviceSompi` は照会したClaimの寄与額、`outputSompi` は支払出力全体の額。複数のClaimで同じ `transactionId` と `index` が返ったら同一の原資として扱う。`contributions` の総額から経費の個別負担額は推定できない。
- 後続Jobの単一入力、取引本体、選択枝で受理されたブロックと位置、同じ受取人への釣銭と手数料を照合する。釣銭が後日使われても、受理履歴が残っていれば直接支出を照合できる。`changeLive` は照会時の状態。応答は署名権限を与えない。
- `core-a`、`check-test`、`check-normal`、CLI、`extra-a`、`mining-a` は型検査まで。Rust回帰の実行、4,096件超の実履歴での支払成立、全モデルの報酬決済・無人再投資、4台の再編・再起動・IBDは未実証。全46項目を含む実装後の隔離会期で別判定する。

### RFC-0002・0005・0006・0008・0015・0016・0019　低活動時の再開と入出金の照合（continuity02）

| 処理 | 入口と変更 | 維持する条件 |
|---|---|---|
| 低活動時の収入探索 | [holderの巡回](../../kaspad/src/palw_tb1_holder/successor_exchange/funding.rs)から[支出確認](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/income.rs)と[次ページの準備](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/income_scan.rs)を行う。最大64行で止め、候補を残したまま次ページへ進まない。探索を一周した後、同じ先端での空の巡回を抑える。 | 休止中は新しい予約や署名を作らない。実際の候補選択では、価格・受賞元・成熟・UTXO・署名済みの金額枠を再検査する。 |
| 再起動と再編 | 委任ごとに未処理の割当、次ページ、元の入金記録と支出観測の巡回位置を一時ファイルに書き、同期して置き換える。元の台帳を復元してから既存記録だけを巡回する。旧枝の候補は採用前に破棄して探索をやり直す。 | 位置ファイルは金額・受理・署名権限を保持しない。形式不正や別の委任では先頭から再開し、リンクへの置換は拒否する。署名原本や予約の欠落を位置情報で補わない。 |
| 釣銭の再利用 | [親取引の照合](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/change.rs)で元の署名、入力の消費、釣銭の額と宛先を確認する。[後続Job](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy/cycle.rs)の資金選択から署名・送信で仮想世代を照合する。 | 入力の読取失敗で支払済みにしない。釣銭を使う再送でも、署名を含む元取引と委任期限を再検査する。費用支払だけで役務やJobの受理を推定しない。 |
| 外部出金V2 | [RPC](../../rpc/service/src/resident_observation/payout.rs)は原資、拘束、支払い受理の祖先関係を検査。[SDK](../../misaka/palw/sdk/src/external_fulfillment/payout.rs)は4台の観測と保存済みの拘束・支払い取引を照合し、受取出力の消費後も保護済みなら決済を記録。[CLI](../../misaka/apps/cli/src/market_payout.rs)は前回決済と当該要求の保護点を確認する。 | 直接観測しなかった受取時刻は空欄。署名準備後に別原資や別の受理位置へ切り替えない。未保護の支払いで出力不在だけを決済根拠にしない。 |
| G14モデル準備 | [登録済み資材の解決](../../misaka/palw/remote/src/registered_artifact.rs)と[先行読込](../../misaka/palw/remote/src/tb1_exposure/minimal_review_vote/preload.rs)は認可済みのローカル資材を使う。[再実行枠](../../misaka/palw/remote/src/tb1_exposure/replay_slots.rs)で実処理を優先し、割当を確認後に該当する資材を取り出す。 | 先行読込では外部取得やヘルパー起動をしない。認可、網、取込世代、モデル、実行条件とファイル状態を照合し、Jobごとの完全再実行とCCU照合を維持する。 |

[長履歴の回帰](../../consensus/core/src/palw_state_v2/moe3_award/gc2_release_regression.rs)は4,096件の過去の拘束に続く原資消費、5 sompiの役務支払キュー、選択差分と巻き戻しを対象とする。[後続役務の回帰](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy/tests/cycle_recovery.rs)と[出金の回帰](../../misaka/palw/sdk/src/external_fulfillment/payout/tests.rs)を含めRust側は型検査まで。長履歴で実際に着金すること、連続採掘での回復、G14の待ち時間と資源使用量、実際の出金・再編・再同期は未実証。公開網の発効設定は変更していない。

### RFC-0004・0006・0008・0014・0015・0016・0019　後続Jobと終端時の資源管理（terminal01）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と継続差分。新たな発効条件・公開設定の追加はない。

| 通常の入口 | 受付と復元 | 失敗時の扱い、残る確認 |
|---|---|---|
| [常駐Jobの供給](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs) | V3の新規署名は送信担当が行う。元の所有者3者の署名枠を使う前に、[搬送原資](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/job_preflight.rs)の所有、独立性、費用、Mass、累計予算を実際の支払処理と同じ条件で調べる。確定済み収入や釣銭の照合記録は残り得る。見積もりだけでは支払予約を作らない。 | 競合、未成熟、費用不足、選択枝・候補世代の変更では保留。直後の支払いに同じ入力を用い、再起動後は保存した原本・予約で再判定。見積後の競合や原期限内の収録は保証できない。 |
| [有償CLIの後続発注](../../misaka/apps/cli/src/paid_submission/follow_on_guard.rs) | 元のEXEC期限、候補、原資と釣銭、役務・資料・C1の権限を署名前に照合。先端が変化しなくても未着の公開資料を最大毎秒2回確認し、到着時は通常の検査を繰り返す。 | 既存署名・予約を維持。全モデルの並列運転、障害後の無人発注は未実測。 |
| [Original支払の検証](../../consensus/core/src/palw_state_v2/fast_jobs/funding.rs) | 候補検証と復元は元の選択親の受理記録とEXEC本文の同じslotを照合。署名前の外部見積は現在の先端を確認する。 | 元資料がない場合は保留。長期Pruning後の復元は別途実証する。 |
| [役務の解放](../../consensus/core/src/palw_state_v2/fast_cycle/protected.rs) | V3のExecBoundで凍結済み単一Jobの終端を確認して未処理印を解消。委任を解放する際は元の両期限、事件、保護枠、検証料と乱数ラウンドの状態を照合する。 | 未決の債務を残したまま一括解放しない。旧委任の条件を保持。再編・再起動後の解放と後継委任への引継ぎを実台帳で確認する。 |
| [市場の候補予約](../../consensus/core/src/palw_state_v2/moe3_order/provisional.rs) | 新上場と連続板では選択枝の注文、nonce、取消・差替の対象と所有者を確認。同一候補の二重予約を抑え、払出枠が不足した場合に再試行できる。 | テンプレートでの予約は決済を保証しない。無取引40回から連続板への切替、競合、巻き戻しを回帰対象にした。 |

通常版・テスト構成の型検査と既存のT13オフライン回帰107件を確認した。追加Rust回帰の実行、自然受賞から成熟、UTXO着金、再投資、後続Jobの無人受理、46項目の同一会期での実証は未完了。

### RFC-0002〜0005・0008・0015・0016・0018・0019　入力、受賞、注文と保存資料の復元（client01）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` とterminal01以降の継続差分。公開設定、既存契約、GC2の同期方式は変更していない。

| 対象 | 通常経路の検査 | 残る実証 |
|---|---|---|
| モデル実行と再開 | [通常の採掘者](../../misaka/palw/remote/src/tb1_exposure/minimal_producer/execution.rs)が登録済みモデル、tokenizerと入力を検査。[保存された計算結果](../../misaka/palw/remote/src/tb1_exposure/minimal_producer/recovered.rs)は落選も含め、対象の試行、仕事、slot、入力、Ticket、当落を照合。原本不足のときは再署名しない。 | 全有償モデルで実行中断と再開、G14完全再実行とCourtまでの一致。 |
| Minimal受賞の復元 | [即時発行の原資](../../consensus/core/src/palw_state_v2/moe3_award/immediate_custody.rs)を受賞時、次ブロックの役務控除、市場控除の再試行、期限切れに分けてUTXOと照合。[CLI](../../misaka/apps/cli/src/paid_submission/series_award_receipts.rs)は名目額、実発行額、次ブロック予定の控除、反映済みの控除を分ける。旧契約は従来どおり元の成熟記録を使う。 | 原資側の一致だけでは受取人の着金や再投資を判定しない。選択枝の再編、長期履歴での再開、後続Jobでの実支出を確認する。 |
| 資料の期限と保存世代 | [保存点](../../consensus/src/pipeline/virtual_processor/processor/palw_pruning_capture_v1.rs)で完了世代を照合し、[履歴](../../consensus/src/model/stores/palw_prefix_history_v1.rs)は索引と本文を確認して定期GCで処理。[共有資料](../../kaspad/src/palw_flat_public_source.rs)と[公開prefix](../../kaspad/src/palw_public_prefix.rs)は1回1件で現DBと削除権限を照合して削除・応答する。ロック競合時は延期する。 | IBD切替、再保護、複数GC周期の実DBで保護対象が残ること、期限後に回収が追いつくこと。 |
| 注文決済 | [注文照合](../../consensus/core/src/palw_market_observation_v1.rs)を[SDK](../../misaka/palw/sdk/src/moe3_settlement.rs)・[通常RPC](../../rpc/core/src/market_order.rs)・[WASM](../../rpc/wrpc/wasm/src/client.rs)で共用。[Web](../../web/misaka-options/position-read.js)は前回読み取った注文内容と再提示された旧履歴を照合し、価格・手数料変更と旧約定の撤回を分ける。 | ネットワーク切替を含むWallet実行、公開設定との照合、実際の売買・取消・再編と外部決済。 |

#### WalletとWASMでの注文決済表示

1. 市場が有効な接続先を使い、信頼する設定で `misaka palw order-read-contract` を実行する。[エクスポート](../../misaka/apps/cli/src/palw_position.rs)はCLIのローカル設定からネットワーク、Genesis、合意パラメータ、日程、TX profile、板と手数料の規則を取り出す。未発効の場合は出力しない。結果のJSON文字列はアプリケーション設定として管理し、注文を照会する相手から取得した値で置き換えない。
2. 同じネットワークに接続した `wallet.rpc` または `RpcClient` で `await wallet.rpc.getMoe3OrderSettlement(contractJson, orderId)` を呼ぶ。戻り値はJSON文字列。大きい整数は十進文字列のまま読む。CLIでの注文照会は既存の `misaka palw order-settlement --order <ID>` を使う。
3. 前回の選択点がある場合は、第3・4引数に同じ注文の `latest.block` と `latest.root` を渡す。IDと両座標は非零の小文字16進128桁。`pending`、`safety-stop`、`previous-unavailable`、約定履歴の打切りを区別する。同一IDが新しい枝で観測されても、再送の有無は推定しない。照会は出金権限を付与しない。

WASM向けの型検査、通常版・テスト構成の型検査、オフラインWeb回帰30件とT13 Python回帰107件を確認した。Web回帰はChromeでの画面試験を含み、WASM実行や実ノードへの接続を含まない。

### 2026-12-27　選択された支払いと未署名Jobの継続（receipt01）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4`、client01以降の継続差分。今回の変更は公開有効化、署名条件、発行額、原期限を変更しない。

| RFC | 通常の処理と回復条件 | 未実証の境界 |
|---|---|---|
| 0007・0012・0017 | [配賦前の検査](../../consensus/core/src/palw_bond_budget_v1/preflight.rs)は主対象と明示された継続対象を検査する。[モデルの審査](../../misaka/apps/cli/src/paid_submission/model_review.rs)では既定のGenesisWorkとMAD2の権限を区別する。[連続採掘](../../misaka/apps/cli/src/paid_submission/miner_series.rs)で停止中の未署名Jobを後へ送れるのは、並行処理を指定し全件の割当が独立かつ明示的な場合だけ。再開時は先へ進んだJobの署名済みOriginalと予約を再確認する。 | 6有償モデルの停止・解除・並行再開。旧契約の順序、資源上限、原期限を保った運転。 |
| 0009・0010・0011 | [Court資料取得](../../kaspad/src/palw_panel/court_outbox.rs)で枠を得ていないClaimを送信済みにせず、受理元・資料・期限を再確認する。[取得経路](../../misaka/palw/remote/src/transport.rs)は設定済みのディレクトリとHTTPを使う。[反証履歴](../../kaspad/src/palw_fraud_filer.rs)を同一DAAでも選択枝と進捗に応じて読み直す。 | 複数欠落と再編の実運転、Minimal GC2の反証から実裁定までの一貫性。 |
| 0015・0016・0017 | [再生・巻戻し](../../consensus/core/src/palw_state_v2/queue_drain_workspace_v2.rs)では、完全な差分に含まれる払出行と親の先頭分の順序、繰延返金の取引ID・受取先・金額・予約件数を照合する。[出力生成](../../consensus/src/pipeline/virtual_processor/processor/palw.rs)では8件を超える待機分を次回以降に残せる。 | 受賞・市場の同時決済、履歴DBの復元、旧契約をまたぐ再編。 |
| 0015・0019・0020 | [入金の検査](../../consensus/core/src/palw_autonomous_income/credit.rs)は掲載ブロックの先頭取引を直後の選択子の受理記録で特定する。[再投資](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/income.rs)と[釣銭の再利用](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/change.rs)では選択枝と仮想状態を照合する。元の入金記録と異なる受理DAAに自動で付け替えない。 | 実際の自然当選、受取先の着金、署名した後続Jobの受理、再編後の資金再利用、長期Pruning後の読み出し。 |

#### 入金記録の読み方

[役務収入のRPC](../../rpc/service/src/resident_observation/reuse.rs)の `paymentDaa` は従来どおり支払いを載せたブロックのDAA。`paymentAcceptingBlock` はそのcoinbaseを受理した直後の選択子で、`paymentUtxoDaa` がUTXOの登録DAAになる。同値でもブロックの一致は別に検査する。子の受理前は記録を確定しない。後続Jobに使用した場合の `directSpend.acceptingDaa` はそのJobの支払いを受理したブロックのDAAを示す。

[通常のクライアント](../../rpc/core/src/service_income.rs)は新しい応答から受取記録を再構成し、IDと保存バイト列の要約を検査する。[隔離会期向け照合](../../scripts/drills/t13_payment_reuse.py)は掲載元・受理子・後続Jobの選択履歴を照合する。旧応答に受理情報が欠けている場合は現行ノードで取り直す。保存済みのV1受取記録と署名済み取引の形式は変えない。原記録のDAAと異なる選択子に替わった場合は当該記録の利用を保留し、予約枠を二重に作らない。

一括型検査は通常版とテスト構成で終了0。RustソースとCargo.lockの6,102件が前後で一致した。T13のPython回帰は110件合格し、うち20件が入金・再利用の模擬履歴。追加Rust回帰の実行、隔離46項目の実走、公開網での再現は未実施。

### 2026-12-27　公開資料要求・計数事実への反証・未決Courtの復元（court01）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` とreceipt01以降の継続差分。RFC-0009、0010、0011、0012、0013、0017に関わる。Minimalの6時間は合意時計の21,600,000 ms。開始を含み、終了を含まない。旧P2のDAAによる期限と発効条件は保持する。

| 通常入口 | 保存・再確認する内容 | 残る確認 |
|---|---|---|
| [有償CLI](../../misaka/apps/cli/src/paid_hex64.rs)と[SDK](../../misaka/palw/sdk/src/paid_court.rs) | `material_request` ではClaim、選択されたOriginalと実行slot、必要な座標、異なる2つの支払入力を照合する。署名済み要求を[再送](../../misaka/apps/cli/src/paid_submission.rs)するときも、引用元と座標を選択枝で再見積する。 | 実送信、手数料の引落し、応答、代理供給、同一資料への同時要求。 |
| [役務ノード](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining.rs)と[反証資料の探索](../../misaka/palw/remote/src/tb1_exposure/exec_input/minimal_facts.rs) | 先頭の資料が欠落しても中間EOSと登録routeの検査を続け、未取得座標に戻る。再起動時は元の署名済み要求を探索順の参考にし、選択元が替わると再評価する。資料欠落だけで虚偽を認定しない。 | 複数供給者の停止、再編中の再要求、実際の局所反証の成立と不成立。 |
| [合意受付](../../consensus/core/src/palw_state_v2/minimal_review/fault.rs)と[探索](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs) | 旧DAA期限を過ぎてもFast契約の準備・公開中・未決の義務を探索する。元の準備期限、公開窓、適時の通知に基づく追完を区別する。候補の搬送時計で受付可否を再検査し、受理済みの署名者と元lotを回収前に照合する。 | 同一ブロックの承認・反証競合、個人別の実回収、再編後の二重回収防止。 |
| [時計の照合](../../consensus/core/src/palw_state_v2/court6h_timing.rs)と[復元検査](../../consensus/core/src/palw_state_v2/minimal_review/validation.rs) | 一つの差分で、承認・供給・公開開始・通知・裁定・失敗・解放などの受理点と合意時計を照合する。DAAが同値でも異なる選択ブロックの順序を検査する。終端後の復元では裁定当時の受付範囲を使う。 | 時計を含む実際の旧差分を使った完全再生、巻戻し、同時刻のイベント順。現在の保存行だけでは過去のブロック内の全処理順を再構成できない。 |
| [候補の読取り](../../consensus/src/consensus/mod.rs)と[冷起動・取込](../../consensus/src/pipeline/virtual_processor/processor/gc2_court_restore.rs) | GC2で認証済み台帳の先端と候補のBlue・DAAを同じ世代から読む。資料保持が必要な案件を64行ずつたどり、Original、EXEC、署名済み登録、当初の義務、旧P2のFinal後の期限とMinimalの供給開始ヘッダーを再確認する。 | 長期DBでの起動時間、外部資料の実在、保持期間をまたぐIBD。既存のPruned取込制限は変更していない。 |

#### 資料要求後の照合

`material_request` の出力 `fundedOpenings` から実際に要求した座標と `actor` を確認する。`material_request_status` は同じ `claim` と `actor`、必要に応じて `opening` を指定して照会する。通常のG14照会の `courtReceipts` に公開窓、未解決で保持中の義務、終端、計数反証と回収の記録が含まれる。要求を作成した段階では、資料の選択受理、裁定、資金回収は未確認である。

合意コア・通常構成・テスト構成の型検査は修正後に終了0。RustとCargo.lockの6,105件は前後一致。既存T13 Python回帰は110件合格。新規Rust回帰の実行、実台帳での提出・回収・復旧、公開互換性、隔離46項目は未実施。

### 2026-12-27　個人別の裁定・発見報酬・焼却（recovery01）

[RFC-0017 §7](../rfc/0017-model-stop-and-retirement.md) の適用境界は元の責任契約で確定する。2026-12-27にMainnet P2 v4と同時の発効条件を設定。既存の49%契約に後から新しい受給権を追加しない。

| 通常入口 | 今回の接続 | 残る実証 |
|---|---|---|
| [常駐役務](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining/reporter.rs) | 資料要求と参照の2件を一括予約。欠落していた親資料の取得後に該当箇所を再訪する。明示依頼を受けた同じ費用鍵の独立立証者には、同じOriginalの未署名反証を期限付きで1件引き渡せる。設定なし、失効、別枝では通常の反証送信を維持する。 | 実際の手数料入力、予約後の障害復旧、残り時間内の申告と資料伝播。 |
| [事前確認](../../consensus/core/src/palw_state_v2/bmr1/qf1/reporter_view.rs)・[合意受付](../../consensus/core/src/palw_state_v2/minimal_review/fault.rs) | 同一の計数事実と署名済み承認から個人別に責任を特定。新40%契約のMinimalでは、反証取引の署名・単一入力・正の費用・同じ鍵への釣銭から提出者を取得。[新しい記録](../../consensus/core/src/palw_state_v2/bmr1/qf1/work_filing.rs)を裁定、証拠、回収と同一の選択枝に保存する。提出者不明でも回収を行い、事前申告と独立性を満たす開示だけを受け付ける。 | 新旧契約をまたぐ実再編、期限切れ焼却、実際の支払いと重複請求拒否。 |
| [CLI](../../misaka/apps/cli/src/paid_hex64/court_reporter.rs)・[SDK](../../misaka/palw/sdk/src/paid_court/reporter.rs) | `mining paid-hex64 --request` の `court_reporter.stage` に `commit`、`reveal`、`review` を指定。対象別の署名材料、外部署名の照合、申請オブジェクトの生成、実回収・未決・焼却・受取額・分割払いの読取に対応。申請の送信と再送時に選択枝とDAAを再照合する。 | 費用鍵と報酬申請権限は別。外部署名、送信、出金、各支払いのUTXO照合は未実施。 |
| [起動と取込](../../consensus/src/pipeline/virtual_processor/processor/bmr1_restore.rs) | 回収・留保・支払・焼却の合計を再確認し、選択枝のUTXOが純担保と既回収分を賄うことを確認。正当な引出し、資金不足、DB読取失敗を区別する。 | 停止DB、Pruned IBD、実際の解放と再編。過去の全支出を再実行する検査は含まない。 |

`recovery01` は型検査とオフライン回帰まで。立証者の申請は役務鍵に自動委任しない。支払い資料が残っていない場合、受賞や支払待ち行の消滅だけでは支払済みと判定しない。

### 2026-12-27　役務報酬の支払待ち・実入金・後続Jobの支出（payout01）

RFC-0015・0016・0019・0020。支払待ちへの計上、Coinbaseへの収録、選択子での受理、支出可能な残高、後続Jobによる消費を区別する。網別に承認済みの条件、署名権限、支出上限は維持する。

| 通常処理 | 実装した照合 | 実動で残る確認 |
|---|---|---|
| [役務収入](../../consensus/core/src/palw_state_v2/moe3_award/issued_income.rs)・[差分探索](../../consensus/core/src/palw_state_v2/moe3_award/service_delta.rs) | 後日成熟する契約と、発行前に確認を済ませるMinimal契約を同じClaim順で探索。Minimalは受賞時の元の役務配分と受取人別の実額を使う。BFTの配分がなければ収入ゼロ。立替の返金、未発行分、POSITIONを足さない。 | 両契約が同じブロックで入金を得る場合、途中からの再読、履歴の局所欠落。 |
| [再生・巻戻し](../../consensus/core/src/palw_state_v2/moe3_award/service_replay.rs) | 成熟時は保存済みの席順と支払増額、引落しを照合。Minimalは実際の立替返金と当初のBFT配分を別々に検査。同一宛先への複数の増額は元の順番を保つ。 | 受取先、増分、原資の欠落を含む実際の再編と停止DB復元。 |
| [起動と初期同期](../../consensus/src/pipeline/virtual_processor/processor/payout_restore.rs) | 選択先端のCoinbase、仮想受理の差分、DBの出力、受理DAAを確認。保持された支払列は消費順で検査。取込時には仮想状態の確定前に確認する。 | 実際のPruned IBDと、異なる子で再受理される場合の成熟高さ。 |
| [常駐worker](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/income.rs)・[次Job](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/job_preflight.rs) | 履歴の一時的な照合待ちは再試行する。原支払から最初の再投資を記録し、釣銭再使用と世代交代の際に元の支出を再確認。署名前に選択UTXO、世代、先端、取込状態を確認する。 | 旧履歴で原取引の証跡を欠く場合は遡及認定しない。次Jobの実受理と無人継続は未実証。 |

`palw service-income --claim CLAIM --recipient RECIPIENT` の [CLI](../../misaka/apps/cli/src/palw_position.rs) は [SDK](../../misaka/palw/sdk/src/service_income.rs) で支払本体とウォレットの状態を照合する。`--successor OFFER` で直接の支出と釣銭を追える。`walletReview` は成熟、担保、予約、未確定の支出を含み、後続Jobの認可は別に必要。複数Claimが同じ出力を受け取るときは `unique_live_payments` で集計する。立替返金が同じ出力に混在して役務収入の合計と一致しなければ、その出力を自動再投資の原資にしない。

通常構成とテスト構成の型検査、T13 Python回帰まで確認。Rustテスト実行と台帳実証は未実施。

### 2026-12-27　RFC-0015・0016・0019・0020　実発行からPOSITION保有まで（issuance01）

| 通常経路 | 実装した照合 | 候補で必要な実証 |
|---|---|---|
| [受理時の発行比較](../../consensus/src/pipeline/virtual_processor/processor/palw_candidate_v3.rs)・[移行元と新規台帳](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/history.rs) | 有効なMDC契約で、前後の累計発行差を手数料等を除くCoinbase純発行と照合。切替時の既発行額を再加算せず、発効後に親台帳が欠落した場合は拒否。資源・ローカル資料不足を合意違反と区別する。 | 新規Genesis、移行境界、複数の報酬元、無発行、再編、累計上限。初回公開用の数値は固定。移行原本の承認は未了。 |
| [焼却の原資料](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc/pending.rs)・[MDC台帳](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc.rs) | 保護境界が選択DAAを超えた場合は拒否。undo/redoで変更対象の焼却ID、元ブロック、金額、発生DAAと成熟を確認。固定履歴と繰越方式で既存の発行記録を同一受賞・実発行額と照合。 | 期限境界、保護前の再編、720周期、世代失効、重複発行の拒否。 |
| [市場約定](../../consensus/core/src/palw_state_v2/moe3_award/position_fill.rs)・[原資の引き落とし](../../consensus/src/pipeline/virtual_processor/utxo_validation/moe3_debits.rs) | 名目額を基準とした購入・LP配分、実際の役務額、未設定のBFT分を照合。約定時の準備金と在庫で再計算し、同じ受理内に消費した原資と最後のお釣りを復元時にも追う。 | 通常・Minimal両契約で自然受賞、成熟、実決済、最終UTXO、一度だけの再投資を別々に確認する。 |
| [供給総量](../../consensus/core/src/palw_state_v2/moe3_order/batch/checkpoint.rs)・[再起動とIBD](../../consensus/src/pipeline/virtual_processor/processor/moe3_maturity_restore.rs) | モデルごとに採掘口座、ウォレット、売り予約、移行後の未引換分を一度ずつ集計。廃止後は署名された廃止記録の保有総量を使う。起動とIBDで市場契約、選択ヘッダ、合意時計、発行台帳と予約を照合。 | 旧保有者の引換、取消・部分約定、BMR1、複数モデル、停止復元・Pruned IBDの実測。 |
| [SDK](../../misaka/palw/sdk/src/moe3_position/holdings.rs)・[CLI](../../misaka/apps/cli/src/palw_position.rs) | `palw position-holdings --model MODEL --owner OWNER` に必要に応じて `--claim CLAIM` と `--bond TXID:INDEX` を指定。単一受賞と累計、口座間移管、予約済みと自由残高を別表示。売りロット上限にはウォレット自由残高だけを使用。 | 署名権限・nonceの実確認、移管後の発注、約定、入出金。表示だけでは受理・決済を判定しない。 |

基点 `56909e71ef` と作業差分に対しRustの通常・テスト構成を型検査し、T13 Python回帰110件に合格。Rust試験は未実行。MDC-24の経済条件と承認された移行履歴は未設定で、公開設定は変更していない。

### 2026-12-27　外部決済とAccount・EVMの鍵世代（settlement01）

| 通常経路 | 今回実装した処理 | 残る確認 |
|---|---|---|
| [拘束専用V1](../../consensus/core/src/palw_state_v2/external_lock.rs)・[払出しV2](../../consensus/core/src/palw_state_v2/external_payout.rs) | 保存時のネットワーク、選択点、元の拘束、原資と手数料、別の要求で使われた取引ID、既知の取引のお釣りの出力番号・所有者を照合する。差分再生では変更対象だけを照合する。復元時には[一時領域](../../consensus/core/src/palw_state_v2/external_settlement.rs)を予約し全行を照合する。 | 再送・再編後の旧契約、同じ原資の二重消費拒否、未決・決済済み双方でのDB復元。 |
| [起動・IBD](../../consensus/src/pipeline/virtual_processor/processor/external_restore.rs)・[受理履歴](../../consensus/src/pipeline/virtual_processor/processor/external_history.rs) | 未決の拘束出力と実UTXO、仮想状態だけで受理した支払い、決済後のお釣りと原資を確認する。履歴を保持する範囲で元ブロック、受理位置、入力、署名、保護点を選択枝に照合する。 | Pruning済み区間の原署名は再検査できない。認証済みの履歴と実UTXOで確認できる範囲を実際の長期同期で測る。 |
| [RPC](../../rpc/service/src/resident_observation/payout.rs)・[SDK](../../misaka/palw/sdk/src/external_fulfillment/payout.rs)・[CLI](../../misaka/apps/cli/src/market_payout.rs) | 拘束DAAより後、支払DAA以下の署名対象の保護点で、未払の同じ要求と状態rootを確認する。受取出力を使用済みでも受理記録を追跡する。既存の支払記録を `market-payout status` で鍵なしに4台照合できる。各先端を再確認し、動いた場合は一度だけ読み直す。矛盾時には安全停止を記録する。 | 受取直後の再支出、保護前の枝変更、履歴の不足と保全停止、4台での連続稼働。 |
| [Falcon登録](../../consensus/core/src/pq_accounts.rs)・[口座照合](../../consensus/core/src/pq_accounts/falcon.rs)・[Wallet](../../consensus/core/src/pq_accounts/wallet.rs) | 差分適用と巻き戻しで登録鍵と通常口座の世代を照合する。口座が存在しない登録、現世代より先の登録、同世代の高保護との不整合を拒否する。古い登録は履歴に残す。 | 通常Account・EVMを通じた登録、支出、更新、復旧、再編を同一候補で確認する。 |

今回の型検査は100件、T13 Python回帰は110件合格。Rust試験関数は未実行。申請の状態、支払取引の受理、保護済み決済、受取出力の残存を別々に判定する。これらの検査による公開設定の変更はない。

#### 全20 RFCの進捗の読み方

[各RFCの入口と残作業](#20件の入口と残作業)は20件の対応付け。要件単位の完了率は未集計。以下の三種類の残件を分けて判定する。

- 実装と統合の残件には独立ラウンドの受付契約、最小GC2のPruned取込、全クライアントの状態表示の照合がある。最小GC2の現行宣言では引き続きアーカイブが必要。
- MDC-24の経済値、新40/60の発効条件は2026-12-27に決定。移行元の認証済み履歴は実際の選択親から作成する。
- 性能と無人運転には同じ固定候補での実測が必要。EXECの毎秒選択受理、6有償モデル、BFT全席停止、自然受賞から決済・再投資・無人後続Job、上場40回から連続板への移行を含む。各会期の判定は[全46項目](../devnet/verification-46.md)に従う。

### 2026-12-27　常駐役務の委員交代・先行準備とJob復元（rounds01）

| 入口 | 変更と確認範囲 | 実動で残る判定 |
|---|---|---|
| [委任](../../consensus/core/src/palw_fast_final600/cycle.rs)・[復元](../../consensus/core/src/palw_state_v2/fast_cycle/intake_restore.rs) | V3同士の半開区間は通番順に担当世代が進む。同一世代は同じ割当だけを認める。同じ割当の複数範囲を準備した順序は問わない。閉じた役務も含む全件の並べ替えは復元時に件数分の一時領域を予約する。 | 発効を挟む未完了の旧Job、隣接・空白・逆転、同じ役務の再使用、再編後に戻る予約。 |
| [Holder](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/leases/native.rs)・[巡回](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/turns.rs) | 後継の起点で旧V3委任の最後の通番を確認し、同意範囲内で候補を決める。旧役務に進める回がなければ同じ選択点で次の役務を確認する。旧先端の削除時は署名・送信記録と現先端を照合する。 | 6交代と第7世代の準備、全席失効、通信待ち、並列Job。1委任の自動署名を繰り返す権限は追加していない。 |
| [Ready](../../consensus/core/src/palw_state_v2/fast_vss/validation.rs)・[選択履歴](../../consensus/src/pipeline/virtual_processor/processor/round_restore.rs) | Blueの飛越、DAA据置、複数の境界が同じ親を参照する場合を扱う。未決資料を起動・IBDで保持範囲のヘッダー、本文、選択親と時計に照合する。役務契約を収録するブロックで消費する担保は新規予約に使えない。 | 実際の枝替え、Pruningを挟む再起動、IBD。保持範囲外の原本を再認証したことにはならない。 |
| [RPC](../../rpc/service/src/resident_observation.rs)・[SDK](../../misaka/palw/sdk/src/resident_job.rs)・[CLI](../../misaka/apps/cli/src/paid_submission/manual_job.rs) | 指定した委任と通番の照会に公開契約の固定長Borshを小文字hexで返す。SDKはこの契約からEXEC・PANELの参照を再計算する。V3手動Job署名は通番や手数料入力を変更しても同じJobを再署名しない。 | 先端変更時の再確認、署名直後の中断、別委員への交代後の既存Job追跡、無人後続Job。 |

Unixで既存の原本を保護する署名台帳に接続した。受理後の照会は `palw review-job-status --pinned-block <親状態を確定した選択ブロック> --offer <元のJobOfferファイル>` を使う。参照先に元の受理記録がない場合は再割当や署名を許可しない。

今回の作業差分を含めたRustメタデータ検査は合意コア1、通常42、テスト構成47、追加7、採掘3がすべて終了0。PythonのT13対象回帰は56＋9＋45件を実行して合格。Rust回帰の実行、実ノード、常駐役務の待ち時間、公開での再現は未判定。機能の網羅率は集計していない。隔離用の別候補 `41a6fc6c1a` にはこの節の差分が部分的にしか含まれない。

### 2026-12-27　RFC-0018・0020　GC2の発効前起点からの再実行（pruned01）

[原則](../PRINCIPLES.md)と[RFC-0018の保持・復元条件](../rfc/0018-storage-pruning-and-ibd.md)を適用する。通常のハンドシェイク、作業量、最終性、既存契約、受付の発効点は変えない。

| 時点 | 照合する内容 | 処理を保留する条件 |
|---|---|---|
| 起動 | [4台監査](../../consensus/src/model/stores/gc2_bootstrap.rs)は元のネットワーク、規則、採択点、元帳の内部ルート、未決責任、原本、署名履歴を照合。公開Courtは[元の選択親と発効直後の子](../../consensus/src/model/stores/gc2_predecessor_court.rs)も照合する。 | 起動したプロセスに同じ採択点の監査結果がない場合。以前の報告書や同期相手から受け取った値は代用できない。 |
| 方式選択 | [IBD](../../protocol/flows/src/ibd/gc2_bootstrap.rs)は共通履歴がある場合は通常の再生を行う。GC2発効後の相手からPruned同期を開始する場合は、相手が提供する点と事前に採択した発効前起点のハッシュ、DAA、Blueを確認する。 | 同一DAAでも別の起点、採択後の点、発効済み状態の上書き。切替時に稼働側を再確認する。起点直後の仮想DAAが既に発効域に入る場合も拒否する。 |
| 状態の取込 | [取込処理](../../consensus/src/pipeline/virtual_processor/processor.rs)では子ヘッダーが指す親の状態と当該起点の状態を区別する。[実UTXO表](../../consensus/src/model/stores/gc2_bootstrap/staged.rs)の再集計値、EVM、未決債務、保持必須のOriginalとEXEC、復元したPALWの内部ルートと採択済みコミットメントを検査する。 | 元DBと受信状態の不一致、実行済みEVMや資料の不足。取込完了時に先端と保存世代の両方を照合する。 |
| 再起動と資料管理 | [物理削除](../../consensus/src/pipeline/pruning_processor/gc2_replay.rs)は採択時の履歴を再実行できるよう制限する。正規に取り込んだ起点は元の差分行がないので、保存世代交代後も4台の監査で一致した当該起点の内部ルートを照合できる。 | 取込未完了、別枝、削除境界不明、DB読取失敗時は物理削除を進めない。過去に失った資料はこの制御で回復しない。 |

[最小GC2の記述子](../../consensus/core/src/palw_gc2/minimal_activation_v1.rs)の `archivalRequired` と `prunedImportSupported` は発効済み履歴に対する制限を維持する。新しい `preActivationReplay` が表す範囲は発効前起点と、その後の全履歴の再実行に限る。[隔離ノード](../../kaspad/src/bin/misaka-rfc12-private-node.rs)の非archival起動には既存の同期専用設定と採択済み4台監査が必要。元のアーカイブ、役務鍵、署名履歴の物理転送や、任意の最新点で履歴を打ち切る仕組みは含まない。

この方式には保存量の制約がある。次の起点が採択されるまでは再実行区間が伸びる。公開網での起点の取得元、更新・最大経過期間、資料供給、長期保存上限は別途確認する。実動検査は候補を揃えて[46項目](../devnet/verification-46.md)に含める。旧版や他会期の同期結果を転用しない。

### 2026-12-27　RFC-0015・0016・0019・0020　役務入金とクライアント表示（clients02）

[役務入金の読取契約](../../rpc/core/src/service_income/contract.rs)はGenesis、ネットワーク、合意設定・スケジュール、Minimalの発効記述子、常駐役務の開始DAA、Coinbase成熟下限をローカル設定から取得する。発効記述子の識別子だけでは成熟下限を認証できない。WalletはCLIの `misaka palw service-income-contract` の出力全体を独立に固定し、応答ノードの自己申告を設定に使わない。

| 入口 | 照合対象 | 判定範囲 |
|---|---|---|
| [共通読取](../../rpc/core/src/service_income/wallet.rs)と[本文検査](../../rpc/core/src/service_income/receipt.rs) | Claim、役務受取payload、任意の後続offerから、実際のCoinbase本文と出力、後続Jobの本文・支出元・釣銭を照合する。前後で同じ選択先端、取込世代、仮想状態の世代、内部ルート、入金記録全体を要求する。 | 32ビット環境の読取は対象3型に限り固定スキーマ、全バイト消費、動的領域なしを検査する。ノードの合意受付、署名条件、既存の64ビット検査は維持。 |
| [SDK](../../misaka/palw/sdk/src/service_income.rs)・[CLI](../../misaka/apps/cli/src/palw_position.rs) | `palw service-income --claim … --recipient … [--successor …]` で選択状態とWalletを再照合。成熟、bond、予約、未確定支出を出力別に区別する。 | 同じ出力に複数の取り分がある。合算額に取り分を加算しない。直接支出後の釣銭は新規収入に含めない。 |
| [Wallet・RpcClient](../../rpc/wrpc/wasm/src/client.rs) | `wallet.rpc.getPalwServiceIncome(contract, claim, recipient, successor?)` は同じ入金検査を使用し、JSON文字列を返す。注文の `getMoe3OrderSettlement` は別の注文用契約を使用する。 | Walletの保留や予約を含む出力選択の判定はCLIの追加検査。ブラウザ版は支出権限を返さない。 |
| [Web](../../web/misaka-options/service-income.js) | POSITION画面から選択先端、ネットワーク、公開世代、合算出力と内訳、直接支出、記録のハッシュを確認。 | WebCryptoを必要とするノード観測。原本のブロック本文やWalletの資金状態までは検証しない。 |
| MISAKA-Studio のNetwork画面 | 別リポジトリの `codex/llmarket-t13-observations`、基点 a79f6e5。読取専用APIからCLIを使用。注文の選択・保護状態、前回のblockとroot、再編時の取消、入金・釣銭、Wallet拘束を区別する。 | 専用の公開読取設定は発効ファイルのSHA256を検査して一時固定する。設定変更、遅延応答、履歴不足時に以前の金額を流用しない。採掘者の鍵や署名設定を切り替えない。 |

実装の残件は、実際のサービス受領者と注文主体での同一台帳の観測、再起動・再編後の復元、未決資料や保留解消時の再照会を追う。今回の検査は合意設定や公開発効の承認を含まない。公開網の設定値、6有償モデル、毎秒EXEC、自然受賞からの無人継続は未実証。

### 2026-12-27　RFC-0014・0015・0016・0018・0019　EXEC候補と選択枝の取引受理（execflow01）

[毎秒搬送案](../rfc/0014-exec-schedule-and-capacity.md#t13-exec-realtime)は隔離用・未発効。[公開設定](../../consensus/core/src/palw_gc2/profile.rs)でannexを有効にする変更はない。受理履歴と本文を検査する処理は通常の問合せでも使う。

| 入口 | 変更 | 残る条件 |
|---|---|---|
| [生成者](../../kaspad/src/palw_round_producer/realtime.rs)・[候補選定](../../consensus/src/pipeline/virtual_processor/processor/exec_tip_selection.rs) | 同じ秒に未署名の候補が失われた場合を再評価する。提出済み・成否不明の再署名を禁止。全件指値の並びと署名を含む本文、アンカーが一致し、先行候補の試行が通ったときだけ後続候補の優先度を下げる。 | 混合注文と取消を残す。割当がない秒の供給、約定は保証しない。 |
| [到着処理](../../protocol/flows/src/flow_context.rs)・[取引プール](../../mining/src/manager/selected_acceptance.rs) | annex有効時は選択先端と世代を照合して実受理分を反映。再編時には保持した元注文を通常の受付条件で再審査。 | 保持件数・容量に上限があり、再起動や深い再編後の自動再送は未保証。 |
| [受理記録](../../consensus/src/pipeline/virtual_processor/processor/accepted_reads.rs)・[署名用入力](../../consensus/src/pipeline/virtual_processor/utxo_inquirer.rs) | GC2の復元時の記録または従来の取込順と照合。本文のハッシュ、取引IDと元位置を検査。差分にない入力の復元は先行グループに限定。 | 同一DAAは保持範囲で最大64ブロック。これを超える照会では部分結果を返さない。 |
| [RPC両版](../../rpc/service/src/converter/consensus/acceptance.rs) | 選択履歴の連続性、受理IDのルート、世代変更に伴う分岐、V2本文の位置と同一性を検査。 | 固定候補で実台帳に対する両版の照合、再編・再起動・IBDと混合負荷の測定を残す。 |

型検査とPython回帰の記録はPLANS.mdのexecflow01を参照。Rust回帰の実行、実測、Mainnetの発効は未実施。

### 2026-12-27　RFC-0014・0015・0016・0018・0019　注文原本と再起動後の照会（orderresume01）

[署名と復旧の規則](../rfc/0019-clients-rpc-and-diagnostics.md#signed-action-recovery)をPOSITIONに適用。合意・発効条件は従来どおり。以下はこのCLIで作成した新規注文を対象とする。既存の送信から署名原本を推定しない。

- [資金選択](../../misaka/apps/cli/src/palw_position/funding.rs)は手数料・質量・釣銭を署名寸法から決定する。プレビューは署名しない。確定送信は原本保存に対応するUnix環境で行う。見積と実際の入力、価格、署名、支払出力を再検査する。未確定釣銭は親取引と出力も再読する。
- [署名記録](../../misaka/apps/cli/src/palw_position/journal.rs)の保存先は `~/.misaka-position-v1/<genesis>/`。支払入力を予約し、契約、送金元、モデル、nonce、期限、元の先端、取得した状態root、手数料を束縛する。署名後に元の取引を再読して全入力を検証する。送信意図とRPC応答は別記録。送信結果不明や記録欠損時は自動再署名・再送・予約解放を行わない。原本に秘密鍵は含まれないが、署名済み取引を含むためディレクトリごと非公開にする。これは当該CLIのローカル予約であり、他の端末・Walletの支出を排他制御しない。
- `misaka palw position-receipt` は秘密鍵やRPC接続なしでローカル予約を64件ずつ列挙する。さらに読む場合は `--after <nextAfter>` を指定する。予約の存在だけでは送信の有無はわからない。
- `misaka palw position-receipt --operation <操作ID>` は[再照会](../../misaka/apps/cli/src/palw_position/journal/observation.rs)専用。RPC応答の有無、mempoolの同一原本、選択枝での実受理、掲載元の本文、支払入力と注文決済を照合する。取消では対象注文を参照する。受理履歴が16ページを超える、履歴が欠ける、照会中に先端が移る場合は確認を保留する。元の審査点からの観測であり、他の送信先や側枝を含む未送信の保証はしない。
- [取引プール](../../mining/src/manager/selected_acceptance.rs)は通知漏れを再照会する。深い再編で欠けた区間を明示し、検証できる新しい先端から処理を継続する。原資が選択状態と仮想状態の両方で一致するまで不明な注文を再投入しない。ノードの揮発性履歴は再起動で消える。
- [RPCの再読](../../rpc/core/src/market_order.rs)では、金額を含む応答を同一キーで照合する。[Webの保存](../../web/misaka-options/position-read.js)は利用者の選択制。ネットワーク、接続先、注文ごとに比較地点とダイジェストを最長30日保持する。期限切れ、破損、タブ競合時は上書きしない。過去の金額は再取得して検証する。

現行ソースの型検査、既存ライブラリを使った局所的な実行回帰、Webのオフライン検査を実施。ノード実動、注文の自動再送、深い再編後の全件復元、実市場の反映速度は未実証。適用契約・一回性・原期限と全46項目の受入条件を維持する。

### 2026-12-27　RFC-0006・0015・0016・0019・0020　役務収入の確認と再投資の予約（reinvest01）

対象は選択枝で割り当てられた役務収入。自然受賞、採掘報酬の成熟、実際の入金、再投資、無人の次Jobをそれぞれ判定する。

| 処理 | 実装と再開条件 |
|---|---|
| [役務入金](../../consensus/core/src/palw_autonomous_income.rs)・[RPC](../../rpc/service/src/resident_observation/reuse.rs) | 支払いと後続Jobの本文をヘッダに照合し、先頭Coinbaseの一意性、配賦元・金額、受理順を確認。集約された1出力内でClaim、Work、発行原資の重複を拒否。支出確認には選択・仮想の両UTXOからの消費を要求し、履歴不足は保留する。 |
| [見積](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/income.rs)・[予約](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy.rs) | 最大32件をメモリ上で見積もり、採用する入力だけを予約直前に記録する。複数支出の原資・手数料・件数・金額をまとめて検査する。旧V1と記録途中で停止した入金は予算に残し、元の取込DAAを含めた完全一致を要求する。 |
| [役務の署名](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy/cycle.rs) | 新規予約前と署名直前に先端・入力・依頼を再確認。予約前の失効では支出枠を取らず、予約後の競合では元の入力を維持する。後続Jobの再見積時は前の候補を破棄する。 |
| [連続採掘CLI](../../misaka/apps/cli/src/paid_submission/series_award_receipts/payments.rs) | `--inspect-rewards --service-recipient <ID>` に任意で `--service-successor <Claim>=<Offer>` を指定する。元の受賞と配賦を照合し、同一出力を一度だけ表示。支出した後続Jobと釣銭を追い、再編や資料不足で照合できない入金は未確認のまま残す。 |

基点56909e71efと作業差分。型検査、T13 Python 110件、入金・CLIの局所実行6件を確認。Holderの新しい予約・再起動の回帰は型検査まで。現行版の実ノードでの自然受賞から無人後続Job、全モデル・複数Job、実際の再編・長期同期、毎秒EXECと市場遅延は未実証。公開発効条件は変更していない。

### 2026-12-27　RFC-0006・0012・0014・0019　独立したJobと役務の再判定（jobfair01）

基点56909e71efと作業差分。[既存の公開・後継役務の優先](../rfc/0006-tb1-randomness-and-release.md#resident-service)、[資源予約](../rfc/0012-bonds-budgets-and-slashing.md#atomic-job-reservation)、[処理容量](../rfc/0014-exec-schedule-and-capacity.md#resident-latency)、[Job再判定](../rfc/0019-clients-rpc-and-diagnostics.md#job-recheck)を照合した。

| 保留のきっかけ | 通常経路と再開条件 |
|---|---|
| 同じ役務の別の契約が選択済み | [契約交換](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/leases/native.rs)はV3同士の範囲競合を台帳と同じ条件で照合する。受理済み、競合、最初の準備期限を過ぎた契約は送らない。再編後も元の署名と原期限を使用する。 |
| 新しい契約の容量・担保不足 | [署名前の審査](../../consensus/core/src/palw_state_v2/fast_cycle.rs)が返す4種の不足だけを[Holder](../../kaspad/src/palw_tb1_holder/successor_exchange/funding.rs)で区別する。同一先端・取込世代・読取世代で既存役務へ進む。署名失敗、記録破損、権限不一致は対象外。署名済み台帳の適否は従来通り。 |
| 未署名の予約が毎回先頭で停止 | [Job選択](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs)で[最初に調べる対象](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs/dispatch.rs)を交替する。各回で未署名は最大8件、署名済みの探索は試行記録最大64件。エラー時はその回を中止し、次回は新しい選択窓を読む。新規受付は既存分の後に限り、同じ通番の独立枠を増やさない。 |
| 開示資料・元履歴の一時欠落 | [開示候補](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining/supply.rs)を最大2件確認して1組だけを資金予約へ渡す。検証位置は保持し、再編や送信記録の読取異常で別の支出に進まない。 |
| モデル・資金・候補・容量待ち | [連続採掘CLI](../../misaka/apps/cli/src/paid_submission/miner_series.rs)で pipeline=1、全件明示指定、別件あり、未署名・未予約のときだけ[再試行順](../../misaka/apps/cli/src/paid_submission/miner_series/turns.rs)を変更する。PLAN6の金額不足を元の案件で報告し、他案件の余剰を流用しない。共同Readyの原期限や署名意図の束縛は維持する。 |

局所回帰13件、T13 Python 110件と通常・試験・CLIの型検査を実施。V3の選択台帳・実際の署名と転送、複数workerの原子的予約、期限内の進行、全候補が待機する場合の実負荷、再起動・再編は未実証。巡回順は揮発性で、停止を繰り返す環境の待ち時間を保証しない。実装の接続と実会期の合否を区別する。

### 2026-12-27　RFC-0014・0016・0018・0019・0020　割当とEXECの再照会（execslot02）

基点56909e71efと作業差分。[隔離用の毎秒搬送案](../rfc/proposals/RFC-T13-Exec-Market-1s.ja.md#exec-recheck)の明示指定と現行のネットワーク別発効条件を維持した。SCHEDULE割当、生成、ローカル提出、正規取込、決済を別の事象として扱う。

| 実装 | 変更と境界 |
|---|---|
| [原資と割当の事前審査](../../consensus/core/src/palw_state_v2/exec_carrier/control.rs)・[ノード読取](../../consensus/src/consensus/mod.rs) | TX用は実候補のBlue・DAAと選択履歴の時計を照合する。保護枠、公開までの余裕、既存の凍結・ロック、原期限を検査する。予約や本体の検証を省かない。 |
| [起床](../../kaspad/src/palw_round_producer.rs)・[再照会](../../kaspad/src/palw_round_producer/realtime.rs) | 明示的なrealtimeの場合、初回をgenesisから200 ms刻みの境界に合わせる。以後は単調時計で遅延した回を飛ばす。現在roundの読取予算は200 msごとに1件ずつ、最大5件。未署名で空なら受付数に加えて候補の更新番号でも再照会する。エラー・提出後は閉じ、過去分を生成しない。 |
| [取引プール](../../mining/src/manager.rs)・[選択受理と再編](../../mining/src/manager/selected_acceptance.rs) | 親の受理により待機中の注文・取消が実行可能になれば、追加受付なしでも候補を更新する。競合で外れた子の原本を既存の有限履歴に保持し、再投入時は通常審査と親子関係を再確認する。旧署名の検査結果を同一IDの別署名に流用しない。 |
| [取込候補](../../consensus/src/pipeline/virtual_processor/processor/exec_tip_selection.rs)・[annex](../../consensus/src/pipeline/virtual_processor/processor/gc2_exec_annex.rs) | 採用済みの単一候補と同じアンカーで、全指値が同じ順序・署名込み本文で含まれる場合に後順位とする。混合、取消、別署名、別枝を維持し、余った枠は再試行する。候補ごとに割当と許可を照合する。 |
| [ログ照合](../../scripts/ops/t13_exec_dispatch.py) | 候補更新だけによる再読、重複保留後の空、SLICE、時計不足を区別する。roundごとの最終観測は各秒1件。観測なしの秒を推定で埋めない。 |

[現在の上限](../rfc/0014-exec-schedule-and-capacity.md#t13-exec-realtime)は64枠中少なくとも1枠の制御予約を必要とする。選択親の認証済み時計が次のslotに達しない場合、同じ親を何度照会しても署名権は発生しない。PXA2の取込上限も維持しており、EXECだけで全秒の約定は保証できない。

局所回帰22件は生成側の判定と取込候補の選択。Python 113件はオフライン。予約事前審査、取引プールの再編と実タイマーを含む全経路は型検査まで。実ノードでの連続供給・混合負荷、4台での受理・取消・約定・残高照合、再起動と深い再編は未実証。

### 2026-12-27　RFC-0006・0008・0012・0014・0019　原期限と署名前の資金確認（deadlines02）

[原期限内の実行可能性](../rfc/0014-exec-schedule-and-capacity.md#deadline-admission)のうち、契約に明示された待ち時間と入力を通常経路で再検査する。常駐V3の発効設定・期限値は変更していない。

| 入口 | 変更内容 |
|---|---|
| [Job・EXEC引継ぎ](../../consensus/core/src/palw_state_v2/fast_jobs/intake.rs) と [Minimalの期限判定](../../consensus/core/src/palw_state_v2/minimal_review/window.rs) | V3のMinimal契約ではOriginal収録窓末尾を基準に、同時に始まる証明書の期限、順次応答する既定の2役の各正規席と全予備区間、初回資料供給を加算する。新たな役務の追加はない。旧版の受付基準は維持する。 |
| [原資審査・Work受理](../../consensus/core/src/palw_state_v2/minimal_review/admission.rs) と [履歴検査](../../consensus/core/src/palw_state_v2/minimal_review/validation.rs) | 親の時計をそのまま使っていた事前検査を、候補Blue・DAAと認証済み親ヘッダから得る収録時計に変更した。受理時と復元時も元契約と凍結時計で判定する。Workは上限DAAと一致しても期限内、時刻上限との一致は不可。候補の発行世代が動いた場合は待機する。 |
| [常駐Job](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs) と [原資](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/job_preflight.rs) | 未署名の再開時にテンプレートの期限、Bond鍵、後継役務を照合。V3で両手数料と両担保の選択親・virtual一致を要求し、搬送費の見積にも選択点と世代を保持する。Job受付ではMiner担保の存続と同時消費も確認する。 |
| [有償登録](../../misaka/apps/cli/src/paid_submission/producer_exec.rs) と [共有EXEC候補](../../consensus/core/src/palw_tb1/exec_close_carrier/template_packet.rs) | 署名前に担保合計、予約済み入力、応答費、PANEL、元期限と候補全体のMassを照合。候補の組立てで別slotへの重複、署名違い、不完全な登録集合と追加取引の入力競合を検出する。 |

実行済みは期限関数の局所4件と既存のオフラインPython 113件。通常版・試験版と関連モジュールはRustメタデータ検査済み。追加したHolder・CLI・候補生成の統合回帰は型検査まで。端末別の測定とモデル読込・再実行の所要時間、各搬送枠、並行Job間の予約、選択子での実手数料受理と推論開始、再編と再起動を含む全工程は未確認。期限条件の一部を満たしても全工程の完了は保証しない。

### 2026-12-27　RFC-0003・0004・0006・0012・0014・0019　共有EXECの支払い確認（execaccept01）

[有償EXEC原本の抽出](../../consensus/core/src/palw_tb1/exec_close_carrier/accepted_packet.rs)で、選択受理したcloseと本体、ネットワーク、署名対象の割当、モデル開示、PANEL支払先を確認する。共有の場合は各参加者の単独草稿を実際の合成済み取引に置き換えて照合する。同一descriptorは一度だけ要求し、同じ手数料入力を複数回数えない。

[支払い確認](../../misaka/apps/cli/src/paid_hex64/exec_payment.rs)はV2 RPCの先頭ページで直後の選択子を調べる。子ヘッダと選択親、全受理IDの連鎖root、close本体における順序と各取引の署名込みハッシュを照合する。[判定関数](../../misaka/apps/cli/src/paid_hex64/exec_payment/history.rs)では別の収録元や後続ブロックを補充に使わない。rootが一致しても収録元と順序はrootだけでは判定できない。V2の正規ノードによる選択枝・収録元の読取を前提とする。

| 入口 | 確認時点と再開条件 |
|---|---|
| [有償登録](../../misaka/apps/cli/src/paid_submission.rs)・[計算](../../misaka/apps/cli/src/paid_hex64.rs) | 新規の試行予約前とMine・Originalの共通経路で全額受理を確認する。選択子待ち、履歴の一時欠測、枝の変更、不完全な受理を分ける。オフラインの原本だけでは新規計算を開始しない。旧Original・落選記録の照合、G14再実行、Courtはこの新規条件を課さない。 |
| [共有EXECの監視](../../misaka/apps/cli/src/paid_submission/producer_exec_watch.rs) | 署名原本が選択枝に現れても、支払確認前は受付完了を書き込まず、再送に戻らない。先端が変わったら確認し直す。観測期限でも判定できない場合は原本を保存して停止する。 |
| [FastJob常駐worker](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining.rs) | 新規処理・保存済みOriginalの再開に当たり、現選択点のEXEC割当、証明書、Original手数料の未消費・未解放を再確認する。親と取込世代が安定した場合に次のJobへ進める。独立したFFEXE002の実手数料受理は別途追跡する。 |

局所試験は受理履歴6件、現行の抽出関数と原本照合2件を共有キャッシュの依存ライブラリで実行した。オフラインPythonは113件。常駐workerとRPC接続は型検査まで。実際の受理欠落、再編、Pruned履歴、再起動時の再開および推論開始遅延は未実証。

### 2026-12-27　RFC-0003・0004・0006・0012・0014・0018・0019　独立回の計算開始（fastaccept01）

[予約規則](../rfc/0012-bonds-budgets-and-slashing.md#atomic-job-reservation)と[常駐役務の受付](../rfc/0014-exec-schedule-and-capacity.md#resident-latency)のうち、FastJobで新規計算に入るまでの選択履歴、入力と準備済みモデルの再確認を実装した。ネットワーク設定、合意の発効条件、署名形式、原期限は維持した。

| 処理 | 確認する内容 |
|---|---|
| [FFEXE002と開示原本](../../consensus/core/src/palw_state_v2/fast_jobs/execution/accepted_transactions.rs) | 選択されたcloseと凍結記録、実ブロックと元のJobを照合し、登録と各モデル開示の取引ID・絶対位置を取得する。同じ開示を複数Jobで利用できる。 |
| [提案と推論入力](../../consensus/src/pipeline/virtual_processor/processor/gc2_original_input_v1.rs) | 通常の提案照会と常駐workerを同じ親状態に接続する。実際の選択子の受理記録を復元した時点で[取引の照合](../../consensus/src/pipeline/virtual_processor/processor/gc2_original_input_v1/paid_close.rs)を行う。親以外で受理された同じIDを充当しない。原本との矛盾と取引の一部不受理を区別し、取込・剪定中の読み取りや候補変更は再試行する。既存Originalの検証には新規の開始条件を加えない。 |
| [Holderの原資確認](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining/original_funding.rs) | 独立回の両手数料と両担保について、選択親とvirtual、必要額、支払人、取引プール・保存済み予約との競合を実行前に確認する。支払予約が既にあれば同じ署名原本の復旧に限る。 |
| [モデル準備と再確認](../../misaka/palw/remote/src/tb1_exposure/minimal_producer/preparation.rs) | モデルを開く作業は別スレッドで行う。次の確認で元の選択子、Job、原資、予約、モデル参照、権限と期限が一致する時にだけ計算へ移る。準備済みのJobには一度優先して処理機会を与える。履歴欠測などの一時的な失敗は次のJobに引き継がない。 |

現行コードの局所試験は16件。内訳は選択子4、原本3、原資と巡回3、準備4、計算worker終了時2。共有キャッシュのライブラリを使った局所試験で、保存済み状態からの全件抽出、実効祖先の探索、永続予約の復旧とモデル実行を一体で試す段階は未実施。T13オフラインPython 113件成功。今回の準備枠と計算枠は従来の同時実行上限内で使う。複数worker間で最後の予約枠を競合させた場合、全モデルの実効並列性、実台帳での再編・再起動・IBDは未実証。

### 2026-12-27　RFC-0006・0012・0014・0015・0018・0019　同時予約と再開（atomic01）

T13基点 `56909e71ef` と作業差分。実装記録。検証と実証は別担当。公開設定とMDC-24の未採択条件を維持。

| 入口 | 実装範囲と制約 |
|---|---|
| [V3の巡回](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle.rs) | 前世代の開示ブロック欠測では、署名・予約前に先端と取込世代を再確認し、別用途や次の委任へ進む。送信済み・待機中の相手を飛ばす。原本・署名履歴の矛盾は停止。 |
| [常駐の手数料](../../kaspad/src/palw_tb1_holder/successor_exchange/funding.rs)・[予約原本](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy/journal.rs) | EXECと開示、資料供給も新規分の先端・世代・DAA・予算とMassを照合して一括追記。単独と一括で短期排他を共有。旧行は維持。5件以上の通常入力は16 KiB上限内でローカル形式 TB1FEE03 を使い、旧readerは非対応。別の支払権限には別journalが必要。予約行と確定記録の両方を失う障害には別途保全が必要。 |
| [役務入金](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/income.rs) | 予約済み入力と失効した見積を除外。資料不足・釣銭の確認待ちは系統別に保留し、独立する候補を処理する。 |
| [FastJob](../../consensus/core/src/palw_state_v2/fast_jobs/validation/atomic.rs) | 期限切れ時に解除する入力の所有者、移管時の予約、slotとclose、活動索引を照合。V1にV2のcloseを要求しない。 |
| [共有EXEC](../../misaka/apps/cli/src/paid_submission/producer_exec_direct.rs) | 単発でも署名意図と許可を照合。署名結果不明や新形式での予約欠落で再署名を保留。排他は同じローカル予約帳の範囲。 |
| [GC2同期](../../protocol/flows/src/ibd/gc2_bootstrap.rs) | 採択した発効前起点のUTXO・EVMを照合。経路選択中の取込状態・先端変更は再選択。発効後の任意のsnapshotの取込は対象外。 |
| [Wallet](../../wallet/core/src/utxo/context/service_income.rs)・[WASM](../../wallet/core/src/wasm/utxo/context.rs) | UtxoContext.observePalwServiceIncome が役務入金・後続支出・釣銭を追跡UTXOと照合。成熟・予約・拘束・未確定支出を区別する。照会は支出許可を伴わない。 |

### 2026-12-27　RFC-0014・0016・0019　EXEC供給と指値の補充（execquota01）

基点 `56909e71ef` と通常経路の作業差分。毎秒搬送案の有効条件、署名権限、公開プリセット、GC2の取込み上限と制御用slotは変更していない。ここでは実装箇所を記す。試験・実証は別担当。

| 入口 | 変更と境界 |
|---|---|
| [Holder](../../kaspad/src/palw_tb1_holder/successor_exchange/schedule.rs)・[資金](../../kaspad/src/palw_tb1_holder/successor_exchange/funding.rs) | 待機・完了した回と再送枠を使い切った行を残し、別の生きた回を巡回する。予約直前に選択親・取込世代とEXCRSV02候補を再取得。再起動時は保存済み署名とfreeze・席・資格を再照合する。 |
| [自動引継ぎ](../../misaka/apps/cli/src/schedule_control/automatic.rs) | 既凍結と有効な既存packetを先に計上。未凍結で原期限や公開余裕を失った回を新規候補から除外し、枠不足の回は待機。全完了・部分引渡・全失効を区別する。新しい資金・権限を自動で付与しない。 |
| [生成担当](../../kaspad/src/palw_round_producer.rs)・[一時保留](../../kaspad/src/palw_round_producer/realtime.rs) | 同一選択親・次の2回に限定したローカル提出済みの指値を、IDと署名を含む取引ハッシュで照合。取消・別署名・必要な祖先は維持する。候補が作成中に失効し保留だけで空になった場合は元の5照会内で再照会。未署名の探索と公表待ちを当該秒内に制限する。 |
| [テンプレート](../../consensus/src/pipeline/virtual_processor/processor/template.rs)・[選択](../../mining/src/manager.rs) | 専用の生成要求は通常のキャッシュを読まず、書き込まない。同じ組立の検証済み初回・補充バッチで、保留した指値のMass等を解放し、暫定板や払出枠を取らせない。加重・列順の両選択器で保留を無効取引の件数に加えない。受信側の合意規則は維持する。 |
| [選択受理](../../mining/src/manager/selected_acceptance.rs) | 空受理・再編や部分適用失敗でも候補更新を通知。原本と復元待ちに同じ署名がある場合は一度だけ残し、親の復元待ちで取消を失わない。 |
| [CLI](../../misaka/apps/cli/src/main.rs)・SDK | `palw position-receipt --operation <id> --remember-settlement` は接続先・網・契約・署名原本別に前回点を保存。`--forget-settlement` は比較点だけを削除。置換の新旧両注文を同じ公開点で照合する。資料不足・保留中は前回点を更新しない。 |

実際の補充件数は選択器に残る候補と手数料・Mass・予約・契約次第。リアルタイムの照会、割当、署名、提出、正規取込み、約定、残高反映を別判定とする。現行の保護枠・許可数から毎秒の連続供給を保証しない。

### 2026-12-27　RFC-0003・0006・0012・0014・0019　独立Jobの先行計算と再開（residentturns01）

| 通常入口 | 実装と境界 |
|---|---|
| [有償採掘CLI](../../misaka/apps/cli/src/paid_submission/miner_series.rs)・[登録再開](../../misaka/apps/cli/src/paid_submission/registration_resume.rs) | 明示した `pipeline_version=1` の独立Exact割当で、登録済みの署名原本を再開し、待機中に別の署名済みJobへ交代する。再見積中のテンプレート交代で候補の見積を全て捨てる。解決していない登録を越えて新しい支出を許可しない。 |
| [HolderのJob選択](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs)・[搬送](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/dispatch.rs) | 競合入力の除外を前倒し。署名・予約前に容量不足等が確定したときだけ、別の許可枠を追加で一つ探す。保存済み配送のメモリ上の走査は64件ずつ。選択済み・失効済みを待ち行列から外し、署名原本を残す。 |
| [常駐採掘](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining/original_turn.rs)・[計算](../../misaka/palw/remote/src/tb1_exposure/minimal_producer.rs) | 同じ選択親で同じ有効な通知が続く場合、5巡ごとに未公表の独立V3 Originalを先行計算できる。現用通知を維持し、先行計算では署名・公表しない。モデル準備と数値計算完了の通知を区別し、後者は通常の署名可能な巡回へ残す。候補は最大2件、処理開始は1件。再起動時は保存したJob位置と原本を使い、選択枝・権限・原期限・原資を再照合する。 |
| [予約](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy.rs)・[保存容量](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining/room.rs) | 新規独立Originalは本体と開示3件分の予約余力を前提とする。保存件数・総量を使い切った場合は保存済みの同一組のみ再送対象。全種別について署名後の台帳と通知のサイズを手数料予約前に別々に算入し、保存済みの組を二重計上しない。 |

巡回数は時間保証ではない。標準V3の単一枠、各Holderの権限・独立した原資・モデル資源、既存の支出上限を維持する。複数モデル同時実行、自然受賞、報酬成熟・決済、再投資、無人後続Jobは別々の未実証事項。公開プロファイルの発効条件は変更していない。

### 2026-12-27　RFC-0018・0019・0020　GC2起点の有効期間と同期保留（checkpoint02）

[4台の監査入力](../../kaspad/src/gc2_bootstrap.rs)の版2は、従来の4組のDB・journal・archiveおよびjournal基準の指定に `adoption` を加え、入力ファイル全体を運用者がSHA256で固定する。項目は `network`（ノードの網名）、`genesis`、`profile`（GC2 profile ID）、`block`（事前採択した起点）、`source`（取得元）、`procedure`（採択手続）、`maximumAgeMs`（許容経過ミリ秒）。取得元・手続の記録には運用者の信頼が必要。公開網の値はこの作業で決めない。旧版1は従来の資料一覧と隔離archival用に残す。

- [起点の照合](../../consensus/src/model/stores/gc2_bootstrap/freshness.rs)は4台で照合した元ヘッダー時刻に上限を加え、監査開始からの単調時計も併用する。同期・再起動で期間を延ばさない。失効は当該プロセスで保持する。将来時刻、桁あふれ、時計・原本の不足を保留する。通常のブロック有効性や過去の状態遷移には使わない。
- [IBD](../../protocol/flows/src/ibd/gc2_bootstrap.rs)は交渉、取得、取込worker、再開と切替で再照合し、期限切れをローカル事情として扱う。実行中の単一処理は次の境界で保留し、相手の違反扱いを避ける。[通常RPC](../../rpc/service/src/service.rs)は同期済み表示、決済、外部払出、役務入金・再利用を保留する。POSITIONの現在値とsafe・settledを区別する。
- 公開GC2の稼働と版2のPruned起動には採択資料が必要。古い起点は独立した再採択と再起動が必要。現在の取込は発効前起点からの再生に限定され、任意の発効後スナップショットや稼働中の起点更新には対応しない。公開網の更新手続と許容期間、長期間停止後の復帰、別系統の外部クライアントは未実証。

### 2026-12-27　RFC-0006・0014・0019・0020　TB1通信受付・先行準備・役務交代（checkpoint02）

[Mainnet前P0の決定](../adr/0006-threshold-randomness-and-custody.md)と[役務通信の規則](../rfc/0006-tb1-randomness-and-release.md#resident-ingress)を適用する。

| 通常入口 | 処理内容と再開条件 |
|---|---|
| [受信](../../kaspad/src/palw_tb1_holder/successor_exchange/ingress.rs)・[通信予算](../../kaspad/src/palw_tb1_holder/vss_exchange.rs) | 常駐の受付スレッドは鍵やDBを持たず、未完16接続、9種類各8件まで。SRP1/2、SFV1/2、HCV1は本文まで受け、対話型は応答前の所定の要求部分まで読む。期限を迎えた対話接続と完全一致する待機中の再送を除き、満杯なら新着を保留せず破棄する。待ち行列は非永続。再送時も正規の原本と元期限を使う。分割I/Oの通信予算を通算する。 |
| [役務処理](../../kaspad/src/palw_tb1_holder/successor_exchange.rs)・[SCHEDULE](../../kaspad/src/palw_tb1_holder/successor_exchange/schedule.rs) | 早期受付時は別の送信を先行させない。受信した解放資料の用途、SCHEDULEの要求した回だけを照合。元の選択履歴・割当・世代・署名の照合を保持し、次巡にローカル処理を確保。受付と検証の時間は ingress_frame_us・ingress_queue_us・段階別計測に分離。 |
| [先行準備](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/publication.rs)・[新規Job](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs) | 欠けたdealerのcross私信に送信枠を使わず、他dealerの資料と準備可能な別の回を処理。未受理の新規Jobは合意時計が次の受付窓を指してから、当該回のReadyと資源を再照合する。受付済み、署名済み、支出予約済みの所属回を変更しない。 |
| [現任と後継](../../kaspad/src/palw_tb1_holder/successor_exchange/funding.rs) | 親が限定されるROLE凍結を先行。両者の原本・権限・原資を分けて交互に送信機会を与え、同一巡の搬送は最大1件。待機判定は役務の認可IDごとに保存。前提不足は再照会し、別の役務の判定を流用しない。 |
| [計画停止](../../scripts/ops/testnet12_tb1_maintenance.py) | T12のVPSビルドと一括停止入口に追加。対象プロセス、選択点、同期、取込世代、EXEC・PANEL・ROLEの期限、後継と独立leaseを照合。交換・交代中、期限情報のない旧版、不明時は停止を保留し、次回の操作で再取得する。緊急停止や他の運用入口には適用していない。 |

現行のTB1暗号、閾値、署名原本、通信形式、公開Testnet12の合意規則を維持する。相手側の履歴処理は対話中の応答待ちに含まれる。独立回の公開発効、連続供給、現任と後継の実際の併走、遅延時の期限内収録、公開第2世代Finalは未判定。

### 2026-12-27　RFC-0006・0014・0019　TB1の応答待ちと履歴検査の分離（reply01）

基点 56909e71efc5052f6462d2f4ecb2be73b00ad9a4 とT13の作業差分。checkpoint02に続く通常のHolderの変更。通常ROLEにも適用する。公開網の発効条件、暗号、通信形式、原期限と採択済みJobの割当は変えない。

| 処理 | 実装と保全する条件 |
|---|---|
| [受付と順序](../../kaspad/src/palw_tb1_holder/successor_exchange/ingress.rs) | 独立日程のない構成も待ち行列があれば早期受付の対象。早期受付の次巡は役務側を優先する。GC2の公開資料TGC5と投票TGC6は有効な構成・識別子・長さを確認してから別々の最大8件の列へ。完全に受けた本文を通信待ちの期限で失効させない。TGC6には保存確認を要する送信元があり、dial01で応答用の接続を保持するよう修正。資格、選択履歴、署名、原期限、保存の判定は従来の各処理で行う。満杯時は新着を落とし、既存の待機分は追い出さない。 |
| [返信](../../kaspad/src/palw_tb1_holder/successor_exchange/response.rs)・[通信時計](../../kaspad/src/palw_tb1_holder/vss_exchange.rs) | 短期凍結票、lease同意、SCHEDULE取得ごとに各席1接続、各処理最大4枠。本文上限の予約後に送信。送信済み接続の読み取りだけを別スレッドに渡し、残りの通信時間を断片ごとに延ばさない。鍵、台帳、送信判断はHolderに残す。終了時は接続を閉じて回収。未処理返信は揮発性で、再起動や不応答で署名記録・送信試行の消費を巻き戻さない。 |
| [独立回](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/publication.rs)・[役務同意](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/leases/exchange.rs) | 返信採用時は取込世代と現在の選択枝で元のleaseと席を再照合。短期凍結票は回、用途、凍結対象、発表期間、署名まで照合。役務同意は所有者・役務鍵の組を確認する。元の支出・署名記録を保ち、既存Jobを別の回で再抽選しない。 |
| [SCHEDULE](../../kaspad/src/palw_tb1_holder/successor_exchange/schedule.rs) | 同一巡の対象計画で選択親の状態読出しを共有。各回の原資、鍵、期限と選択枝を独立に照合し、個別準備エラーがあっても他の回を処理。取込世代・先方・席・回・段階ごとの要求識別子を照合し、署名や解放資料の検査を通った返信だけを取り込む。対象限定の照会で他の回の返信を捨てない。 |
| 観測・別担当の判定 | ingress_frame_us、ingress_queue_us、peer_response_us、schedule_fetch_unavailable_countと既存の段階別記録を使用。遅延・切断中の他席と他回の進行、枝変更・再起動時の署名原本と試行上限、現任・後継の並行、期限内収録、連続Jobの成立は未検証。 |

TCP接続・要求書込み・複数往復のVSS交換は同期処理が残る。相手が応答を作るまでの時間は通信待ちに含む。未完の受信、応答が必要な接続、合意上の締切は引き続き失効し得る。ビルド・実証・公開操作は行っていない。

### 2026-12-27　RFC-0006・0014・0019　役務の接続開始と送信の分離（dial01）

基点 56909e71efc5052f6462d2f4ecb2be73b00ad9a4 とT13作業差分。reply01の返信読取り分離に続く変更。通常のHolderで、勤務中の署名者と接続担当の権限を分離する。既存ネットワークの発効条件、暗号、署名閾値、wire形式、Jobの所属回、合意時計を変更しない。

| 入口 | 接続中に保つ状態と再開条件 |
|---|---|
| [接続処理](../../kaspad/src/palw_tb1_holder/successor_exchange/dial.rs)・[Holder](../../kaspad/src/palw_tb1_holder.rs) | 各処理につき最大4枠。既存TokioのタスクにTCP接続だけを渡す。要求、鍵、通信容量予約、選択状態はHolderが保持。接続成功や確認を要する投票の到着を通知し、通知をまとめて再開する。接続の間は合意セッションを保持する必要がない。通信待ちの終了、原期限内の受理、永続保存を別々に判定する。 |
| [現任と後継](../../kaspad/src/palw_tb1_holder/successor_exchange.rs)・[送信順](../../kaspad/src/palw_tb1_holder/successor_exchange/dealer_routes.rs) | 開始時だけ巡回位置と試行数を進める。接続中の席は新規選択から外す。元の選択親との祖先関係、取込世代、役務、席、送信先、両期限、必要なdealerの資料、鍵を再照合。受信後はローカル処理の機会を保つ。短期凍結票、交代票、解放資料も接続待ちを分離。旧世代は元のjournalから同じ世代をもう一度だけ処理でき、その続きのために新しい接続は開始しない。 |
| [SCHEDULE](../../kaspad/src/palw_tb1_holder/successor_exchange/schedule.rs)・[独立回](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/continuation.rs) | SCHEDULEは元の段階、相手、方向、要求識別子を再照合。独立回は元のlease・Claim・通番・用途・回・対象段階を選択履歴から再取得。凍結票は保存原本を再検査。役務同意も同じ署名原本・宛先・要求だけを送信する。返信用予約は接続から読取りへ移す。送信試行を再度消費せず、失効・停止・再起動時にも記録を取り消さない。 |
| [GC2](../../kaspad/src/palw_tb1_holder/successor_exchange/gc2.rs)・[受信](../../kaspad/src/palw_tb1_holder/successor_exchange/ingress.rs) | 選択済みで原資のある役務交換、公開資料、P2票の接続を分離。TGC5は本文だけを保持。TGC6はGatewayが各接続でRETAINEDを待つため、個々の応答先を保持し、同じ本文でも応答先を統合しない。割当、署名、原期限、保存、選択状態を確認後にだけ受領を返信する。 |
| 停止・観測 | 未完の接続と予約はメモリ上に限定。接続の破棄時はタスクを中止し、未使用の接続を解放。再起動は署名・送信・資料の既存記録から再開。peer_connect_us、peer_dispatch_expired_count、peer_response_us、ingress_queue_us と役務別記録を分ける。ローカル照合で先頭送信が遅れた場合は遠隔席の通信失敗回数に加えない。 |

別担当による確認対象は、応答のない1席と他席の同時進行、連続着信時の交代と先行準備、選択枝・取込世代変更時の破棄、消費済み試行の再起動、TGC6の複数接続と保存確認、現任と後継の期限内収録。初回復旧用VSSの接続、接続後の要求書込みと複数往復のVSS交換には同期処理が残る。Gatewayの250ミリ秒以内の応答、2秒以内の役務交換、Mainnetの性能目標、公開T12での改善は未実測。

### 2026-12-27　RFC-0006・0014・0019　TB1の対話型VSSと役務の並行処理（tb1startup01）

基点 56909e71efc5052f6462d2f4ecb2be73b00ad9a4 とT13の作業差分。dial01で残った初回復旧・後継役務・独立回・SCHEDULEの対話型VSSを対象とする。既存の認証方式、署名対象、フレーム順、原期限、受付済みJob・Claimの所属回を維持する。選択された契約と各機能の発効条件は変更しない。

| 通常入口 | 進行と失効 |
|---|---|
| [認証通信](../../misaka/palw/tb1-channel/src/progress.rs)・[通信時計](../../kaspad/src/palw_tb1_holder/vss_exchange.rs) | 1接続で1レコード。送受信の途中位置と未完の段階をメモリ上にだけ保持する。通信の待ちで他の席へ制御を返す。署名・暗号化・受取処理を短い書込みのたびにやり直さない。受信側は元の保存処理に成功後、受領返信を送信。送信側はその認証後に完了。保存処理自体の WouldBlock は接続を終了する。 |
| [初回復旧](../../kaspad/src/palw_tb1_holder/vss_exchange/startup.rs)・[資料保存](../../misaka/palw/remote/src/tb1_exposure/vss_link.rs) | 専用受付は5バイトのヘッダーまで。読取り中と待機中を合わせて最大12件。下位席から接続し、相手ごとに進行。EXEC・PANELの各担当が元のjournalと保管済み入力を開く。返信喪失後の同一資料の再送を許し、同一経路を重複計上しない。選択枝・取込世代・計画・交換終端を照合。 |
| [現任と後継](../../kaspad/src/palw_tb1_holder/successor_exchange.rs)・[通信状態](../../kaspad/src/palw_tb1_holder/successor_exchange/conversations.rs) | 通常のEXEC・PANEL・ROLEと選択子に基づく契約は相手ごとに1接続。元の経路・鍵・担当・祖先関係・窓を再照合する。再開に新しい送信順を消費しない。後継委員会の交代だけで独立回やSCHEDULEの通信を終了しない。 |
| [独立回](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/continuation.rs)・[SCHEDULE](../../kaspad/src/palw_tb1_holder/successor_exchange/schedule.rs) | 独立回はEXEC・PANELと相手ごとに1枠。受信開始と発信予約に既存の試行記録を使い、再開中は再課金しない。元lease、通番、Claim、完全な回ID、段階、原期限、担当と宛先を再取得。SCHEDULEは相手ごとに1枠で対象回を固定し、特定回の受信だけで兄弟回を破棄しない。 |
| [常駐処理](../../kaspad/src/palw_tb1_holder.rs) | 既存の通信予算を分割I/Oに通算する。ローカルの履歴確認中は進行中の対話の待ち時計を除外し、先頭送信の上限、Blue・DAA・合意時刻は延長しない。取込中・役務終了時は未完の通信を破棄。切断・再起動後は元の保管資料、試行記録、受付時契約から再開。 |

別担当に引き継ぐ確認は4席各60件の初回交換、通常各用途30件、分割送受信、受領返信の喪失、1席停止時の他席・後続回の進行、現任と後継の併走、通常の先端更新と再編、取込・再起動、期限をまたいだ通信の破棄、既存版との相互運用、試行枠と署名原本の一致。GC2専用VSS、公開資料の要求送信・応答書込み、他ノードでの処理待ちには同期区間が残る。全処理の2秒以内の完了、独立回の継続供給、公開網の改善は未実測。本差分でのビルド・試験・公開操作は行っていない。

### 2026-12-27　GC2資料交換と投票の通信待ち（gc2sessions01）

基点 56909e71efc5052f6462d2f4ecb2be73b00ad9a4、T13作業差分。RFC-0006・0008・0014・0019。対象は既存のGC2契約で許可された交換。契約の対象、署名条件、費用、期限、公開設定を維持する。

| 通常の処理 | 中断、再開、完了の条件 |
|---|---|
| [TGC3・4](../../kaspad/src/palw_tb1_holder/successor_exchange/gc2/private.rs)と[保管処理](../../misaka/palw/remote/src/tb1_exposure/successor_dealer/inbox/common/gc2.rs) | 資金確認済みの回を交互に巡回する。継続中の通信は発信・着信各4件まで。回と相手の席を組にし、再開時に親・取込世代・認可起点・原資・両鍵の担当・宛先・Blue窓と解放DAAを照合する。受信待ちの行が必要な相互検査だけを保留する。途中からの再開時は元の保管記録を開き、完了を確認した発信経路だけを記録する。 |
| [TGC5](../../kaspad/src/palw_tb1_holder/successor_exchange/gc2/quorum.rs)・[TGC6](../../kaspad/src/palw_tb1_holder/successor_exchange/gc2/c1.rs) | 送信途中は書込位置と宛先・原本識別子を保持。選択状態と保存済み本文を再確認し、同じ接続で続きを送る。投票の送信予約は再取得しない。受領通知は元の投票が保存され同じ親である場合にのみ個々の接続へ返す。返信保留は最大8件。 |
| [通信管理](../../kaspad/src/palw_tb1_holder/successor_exchange/gc2/transport.rs)・[常駐役務](../../kaspad/src/palw_tb1_holder/successor_exchange.rs) | 履歴処理を挟む際は、通信中断直後から同巡のほかの役務にかかった時間も通信待ちから除く。専用受付のヘッダー待ち、接続開始から先頭送信までの上限、合意上の期限は延長しない。同期取込、担当失効、枝替えで対象外になった通信は破棄し、未完の状態をDBには保存しない。 |

引継ぎ項目は接続途中の短い読み書き、担当の違う複数回、行不足、履歴遅延、受領通知の喪失、再編・取込・停止と復元。送信完了は相手の台帳での採択やFinalを保証しない。今回の実装ではコンパイル・回帰・実動はいずれも未実施。

#### 全20 RFCの残件の区分（2026-12-27）

- [V3の公開設定読込](../../consensus/core/src/config/params.rs)と[新規Jobの受付](../../consensus/core/src/palw_state_v2/fast_jobs.rs)および[復元](../../consensus/core/src/palw_state_v2/fast_cycle/intake_restore.rs)には実装がある。隔離用V2と区別する。委員交代、複数モデル、報酬再利用、再起動までの無人運転と全クライアントが同じ状態を表示できるかは未実証。
- [最小GC2の制限](../../consensus/core/src/palw_gc2/minimal_activation_v1.rs)は稼働中履歴のアーカイブ保持を要求する。[発効前の採択起点からの再生](../../protocol/flows/src/ibd/gc2_bootstrap.rs)は既存の対応。発効後の状態を直接取り込む機能は提供していない。対応範囲を越えた取込には採択済みの認証・復元条件が必要。
- 配布用Genesis、初期モデル登録資料、実網のP2日程と移行資料は公開準備の残件。隔離値の転用は行わない。未実測の性能・継続運転と未実装を分けて管理する。20件の対応表は完成率を表さない。

<a id="mainterms01"></a>
## 2026-12-27　Mainnet v4の経済値と個別Courtの発効点

T13基点 `56909e71ef` と作業差分。上記の経済値・40/60の採択待ちの記録を更新する。実網の選択親・移行履歴・発効操作は対象外。

| 工程 | 通常経路と保存 | 別担当での確認 |
| --- | --- | --- |
| 先行Court | [v4の記述子](../../consensus/core/src/palw_gc2/public_court_activation_v1.rs)と[CLI](../../misaka/apps/cli/src/public_gc2.rs)で市場と先行BMR1方針IDを固定。v1〜v3は従来のバイト列。 | v4旧候補は再作成。別網、差替え、ID欠落、短期台帳の拒否 |
| 市場・P2 | [Trial::MAINNET_V4](../../consensus/core/src/palw_state_v2/moe3_order/batch/mdc.rs)、[市場](../../consensus/core/src/palw_gc2/mainnet_market.rs)、[P2](../../consensus/core/src/palw_gc2/public_activation.rs)のHと履歴の一致。履歴監査の `matchesMainnetV4MonetaryTerms` は値のみの比較。 | 異なる履歴・未承認の親の拒否、成熟差2と保護境界、端数・失効・両窓・生涯上限、再起動・IBD |
| 責任受付 | [QF1](../../consensus/core/src/palw_state_v2/bmr1/qf1.rs)で有効なP2を参照。役務予約が同ブロックでP2の行挿入に先行しても同じHを適用。[復元時](../../consensus/core/src/palw_state_v2/bmr1/qf1/accounting.rs)は選択枝の両記述子を照合。 | H−1、H、H飛越の新規責任、H後の旧債務回収、分割、受取資格、再編・再適用と復元 |

経済評価・公開移行は未完了。発効のための `history::APPROVED` は実網の選択親・状態root・残債・既発行IDを照合した原本とdigestに限る。今回ビルド・試験・公開操作は行っていない。

<a id="publicio01"></a>
## 2026-12-27　TB1の受信済み資料と公開要求の送信（publicio01）

T13基点 `56909e71ef` と作業差分。[RFC-0006の役務通信と履歴照合](../rfc/0006-tb1-randomness-and-release.md)とRFC-0014の元時計を適用する。公開環境の設定、署名方式、採掘認可、合意期限、送信上限は変更しない。

| 通常経路 | 保存・再開・中断 |
| --- | --- |
| [受付](../../kaspad/src/palw_tb1_holder/successor_exchange/ingress.rs) | 先頭から2秒以内に受信を完了したFCP1短期投票とFCL2同意は、履歴待ちで返信用接続が失効しても本文とメモリ予約を保持する。短期投票、対話型ルート、同意は別々の各8件の待ち行列。同じ本文でも接続を取り違えない。未完成の通信やTSX1照会には従来の時間制限を適用。 |
| [短期投票](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle.rs) | 選択状態、元の回、席、署名を確認してから予約。検査済みの相手票を元の回・席で保存し、返信先が失効していれば返信の試行枠を消費しない。 |
| [同意](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/leases/exchange.rs)と[日程](../../kaspad/src/palw_tb1_holder/successor_exchange/schedule.rs) | 同意の送信時は選択親・取込世代に加え元の候補時計を再照合。日程資料は元の親と取込世代を固定。日程の取得結果は元の回と資料識別子で再照合。 |
| [要求・返信の継続処理](../../kaspad/src/palw_tb1_holder/successor_exchange/response/writes.rs) | 役務ごとに発信は各席1件、返信の書込み保留は8件。部分送信時だけ残りの本文を別途予約し、同じ接続で続きを書く。選択変更と通信の一時停止を区別。送信完了後に限り受信担当へ引渡し、応答までの通信予算を引き継ぐ。 |

未処理の受信本文・接続・部分送信はメモリ内だけに置く。再起動では保存済みの票・同意・試行台帳を使い、未完の通信に新しい試行権を付与しない。取込中断、期限超過や先端変更で未送信分を破棄しても既消費の枠は戻さない。返信完了と台帳上の採択は別判定。

別担当の確認項目は、2秒を跨ぐ履歴処理、同一本文の別接続、待ち行列の競合、短い書込み、未送信時の選択変更、候補時計の更新、再編・取込・再起動。受付と分割書込みの回帰ケースは追加済み、実行は未実施。Minimalの資料本体の読込み、旧世代の解放資料・引継ぎ票の一方向送信には同期処理が残る。全役務の所要時間は未実測。

<a id="minimalio01"></a>
### 2026-12-27　Minimalの資料受付と保存通知（minimalio01）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と作業差分。publicio01で残したMinimalの同期読込みを変更した。合意上の期限・署名条件・公開設定は変更しない。

| 経路 | 入力・制限・再開 |
| --- | --- |
| [送信形式](../../kaspad/src/palw_tb1_holder/minimal_wire.rs)・[送信許可](../../kaspad/src/palw_tb1_holder/worker_authority.rs) | MNR3の承認票とMNM3の採掘資料で内外の用途と長さを照合。承認票上限、資料上限と付随する署名文の長さ、64 MiBの保管上限、署名済みの送信枠を適用する。 |
| [搬送](../../kaspad/src/palw_tb1_holder/gateway_delivery.rs)・[試行台帳](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/action_journal.rs) | 旧上限8,192バイト以下の送信待ちは250 ms。今回扱えるようにした大きな資料は受信側の2秒に合わせる。接続先を並行処理し、書込み前に選択状態を再照合する。元の試行IDと回数上限を保ち、保管通知を受けた相手を記録する。 |
| [受信](../../kaspad/src/palw_tb1_holder/successor_exchange/ingress.rs)・[予約](../../kaspad/src/palw_tb1_holder/successor_exchange/ingress/minimal.rs) | 本文の領域を事前予約し、1接続1巡64 KiB以内で読み進める。承認票と採掘資料で待ち行列各8件とバイト枠を分ける。期限内に揃った本文は返信接続が失効しても保持する。未保存の本文は再起動で消える。 |
| [照合と保存](../../kaspad/src/palw_tb1_holder/successor_exchange/minimal_review.rs) | 担当workerが元の割当、選択枝と取込世代を確認。保存後に限り同じ接続へ受領を通知する。同一行為の同一本文を再受信しても保管量を重複計上しない。異なる本文を拒否し、再起動時は保存済み原本から件数・容量・メモリ予約を復元する。受領は合意上の採択を意味しない。 |

回帰項目は断片受信、途中切断、返信期限後の本文保持、容量枠間の独立性、再送ID互換。実行は別担当。保存前後の枝替え、再起動と実効帯域、旧世代の解放資料・引継ぎ票の同期送信も引き続き確認する。

<a id="market-resident-status"></a>
### 2026-12-27　連続市場と役務の先行準備の実装範囲

- [RFC-0016 §11.8](../rfc/0016-position-market-and-rewards.md#t13-market-latency)の[15分×40回](../../consensus/core/src/palw_model_market_v1/moe3/auction/listing.rs)、[切替・取消優先](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue.rs)、[価格時間優先](../../consensus/core/src/palw_model_market_v1/moe3/auction/clob.rs)、[残量・手数料・払出処理](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/continuous.rs)がある。[市場の発効判定](../../consensus/core/src/palw_gc2/mainnet_market.rs)と[リアルタイム生成](../../kaspad/src/palw_round_producer.rs)は別条件。TX設定時は[隔離用annexまたは公開Minimal版3の条件](../../consensus/core/src/palw_gc2/profile.rs)が必要。[公開向け接続候補](#execmarket01)のEXEC許可は未発効。毎秒の選択受理・通知遅延・決済は別々に測る。
- [RFC-0006](../rfc/0006-tb1-randomness-and-release.md#resident-service)の[600秒周期で2回先](../../consensus/core/src/palw_fast_final600.rs)、[後継の担当範囲](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/leases/native.rs)、[複数委任の巡回](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/turns.rs)、[Readyを要求するJob受付](../../consensus/core/src/palw_state_v2/fast_jobs.rs)がある。未来の秘密は公開せず、G14担当の抽選はClaim固定後。30〜60秒周期・8回先は比較案。交代6回と第7世代の準備、欠落時の後続Job、BFT全席停止中の継続は同一候補での実測を要する。

<a id="execmarket01"></a>
### 2026-12-27　公開Minimalと市場EXECの接続候補（execmarket01）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と作業差分。[改訂案 §8](../rfc/proposals/RFC-T13-Exec-Market-1s.ja.md#mainnet-market-exec-candidate)の実装。上記の調査時点で隔離用annexだけを見ていた箇所を更新した。公開採択・発効・実測は未了。

| 入口 | 条件と観測点 |
| --- | --- |
| [公開Minimal](../../consensus/core/src/palw_gc2/public_minimal_activation_v1.rs)と[GC2](../../consensus/core/src/palw_gc2/profile.rs) | 初回の公開Minimal版3だけで既存市場のTXと日程を照合。P2のIDを維持する。旧版・他網・元契約の置換を拒否。共通の発効判定をヘッダー、テンプレート、履歴、生成担当で使用する。 |
| [CLI](../../misaka/apps/cli/src/public_gc2.rs) | MainnetのP2設定を `--override-params-file` に指定し、`palw gc2-activation inspect-market-exec --input <Minimal入力JSON> --parent-carriage <採択親の正規状態>` を使う。前提不一致はエラー。整合時も `releaseHolds`、`directExecHistoryLimit`、`laneMergeLimit` を確認する。設定の作成・書換え、署名、発効はしない。 |
| [生成](../../kaspad/src/palw_round_producer.rs)・[順序](../../consensus/core/src/palw_gc2/order.rs) | 発効後に生成を明示しなければ過去のroundを埋めない。発効後の通常順序とEXEC取込順序にMinimal IDを拘束。履歴枠で直接参照1件も処理できない候補を拒否。 |
| [選択](../../consensus/src/pipeline/virtual_processor/processor/gc2_virtual_v1.rs)・[伝播](../../protocol/flows/src/flow_context.rs)・[メモリプール](../../mining/src/manager/selected_acceptance.rs) | EXECを台帳の親から除き、選択受理の照合へ接続。取込前と再編時の注文保持・復帰を確認する。 |
| [復元](../../consensus/core/src/palw_state_v2/gc2_protocol_profile.rs) | 保存した公開Minimalと選択Court・P2の照合。親状態・元の設定・発効境界を再確認し、巻き戻しでは前契約を使う。 |

[公開EXEC許可](../../consensus/core/src/palw_exec_v2.rs)は false のまま。新規のMainnet設定は採用できない。事前検査には配布対象のGenesis、先行するCourtとP2、指定親の状態が必要。隔離値で代用しない。回帰ケースは版・外枠取り違え、履歴上限、発効前後、単独親、取込順序、巻戻し・再適用、読取専用CLI。Rustの構文読込みと差分の空白検査のみ。型検査、回帰実行、4台の連続運転、毎秒の選択受理、実際の市場決済は別担当の未確認項目。

<a id="handoffio01"></a>
### 2026-12-27　RFC-0006・0014　交代中の解放資料と票の送信（handoffio01）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と作業差分。[常駐役務](../rfc/0006-tb1-randomness-and-release.md#resident-service)・[通信と期限](../rfc/0014-exec-schedule-and-capacity.md#deadline-admission)の通常Holderが対象。役務の任期、将来2回分の準備、署名条件、公開時点、選出規則と旧契約は変更しない。

| 入口 | 送信前と再開時の条件 |
| --- | --- |
| [解放資料](../../kaspad/src/palw_tb1_holder/successor_exchange/release_packets.rs) SRP1・SRP2 | 元の割当、用途、close、席に対応する資料を検査。イベント方式では仮想DAAでの解放許可も再照合する。 |
| [凍結票](../../kaspad/src/palw_tb1_holder/successor_exchange/freeze_votes.rs) SFV1・SFV2 | 予約済みの票と同じ回の委員鍵、原期限で処理。元契約の経路はEXEC・PANELに限定する。 |
| [引継ぎ票](../../kaspad/src/palw_tb1_holder/successor_exchange/handover_votes.rs) HCV1 | 親と予約済みの声明に対応する現任の票だけを送る。交代後に現任の未完了送信を引き継がない。 |

- [送信処理](../../kaspad/src/palw_tb1_holder/successor_exchange/response/writes.rs)は初回に一括書込みを1回試す。途中まで送った場合は未送信分のメモリを予約し、同じ接続と検査条件を保持する。[継続枠](../../kaspad/src/palw_tb1_holder/successor_exchange/response/writes/push.rs)は現任3種と元契約2種に各4席まで。1巡で各接続に最大1回書き込む。待機中の接続は書込み可能になるまで履歴を再読しない。再開直前に選択親、取込世代、読取世代、仮想・候補DAAの原期限を再照合する。照合失敗時はその接続を閉じる。
- [Holder](../../kaspad/src/palw_tb1_holder/successor_exchange.rs)の既存の25ms待機を共有する。[通信時計](../../kaspad/src/palw_tb1_holder/vss_exchange.rs)はローカルの履歴処理を除き送信待ちに累計500ms。初回書込みの2秒上限と受信側の全体期限は延ばさない。席変更時は元契約用の枠を維持し、取込中や選択状態の喪失時は全枠を破棄する。再起動では接続を復元せず、元の署名記録と選択枝から再判定する。送信の受付・完了は相手の受理や定足数の成立を示さない。
- 観測は `public_push_partial_count`、`public_push_resumed_count`、`public_push_abandoned_count`。最後の値は再開処理でのエラーのみ。期限での掃除や席変更による破棄を含まない。全分割位置、期限切れ、権限喪失、同一席の二重送信、現任と元契約の並行処理を回帰に追加した。Rust構文読込みと差分空白検査のみ実施。型検査、回帰実行、6交代・第7世代準備、通信遅延下のJob継続と実測は別担当で未確認。

<a id="execmarket02"></a>
### 2026-12-27　RFC-0014・0016　市場EXECの生成待ちと注文受付（execmarket02）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と作業差分。[市場搬送案 §8.1](../rfc/proposals/RFC-T13-Exec-Market-1s.ja.md#exec-template-budget) の通常ノード実装。公開EXEC許可は閉じたまま。既存の市場決済、親の選択、予約済みslot、署名journal、原期限を保つ。

| 経路 | 変更・確認点 |
| --- | --- |
| [注文受付とテンプレート生成](../../mining/src/manager.rs)・[キャッシュ](../../mining/src/cache.rs) | 生成の排他を通常とEXECで分離し、保持は各1件。注文・取消、[選択受理と巻戻し](../../mining/src/manager/selected_acceptance.rs)で再利用を停止する。構築中の通常候補が後から古い内容を再登録するのを防ぐ。無効化で外部所有者の予約を解放しない。 |
| [生成担当](../../kaspad/src/palw_round_producer.rs)・[再試行](../../kaspad/src/palw_round_producer/realtime.rs) | 割当照会時に残る時間を基に、同じroundの再試行、nonce探索、提出待ちに共通の上限を置く。親変更や時刻補正で延長しない。署名予約と署名前には従来の権限、壁時計と日程も再照合する。再起動時は永続記録を読む。 |
| [候補選択](../../consensus/src/pipeline/virtual_processor/processor/template.rs)・[EXEC変換](../../consensus/src/pipeline/virtual_processor/processor/evm.rs) | 期限後に次の取引補充を始めない。期限切れはローカル処理のみ。EXECに載らないEVM候補や自動入金申請を選択せず、通常経路の入金検査を保持する。 |

回帰6件を追加。通常候補作成中の受付・EXEC選択、キャッシュ所有権と競合、親の往復、入金申請と期限切れ・同時要求、時計補正、[履歴検査前の期限切れ](../../consensus/src/pipeline/virtual_processor/tests/template_parent_snapshot_v1.rs)を対象とする。Rust 10ファイルの構文と差分空白を確認。型検査・回帰実行・実測は別担当で未確認。進行中の個々の処理を割り込み停止する保証はない。通常とEXECが同時に資源を予約する場合のピーク量、PALW同時負荷、注文・取消・約定遅延は実測が必要。64枠の制御予約を維持するためEXEC単独での連続生成は最大63秒。

<a id="execmarket03"></a>
### 2026-12-27　RFC-0006・0014　SCHEDULEの全回の容量検査と予約の再開（execmarket03）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と作業差分。[毎秒搬送案](../rfc/proposals/RFC-T13-Exec-Market-1s.ja.md)に使う既存SCHEDULEの事前検査。発行数、制御枠、凍結規則、公開設定、wireと台帳形式を維持した。

- [ノードの日程読取](../../consensus/core/src/palw_unified_carrier_and_eligibility_v1/schedule/plan.rs)と[CLIの自動引渡し](../../misaka/apps/cli/src/schedule_control/automatic.rs)で計画の復号、同一回の再送、全回の同時容量、保持量、搬送Massを同じ処理で検査する。保持された履歴では計画以外を含む全受理件数を走査予算に算入する。未凍結の対象では元の4席、委任・独立通信鍵、役務期間と保護予約を照合する。全回が共用する予算の違反や異なる同一回の本文は全体の検査失敗とする。
- [予約済み記録](../../consensus/core/src/palw_state_v2/exec_carrier/control.rs)と既存ファイルを新規割当より先に照合する。凍結済みなら委員退任後も凍結時の生成権の件数・用途・元の予約内容を照合する。既存の未凍結ファイルは選択枝での生成権、使用済み予約と空き枠を照合し、不足時はその回を待機に戻す。ファイルや署名履歴は変更せず、他の回の引渡しを続ける。見失った先端からの結果を破棄し、同じ先端での読取エラーは報告する。
- [操作と出力](../../scripts/drills/tb1_recovery_signing.md#schedule-handoff)。自動引渡しは未署名で、[Holder](../../kaspad/src/palw_tb1_holder/successor_exchange/funding.rs)側の署名前の候補時計・正規アンカー・担保・手数料検査を維持する。引渡し、公開、許可消費、正規取込みを別判定とする。
- [全回の容量・走査と再送・読取経路の一致](../../consensus/core/src/palw_unified_carrier_and_eligibility_v1/schedule/plan/retained_tests.rs)の3件、CLIの凍結内容・再編時の再開2件を追加し、使用済み予約の既存回帰を拡張。Rust構文と差分空白のみ確認。型検査、回帰実行、複数回の同時運転・取込み性能は未確認。

<a id="schedrestore01"></a>
### 2026-12-27　RFC-0006・0014　委員会交代後のEXEC日程の復元（schedrestore01）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と作業差分。[連続市場と役務の準備](#market-resident-status)のうち、将来の市場EXECに使うSCHEDULEを対象とする。Job用のEXEC乱数・PANELの選出時点、委員の任期、公開設定、台帳形式は変えていない。

- [通常受付](../../consensus/core/src/palw_unified_carrier_and_eligibility_v1/schedule/plan.rs)と[保存状態の復元](../../consensus/core/src/palw_state_v2/exec_carrier/restore.rs)で、日程、独立通信鍵、最低容量、記録済みの起点Blueを共通検査する。起点Blueを持たない旧形式は当時の情報で照合する。起点ごとに全計画を調べ、4席が揃った後も同一世代・同一回の別本文を拒否する。元の本文の再送は許し、異なる席の署名を補える。凍結済みの対象はネットワーク、規則の世代、予約と使用記録の対応も検査する。
- [公開記録](../../consensus/core/src/palw_unified_carrier_and_eligibility_v1/schedule/checkpoint.rs)の生成、復元、生成権の利用時に、凍結、公開、対象回と先頭slotの順序を照合する。復元単独では元の設定のない場合にも必ず成り立つ条件まで検査する。生成時と利用時には設定の先行時間も必要。過去の委員を現任の鍵で置き換えない。
- [回帰](../../consensus/core/src/palw_unified_carrier_and_eligibility_v1/schedule/plan/retained_tests.rs)1件を追加し、復元回帰1件を拡張。旧形式、起点境界、署名の分割再送、異なる本文の両順序、使用済みの回の不一致、公開期限を対象とする。Rust構文読込みと空白検査のみ。型検査、回帰実行、再編・Pruned IBDと交代をまたぐ生成権の使用は未確認。

<a id="orderwatch01"></a>
### 2026-12-27　RFC-0016・0019　注文の再照会と差替え時の履歴照合（orderwatch01）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と作業差分。[注文状態と再編時の表示](../rfc/0019-clients-rpc-and-diagnostics.md)の読取り経路。発効条件、署名、台帳と既存RPCのwire形式は変更していない。

| 入口 | 保存と再開の規則 |
| --- | --- |
| [共通検査](../../consensus/core/src/palw_market_observation_v1/checkpoint.rs)・[SDK](../../misaka/palw/sdk/src/moe3_settlement.rs) | 信頼する契約と新旧の注文IDを順序付きで固定する。選択ブロック、状態root、DAA、経過時間、注文と約定列の内容を照合し、決済状況の表示ラベルだけを除く。未観測の行も保存対象。再編前の履歴が保存内容に一致した場合に取消明細を照合できる。新旧どちらかの履歴不足、約定の省略、保留、保全停止では更新しない。 |
| [CLI](../../misaka/apps/cli/src/palw_position/journal.rs)・[比較記録](../../misaka/apps/cli/src/palw_position/journal/comparison.rs) | `misaka palw position-receipt --operation <ID> --remember-settlement` で原本と選択受付を確認し、比較結果を出力後に記録を差し替える。従来の座標のみの記録は旧検査値で読み、次の完全な照会で更新する。初回・旧形式では `previousSnapshotMatched` をfalseとし、前回明細を確認済みと扱わない。保存するのは座標と照合用ハッシュ等。競合した保存やリセットを上書きしない。 |
| [Wallet・WASM](../../rpc/wrpc/wasm/src/client.rs)・[RPC](../../rpc/core/src/market_order.rs) | `await wallet.rpc.getMoe3OrderUpdate(contractJson, orderId, replacedOrderId, checkpoint)` を呼ぶ。契約は従来の `palw order-read-contract` を使う。差替えでなければ第3引数、初回は第4引数を `undefined` にする。取消の照会は元注文IDを使う。戻るJSON文字列の `settlement` と `replacedSettlement` を処理後、同じ接続先と注文の組で入金も含む `nextPaymentCheckpoint` を保持する。注文単独は旧 `nextCheckpoint` でも読める。nullやエラー時は保存値を維持する。並行する別の照会の古い結果で上書きしない。従来の単独照会も維持した。 |
| [WebのPOSITION画面](../../web/misaka-options/app.js)・[照会](../../web/misaka-options/position-read.js) | 単独注文の表示に先立ち、同じ選択先端で応答本文とDAAを再確認。保護点や明細の変化を検出したら保存しない。履歴が省略されたときは画面内の比較点も維持する。Web独自のノード観測は、Walletの固定契約照合と区別する。 |

[履歴の差替え・再編・新旧注文](../../consensus/core/src/palw_market_observation_v1/tests.rs)、CLIの旧記録移行と同時リセット、RPCの入力上限と正規形式、[Webの再公開](../../web/misaka-options/position-read.test.cjs)を回帰に追加した。Rust 9ファイルとJavaScript 3ファイルの構文読込み、差分空白、文書リンクを確認。型検査、回帰実行、ブラウザ実動、実台帳の再編・再起動、再照会による遅延は別担当で未確認。選択状態の観測から外部送金や出金権限を推定しない。

<a id="roleintent01"></a>
### 2026-12-27　RFC-0006　後継委員会の事前引受け（roleintent01）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と作業差分。対象は[新規則](../rfc/0006-tb1-randomness-and-release.md#role-candidate-intent)を明示した共通ROLEの次任期。旧世代、初回選出、公開Testnet12の一任期例外と公開発効は対象外。

| 段階 | 通常入口と保持する情報 |
| --- | --- |
| 申請・確認 | [CLI](../../misaka/apps/cli/src/paid_submission/role_intent.rs) の `prove-tb1-role-intent` で回、任期JSON、担保出力JSONと既存の保管鍵を指定。[運転者](../../misaka/palw/remote/src/tb1_exposure/common_keys/intent.rs)の署名済み申請を所有者へ渡す。`review-tb1-role-intent` は署名と内容をオフラインで表示し、選択台帳での適格判定は行わない。 |
| 所有者と支払者 | `fund-tb1-role-intent` で同じ申請、承認したダイジェスト、選択ブロック、所有者鍵、署名記録先、手数料入力を指定。撤回は同じ申請に `--withdraw`。手数料上限・Massを調べてから署名する。保存と送信は別操作。`submit-paid-hex64` で再照合する。 |
| 登録・撤回 | [通常受付](../../consensus/src/pipeline/virtual_processor/private_tb1_close.rs) → [同意の検査](../../consensus/core/src/palw_tb1/common_role/intent.rs) → [選択台帳](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs)。回別の行は `TB1RIV01`、割当別の当選鍵は `TB1RIK01`。各行を状態遷移と保存形式の検査に接続。 |
| 凍結・割当 | [共通の凍結処理](../../consensus/core/src/palw_tb1/common_role.rs)を通常時計と選択辺の双方から呼び、同意した担保だけを抽選対象にする。選出済み4席の[鍵登録](../../consensus/core/src/palw_tb1/common_keys.rs)で当選順・用途を照合する。 |
| 外部観測 | `tb1-role-intent-status --pinned-block … --round …` で累計登録、撤回、残る同意、凍結候補、割当の有無、登録済み席数を区別。凍結前の同意数は実際の稼働数や最終的な適格数を保証しない。 |

未実証。次の統合確認では24候補中8人のみが引受ける場合、3人への減少、4人の境界、同じ運転者の別担保、登録・撤回の再送、任期と用途の入替え、支払原資不足、親差替え、再起動、Pruned IBD、当選後の停止と既存再開計画の可否を分ける。低活動時の候補枠枯渇、通信経路の相互確認、将来の費用と収録機会の事前確保、役務ノードからの無人更新は引き続き課題。新規則を公開設定に入れていない。

<a id="roleintent02"></a>
### 2026-12-27　RFC-0006　常駐ノードによる事前引受け（roleintent02）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と作業差分。[事前引受け](#roleintent01)の通常取引を常駐処理から作成する。[RFC](../rfc/0006-tb1-randomness-and-release.md#resident-role-enrollment)・[ADR](../adr/0006-threshold-randomness-and-custody.md#resident-role-enrollment)は実装案。公開設定、初回委員会、Testnet12の期限切れと復旧例外に変更なし。

#### 初期設定と承認

1. 対象は `candidate_intent` が指定された役務契約の隔離v4、Mainnet用v5・v6。既存の署名済み役務・支払契約と役務支払用の指定を用意する。[申請承認](../../misaka/palw/remote/src/tb1_exposure/resident_authority/enrollment.rs)の `resident-role-intent-v1.json` に両契約ID、規則ID、担保、4つの主体ID、初回割当から数えた後継世代の始点と終点、世代順の専用出力、登録1件の費用上限と期限を指定する。初代からの最初の交代には各署名側の `initial-role-terms.borsh` を使い、以降は選択履歴から次の条件を得る。
2. Unix版[CLI](../../misaka/apps/cli/src/paid_submission/role_intent.rs)の `mining review-tb1-enrollment --mandate <JSON> --duty-policy <署名済み契約>` で範囲・総登録費上限・承認IDを確認する。原資は常駐側で照合する。各主体は `mining approve-tb1-enrollment` に同じ2引数と `--approved <承認ID> --role <役割> --seed <鍵ファイル> --approval-out <新規ファイル>` を指定する。役割は `owner`、`operator`、`worker`、`payer`。CLIは申請を送信しない。
3. 承認JSONと `role-intent-<役割>.approval` 4件を役務・支払の記録先と分離所有者の記録先に配置する。運転者が別鍵の場合は役務側で `resident-duty-operator-87.seed` を開く。分離所有者は専用の保管先にある `resident-duty-owner-87.seed` を使い、交換先には依頼と返答だけを渡す。

#### 通常運転と復元

| 段階 | 実装入口・停止条件・観測点 |
| --- | --- |
| 受付 | [役務ノード](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/enrollment.rs)が選択親、候補時計、担保、次世代、任期、稼働・保管の期限、既存登録・撤回を照合。[通信設定](../../kaspad/src/palw_tb1_holder/successor_exchange.rs)は交代可能な経路と自分以外の3件以上の異なる相手先を要求する。 |
| 署名 | [所有者側](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/owner.rs)と[役務側](../../misaka/palw/remote/src/tb1_exposure/common_keys/intent.rs)で用途別署名を照合。`enroll-<承認ID>-<世代>` の `.slot` に親と申請と保管方式を固定し、依頼・返答・受領内容が矛盾する場合は当該申請を保留する。 |
| 支払 | [原資指定](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy/key_pool.rs)が署名済み原資の一部を鍵登録専用に固定。記名済み原資との重複や異なる支払区分を拒否。[登録処理](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/role/enrollment.rs)で登録と鍵登録の費用・入力額・件数・署名バイト数を合算する。支払記録を保存し、[送信時](../../kaspad/src/palw_tb1_holder/successor_exchange/funding.rs)には同じ予約・署名済み取引、期限、停止指示を再確認する。 |
| 停止と再開 | 支払・役務記録先の `role-intent.stop` はローカルの申請停止用。収録済みの撤回は従来の `--withdraw` を使う。再編後も同じ記録で別申請に署名しない。選択台帳は `tb1-role-intent-status` で登録・撤回・当選後の鍵登録を別々に観測する。 |

回帰を追加。統合確認は別担当。隔離会期では[全46項目](../devnet/verification-46.md)に加え、v4とMainnet向けv5・v6の同一条件を照合する。承認欠落、運転者兼任、分離所有者の遅延、通信先重複、2件目の予算不足、落選時の専用出力、署名途中の再起動、再編、撤回、送信前停止を分けて確認する。全期間の疎通と収録容量、当選直後の鍵未登録に対する事前認証済み自律復旧、無人交代の実証は未完了。

<a id="roleintent03"></a>
### 2026-12-27　RFC-0006　当選後の鍵登録準備と署名済み原本の中継（roleintent03）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と作業差分。[RFC](../rfc/0006-tb1-randomness-and-release.md#elected-key-relay)・[ADR](../adr/0006-threshold-randomness-and-custody.md#elected-key-relay)のT13実装案。[前段の承認](#roleintent02)を拡張。公開設定の変更なし。

| 処理 | 通常経路と確認条件 |
| --- | --- |
| 独立準備 | [役務ノード](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys.rs)は鍵固定のあるKEY06に限り、[選出結果の受理後状態](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/elected_schedule.rs)から席順に依存せず同じ日程を導く。選択親の容量、既存提案、分離所有者の再照合を維持する。従前の任期は既存の順番を維持する。 |
| 中継の承認 | [承認条件](../../misaka/palw/remote/src/tb1_exposure/resident_authority/enrollment.rs)の `relay_key_fee_cap_sompi` に1件の鍵登録費上限を指定する。継続契約がある場合は `relay_continuation` に同じ契約IDを指定する。両方省略時は従来どおり。新規承認では[CLI](../../misaka/apps/cli/src/paid_submission/role_intent.rs)の `mining review-tb1-enrollment` で中継条件と `signedKeyRelay.mode` を確認し、4用途の承認を揃える。 |
| 支払と送出 | [支払者](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy/key_pool.rs)が元の支払契約、承認した原資と期限、継続契約を確認。[申請時](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/role/enrollment.rs)に専用の出力先と鍵登録見積を検査し、[当選後](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/role.rs)に支払予約・署名原本を照合してから `key-relay/elected-<承認ID>-<世代>.key` を保存する。書出し障害は主担当の送信を保留しない。 |
| 中継 | [専用ノード](../../kaspad/src/palw_tb1_holder.rs)が[署名・選択状態・原資](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/key_relay.rs)を再検査し、通常の取引受付へ同じ署名済み取引を渡す。原本は中継側の専用記録先に同名で保持する。[送信記録](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/action_journal.rs)は署名を含む全バイトごとに主担当3回、中継2回。送信前に費消し、再起動・再接続でリセットしない。 |

**初期設定**　主担当の支払記録先にローカルの `key-relay/` を用意する。中継用には独立した永続ディレクトリを一つ用意し、承認JSONと4承認、署名済み役務契約・支払契約、該当する継続契約の公開資料だけを配置する。秘密鍵や主担当の記録一式は複製しない。`role-key-relay-v1.json` にCLI出力の `signedKeyRelay.mode` オブジェクトを保存する。このオブジェクトには `approval` が必須。省略時の受信先は中継ディレクトリ直下の `key-relay/`。別の場所を読む場合は `source_dir` に末尾が `key-relay` の絶対パスを指定し、原本の読み取りだけを許可する。[通常の起動引数](../../kaspad/src/args.rs)は `--palw-tb1-custody-dir=<中継ディレクトリ>`。送信元と別のホストでは読み取り可能な共有領域か原本の複製が必要。ホスト間の複製サービスは本実装に含まれない。

**停止と復元**　`role-key-relay.stop` は各記録先での書出しまたは中継を停止する。片側だけでは他方に伝わらない。継続契約の停止も両側で管理する。署名済み原本を取り込んだ後は受信先が消失しても保存した原本を再検査できる。原本の差替え、承認・入力・世代・当選席・選択履歴の不一致、期限切れでは送信しない。中継記録先を複製して多重起動すると回数を共有できない。単一の記録先の排他を維持する。

**検証引継ぎ**　型検査・追加した回帰・実動は未実施。[隔離全46項目](../devnet/verification-46.md)に、先頭席停止、異なるtipからの同一選出履歴、日程の不一致、主担当の署名前・署名後かつ書出し前・書出し後の各停止、入力競合、原本の欠落・改変、受信後の再起動、累計送信上限、期限、再編、IBDと4席成立前の開始拒否を含める。観測は `tb1-role-intent-status` の登録済み席数、選択履歴、両側の原本と送信記録を分ける。署名前の離脱を埋める事前認証、遠隔疎通と収録枠の確保、全役務の無人交代は未完了。

<a id="roleintent04"></a>
### 2026-12-27　RFC-0006　鍵登録原本の先行保存（roleintent04）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と作業差分。T13の[原本中継](#roleintent03)を承認したKEY02・KEY06の常駐経路。[RFC](../rfc/0006-tb1-randomness-and-release.md#elected-key-durability)・[ADR](../adr/0006-threshold-randomness-and-custody.md#elected-key-durability)は実装案。公開発効なし。

- [主担当](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/role.rs)は[予約と承認](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy/key_pool.rs)を照合し、[署名開始](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/action_journal.rs)の記録と `elected-key-{action}.basis` を保存する。[保存処理](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/action_journal/relay.rs)は支払署名と最新状態を検査して[中継先](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/key_relay.rs)の `key-relay/elected-{approval}-{generation}.key` を先に書き、次に `.signed` と従来の取引記録を書く。外部に渡すのは専用の中継先だけ。秘密鍵・予約・復元情報を共有しない。遠隔転送は運用側で行う。
- [再起動](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy.rs)では排他中に予約を読み、復元情報がある取引の欠落を補完してから[釣銭](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/change.rs)を照合する。補完処理に署名鍵、未使用出力の問い合わせ、送信許可は渡さない。復元後の主担当は送信前に再度原資と選択状態を照合する。中継を承認していない経路、既存予約の識別子、主担当3回と中継2回の上限は維持する。

| 停止位置・事象 | 再開条件と観測点 |
|---|---|
| 署名開始後、最初の原本保存前 | 予約を保持。署名開始の記録から再署名しない。原本がない限り当該支払は保留 |
| 中継用のみ保存済み | 元の予約・承認・入力・手数料・日程・支払署名を検査し、支払記録を同じバイト列で補完。中継側で収録済みでも二重送信しない |
| 中継への書き込み失敗、支払側のみ保存済み | 主担当の通常送信を許可条件内で継続。再試行時は原本を再検査して中継先に渡す |
| 支払側の片方の記録だけ欠落 | 正しい `.signed` が残る場合のみ従来形式を再作成。既存の競合記録を上書きしない |
| 署名・日程・入力・世代の改変、予約欠落 | 補完を拒否。再署名、代替入力、送信回数の再付与は行わない |

[回帰ケース](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy/tests/relay_recovery.rs)は一時領域に停止時の残存ファイルを再現する。型検査・回帰・実動は未実施。[隔離46項目](../devnet/verification-46.md)では上表の実停止、原資の使用済み・未使用、途中の再編、二度目の再起動、送信回数、全席の受理と原期限を照合する。署名前の欠員補充、遠隔到達性と収録枠の保証は未完了。

<a id="roleintent05"></a>
### 2026-12-27　RFC-0006　同じ当選席での常駐役務再開（roleintent05）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と作業差分。[RFC](../rfc/0006-tb1-randomness-and-release.md#same-holder-standby)・[ADR](../adr/0006-threshold-randomness-and-custody.md#same-holder-standby)の未発効案。主担当が鍵登録の署名に入る前に停止した場合を含む。役務ホスト喪失と別候補の就任は対象外。発効点変更なし。

**運転条件**

- [審査CLI](../../misaka/apps/cli/src/paid_submission/role_intent.rs)の `review-tb1-enrollment` で得た承認IDを指定する。[待機オプション](../../kaspad/src/args.rs)は `--palw-tb1-standby=<128桁の承認ID>@<元の保管先の絶対パス>`。そのプロセスに通常Holder、Court、初期登録を重ねない。[ノード起動](../../kaspad/src/daemon.rs)で独立DBと別のノード用ポートを使用し、同一ホスト・同一保管者の元ディレクトリを指定する。元の役務リスナーは取得後に引き継ぐ。保管先や署名記録の複製・巻き戻し、ネットワークマウント、稼働中のロック削除は禁止。対象はmacOSのローカル媒体、Linuxのext系・XFS・Btrfs・ZFS。保管先の実体と記録の保全は運用前提。
- [待機処理](../../kaspad/src/palw_tb1_holder/standby.rs)は既存の `.holder-service.lock`、役務・支払側の承認ID記録、事前引受け規則と4者の承認を要求する。元の役務が未初期化なら待機を開始しない。起動時のディレクトリとロックの実体、`successor-peers.json` を固定する。待機中の1秒間隔の確認は運転上の目安。切替時間や選出後の収録を保証しない。
- 計画停止時は主担当の停止前に元ディレクトリへ `holder-standby.stop` を置く。待機者が引き継ぐ前に判定する。既に引き継いだ役務を停止する機能はない。復帰時は元の担当がロックを再取得してから保守指定を解除する。自動で主担当へ戻す処理は行わない。
- 排他後は[通常の復元](../../kaspad/src/palw_tb1_holder.rs)と[役務・支払の照合](../../kaspad/src/palw_tb1_holder/successor_exchange/funding.rs)を経て共通役務全体を引き継ぐ。鍵登録、支払、資料交換、既存の原期限と各契約の停止条件は通常通り。別保管の所有者は引き続き自分で署名する。[支払原本の復元](#roleintent04)と[秘密鍵を持たない中継](#roleintent03)はそれぞれ従来の権限に従う。

**検証引継ぎ**　型検査と回帰は未実施。Rustの `palw_tb1_holder::standby::tests` と `tb1_standby_is_explicit_and_separate_from_active_custody` で元のロック、二つの待機者、子プロセス異常終了、パス・ロック交換、停止指定、設定競合を確認する。[隔離46項目](../devnet/verification-46.md)では未承認・期限切れ・経路改変・取込中・分断保留で引き継がないこと、主担当の通信断中は排他が続くこと、署名前のプロセス停止後に同じ当選席と予約が復元されること、署名途中の再署名拒否、中継で収録済みの場合の再送抑止、再編・再起動・IBD・次世代の動作を確認する。待機開始と実際の引き継ぎログ、登録席数、原本、送信回数、期限を記録する。

<a id="roleintent06"></a>
### 2026-12-27　RFC-0006　別ホストの通常メモリプールからの鍵登録原本復元（roleintent06）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と作業差分。[RFC](../rfc/0006-tb1-randomness-and-release.md#pooled-key-relay)・[ADR](../adr/0006-threshold-randomness-and-custody.md#pooled-key-relay)の未発効案。通常の取引を受け取った別ホストでKEY02・KEY06の原本を保全する。合意規則・公開条件に変更なし。

**設定と権限**　[常駐申請](#roleintent02)で `relay_key_fee_cap_sompi` と必要な継続契約に加え、[申請承認](../../misaka/palw/remote/src/tb1_exposure/resident_authority/enrollment.rs)に `recover_pooled_key=true` を指定する。[審査CLI](../../misaka/apps/cli/src/paid_submission/role_intent.rs)で `signedKeyRelay.recoverFromAcceptedPool` と承認IDを確認し、4者が同じIDを承認する。既存の固定済み契約や送信記録は改変せず、新しい承認はその契約の運転開始前に準備する。主担当の専用書き出し先は引き続き必要。別ホストの[中継者](#roleintent03)は秘密鍵を持たず、独立した一つの記録先と `role-key-relay-v1.json` に同じIDを設定する。ファイルを転送しない場合は `source_dir` を省略し、遠隔ファイルシステムに依存しない。中継抑止は中継者自身に `role-key-relay.stop` を置く。

| 入口・処理 | 保全と拒否条件 |
|---|---|
| [通常プールの支払入力索引](../../mining/src/mempool/mod.rs)・[照会](../../mining/src/manager.rs) | 当選世代の専用入力の使用者と取引を一つの読取ロック下で取得。孤立取引を除外。所有者索引の不整合では保留。Massを含めて複製し、検査前にロックを解放 |
| [原本候補の選択](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/key_relay/pooled.rs)・[中継者](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/key_relay.rs) | 元の選出・親・日程を通常の読取処理で導く。既存の承認、鍵、署名、支払と収録条件を再検査。ファイルとプールの不一致は拒否。`retained verified KEY` の `from_pool=true` はプールからの復元を示す |
| [送信処理](../../kaspad/src/palw_tb1_holder.rs)・[受付時の照合](../../kaspad/src/palw_tb1_holder/relay_submission.rs) | 保存後に再起動しても同じ原本を使用。取引がプール内にあれば再投入しない。中継の送信枠は2回。置換は禁止。承認・原本・取込と選択状態を受付workerで再検査し、挿入直前は同一の合意インスタンスと[選択親・仮想世代](../../kaspad/src/palw_tb1_holder/reconnect.rs)を照合 |

**検証引継ぎ**　型検査・回帰実行・実動は未実施。[索引と孤立取引の回帰](../../mining/src/manager_tests.rs)、新旧の承認ID、同じIDの署名・Mass変更、世代違い、取得途中の除去、停止指定、受付直前の選択変更を確認する。[隔離46項目](../devnet/verification-46.md)ではファイルを転送せず通常P2Pだけで取引を受け取らせ、保存後の主担当ホスト停止、中継再起動、未収録の除去と再投入、収録後の抑止、再編、期限切れを分ける。中継元の署名記録と中継先の原本、送信累計、選択枝の登録席を照合する。受信前の両経路喪失や役務そのものの代替は未対応。

<a id="roleintent07"></a>
### 2026-12-27　RFC-0006　常駐申請と当選後の累計支払枠（roleintent07）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と作業差分。[常駐申請](#roleintent02)の新規予約に適用。[RFC](../rfc/0006-tb1-randomness-and-release.md#elected-key-budget)・[ADR](../adr/0006-threshold-randomness-and-custody.md#elected-key-budget)。T13のローカル支払経路。公開網未発効。

| 処理 | 通常入口・保存・期待結果 |
|---|---|
| 立候補 | [常駐申請](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/role/enrollment.rs)で選択状態と仮想状態の両方から異なる入力を検査。[支払元](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy/key_pool.rs)は承認と世代に固定。申請入力だけ固定して停止した場合、[同じ申請からの見積もり](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/reservation_limits.rs)に限り専用入力も参照できる |
| 保存と競合 | [支払処理](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy.rs)が排他中に[予算](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy/key_budget.rs)を再検査。[新形式](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy/group.rs)は申請1件分の番号を使用する。他の単発・一括支払には未使用の確保分を差し引いた残量だけを許可 |
| 復元と当選 | [支払記録](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy/journal.rs)と受領記録を照合。[鍵登録](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/role.rs)で実際の割当を検査し、見積もりと一致した支払を一度だけ予約。署名済み原本の中継は[既存手順](#roleintent06)を維持 |

**検証引継ぎ**　型検査、[回帰4件](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy/tests/key_budget.rs)、実動は未実施。回帰は承認済みの対応表を模したローカル試験。4種類の上限、競合、一括処理、記録破損、受領記録前の中断、旧記録、振替と再送を対象とする。[隔離46項目](../devnet/verification-46.md)ではKEY02とKEY06の両方で、入力固定直後・申請予約直後・当選支払直後に再起動し、他役務の支払を挟んでも原本、残枠、選択枝の鍵登録が一致することを確認する。落選後の保持、専用入力の喪失、未収録枠不足、送達不能、期限切れは分けて記録する。

<a id="roleintent08"></a>
### 2026-12-27　RFC-0006　役務取引の搬送上限（roleintent08）

[日程の版](../../consensus/core/src/palw_tb1/common_role/handover/generation.rs)に[有償搬送の検査](../../consensus/core/src/palw_tb1/common_role/funded.rs)を追加。T13の新規日程向け、未発効。支払を含む各1件が規定の枠に収まることを検査する。

| 段階 | 入力と受入条件 |
|---|---|
| 申請・撤回 | [常駐処理](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/role/enrollment.rs)と[CLI](../../misaka/apps/cli/src/paid_submission/role_intent.rs)が同じ規則で支払候補を絞り、上限を超える入力を使わない |
| 当選・再送 | [鍵登録](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/role.rs)と[中継](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/key_relay.rs)が元の割当と支払を照合。再起動後も[累計支払枠](#roleintent07)と署名原本を維持 |
| 受付・復元 | [プール](../../consensus/src/pipeline/virtual_processor/processor.rs)で親に依存する不適格を区別。[選択枝の検証](../../consensus/src/pipeline/virtual_processor/private_tb1_close.rs)で消費前の入力と元契約を読み直す。再編後も旧鍵登録に新規則を遡及しない |

[対象回帰](../../consensus/core/src/palw_tb1/common_role/funded/tests.rs)と[搬送側](../../misaka/pq/validator-core/src/palw_carrier.rs)を追加。型検査・実行は未実施。[46項目の隔離試験](../devnet/verification-46.md)で上限一致・超過、申請と撤回、通常鍵と日程付き鍵、失効、原資競合、再編・再起動・IBD後の同一結果を照合する。連続して4席を収録できるか、役務が応答するかは別に実測する。

<a id="roleintent09"></a>
### 2026-12-27　RFC-0006　所有者署名前の原本復元（roleintent09）

[当選席の所有者署名](../rfc/0006-tb1-randomness-and-release.md#owner-pending)の処理をKEY02とKEY06に接続した。合意・鍵・手数料の権限変更はない。分離保管でも、元の所有者プロセスが同じ私有領域で再開する必要がある。

| 停止時点 | 通常経路の再開条件 |
|---|---|
| 署名前の原本保存後 | [役務処理](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys.rs)が同じ枠を復元。通常保管では `owner-pending` と署名本文を要求。鍵の所持確認を再生成しない |
| 所有者を分離した場合 | [所有者](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/owner.rs)が `separate-owner-pending` と交換先原本を照合。[分離した役務担当](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/worker_split.rs)は所有者の準備記録を中継しない |
| 署名開始から原本保存まで | [上書き禁止の移動](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/owner_pending.rs)後の `request` だけなら自動署名を停止。競合、リンク、保管方式の変更、割当の不一致、記録欠落を拒否 |
| 署名完了後 | 既存の `packet` と署名済み支払原本をそれぞれの契約で再照合。支払の署名開始記録は変更しない |

[通常・分離保管](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/owner/tests/pending.rs)、[日程付き登録](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/tests.rs)、移動競合、同期後の保管方式変更の計6件を回帰ソースに追加。型検査、実行は未実施。[隔離46項目](../devnet/verification-46.md)の再開試験では最後の登録枠、署名前後の停止、枝替え、期限切れ、交換先差替えを照合する。所持確認の作成途中で本文しか残らない場合、保管ホスト喪失、代理交代は対象外。

<a id="roleintent10"></a>
### 2026-12-27　RFC-0006　新規立候補の非同期接続確認（roleintent10）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と作業差分。[RFC](../rfc/0006-tb1-randomness-and-release.md#enrollment-tcp)・[ADR](../adr/0006-threshold-randomness-and-custody.md#enrollment-tcp)の任意設定。T13の通常経路で候補登録が有効な場合に限る。

- [設定](../../kaspad/src/palw_tb1_holder/successor_exchange.rs)で交代対応の通信先を検査し、[費用検査](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/role/enrollment.rs)と[承認・保管・履歴検査](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/enrollment.rs)を経て、未予約かつ新規の署名枠にだけ適用する。検査待ちは候補処理だけを保留する。
- [接続処理と回帰](../../kaspad/src/palw_tb1_holder/successor_exchange/enrollment_routes.rs)は担当workerごとに最大4接続、各2秒、バッチ開始間隔1秒以上、一巡後10秒待ち。直近30秒以内に開始して成功した3宛先を必要とする。委任、申請内容、Pruning取込世代の変更または再起動で観測を破棄する。観測は台帳や署名記録に保存しない。
- 旧設定、探索順と再試行、IPv6スコープ、自己接続、無送信のループバック、重複・期限・申請切替の回帰ソースを追加。実動では候補2宛先だけが応答する間に現任が処理を継続し、新規枠が未作成であること、3宛先目の復帰後に通常の承認・費用条件で申請できること、既存枠や予約済み支払が通信停止後も復元できることを確認する。起動、型検査、回帰、隔離実測は未実施。遠隔での役務予約と収録枠の確保は残件。

<a id="t13-gc2-recovery"></a>
## 2026-12-27 最小GC2の保存・復元・Pruned同期

[入力契約・異常系・統合検証手順](t13-gc2-pruned-recovery.md)。基点は冒頭と同じで未コミット差分を含む。以下の「接続」はコード上の接続で、全行ともビルド、実機確認、公開再現は未実施。過去行の「発効後の取込不可」は従来のpeer経路に限る。通常起動時の独立採択世代を別に扱う。

| 仕様 | 対象・不変条件 | 通常処理と判定 | 残作業・検証点 |
|---|---|---|---|
| 0018・0020 | 起点の取得元、手続、原時刻、最大経過、網とprofile | [入力監査](../../kaspad/src/gc2_bootstrap.rs)と[鮮度](../../consensus/src/model/stores/gc2_bootstrap/freshness.rs)にv3を接続。[公開用](../../consensus/core/src/palw_gc2/public_minimal_activation_v1.rs)と隔離用で復元条件の表示を共通化。前身監査結果は復元の完了と分離 | 公開用の具体的な採択主体・値・移行条件は本差分で決定しない。公開発効待ち |
| 0018 | 空DB、長期停止、部分取得、再開、供給元変更 | [世代管理](../../consensus/src/consensus/factory/gc2_recovery.rs)と[ページ](../../consensus/src/model/stores/gc2_bootstrap/recovery/pages.rs)に接続。[HTTPS](../../consensus/src/model/stores/gc2_bootstrap/recovery/https.rs)とローカルでの部分取得、RAM予約、物理DB再開後の再読込を追加。既存GC2の先端・確認済み祖先・証明書本文を保全 | 監査済み前身と同一点でIBD完了済みのDBからも接続。それ以外の発効前DBは通常再生。発効後の直接P2P取得は未接続 |
| 0011・0004 | 実効順序、SecurityParent、承認、WorkとTicketの一回性、認証index、secure/confirmed | [受理経路](../../consensus/src/pipeline/virtual_processor/processor/gc2_ancestry_v1.rs)で履歴と認証indexを再構成。旧Finalをcreditに代用しない | 二重収録、別枝の同一Work、証明書追加直後の停止からの再開 |
| 0018 §9 | 仮想・選択・配信用UTXO、MuHash、PALW、EVM | [復元検査](../../consensus/src/model/stores/gc2_bootstrap/recovery.rs)で各DAAの写像から再計算。仮想差分の逆適用と非正規キーの拒否を追加 | 写像切替を越すreorg、会計と仮想差分の復帰 |
| 0006・0008 | TB1登録・交代、独立回、Job、Claim、G14 | [round_restore](../../consensus/src/pipeline/virtual_processor/processor/round_restore.rs)を先端と配信用状態から呼ぶ。旧契約の受付時点を維持 | 交代境界・未決の旧回・失効済み署名を混在させてundo/redo |
| 0009・0010 | Original、EXEC、Final、反証、要求、応答、Slash、原期限 | [Court](../../consensus/src/pipeline/virtual_processor/processor/gc2_court_restore.rs)と本文・資料参照の再読込を接続。署名済み上限と共有本文のowner数が未決件数を満たすか起動・取込時に検査 | 供給者の大型TRACE可用性、遅い申立・裁定・再編中の共有pinは別途確認 |
| 0012・0017 | 担保、資源予約、未決債務、権利と既回収 | [担保復元](../../consensus/src/pipeline/virtual_processor/processor/bmr1_restore.rs)とnative collectionの未決責任digestを接続 | 既存予約を二重解放しないことを物理資源と照合 |
| 0015 | AwardLocked、成熟、解放、報酬UTXO、決済frontier | [起動・配信用状態](../../consensus/src/pipeline/virtual_processor/processor/moe3_maturity_restore.rs)と[支払](../../consensus/src/pipeline/virtual_processor/processor/payout_restore.rs)を利用 | 異なる子での受理、成熟前後の戻しと再適用 |
| 0016・0015 | MOE3、注文・約定、POSITION、MDC-24、旧負債 | 市場checkpointと[外部決済](../../consensus/src/pipeline/virtual_processor/processor/external_restore.rs)を各時点のUTXOに結合 | 旧契約と新発行ID混在時の全経路照合、注文取消と再編 |
| 0018 §§4–7 | 有界転送、差分再利用、圧縮、世代回収、独立journal | 論理ページの共有、同期batch、[最小GC2 Prunedの既定容量](../../kaspad/src/args.rs)、再開時の重複計上防止、世代入替に接続。署名・曝露journalは対象外 | 全履歴の上限は未達。[物理GC](../../consensus/src/pipeline/pruning_processor/gc2_replay.rs)は発効前からの再生資料を保持。長期DB・RAM・I/Oと複数GC周期は未実証 |
| 0019 | 同期、checkpoint、履歴・期限保留、再開条件、資料参照数 | [RPC](../../rpc/service/src/service.rs)のgc2-sync-v1、[選択枝の資料一覧](../../consensus/src/consensus/gc2_material_status.rs)のgc2-materials-v1と[CLI](../../misaka/apps/cli/src/palw_status.rs)に接続 | 起動前はログのみ。採択時の必要本文数と現在の供給元可用性は別 |
| 0020 | PrunedとArchivalの合意一致、再起動、復元と再編 | 手順書に同一枝、同時点、同一候補での照合を定義 | 実証は全46項目の会期ごと。未採択の認証・本番パラメータと公開操作は対象外 |

<a id="roleintent11"></a>
### 2026-12-27　RFC-0006　当選した4席の鍵登録を通常プールから優先搬送（roleintent11）

基点 `56909e71efc5052f6462d2f4ecb2be73b00ad9a4` と作業差分。[RFC](../rfc/0006-tb1-randomness-and-release.md#elected-key-priority)・[ADR](../adr/0006-threshold-randomness-and-custody.md#elected-key-priority)。常駐・分離保管・中継・外部RPC由来の原本を同じ取引プールで扱う。優先搬送は `bounded_role_controls` と `candidate_intent` の発効、共通役務の有効化、選択親の当選鍵固定が前提。Genesis、公開設定、受信時の規則を変更していない。

| 入口 | 処理と復元 |
| --- | --- |
| [共通の形式判定](../../consensus/core/src/palw_tb1/common_role/funded.rs)・[索引](../../mining/src/mempool/model/transactions_pool/elected_keys.rs)・[取引の増減](../../mining/src/mempool/model/transactions_pool.rs) | 親がプールにないKEY02・06を割当と席で管理。1席あたり8件まで巡回、独立した原本を2件まで返す。親の復帰時に子を除外し、親の除去時に再登録する。索引はメモリ上だけに置き、再起動後は通常の取引再受付から再構築する |
| [生成API](../../consensus/core/src/block.rs)・[通常プール](../../mining/src/mempool/mod.rs)・[キャッシュ](../../mining/src/manager.rs) | マーカーの空き状況が異なる依頼でテンプレートを再構成。申請・撤回・当選鍵の受付で再選択を通知。未登録席に候補があれば、その回の探索結果が空でも保存を省く |
| [当選席の照合](../../consensus/src/pipeline/virtual_processor/processor/template/elected_key.rs)・[通常の生成](../../consensus/src/pipeline/virtual_processor/processor/template.rs) | Blueで開始席を循環。選択親、鍵の固定、割当、役務期限、署名、KEY06の起点と履歴を確認。仮想状態の再照合後に担保と未使用原資、署名・Massを含む取引全体を再確認。候補の入替えは1回まで。担保支出を初回・補充とも照合 |
| [Heartbeat生成](../../consensus/src/pipeline/virtual_processor/private_tb1_close.rs) | 既存T12条件を維持し、新世代の単独制御に無関係な自動裁定や日程のマーカーを付加しない。既存の専用枠、認証済みのEXEC・Original、Court、H1、進行中の役務を優先する |

**検証引継ぎ**　回帰ソース10件を追加。内訳はプール5件、キャッシュ2件、生成3件。型検査・試験実行は未実施。[隔離46項目](../devnet/verification-46.md)を含む会期で、高手数料取引の飽和、当選4席中1席停止、同席の重複・置換、別署名・Mass、同時担保消費、再編と再同期、専用EXECと通常枠の切替、支払と選択台帳の鍵登録を追う。索引への登録、候補選択、実際の収録、4席の成立、後継の稼働を分ける。将来の収録枠の確約、署名前のホスト喪失、実際の連続運転は未解決。

<a id="roleintent12"></a>
### 2026-12-27　RFC-0006・0014　当選鍵の受付保護（roleintent12）

[優先搬送](#roleintent11)に続き、[新世代日程](../rfc/0006-tb1-randomness-and-release.md#protected-key-intake)を明示した場合の[処理機会](../rfc/0014-exec-schedule-and-capacity.md#protected-key-intake)を実装した。既定は無効。公開発効・署名・配備なし。

| 通常経路 | 判定と保存 |
|---|---|
| [世代規則](../../consensus/core/src/palw_tb1/common_role/handover/generation.rs)・[日程](../../consensus/core/src/palw_tb1/common_role/handover/generation/clock.rs) | 旧IDを保全。新IDでは結果から最初のVSSまで最低11辺を見込む。DAAによる開始下限も維持 |
| [選択履歴](../../consensus/core/src/palw_tb1/common_role/handover/generation/key_intake.rs) | 選出判断・事前固定鍵・収録点と鍵の既存行を利用。位置2〜5の未登録席を再計算。新たな保存行なし |
| [新規Job](../../consensus/core/src/palw_state_v2/fast_jobs.rs)・[テンプレート](../../consensus/src/pipeline/virtual_processor/processor/template.rs) | 署名前に割当・位置・未登録席を返す。初回選定と補充で保留し、署名済みは通常受付で再判定 |

**検証引継ぎ**　回帰ソース7件を追加。型検査・実行は未実施。[全46項目](../devnet/verification-46.md)を含む会期で旧日程と新日程、4席登録と1席停止、期限一致、親の置換、履歴不足・復元、両Job版の初回選定と補充、受理済みJobの継続を照合する。全用途の共有予約、支払入力の事前拘束、遠隔ホストの喪失時の復旧は別途残る。

<a id="roleintent13"></a>
### 2026-12-27　RFC-0006・0014　当選鍵の支払入力とJobの無人再試行（roleintent13）

[前回の日程](#roleintent12)と[専用入力](../rfc/0006-tb1-randomness-and-release.md#key-input-exclusion)を常駐運転に接続。支払入力の重複は同じプロセス内で検出する。新しい日程の公開発効は行っていない。

| 入口 | 処理と観測点 |
|---|---|
| [共通の入力検査](../../kaspad/src/palw_tb1_holder/fee_scope.rs)・[常駐支払](../../kaspad/src/palw_tb1_holder/successor_exchange/funding.rs) | Genesisごとに専用入力と他の計画の重複を拒否。普通の入力を共有する複数の担当は個別に計数。追加の失敗で一部だけ登録しない |
| [承認と予約](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy.rs)・[鍵の支払元](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy/key_pool.rs) | 元の権限と保存済みの予約から復元。Original推論前に原資4点を検査。新規の一括支払は書込み前に競合を再確認 |
| [Courtの支払](../../kaspad/src/palw_tb1_holder/operation.rs)・[2入力の照合](../../kaspad/src/palw_tb1_holder/ready_fees.rs) | 当初計画の全出力と供給者・釣銭の再試行で得た2入力を、最初の署名前に照合 |
| [役務収入](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/income.rs)・[審査の支払](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/minimal_payment.rs) | 専用入力を選択候補から除外。予約前と再開時に再検査 |
| [採掘準備](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle.rs)・[Job事前検査](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/job_preflight.rs)・[署名と再送](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs) | 初期設定と遅れて届くJobの原資・担保を照合。v1・v2で署名前と再送時に選択親と候補時計を照合し、鍵の保留終了後に再試行 |

**検証引継ぎ**　回帰ソース9件。型検査・実行は未実施。[全46項目](../devnet/verification-46.md)を含む会期で、起動順を入れ替えたCourtと役務、同時登録、二つの通常担当の片方だけを終了、失敗した2入力の再試行、保存後の再起動、v1・v2の保留と再編・再送を照合する。署名開始数、実支払、鍵の登録、既存Jobの進行を別々に記録する。別プロセスと外部ウォレットの競合、遠隔保管者の停止、全用途の将来の収録枠は引き続き別課題。

#### T13 GC2 保管先の分離（RFC-0010・0018・0020）

`kaspad/src/gc2_bootstrap.rs::validate_custody_paths` → `daemon.rs` のDB削除・作成前に監査入力と稼働中の保持先を照合。DBとspill配下・リンク経由・欠損で解決できない別名を拒否。実装済み、[回帰・通常起動](t13-gc2-pruned-recovery.md)は未検証。公開発効なし。

<a id="roleintent14"></a>
### 2026-12-27　RFC-0006・0019　当選鍵の専用入力と外部ウォレット（roleintent14）

[役務内の排他](#roleintent13)を、当該ノードの外部送信とPanelにも接続した。[RPC仕様](../rfc/0019-clients-rpc-and-diagnostics.md#exclusive-fee-inputs)・[設計判断](../adr/0019-clients-and-cause-preserving-diagnostics.md#exclusive-fee-inputs)。Devnet、Testnet、Mainnetで通常ノードの共通経路を使う。ネットワーク上の全参加者に対する予約ではない。

| 入口 | 実装した条件 |
|---|---|
| [予約表](../../kaspad/src/palw_tb1_holder/fee_scope.rs)・[ノード](../../kaspad/src/daemon.rs)・[RPC受付](../../rpc/service/src/local_fee_inputs.rs) | 同じGenesisの専用出力だけを抽出し、選択した全入力の使用を受付完了まで記録。通常と差替の両方で競合を拒否 |
| [照会と送信](../../rpc/service/src/service.rs)・[wRPC](../../rpc/core/src/model/message.rs)・[gRPC](../../rpc/grpc/core/proto/rpc.proto) | 後継出力の判定後に専用出力を合算し、同じ観測で部分集合も返す。旧応答を読めることと旧ノードの保護範囲を区別 |
| [Panel](../../kaspad/src/palw_panel/carrier_chain.rs)・[CLI](../../misaka/apps/cli/src/wallet/ordinary_locks.rs) | Panelは署名前に確保し送信する入力とネットワークを照合。通常送金、集約、POSITION、EVM入金、一般役務の各経路で再照会。Panelの従来の例外でも専用出力は除外 |
| [Wallet](../../wallet/core/src/tx/generator/pending.rs)・[WASM](../../wallet/core/src/wasm/tx/generator/pending.rs) | 接続済み口座は同じ親・DAAでも予約を更新。明示UTXOもオンライン署名・送信時に宛先ノードで再検査。同期オフライン署名は最新観測の対象外 |

**検証引継ぎ**　[RPC接続試験](../../kaspad/src/palw_service_rpc_e2e.rs)と[WASM回帰](../../wasm/tests/t12-wallet-rollback.cjs)を拡張した。実行は未実施。[全46項目](../devnet/verification-46.md)の会期で、同じ親・DAAでの予約開始と解放、署名後の競合、複数入力の途中失敗、差替、Panel例外、旧応答と不完全応答、再起動時の再登録、正規KEY登録を照合する。別ノードにのみ存在する予約、遠隔保管者喪失、将来の収録枠は別課題。

#### T13 GC2 認証index再構成（RFC-0011・0018）

`gc2_restore_index_v1` → `gc2_certificate_ancestor_v1` → `gc2_check_publication_index_v1`。起動時に1件ずつ元資料で認証し、履歴世代と進捗を検査。全件のroot・head・公開先が一致した場合のみ切替可能。実装済み、[長距離の回帰](t13-gc2-pruned-recovery.md)は未検証。保管済み履歴を要する。

#### T13 GC2 有限世代と中断後の回収（RFC-0018 §5–6）

`Import::commit` → `retired_owner` → `finish_generation_removal`。切替世代と回収許可の対応を永続化。旧採択の期限後も新採択で既存の回収を完了できる。回収先、管理行、読者、生存世代の再確認を実装。[回帰](t13-gc2-pruned-recovery.md)は未実行。署名・曝露journalは対象外。

#### T13 GC2 証明書の保存と仮想公開（RFC-0011・0018・0019）

`insert_verified`／`stage_selected` → `verify_recovery_v1` → `resume_stored_bodies` → `stage_publication`。フレーム受理と仮想公開の間の中断、未公開の外部保留、再評価を接続。取込候補への未公開分の混入を拒否。未公開印は追加のcredit根拠にならない。実装済み、[停止点別の確認](t13-gc2-pruned-recovery.md)は未実施。

<a id="roleintent15"></a>
### 2026-12-27　RFC-0019　支払選択・一括送信・中継保留（roleintent15）

[ノードの専用入力保護](#roleintent14)を利用する[送信先ごとの再照合](../rfc/0019-clients-rpc-and-diagnostics.md#payment-recheck)を実装した。[設計判断](../adr/0019-clients-and-cause-preserving-diagnostics.md#payment-recheck)。公開発効・署名・配備なし。

| 入口 | 変更と確認条件 |
|---|---|
| [RPC共通読取り](../../rpc/core/src/payment_locks.rs)・[CLI](../../misaka/apps/cli/src/wallet/ordinary_locks.rs)・[ページ取得](../../misaka/apps/cli/src/wallet.rs) | 送信先の同期・ネットワーク・選択親・DAA、全入力と専用部分集合を照合。残高表示と起動時役務の照会を通常の送信可否から分離。ページ取得・Panelの分類中の予約変更、異なるアドレスの応答、取引ID不一致を検出 |
| [口座](../../wallet/core/src/account/payment.rs)・[送信](../../wallet/core/src/tx/generator/pending.rs) | 通常送金、集約、口座間振替、明示UTXOの掃き出しでRPCと接続世代を照合。違うIDの応答で元のPALW支払の保留を解除しない |
| [旧PSKB契約](../../wallet/core/src/account/pskb.rs)・[一括送信](../../wallet/core/src/account/mod.rs) | legacy-secp256k1有効時は全行の抽出後に送信。入力欠落、金額計算の溢れ、二重使用、曖昧なCommit出力を拒否。実際の手数料とMassを引き渡す |
| [FP原資と資料](../../misaka/palw/fp-submit/src/lib.rs)・[Gateway署名](../../misaka/palw/gateway/src/bin/rail_payments/mod.rs)・[送信](../../misaka/palw/gateway/src/bin/rail.rs) | 旧FP適用時の価格・担保参照と支払の分離、署名前と仮保存後の再照合、応答ID不一致で資料の公開保留。現行の新規有償Jobとは別判定 |
| [中継](../../misaka/palw/remote/src/relay.rs)・[再送](../../misaka/palw/remote/src/resubmit.rs) | 未送信の保留は受領・恒久除外・再送消費に含めず、別の送信先を照合。実際の拒否とID不一致は従来の判定を維持 |

**検証引継ぎ**　型検査・回帰実行は未実施。[全46項目](../devnet/verification-46.md)の同一会期で、同一親・同一DAAでの選択から送信までの予約増減、ページ途中の再編、同じ接続オブジェクトの再接続、部分的な送信失敗時の保留、全中継先の保留と一部復帰を記録する。旧FPと旧PSKBの境界回帰は個別に行い、現行契約の無人Job、自然受賞、再投資の実績に合算しない。異なるノードの予約の共有、遠隔役務喪失の復旧、全役務の将来の収録枠は別課題。

#### T13 GC2 旧契約のEXEC復元（RFC-0009・0010・0018）

`gc2_bootstrap::legacy_close` を原4DB、発効前IBD、発効後の世代に接続。専用行のない旧版でのみ元のOriginalとEXECから再認証。資料要求は選択枝の未決義務と元契約を照合する。旧本文が取得できない場合は保留。[旧契約の回帰](t13-gc2-pruned-recovery.md)を追加、実行前。

#### T13 GC2 同一tipでの公開世代の切替（RFC-0011・0019・0020）

`gc2_clean_generation_v1` で未公開印とメモリ上の公開を同じ排他区間で読み、POSITION、決済、確定を要する常駐観測の前後で公開世代と現在のインスタンスを照合する。判定不能なら参加・外部確定を保留。[再公開競合](t13-gc2-pruned-recovery.md)の回帰を追加、実機未検証。

#### T13 GC2 取込I/Oと観測（RFC-0010・0018・0019）

`recovery/pages.rs::Pace` から取得元変更、同期書込み、再読込へ接続。待機時の採択と容量再照合、再開分と新規分の区別を実装。`gc2-sync-v1` とCLIで読取可能。[実測](t13-gc2-pruned-recovery.md)は未実施。ローカル既定64 MiB/s、物理デバイス全体の上限は未確認。

<a id="roleintent16"></a>
### 2026-12-27　RFC-0012・0014　FastJobとTB1・GC2の共有保管量（roleintent16）

[鍵受付保護](#roleintent12)に続く[共有保管量](../rfc/0014-exec-schedule-and-capacity.md#shared-job-stock)を、[Jobの原子的予約](../rfc/0012-bonds-budgets-and-slashing.md#atomic-job-reservation)に接続。既定は無効。公開設定と既存予約の保存形式は維持。

| 通常経路 | 実装内容 |
|---|---|
| [世代規則](../../consensus/core/src/palw_tb1/common_role/handover/generation.rs)・[既存保管量](../../consensus/core/src/palw_state_v2/gc2_dealer_lifecycle/shared_supply.rs) | 候補DAAで規則を判定し、旧契約を反映した上限、GC2の保持分、TB1の将来上界を読み取る |
| [役務側の署名・再送](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs)・[テンプレート](../../consensus/src/pipeline/virtual_processor/processor/template.rs) | 新規Jobを保留。既存の役務処理と署名済み原本を保全 |
| [受付](../../consensus/core/src/palw_state_v2/fast_jobs.rs)・[容量判定](../../consensus/core/src/palw_state_v2/court6h_shared_stock.rs)・[予約](../../consensus/core/src/palw_state_v2/court6h_job_capacity.rs) | 未署名・署名済みの検査、並列見積り、順序適用で両上限を照合。既存の ACTIVE 行からOriginalに移管し二重加算を防ぐ |
| [容量照会](../../consensus/core/src/palw_state_v2/fast_cycle/capacity_review.rs) | 発効時の該当評価点で material.sharedJobStockBytes に内訳、使用量、上限、残り、超過を表示 |

回帰コードに発効境界、上限一致、1バイト不足、複数件、旧予約の期限、資料欠損、算術異常、照会の互換性を追加。型検査・実行は別担当。[隔離46項目](../devnet/verification-46.md)では同一親で通る2件を順序適用し、後続拒否時に手数料・報酬・予約の部分書込みが残らないこと、Original移管・再起動・再編・IBD後の照会一致を確認する。将来の全収録枠、通信確保、遠隔役務の自律復旧は残件。

#### T13・復元14　RFC-0011、0018の長い保存履歴

保存済み証明書のcredit再集計で、受理時点と支払時点の双方を対象にした。通常の単回読取上限だけが原因のとき、同じ採択・世代内で受理済み親を再照合し、選択枝を逆順に戻して必要な枝を順に再適用する。保持差分欠落と実行不能は区別し、再生途中の状態を公開しない。入口は `gc2_restore_index_v1` と `palw_certificate_state_v1`。実装済み、型・実機未検証。元の証明書、親、差分を物理削除できる条件には変更なし。

<a id="roleintent17"></a>
### 2026-12-27　RFC-0006　初回要求の部分送信と期限（roleintent17）

[通信受付](../rfc/0006-tb1-randomness-and-release.md#resident-request-deadline)と[設計判断](../adr/0006-threshold-randomness-and-custody.md#resident-request-deadline)を役務の通常経路に反映。接続・署名の権限、原本、通信形式、合意上の各期限は従来どおり。

| 対象 | 通常処理 |
|---|---|
| [接続](../../kaspad/src/palw_tb1_holder/successor_exchange/dial.rs)・[共通ストリーム](../../kaspad/src/palw_tb1_holder/vss_exchange.rs) | 送信途中は接続開始基準の期限を保持。応答待ちへの早すぎる移行を拒否。待機中の期限切れを peer_request_expired_count に記録 |
| [初回VSS](../../kaspad/src/palw_tb1_holder/vss_exchange/startup.rs)・[交代](../../kaspad/src/palw_tb1_holder/successor_exchange.rs)・[継続](../../kaspad/src/palw_tb1_holder/successor_exchange/conversations.rs) | 5バイトまたは4バイトの全送信後に対話へ進む。ローカルの送信期限切れによる相手への再試行の遅延を防ぐ |
| [独立回](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/continuation.rs)・[SCHEDULE](../../kaspad/src/palw_tb1_holder/successor_exchange/schedule.rs)・[GC2](../../kaspad/src/palw_tb1_holder/successor_exchange/gc2/transport.rs) | 部分送信のカーソルを維持して選択状態を再照合。初回要求の全体を書き終えた後だけ期限を解除 |
| [応答待ち](../../kaspad/src/palw_tb1_holder/successor_exchange/response/writes.rs)・[一方向送信](../../kaspad/src/palw_tb1_holder/successor_exchange/response/writes/push.rs) | 即時と分割後の送信完了を同じ箇所で判定。失効した接続だけを解放 |

[共通の境界回帰](../../kaspad/src/palw_tb1_holder/vss_exchange/request_deadline.rs)と各経路に回帰コードを追加。型検査と実行は未実施。[隔離46項目](../devnet/verification-46.md)で短い書込みを生じさせ、2秒を越える履歴照合、複数相手、途中の再編、通信再開時の送信位置と原本、実際の受領・収録を照合する。遠隔保管者の喪失と通信容量の事前確保は別の残件。

<a id="roleintent18"></a>
### 2026-12-27　RFC-0006・0018　旧委員会の通信公開鍵の再取得（roleintent18）

[鍵の再取得](../rfc/0006-tb1-randomness-and-release.md#channel-opening-recovery)と[運転上限](../adr/0006-threshold-randomness-and-custody.md#channel-opening-recovery)を[部分送信の期限処理](#roleintent17)に接続した。共通委員会に追従する設定で両端が明示的に有効化する。既定は無効、合意契約と公開設定は維持。

| 通常経路 | 挙動 |
|---|---|
| [交代時VSS](../../kaspad/src/palw_tb1_holder/successor_exchange.rs)・[独立回](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle.rs)・[再開](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/continuation.rs) | 元の登録本文がない場合に、元の担当者の設定済みアドレスに限定して照会。現委員会の鍵で代用しない |
| [受信](../../kaspad/src/palw_tb1_holder/successor_exchange/ingress.rs)・[照合](../../kaspad/src/palw_tb1_holder/successor_exchange/channel_recovery/query.rs) | 198 Bの要求を通常の票から分離。両端で選択先端、取込世代、割当、席、用途、登録点、公開鍵のコミットメントを確認 |
| [再取得](../../kaspad/src/palw_tb1_holder/successor_exchange/channel_recovery.rs)・[回帰コード](../../kaspad/src/palw_tb1_holder/successor_exchange/channel_recovery/tests.rs) | 既存の応答読取と保存処理を共用。再起動時は通常の読み出しで復元。channel_opening_restored_count は保存後の選択点の再確認を含む |

検証担当は[隔離46項目](../devnet/verification-46.md)を維持し、交代前のJobを残して元の登録本文がPruningで取得できない状態から再開する。公開鍵を保持する元の席と未保持の席、無応答、別用途、再編、取込、旧設定、保存済みデータの破損、再起動を区別する。元の鍵でVSSを再開し、後継の準備も止まらないことを確認する。キャッシュを返せる相手がいない場合は該当役務を保留する。型検査・実行・性能実測は未実施。

#### T13・復元15　旧契約の本文・IBD・保持

| 採択要件 | 通常経路と確認点 | 判定 |
|---|---|---|
| 0009・0010・0018　時計導入前のOriginalとEXEC | `palw_qf1_missing_original_page` → `sync_qf1_original_material` → `import_legacy_court_source`。同じページを再読込し、元の受付、Original、EXEC、元登録、EVMを照合。再起動後に本文から再構成 | 実装、未検証。受理済みOriginalヘッダーもなければ保留 |
| 0010・0012・0018　重複、容量、保持 | `qf1_legacy::Inventory`、`legacy_court_pins`、`preserve_legacy_preimage`。削除前の同期書込み、配信用状態と選択先端の保持義務の和、ロック再取得ごとの世代検査、Borsh事前走査と所有期間のメモリ予約 | 実装、未検証。復元可能な全競合枝と複数周期の実測は未確認 |
| 0011・0018・0020　採択世代の資料 | 前身監査と発効後目録で必要な本文に付随するEVM payloadを照合、prefix 68を固定長キーに限定。未採択の新しい信頼起点を導入しない | 実装、未検証。公開条件変更なし |
| 0019　取得不足 | `gc2-materials-v1` → `misaka palw gc2-materials` で旧契約の不足ハッシュと判明済みのEXECを返す | 実装、未検証。外部TRACE供給の実測とは独立 |

<a id="roleintent19"></a>
### 2026-12-27　RFC-0006・0018　通信公開鍵の先行保存（roleintent19）

[再取得](#roleintent18)の応答元に[先行保存](../rfc/0006-tb1-randomness-and-release.md#channel-opening-prefetch)を追加した。[運転上限](../adr/0006-threshold-randomness-and-custody.md#channel-opening-prefetch)は既存の追従設定で明示的に有効にした場合だけ適用する。

| 通常経路 | 実装内容 |
|---|---|
| [現任と継続採掘](../../kaspad/src/palw_tb1_holder/successor_exchange.rs)・[独立回](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle.rs) | 自席のある割当から候補を取得。外部照会で履歴を読まない |
| [順番と再試行](../../kaspad/src/palw_tb1_holder/successor_exchange/channel_recovery/turns.rs)・[先行保存](../../kaspad/src/palw_tb1_holder/successor_exchange/channel_recovery/prefetch.rs) | ローカル処理で一度に1鍵を照合。保存後の再照合を通過したときに channel_opening_prefetched_count を計上 |
| [登録本文](../../kaspad/src/palw_tb1_holder/successor_exchange/channel_recovery/body.rs)・[元の申請と署名済み原本](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/opening.rs) | 元の登録ブロックから取得し、指定した過去の本文がない場合だけ自席のKEY02・KEY06原本を照合。競合する保存物は上書きしない |

[隔離46項目](../devnet/verification-46.md)では、交代前の保存、本文削除後の応答と再起動、保存途中の再編・取込、記録破損、未保持、容量と待ち時間を区別する。どの担当にも資料がない場合は保留。署名前の所有者ホスト喪失の解決は別途必要。回帰コード12件を追加。型検査・実行・性能測定は未実施。

### T13 GC2 復元追補16（0010・0011・0018・0019）

- 実装済み・実行未検証。起動時とIBDの選択Court資料再照合、既存EVM payload検査、同じepochの再欠落に対する再取得、署名・外部確定保留を `gc2_material_gate` と通常IBDへ接続。RPC/CLIは `materialHold`、現在ページの不足、再開条件を返す。
- 採択期限内の履歴照合待ちと期限切れを分離。元の受付条件と期限を維持。第三者の資料供給と複数GC周期の実測は未検証。[手順](t13-gc2-pruned-recovery.md#資料同期保留と再開)。

### T13 GC2 復元追補17（0018・0020・0015）

- 実装済み・実行未検証。v3切替前と再起動の `factory/gc2_execution.rs` で選択先端・配信点を実行器で再照合。新規切替はCourt資料保留時にも拒否する。[回帰と資源設定](t13-gc2-pruned-recovery.md#evm実行状態の再照合)。
- 別担当のTB1交換先保護に、転送設定ファイル自体のDB・spillとの分離を追加。発効条件と業務処理は維持。

<a id="roleintent20"></a>
### 2026-12-27　RFC-0006　分離保管の公開資料中継（roleintent20）

[選択台帳で限定する中継](../rfc/0006-tb1-randomness-and-release.md#separate-duty-transfer)と[設計判断](../adr/0006-threshold-randomness-and-custody.md#separate-duty-transfer)。[所有者署名前の再開](#roleintent09)と併用できる。既定は無効。以下は実装した運転条件で、公開開始や鍵の移設を指示するものではない。

| 段階 | 通常経路 |
|---|---|
| [起動引数](../../kaspad/src/args.rs)・[常駐登録](../../kaspad/src/daemon.rs) | 専用ノードに `--palw-tb1-duty-transfer=/absolute/path/transfer.json` を指定。Holder、待機、登録、Court、役務の署名・支払設定との併用を拒否。[GC2の保存先検査](../../kaspad/src/gc2_bootstrap.rs)に承認の保管先と交換先2件を含める |
| [承認](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/transfer/authority.rs) | JSONの3項目は `approval`（立候補承認ID）、`worker_exchange`、`owner_exchange`。起動時から別々の絶対正規パスで末尾は `exchange`、各 `policy-id` は共通の役務契約IDの生64 B |
| [選択状態](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/transfer/selected.rs)・[形式](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/transfer/wire.rs) | 選択中の凍結前の任期、または当選後の未登録席だけを対象にする。申請原本、日程と所有者の回答をネイティブ処理で再検査 |
| [常駐処理](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/transfer.rs)・[保存](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/transfer/directory.rs) | 1回の処理後に1秒待つ。片側での公開後に停止した場合は元のファイルを照合して再開。既存の原本を上書きしない |

設定と同じ専用ディレクトリに公開資料の `resident-duty-key-policy-v1.json`、`resident-role-intent-v1.json`、`role-intent-{owner,operator,worker,payer}.approval` の4点を置く。初代からの立候補時は両端と同じ `initial-role-terms.borsh` も必要。鍵・署名台帳・支払原本を置かない。`duty-transfer.stop` または `role-intent.stop` があれば中継を保留する。承認、交換ディレクトリまたは識別ファイルを交換した場合は設定を再確認して再起動する。

両端で書込者を制限した公開交換先のみをマウントする。Linux・macOSで上書き禁止のrenameとディレクトリ同期を要する。マウントの提供、停止した署名者の代行、ホストが失った鍵や署名履歴の再作成は範囲外。稼働中のマウント障害でOSの入出力が戻らない場合は中継が待機する。

[隔離46項目](../devnet/verification-46.md)で同一所有者・別operator、日程のみ転送後の停止、応答待ち、原本の改変、期限到達、再編、取込、承認入替え、両端の再起動を区別する。Mainnet発効条件を満たさない構成で拒否されることも確認し、拒否を通常転送の合格としない。型検査・実行・性能確認は未実施。

### T13 GC2 復元追補18（0009・0010・0018・0019）

通常Pruning・idle worker → `gc_confirmed_prefix_history_v1` → 元期限と内容を照合したPublicPrefixの限定回収。実装済み・未検証。起点からのGC2受理履歴自体は保持継続。RPC/CLIの `retention` に物理目標・完了点・配信点との差を追加。[手順・未完事項](t13-gc2-pruned-recovery.md#publicprefixの回収と本文の境界)。

<a id="rounds21"></a>
### 2026-12-27　RFC-0006・0014・0018　常駐委任とJobの履歴照合（rounds21）

[仕様](../rfc/0006-tb1-randomness-and-release.md#resident-history-check)・[判断](../adr/0006-threshold-randomness-and-custody.md#resident-history-check)。V3の[委任](../../consensus/core/src/palw_state_v2/fast_cycle.rs)と[Job](../../consensus/core/src/palw_state_v2/fast_jobs.rs)で[選択履歴の照合](../../consensus/core/src/palw_state_v2/fast_cycle/history.rs)を共通化。[容量診断](../../consensus/core/src/palw_state_v2/fast_cycle/capacity_review.rs)と委任受付は同じ[計画起点の照合](../../consensus/core/src/palw_unified_carrier_and_eligibility_v1/schedule/plan.rs)を使う。

- [常駐ノードの委任](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/leases/native.rs)は同一の受付済み契約の再交換を省き、再編後に再評価する。署名保存後と接続後は先端、同期世代と時計を再照合する。
- [Job再送](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs)と[送信待ち処理](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/dispatch.rs)では履歴待ちを個別に扱い、[通信再開](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/continuation.rs)は旧先端との連続性を確認できなければ破棄する。原本・予算を保持し、破損や現先端の不明を正常扱いしない。
- 残件は後継委任を発効前に準備して役務境界をまたぐ供給に接続すること。V3の発効、無停止供給、長期Pruned同期を未実証。回帰9件を追加。型検査・実行は未実施。次の[隔離46項目](../devnet/verification-46.md)で履歴取得待ち、復帰、再編、同期世代変更と別任期の並行処理を照合する。

### T13 GC2 復元追補19（0009・0010・0011・0018・0019）

`gc2_material_finality` から旧資料の復旧・未使用・終端・ACK・共有キャッシュ・通常Court RPCまで、DAG確定と認証済み確認先端を照合。解放判定に実際の親と公開世代を使用。[実装・未検証事項](t13-gc2-pruned-recovery.md#保持先が使う解放判定)。公開発効なし。

### T13 GC2 復元追補20（0009・0010・0012・0018）

時計付き旧契約のIBD補充を `palw_qf1_import_original` → `Inventory::persist_bounded` → `qf1_source_transactions` と配信・選択両方の保持判定に接続。元のメモリ内本文mapを削除。再起動の在庫再計上、本文とpayloadの原子性、GC2必須行の代用禁止を実装。[実行未検証](t13-gc2-pruned-recovery.md#時計付き旧契約の補助本文)。

<a id="rounds22"></a>
### 2026-12-27　RFC-0006・0014・0018　後継の通信鍵と前任署名の並行準備（rounds22）

[仕様](../rfc/0006-tb1-randomness-and-release.md#certified-successor-channels)・[判断](../adr/0006-threshold-randomness-and-custody.md#certified-successor-channels)。通常の[Holder](../../kaspad/src/palw_tb1_holder/successor_exchange.rs)に接続。配備・発効なし。

- [前任の署名中継](../../kaspad/src/palw_tb1_holder/successor_exchange/handover_votes.rs)と[接続開始の上限](../../kaspad/src/palw_tb1_holder/successor_exchange/handover_votes/fanout.rs)を変更。3席を並行処理し、席交代で接続回数を戻さない。署名定足数、期限、各送信直前の照合を維持。
- [前任証明の再検査](../../consensus/core/src/palw_tb1/common_role/handover/authorization.rs)を[後継の担当確認](../../kaspad/src/palw_tb1_holder/successor_exchange/duty_keys/incoming.rs)から呼び出す。役務鍵の委任版4〜6で、選択済みの後継と自席の条件を照合し、[後継12件の巡回](../../kaspad/src/palw_tb1_holder/successor_exchange/channel_recovery/incoming.rs)から[既存の先行保存](../../kaspad/src/palw_tb1_holder/successor_exchange/channel_recovery/prefetch.rs)に渡す。設定は既存の `recover_channel_openings`。有効時のみ。再起動後は選択台帳から再取得し、通信鍵は元の登録点と内容を再照合する。[現任・旧Jobとの読取り順](../../kaspad/src/palw_tb1_holder/successor_exchange/channel_recovery/turns.rs)を共有する。
- [独立回](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle.rs)の[委任別の履歴待ち](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/turns.rs)は最大2件の読取り、1件の処理に制限。同期中、枝の変更、破損、処理開始後の失敗は別の署名や予約を行う理由にしない。
- 回帰ソース11件。型検査・実行は未実施。[隔離46項目](../devnet/verification-46.md)では登録直後の保存、再編・剪定後の再読取り、後継切替、署名送信の遅延、旧Jobの継続を照合する。後継のV3委任署名と独立回の開始は発効後。発効前の乱数準備と交代時の無停止供給は未完了。

#### RFC-0018 / 0020 起動時移行と切替の中断

全件再照合後の管理DB CHECKINGとPENDINGの世代・pinを結合。通常初期化で更新された未公開DBだけを元の採択ページで再構成し、再照合とVERIFIED切替を経る。部分転送の改変・安全停止・非対象キーは保留。factory/gc2_recovery.rs と recovery/pages.rs の再open回帰を拡張。静的確認段階、障害注入は未実施。

#### RFC-0010 / 0018 / 0019 資料走査中の枝変更

gc2_material_gate::Progressでepoch 0と未確認を区別。新規genesisも初回確認し、同じtipでの世代変更と欠損・読込失敗の競合は materialHold / inventoryChanged を経て全ページ再確認。GC2のcold補充で単件要求前または応答消費後のローカル保留は接続を継続。検証待ち。

#### RFC-0009 / 0010 / 0018 / 0019 時計付き本文照合

IBDと gc2-materials-v1 で clocked_source_read を共有。時計付き必須本文の実在と署名時容量を所有者別に照合、元本文・payload・必須native欠損を区別。RPCでの欠損発見から materialHold を経て通常補充で再検査。RPC専用の単一読者と必須1組上限、CLI整合検査、回帰3件を追加。実行、全提供者からのTRACE取得・再配信は未検証。

<a id="rounds23"></a>
### 2026-12-27　RFC-0006・0014・0018・0019・0020　後継の発効前に独立回を準備する委任V4（rounds23）

[前回の通信準備](#rounds22)から [RFC-0006 の委任候補](../rfc/0006-tb1-randomness-and-release.md#certified-lease-v4)・[ADR](../adr/0006-threshold-randomness-and-custody.md#certified-lease-v4) へ。静的照合のみ。公開日程、既定動作は変更していない。

| 通常経路 | 今回の実装と確認点 |
|---|---|
| 発効 | [設定](../../consensus/core/src/config/params/certified_successor.rs)で前提の発効順と新旧の識別子を照合する。独立した V4 の指定が必要。 |
| 認証から準備 | [選択枝の認証](../../consensus/core/src/palw_fast_final600/cycle/certified.rs)と[常駐役務](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/leases/certified.rs)で後継と交代可能期間を照合する。[委任受付](../../consensus/core/src/palw_state_v2/fast_cycle.rs)後、発効前にも独立回を準備できる。 |
| 受付・履歴 | [Job の権限](../../consensus/core/src/palw_state_v2/fast_jobs/authority.rs)で参照点と親の発効を照合。再編・復元時は元の割当、運転鍵、原期限に拘束する。 |
| 観測・権限 | [RPC](../../rpc/service/src/resident_observation.rs)の minimal-resident-lease-source-v2 で選択枝上の認証点を読む。[CLI](../../misaka/apps/cli/src/minimal_services/authority/certified.rs)・[署名方針](../../misaka/palw/remote/src/tb1_exposure/resident_authority.rs)で初期割当と版を固定する。 |

当初の開始回は認証時の回番号＋4 と署名済み下限を基準とした。[初回委任も含む改定](#rounds24)を参照。交代遅延や重複により空白が生じ得る。今後の[全46項目](../devnet/verification-46.md)では、交代前の共同 Ready と受付拒否、発効後の受付、失効・再編時の二重拘束防止、元の Job の復元、交代をまたぐ供給間隔を分けて記録する。

#### RFC-0018 / 0020 転送先DBの取り違え・破棄中断

factory/gc2_recovery で転送先のDB識別子を初回空DBに固定し、管理DB DISCARD・専用退避・同期・再起動後の削除完了を接続。圧縮DB再走査に論理量上限、取替え・破棄・キー境界の回帰3件を追加。公開発効と実行は未実施。転送先の識別子が失われた場合は同期保留。

#### RFC-0010 / 0011 / 0018 / 0019 同じ先端に戻る再編

gc2_virtual_v1 から LkgVirtualState へ直近の巻戻し世代を原子的に公開。旧照合の再利用、旧枝からの補充完了、同時RPCの欠損通知の取消を抑止。gc2-sync の publication に network、genesis、profile、effectiveOrder、virtualBinding を追加。未実行、移動中の枝での補充性能は未実測。

#### RFC-0018 / 0019 / 0020 PrunedとArchivalの比較

通常CLI `palw gc2-sync --compare-archival FILE` で異なる観測点と同一観測点の不一致を分離。公開された12項目と仮想DAAを比較し、不完全・保留・不一致を非ゼロ終了にする。比較値は観測専用。CLIの引数・各項目差異・同じ役割の拒否を回帰に追加。2台の実測は未実施。

<a id="rounds24"></a>
### 2026-12-27　RFC-0006・0014・0018・0019　後継の初回委任と交代余裕（rounds24）

[委任 V4](#rounds23) の初回範囲と交代時の受付を修正した。[RFC](../rfc/0006-tb1-randomness-and-release.md#certified-start-floor)・[ADR](../adr/0006-threshold-randomness-and-custody.md#certified-start-floor)。候補の既定値と公開網は未変更。

| 経路 | 接続と判定 |
|---|---|
| 認証 B | [開始下限](../../consensus/core/src/palw_fast_worker_v1/lease_source/start.rs)を[元の委任一覧](../../consensus/core/src/palw_fast_worker_v1/lease_source.rs)から算出。V1・V2 は区間重複のみで判定する。 |
| 観測と署名 | [RPC](../../rpc/service/src/resident_observation.rs) の minimal-resident-lease-source-v2 で認証時と現在の委任を別々に返す。[CLI](../../misaka/apps/cli/src/minimal_services/authority/certified.rs) は certifiedStartFloor を再計算。[V4 の初回プレビュー](../../misaka/palw/remote/src/tb1_exposure/resident_authority.rs)には整数 certified_start_floor が必要。V3 までの書式を維持する。 |
| 常駐処理 | [役務選択](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/leases/certified.rs)で未収集の後継と現任を分け、[予約](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/leases.rs)を同一世代の別割当に再利用しない。 |
| 受付と復元 | [仮想子](../../consensus/src/consensus/mod.rs)と[実際の候補](../../consensus/src/pipeline/virtual_processor/private_tb1_close.rs)から[交代判定](../../consensus/core/src/palw_tb1/common_role/handover.rs)へ。復元時は[元の認証・席・担保](../../consensus/core/src/palw_fast_final600/cycle/certified.rs)を照合する。 |

[隔離46項目](../devnet/verification-46.md)で前任終端への隣接、Blue 飛越、同じ DAA での交代、再編、旧契約の決済、復元後の重複防止を追跡する。認証が遅れた場合や署名範囲を使い切った場合の連続供給は保証しない。

<a id="rounds25"></a>
### 2026-12-27　RFC-0014・0015・0016・0019　役務収入と後続Jobの進行（rounds25）

[低活動時の進行](../rfc/0015-dag-blocks-and-settlement.md#job-pipeline)について、常駐処理と連続採掘CLIの通常経路を変更した。台帳の支払順、合意規則、署名の有効期間、予約済みの支出上限を維持する。

| 経路 | 実装と再開条件 |
|---|---|
| 通常の搬送 | [Holder](../../kaspad/src/palw_tb1_holder/successor_exchange/funding.rs)で親限定の締切処理と ROLE を優先する。[巡回位置](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/turns.rs)を手数料計画ごとに保存し、委任、採掘グループ、役務費、再実行、乱数、Job、個別指定の手数料を巡回する。エラー時はその巡回を終え、次回は別の処理から全条件を再照合する。 |
| 最小検証の役務費 | [選択中の口座](../../consensus/core/src/palw_state_v2/minimal_review_fee/scan.rs)を1回最大16件、同じ口座の役務も区別して調べる。候補のJob、Claim、役務、割当、位置、支払順と原資を通常の見積りに照合。既存の割当順RPCは維持する。 |
| 入金と後続Job | [入金探索](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/income_scan.rs)の旧先端の照合待ちで未処理ページを失わない。[原資選択](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy.rs)と[再読取り](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy/source_view.rs)で、選択枝・取込世代・仮想UTXOの公開世代を照合する。別原資への切替は未予約かつ許可済みの範囲に限る。 |
| 観測 | [CLI](../../misaka/apps/cli/src/paid_submission/series_award_receipts/payments.rs)と[SDK](../../misaka/palw/sdk/src/service_income.rs)で役務入金と指定Jobへの再投資を別判定する。合算出力は重複計上しない。同じ先端でも観測世代が変われば全件再取得し、再照合できない場合は未確認とする。 |

[隔離試験の確認手順](../devnet/t13-market-rewards.md#income-resume)。今回の範囲は役務収入の再利用と独立した後続Jobの資金選択。自然受賞から採掘報酬の決済、全モデルの連続運転、公開再現は未実証。

#### GC2 配信用UTXOと再起動（RFC-0011・0018・0019）

|項目|通常入口・保存境界|回帰・判定|
|---|---|---|
|実効親と配信用UTXO|PruningProcessor → serving_span → advance_gc2_serving。選択indexと実効親、MuHash、import世代を検査し差分と位置を同期保存|serving_diff / serving_index / serving_cache、実装・実行未検証|
|点更新後の復元|VERIFIED再起動の verify_recovery_v1 → verify_utxos / recover_gc2_serving → validate_recovery_pruning_v1。仮想・選択・配信それぞれの状態と認証枝を検査|配信中断と保持中の親情報を[手順](t13-gc2-pruned-recovery.md#配信用utxoの再開と保持中の親情報)に追加、複数GC未実証|
|外部確認|gc2-sync-v1 / gc2-sync の retention に配信位置・snapshot不足・進行中を表示|旧応答互換、不整合の拒否を回帰に追加、未実行|

#### RFC-0010・0018 §§4–6・0019・0020 書出し容量と資料取得の再開

|項目|入口と検証|判定|
|---|---|---|
|候補の識別|Export::candidate → Manifest.exporter / dbVersion → checkpoint観測。書出し実行ファイルSHA256、完全なcommit、package版。前身の採択と分離|実装・実行未検証|
|共有量|pages::exportで実際にリンクできた再検証済みページだけ控除し二巡目で再照合。目録、親directoryまで同期|実装・実容量未測定。外部保管庫の独立コピー数は運用側|
|Court資料の途中再開|sync_qf1_original_material → gc2_material_resume_v1 → Progress。未完了ページそのものを再読、末尾でも保留を再検査|同一公開版内の再開を実装。先端が連続して変わる場合の完走は未確認|

#### RFC-0018 §§5–7 / 0020 切替済み世代の回収

|項目|保存・再開|判定|
|---|---|---|
|新世代の同一性|Import::commitでVERIFIEDにDB識別子を残す。Factoryで事前読込と通常openの両方を再照合|実装、型・起動未検証|
|旧世代の同一性|prior_headsで読んだDBの識別子をRETIRINGに結合。retire_copyで旧DBと現用DBを両方照合し、改名・親同期後に回収する。一般の不要世代回収から除外|DB差替え回帰を追加、実停止未実証。識別子なしの開発途中形式は保留|

<a id="rounds26"></a>
### 2026-12-27　RFC-0014・0016・0018　毎秒EXECの照会と再編時の注文復帰（rounds26）

[毎秒搬送案](../rfc/proposals/RFC-T13-Exec-Market-1s.ja.md#exec-recheck)の通常ノード候補。署名条件、予約済み制御枠、受信時の合意判定、公開発効は変更していない。

| 経路 | 変更と制限 |
|---|---|
| [生成](../../kaspad/src/palw_round_producer.rs)・[再照会](../../kaspad/src/palw_round_producer/realtime.rs) | 最初の照会から締切を固定。割当読取中の親・候補DAA・公開世代の変化で結果を破棄し、同じ秒の残り機会で再照会する。署名予約・署名・提出時も照会単位で世代を照合する。 |
| [候補作成](../../consensus/src/pipeline/virtual_processor/processor/template.rs)・[市場の再生](../../consensus/src/pipeline/virtual_processor/processor/template/market_window.rs) | 追加の履歴読取と部分結果の引渡しを締切で止める。進行中のI/Oは完了を待つ。 |
| [実PALW](../../consensus/src/pipeline/virtual_processor/processor/gc2_exec_annex.rs)・[先端の選択](../../consensus/src/pipeline/virtual_processor/processor/gc2_exec_annex/frontier.rs) | 取込み枠を履歴・取引数・親予算で絞り、混雑時は別枝と区間外を順位付け前に除く。読み切れない履歴では従来の個別検査に戻す。同じ枝で上位を占める無効候補の公平性は残件。 |
| [選択受理](../../mining/src/manager/selected_acceptance.rs)・[プール](../../mining/src/mempool/handle_new_block_transactions.rs) | 競合で保留した注文と依存する取消を同じ巻戻し記録に残す。競合解消後も元の署名で再検査し、既にプールを離れた取引の再送を抑える。保持量と履歴に上限があり、再起動後の未受理注文の永続性を保証しない。 |

[検証手順](../devnet/t13-market-rewards.md#exec-rollback)。63秒の連続上限、権利の供給、実PALWによる正規取込みの条件は従来どおり。毎秒生成、取込み遅延、継続売買は未実測。

#### RFC-0011・0015・0018・0019 外部確定の通常読取と受領

|項目|通常入口|判定|
|---|---|---|
|確定タグ・POSITION・注文・外部lock|ConsensusApiのget_evm_canonical_heads、moe3_position_view、palw_order_publication_v1、market_lock_publication_v1の確定読取で前後の公開版・履歴・採択期限・資料を照合|実装、再編・期限回帰未実行|
|外部受領の一回性|with_market_lock_publication_v1 → issue_market_receipt。最終guard内でも同じ世代と資料・容量・期限を要求。不明応答を再送しない|実装、模擬journal統合未検証。市場の業務規則・発効条件に変更なし|

#### RFC-0018 §§5–9・0015・0020 保存形式と配信時の会計

|項目|通常入口と保持条件|回帰・判定|
|---|---|---|
|V2とclassの互換性|Consensus::new → check_palw_layout_before_open。旧回答とschemaの共用prefixを区別し、実データがあれば版不一致時の自動消去を阻止。新目録にも両版を結合|incompatible_snapshot_delta_legacy_answer_or_class_is_preserved_before_initialization、実行未検証。未知版の自動変換なし|
|配信点の受賞と支払い|capture_and_prune / recover_pruning_workflows_if_needed → check_gc2_serving_before_gc → validate_recovery_pruning_v1 → check_served_payouts_v1。起動、世代切替、通常の削除前に元の本文・支払順・担保・責任を照合|served_payout_uses_its_own_body_before_and_after_delta_collection、未実行。実受賞・再編・複数周期の負荷は未実証|

<a id="rounds27"></a>
### 2026-12-27　RFC-0006・0014・0019　独立回へのEXEC_TX生成権の引渡し（rounds27）

| 通常経路 | 実装内容 |
|---|---|
| [選択台帳](../../consensus/core/src/palw_state_v2/exec_carrier/tx_budget/selection.rs) | 予算ごとにFinal・Court・モデル認可・採掘Bondの条件を調べ、予約済み・消費済み・無効・失効した生成権を除く。候補作成後も個別の予約条件を再照合する。 |
| [CLI](../../misaka/apps/cli/src/schedule_control/automatic.rs)・[指定手順](../../scripts/drills/tb1_recovery_signing.md#exec-reservation-ranges) | 複数予算と離れた番号を指定できる。元の承認集合を再編後も保持し、各回の待機理由を出力。先行期間と残り枠が等しい場合の早過ぎる失効を修正。 |
| [役務通信](../../kaspad/src/palw_tb1_holder/successor_exchange/schedule/turns.rs)・[支払](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/schedule_fee.rs) | 接続先ごとに回を巡回する。ROLE用の原資を流用せず、入金待ちの間も固定原資の別日程を調べる。[支払前](../../kaspad/src/palw_tb1_holder/successor_exchange/schedule/window.rs)に候補のBlue・DAAと受理期限を照合。 |

[隔離46項目](../devnet/verification-46.md)のD04・D11では、複数回の同時予約で先行回の入金と1接続先の応答を遅らせ、別の回の進行を記録する。再編で小さい番号だけを空け、再起動後も元の集合・署名・手数料が二重使用されないことを確認する。公開先行期間の境界では制御枠の使用前後を比較する。予約、凍結、公開、生成、正規取込み、約定を別々に計測する。

回帰コード21件を追加。型検査・実行は未実施。生成権の発行条件と63秒の連続上限は維持しており、自然当選間の毎秒供給は未達。

#### T13 復元追補32　RFC-0009・0010・0018・0019
常駐holderとCLIから managed_archive_gc::run_checked および旧gc_legacyへ、最新の解放再照合を接続。hot/coldの変更・許可撤回・共有参照追加で以降の回収を停止する。バックアップ再試行時は重複コピーを省き、初期長と保存先の空きを検査。実装済み・実行未検証。[回帰条件とRust API変更](t13-gc2-pruned-recovery.md)を参照。公開変更なし。

#### T13 復元追補33　RFC-0018 §5–6
recovery/pages.rs の二回の候補走査をprefix境界で区切る。転送再開・再openは採択済み行数で再構成し、旧混在目録との互換を維持。書出し・復元・再検証の回帰を追加、未実行。[手順](t13-gc2-pruned-recovery.md)。

#### T13 復元追補34　RFC-0018 §5
監査候補の作成は Export::candidate → create_generation_directory で世代数を制約。専用親ごとに中断分を含め既定2世代、上限で保留。運用管理下の別領域まで一括削除しない。active/stagingの切替とは別のローカル上限。[設定・異常系回帰](t13-gc2-pruned-recovery.md)を追加、未実行。

<a id="rounds28"></a>
### 2026-12-27　RFC-0006・0014・0016・0018　通常PALWでの予定表公開、EXECと注文の再編（rounds28）

| 経路 | 接続と制限 |
|---|---|
| [予定表](../../consensus/core/src/palw_unified_carrier_and_eligibility_v1/schedule/publication_order.rs)・[履歴](../../consensus/core/src/palw_unified_carrier_and_eligibility_v1/schedule/history.rs) | 締切に間に合う回を選び、検査済みの候補マーカーを同じ親・Blueで利用。証明書の受理と乱数復元は従来の検査を維持。 |
| [通常採掘](../../kaspad/src/palw_producer.rs)・[候補](../../consensus/src/pipeline/virtual_processor/processor/template/schedule_publication.rs) | 抽選前に空き欄で公開できる。原資指定、役務、rider、既署名、同期中は対象外。当選や公開の保証なし。 |
| [EXEC](../../kaspad/src/palw_round_producer.rs)・[再照会](../../kaspad/src/palw_round_producer/realtime.rs) | 親・候補DAA・公開世代の変化を最初の永続予約直前まで確認。元の締切内で再照会。書込み結果不明時は閉じる。 |
| [取込み](../../consensus/src/pipeline/virtual_processor/processor/gc2_exec_annex/rotation.rs) | 最新16件と巡回16件。先端を毎回評価し、判定結果を持ち越さない。上位だけで満杯の場合に全件の取込みは保証しない。 |
| [再編](../../mining/src/manager/selected_acceptance.rs)・[未取得入力](../../mining/src/mempool/model/orphan_pool.rs) | 消えた親に依存する注文と取消を再審査し、旧入力を消去。容量超過・再起動後の未受理注文は復元を保証しない。 |

[候補の仕様](../rfc/proposals/RFC-T13-Exec-Market-1s.ja.md#exec-control-publication)と[隔離試験手順](../devnet/t13-market-rewards.md#exec-control-turns)。24件の回帰コードを追加。型検査、実行、自然当選間の供給、公開網での再現は未確認。連続63秒の制約、発行条件、公開設定は維持。

<a id="t13-recovery-cases"></a>
### T13 復元追補35　保存と復元の項目別照合

[実装入口の一覧](#t13-gc2-recovery)と[回帰索引](t13-gc2-regressions.md)を併用する。対象は基点56909e71と未コミットの通常実装。Nは今回の追加回帰、Rは既存の関連回帰。**全行が実行未検証**。「接続」は復元差分でコードを接続、「既存」は既存実装の照合、「部分」は未接続または個別条件の網羅が残る。テスト名は照合の入口であり、単体回帰だけで行全体を合格にしない。GC2新規受付の公開パラメータ・発効境界は未採択。採択済み設計の公開有効化も別途判断する。

| RFC | 受付時の状態・保持事項 | 通常処理、復元後の照合と保留条件 | 判定 | 回帰 |
|---|---|---|---|---|
| 0018・0020 | 前身、網、genesis、profile、採択主体と原時刻 | audit_with_adoptionで独立原資料を照合。候補の自動採択と期限再設定を拒否 | 接続 | N02–03、N24、N62 |
| 0018 §5 | 停止DB、実行版、schema、設定、選択点 | Export::candidateで識別情報と目録を固定。v8〜10の管理情報をv11に移行し未対応形式の既存行を消さない | 接続 | N23、N36–39、N121–122 |
| 0018 §4 | 交渉済み行転送、旧形式、suffix | row_stream_v1で全体再検査。受信側資源不足はlocal保留。v3論理KV経路と区別 | 既存 | R34–35、R71 |
| 0018 §5 | 空DB、停止した既存世代、別のDBへの差替え | recovery_importで現行DBと前身を照合。正しいPENDINGだけ再開 | 接続 | N06–11、R44 |
| 0018 §5 | 部分取得、欠損、取得先変更、途中失効 | pages::restoreでハッシュ・順序・長さを照合。ローカルとHTTPSの取得失敗で保留 | 接続 | N25–27、N30–32、N35 |
| 0018 §§5–6 | 共有ページ、圧縮、世代と一時容量 | 展開後の上限を適用。hardlink成立分だけ再利用。予算不足で切替禁止 | 接続 | N10、N28–29、N33、N36、N61 |
| 0018 §5 | DB再open、途中移行、原子的な公開 | Import::reopened・commitで同じ所有者と再計算済みrootを要求。旧世代回収はVERIFIED照合後 | 接続 | N06–11、N34 |
| 0018 §9 | 選択点、仮想、配信用の各UTXO、MuHash | verify_utxosと配信用diffでDAA別の写像と実要素を再構成。短縮行は完全値まで最大7段。IBDで親・headerと全行照合 | 接続 | N40、N47、N49–51、N101–103 |
| 0018・0020 | EVM実行可能状態、PQ鍵世代、移行元 | gc2_executionで実データを照合。旧鍵を現行世代で読み替えない | 接続 | N04–05、R46–47 |
| 0011 | 承認本文、受理リンク、選択枝と未公開分 | gc2_certificates・gc2_ledgerのbatchと公開印を照合。同じtipの別世代も識別 | 接続 | N42、N48、R40、R56–59 |
| 0011・0004 | Ticket、Attempt、数値Work、重複と競合 | check_selected_gc2_credit_coverage_v1で旧・時刻付・最小Court確定の各契約から認証indexへの包含と逆引きを照合。別枝の認証を残す | 接続 | R60–66、R20、N84、R77–78 |
| 0011 | 実効順序、SecurityParent、認証・確認済みhead | gc2_ancestry_v1で受理履歴をたどり、過去Finalだけでは加算しない | 接続 | N53、R64、R67、N76–77 |
| 0011・0018 | 長い枝の分岐、undo/redo、欠落 | palw_historical_state_v1で共通点と各親を照合。原本がなければ保留 | 接続 | N55–58、R45、N78 |
| 0018 §§1–2・10 | GC2の物理履歴、配信点と再生下限 | gc2_retention_rootで元証跡を保護し配信用UTXOと分離。本文の可逆圧縮、受理リンク・集計値縮小、期限切れの共有資料回収。上限では保留 | 接続 | R36–38、N49–51、N82–83、N101–103、N111–112 |
| 0006・0018 | TB1登録、元同意、委員会交代 | check_selected_rounds_v1と選択receiptで枝・期限と世代を照合。新規選出は別担当 | 既存 | R01–03、R55、R68–70 |
| 0006・0012 | 独立回の支払、予約、未解放枠 | 通常undoとcold readで元のlotとreview枠に戻す | 既存 | R04–06 |
| 0018 §7 | 署名済み本文、曝露、再送 | 独立署名開始印・原本と受領を保存。DB初期化、再編、再取込から分離し、原本欠落と旧digestのみの再署名を保留 | 接続 | N38–39、R29、R48、R72–76、N113–120 |
| 0008・0010 | Job、Claim、元契約、Original同意 | Job索引と受付時資金を再生。旧契約へ新しい期限や署名条件を適用しない | 既存 | R07–08、R53 |
| 0008・0009 | G14、EXEC、Final、反証 | GC2 Courtの元入力と時刻を確認。別枝EXECと重複引落しを残さない | 接続 | N01、R09–12 |
| 0009・0012 | 公開資料要求、反証中の留保、Slash | validate_recoveriesとcheck_restored_reporter_payments_v1で元期限、旧複数担保、留保、Slash徴収、支払権、分割払い進捗・実体と重複を照合 | 接続 | R10–14、R23、R31、N104–110 |
| 0010 | 取得、共有本文、Original/EXEC、旧契約 | trace-cacheと保管庫で共有参照・取得予算を維持して取得先を切替。欠落だけ再取得し選択鍵と4rootを再照合 | 接続 | N15–22、N41、N44–46、N54、N68–69、N93–99 |
| 0010 | 供給者の世代、開示、ACKと精算 | 署名済みACKの原本とnetwork、bond、世代、残存本文を照合。別rootの回収・精算を保留 | 接続 | N12、R49–52、R54、N92、N96–100 |
| 0010・0018 §6 | 最終参照、期限、原子的な回収 | confirmed_prefixと保管庫でmark後に再検査。再編や追加参照で停止し同じ許可で再開 | 接続 | N43、N52、N59、N63、N70–72、R30–32、R39 |
| 0012・0017 | 担保、資源、未決債務 | check_restored_custody_v1で選択UTXO、物理lot、逆引き、用途別予約・留保と残高、再編後の解放と再拘束を照合 | 接続 | R04–06、R13、R23、R43、N104–110 |
| 0015 | 報酬拘束、成熟、解放と確定 | validate_maturity_cold_start_v1と受賞本文で確定・消費とundoを照合 | 接続 | N60、R14–16、R33、R41 |
| 0015 | UTXO決済、外部支出、frontier | 選択枝で実際に設置済みの承認だけ逆適用。外部処理前後に公開状態を再確認 | 接続 | N13–14、R15–16、R28 |
| 0015・0016 | MDC-24発行履歴、手数料、失効、旧債務 | 元発行ID・元DAA・実支払を再生し、新旧の請求対象を分離 | 既存 | R17–22、R42 |
| 0016・0018 | MOE3注文、FIFO約定、取消、POSITION | check_snapshotとmdc::pendingで終端を含むFIFO、丸め、委任、取消と置換、受領・釣銭・再編順を照合。旧契約は保存項目限定 | 接続 | R24–27、N14、N73、N85–91 |
| 0019 | 同期、保留、履歴と資料ページ | getPalwFenceScheduleからgc2-syncとgc2-materialsへ。RPC開始前はgc2-sync --startup-dirで独立採択記録に紐づく最終観測。生存・完了の根拠に使わない | 接続 | N15–22、N66–69、N79–81、N74–75 |
| 0020 | 同一枝のPruned/Archival照合、公開運用 | gc2-sync --compare-archivalで一致を要求。実測と独立監査は未実施、公開発効待ち | 接続 | N64–65、N73 |

RFC-0018 §3の提案、任意peerによる発効後の起点選択、未確定の移行値は有効化しない。[統合手順](t13-gc2-pruned-recovery.md)の各停止位置で、原契約・未決集合・各rootと会計差分をその会期のArchivalと照合する。

#### T13 復元追補36　RFC-0010・0019
[通常IBD](../../protocol/flows/src/ibd/flow.rs)の送信、待機、本文検査、範囲再照合付き取込を[インスタンス単位の集計](../../consensus/core/src/api/gc2_fetch.rs)からgc2-sync-v1と通常CLIへ接続。確認できなかった取得も計上。認証済み状態の判定には使わない。N74・N75を[索引](t13-gc2-regressions.md)に追加。実行未検証。RPC開始前の転送は引き続きログで確認。

<a id="rounds29"></a>
### 2026-12-27　RFC-0006・0012・0015・0019　独立Jobの待機、再開と入金の照合（rounds29）

[RFC-0015](../rfc/0015-dag-blocks-and-settlement.md)の低活動時の進行に対応。各入口の条件と[未実施の手順](../devnet/t13-market-rewards.md#independent-job-resume)を区別する。

| 経路 | 今回の実装と制限 |
|---|---|
| [署名済みの復元](../../misaka/apps/cli/src/paid_submission/registration_resume.rs)・[選択確認](../../misaka/apps/cli/src/paid_submission.rs) | 独立系列で別の署名済みJobが待つ場合、登録・EXEC・Originalの3段階で1巡6回まで選択状態を走査し、使い切れば20 ms後から再照会可能。署名済み原本、試行の二つの記録、同一先端への重複送信抑止を維持。RPCや推論の実時間上限は保証しない。 |
| [署名前の容量](../../misaka/apps/cli/src/paid_submission/follow_on_capacity.rs) | 独立v1、固定割当、現候補の正確なP2需要が揃うとき、未着手で受付不能な別Jobだけを保留。全件の診断、既存予約、署名中、同時適格な需要は維持。再開時に再検査する。 |
| [役務の支払元](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/job_preflight.rs) | 2組の手数料と担保を安定した選択台帳で照合。既存の予約と搬送費との入力重複を避ける。[常駐Jobの新規候補](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs)は保存前に限り、価格と搬送費の見積を合わせて追加1候補まで照会できる。署名前の再検査と既署名の拘束を維持する。 |
| [報酬資料](../../misaka/apps/cli/src/paid_submission/series_award_receipts.rs)・[入金](../../misaka/apps/cli/src/paid_submission/series_award_receipts/payments.rs) | 正しい選択ヘッダーのみのPruned応答は該当Claimとその共有出力の認定を保留し、独立分を照合。通信失敗、ヘッダー不一致、不正な本文はエラー。本文なしに報酬の再投資を認定しない。 |

同時適格な複数Jobが合計で上限を超える場合は一括保留が残る。全有償モデルの自然受賞、成熟とUTXO決済、再投資後の無人継続は未実証。発効条件と所有者の認可を変更しない。

#### T13 復元追補37　RFC-0011・0018
[通常の認証履歴読込](../../consensus/src/pipeline/virtual_processor/processor/gc2_score_history.rs)で同じ共有祖先の再走査を抑制。勝者の確認点に別候補の情報を使わず合計も再照合。起点、credit付与、比較順序、確認条件の変更なし。N76–77を追加。実行未検証、実メモリと読込回数の計測待ち。

#### T13 復元追補38　RFC-0011・0018 §7
[GC2再評価要求](../../consensus/src/pipeline/virtual_processor/processor/gc2_history_notifications.rs)を8か所から共通化。受信前の重複通知を1件に抑え、解決中の新規要求を次回に残す。永続化された本文・観測・ブロック単位の処理は集約しない。N78を追加、未実行。

<a id="rounds30"></a>
### 2026-12-27　RFC-0006・0014・0015・0019　落選後の容量と再投資明細（rounds30）

- [固定割当の落選記録](../../misaka/apps/cli/src/paid_submission/miner_series/selected_miss.rs)は登録原本、二つの試行記録、保存済みの結果、選択EXECとTicket条件を照合する。選択済み予約があるか、予約がなく空の受付が閉じた場合に限り、同じJobの新規需要を加えない。登録済みの資源は合意処理の計上を維持する。落選を受賞や全件成立に含めない。
- [同一親での合算](../../misaka/apps/cli/src/paid_submission/follow_on_capacity.rs)は候補BlueとDAAを揃え、見積の途中で候補が変われば再照会する。将来分の最小需要の期限も同じ候補に合わせる。真の容量超過なら[RFC-0014](../rfc/0014-exec-schedule-and-capacity.md)に従って署名を保留する。
- [常駐Jobの走査位置](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs/progress.rs)は直近2範囲で保存する。再起動後にテンプレートと範囲を再照合する。保存直前の中断では直前の走査を繰り返し得る。位置情報には署名・支出の効力を与えない。
- [役務収入の照合](../../misaka/apps/cli/src/paid_submission/series_award_receipts/payments.rs)は既知の配賦からも明細を照合し、共有出力の二重計上を防ぐ。確認済みの後続Job搬送費を `verifiedCarrierFeesSompi` で返し、支出を確認できない場合はnull。自動発注と採掘報酬の無人再投資は別判定。

[追加の試験手順](../devnet/t13-market-rewards.md#selected-miss-capacity)。回帰コード12件を追加。型検査・実行・公開網の再現は未確認。

<a id="t13-client-integration"></a>
### T13 クライアント統合　RFC-0016・0019 §§1、5、9–10

- [通常wRPC](../../rpc/wrpc/client/src/client.rs)はURLが同一の再接続を区別する。WASMの注文と役務収入は同一対象への新しい要求開始で古い応答を破棄。進行中の対象を最大128個とし、対話の識別子は外部へ渡さない。
- [注文差替](../../rpc/core/src/market_order.rs)はサーバの単一読取枠に合わせ、2件を直列で取得し新注文を再読込。両注文の公開世代・選択点・保護点が一致するまでcheckpointを更新しない。[POSITION資産](../../misaka/palw/sdk/src/moe3_position/holdings.rs)はnetworkを追加し、wallet・bondの残高と保護接頭辞、接続世代を再照合。
- 同じURLへの再接続・古い要求・128枠・中断を same_url_reconnect_cannot_revive_an_inflight_read_session と superseded_market_observations_never_reappear_after_cancellation に追加。実行未検証。GPT API review high、93396d2b8ad63712101f9ae579517e5f5aa3dc4502d7e7a2625ba3905e13ef86、入力221・出力1461（うち推論149）、完答。同じtipでの公開変更、旧応答・中断の照合を採用。

<a id="rounds31"></a>
### 2026-12-27　RFC-0006・0014・0019　委任交代と並行Claimの照合（rounds31）

- [委任V4候補](../rfc/0006-tb1-randomness-and-release.md#certified-lease-v4)の[委任処理](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/leases.rs)は現任と後継の資料収集・支払試行を別々に交互に進める。進行中の応答を元の委任と席に限定し、4席の収集完了後は再照会を省き、支払時に8署名を再検査する。再起動後は優先順を再計算する。
- [回の特定](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/round_route.rs)を受信、継続、完了処理で共用する。同じ通番の先頭だけを調べて後続Claimの正しい応答を捨てていた。委任、通番、用途別の位置、回ID、元の計画を照合し、一意な回だけを選ぶ。保留応答は元Claimと取込世代も照合する。検査済みの公開票を通信履歴の再取得前に保持し、秘密資料には元の鍵と権限を要求する。通信形式と原期限は維持する。
- [EXECの終了処理](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining/execution_turn.rs)は元委任の未処理Jobも候補に残す。選択点と取込世代を固定し、資料待ちや再送待ちの場合に最大2候補を読取専用で照合する。走査位置を選択枝に対応付け、先行署名・予約は行わない。
- [常駐RPC](../../rpc/service/src/resident_observation.rs)は既存Jobの受付時点をintakeAtAcceptanceとして現在の新規受付権限と分離する。[CLI](../../misaka/apps/cli/src/minimal_services/authority/certified.rs)は候補のBlue、世代、公開状態を照合する。後継の準備完了だけで新規受付を許可しない。
- [隔離試験の追加手順](../devnet/t13-market-rewards.md#resident-claim-routing)は未実施。V4は未発効。役務喪失、旧鍵や支払原資の不足、交代と再編が重なった場合の無人継続は未確認。

<a id="rounds32"></a>
### 2026-12-27　RFC-0014・0016・0019　EXECの予約、生成、正規取込み（rounds32）

- [最早の予定公開](../rfc/proposals/RFC-T13-Exec-Market-1s.ja.md#exec-reservation-lead)をCLIの引渡しとHolderの支払前に照合する。選択親に記録された制御枠と公開の認証時計を区別し、先行期間を満たせない予約を除く。旧契約の受理条件と発行上限は維持。
- [通常生成](../../kaspad/src/palw_round_producer.rs)は署名予約直前の一時欠測にも既存の再照会枠を適用。[正規取込み](../../consensus/src/pipeline/virtual_processor/processor/gc2_exec_annex/rotation.rs)は現在と直前の親の巡回位置を保持する。3親以上の往復や上位候補で毎回満杯になる場合の全件取込みは保証しない。
- [市場容量RPC](../../rpc/service/src/resident_observation/capacity.rs)にClaimと署名roundを指定できる。従来のCLIは旧キーのみ。新規キーのクライアント照合と[同一会期の実測](../devnet/t13-market-rewards.md#exec-reservation-lead)が残る。64枠の保護と発行条件、通常PALWによる最大8件の直接取込みは維持し、自然当選間の毎秒供給は未達。

#### T13 復元追補41　RFC-0018 §5・0019

[Factory](../../consensus/src/consensus/factory.rs)から[初期転送の最終観測](../../consensus/src/model/stores/gc2_bootstrap/recovery/progress.rs)と[CLI](../../misaka/apps/cli/src/palw_status.rs)を接続。ローカルのpinを要求し、未完了時の再確認先と資料取得件数を表示。起動前後を通じて公開済みという判定は通常のRPCだけで行う。[統合手順](t13-gc2-pruned-recovery.md)、[回帰](t13-gc2-regressions.md)を追加。通常の同期・資料・POSITION読取を既存の隔離profile許可リストにも接続。認証条件、公開設定、ネットワークごとの合意条件は変更なし。静的確認、実行未検証。

GPT API review high、b2a4d9123a9ae8c74dad66b494303208997b37092f9016dafc1b39bc53363453、入力171・出力5194（うち推論315）、完答。合成例から起動単位の識別、失敗時の未加算、出力失敗の分離、65536境界を採用。独立監査に含めない。

<a id="rounds33"></a>
### 2026-12-27　RFC-0006・0008・0014　無人採掘での個別待機（rounds33）

- [新規Job](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs)の常駐運転では、最大64枠の走査中に手数料入力2件の選択台帳と仮想台帳での一致を確認する。不一致の候補で最大2件の見積り枠を消費しない。署名前の4入力照合、既存の署名と拘束の再確認は維持する。
- [独立回](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/publication.rs)の公開待ちと[Original提出](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining/original_turn.rs)の読取待ちで、状態が安定し副作用が生じていないときだけ次候補を調べる。原期限と1件の開始制限は維持する。
- [常駐審査](../../kaspad/src/palw_tb1_holder/minimal_review_gateway.rs)は最大8件から対象Claimを1件選ぶ。[承認の集約](../../kaspad/src/palw_tb1_holder/successor_exchange/minimal_review.rs)では原資照会の一時待ちを当該案件に限定する。適用契約、選出席、完全再実行、承認条件は維持。[隔離会期の手順](../devnet/t13-market-rewards.md#resident-scan-isolation)は未実施。完全再実行開始後の待機時間、複数モデルの継続と報酬循環は未確認。

#### T13 復元追補42　RFC-0011・0018 §§1、6、10

[受理リンク](../../consensus/src/model/stores/gc2_ledger/compact.rs)は従来の固定828 Bを、ヘッダーの再照合と元の親openingによって152〜502 Bから復元。認証index、選択点、本文保持条件、合意形式は変えない。新規は実行結果のbatch、既存は[Prunedの定期処理](../../consensus/src/pipeline/pruning_processor/processor.rs)で最大256行走査・8行再検証と置換。再起動で新旧混在を許容し、再度初めから走査する。RPCとCLIの logicalBytesSavedThisInstance は既存行の論理差分。物理回収量は別途測る。本文、undo、本来の支払責任は圧縮率を理由に削除しない。新形式への切替後は旧readerへの直接降格不可。[回帰N82–83](t13-gc2-regressions.md)を追加、実測未検証。隔離profileでTRACE取得を通常の許可リストに接続、接続先の制限を維持。

GPT API review high、cb1144da27c6983ada2937cf4405bf00187c5f211f0db75bef59ac43e790643f、入力173・出力4237（うち推論256）、完答。世代再確認、旧readerへの降格防止、ヘッダー欠落の拒否、再走査の上限を採用。独立監査の代替には使わない。

<a id="rounds34"></a>
### 2026-12-27　RFC-0015・0016　役務収入と後続Jobの原資（rounds34）

- [入金の探索と履歴照合](../../consensus/core/src/palw_autonomous_income.rs)は、読取エラー時にも先端・取込世代・公開世代を照合する。世代が変われば再照会し、同じ世代の破損はエラーのまま返す。
- [原資の再照会](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/autonomy_policy/source_view.rs)で未予約の出力だけが一時的に消えた場合、[対応する見積り](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/income.rs)だけを外す。保存済みの未予約収入なら予算を維持し、次の探索機会を[再起動後にも引き継ぐ](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/income_scan.rs)。保存失敗時は選択を止める。役務収入限定の指定、予約済みの入力、成熟と署名の条件は維持。
- [釣銭](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/change.rs)は原本と両台帳での確認、祖先入力の消費、役務収入の履歴照合の順に調べる。[追加手順](../devnet/t13-market-rewards.md#income-second-read)は未実施。自然受賞後の決済、実際の再投資、後続Job受理は別判定。

#### T13 復元追補43　認証履歴、注文履歴と外部資料

[認証履歴の照合](../../consensus/src/pipeline/virtual_processor/processor/gc2_virtual_v1.rs)は復元世代の公開点検査と新しい選択枝の公開前に実行する。原契約の各受理記録で原本、Ticket由来の重み、証明書、WorkとAttemptの両方向を照合。再編前の独立認証を削除しない。再検査中の公開世代変更、履歴不足は保留。[注文監査](../../consensus/core/src/palw_state_v2/moe3_order/batch/checkpoint.rs)は未決注文・完了・取消を含む。旧版が保存していない取消時の所有者や金額、旧非burn約定の受領証は生成しない。[TRACEの取得](../../misaka/apps/cli/src/paid_submission/trace_cache.rs)は最大8取得先と合計予算を共有。供給ACKは再起動時も署名済み原本と資料を照合して許可のない再作成や別世代の解放を止める。N84–100、R77–78。実行・長期容量測定・公開運用は未検証。

APIはgpt-6.3-astra。次の数値は入力・出力・出力内推論。各完了、合成事例のみ、独立監査ではない。

- 認証 review high `57bce037759ab13305789493bd9828c7dbaeab07e1bcd89acf65dedfc9e19114` 140・1340・273。逆引きの値と余剰件数を別に検査し、件数を保った差替えを追加。
- 市場 review high `5c5f29d5dd24be28b7430bbbeefb211800cd43d3461bbdd7b709f62d5330c754` 267・2151・610。完了順位、取消ID重複、旧契約の保存範囲を採用。
- 供給 implement xhigh `878aaa9ee314c09e51063f2e8a1ec8956cc7e6a441de11222a457102be08e7a1` 225・19853・13584。同一inodeの排他、退役直前の再照合と保全検査を採用。

<a id="rounds35"></a>
### 2026-12-27　RFC-0014・0016　注文到着とEXECの署名・取込み（rounds35）

- [取引受付](../../mining/src/manager.rs)は後続の依存取引の検査前に、書込みロックを解放して候補更新を通知する。[通常生成](../../kaspad/src/palw_round_producer.rs)は公開順待ちの前と、両カウンタの永続化後の署名直前に元の公開世代を照合する。保存後の不一致は再署名しない。
- [同一署名注文](../../kaspad/src/palw_round_producer/realtime.rs)を裏付ける候補を別々に追い、片方失効時も元の期限を維持する。[混雑時の取込み](../../consensus/src/pipeline/virtual_processor/processor/gc2_exec_annex/rotation.rs)は最新16件の後、未検査順位を折返し分より先に調べる。正規順序、直接取込み上限、保護枠、署名権と発効条件を維持する。[実測手順](../devnet/t13-market-rewards.md#exec-quote-and-rotation)は未実施。生成権の連続供給と毎秒の正規取込みは未達。
- [復元担当への追加指示](t13-gc2-handoff-rounds35.md)に長い選択履歴の有限読取と原因の引継ぎを記録。報酬の直後の子を要求しても経路全体の読取上限に達し得る。履歴API側の修正と利用側の接続が残る。

#### T13 復元追補44　集計値、担保と支払の復元

[UTXO集計値の差分](../../consensus/src/model/stores/utxo_multisets/delta.rs)は準備済みGC2受理リンクのある新規書込みだけ。既存差分が20エントリ以内かつ2048 B以内で、同一方式の親から全バイトを再現できた場合に137 Bに短縮する。完全値は従来の4104または4105 Bで、最大7段、方式変更やimportは完全値。元ブロック・親・深さ・元差分・復元値のローカル検査と、独立採択済み世代の全量再読込時に行うheader照合を分ける。起点と子孫の保持が前提。削除境界を更新する際は依存元の再実体化が必要。旧readerへの直接降格は不可。物理削減量は未測定。

[担保監査](../../consensus/core/src/palw_state_v2/bmr1/qf1/accounting/restore.rs)は登録UTXO、元原資と各lot、TB1・QF1・GC2各予約、廃止審査の留保と支払義務を照合。現行の支払markerは発効後に限る。個別の確定証跡を持たない旧契約は徴収合計と現存する受取行を検査し、支払先や完了を推定しない。N101–109、実行未検証。

API review、gpt-6.3-astra high、合成事例、完了。入力・出力・出力内推論を記録。

- 集計値 `2d32b28d181d1625289f19db37b6eb26f1f097a1a3fbe95803defa28be5ad3bb` 207・1260・214。保持起点、深さ、同一batch、再開時の全短縮行とヘッダー照合を採用。
- 原資 `1d1377a5468b21ef9ea974ae4eab092defaa30b7f56b1e7b6a47b925371640e2` 134・3297・655。双方向索引、原資ID、実徴収額と受取権を採用。旧版の複数担保徴収を維持。

<a id="rounds36"></a>
### 2026-12-27　RFC-0015・0016・0018・0019　役務報酬の支払待ちと再開（rounds36）

- [通常Consensus](../../consensus/src/consensus/mod.rs)と[日程・会計状態の照会](../../consensus/src/pipeline/virtual_processor/processor/palw_schedule_history_v2.rs)で既存のGC2受理済み経路を利用し、指定親の直後の子を取得する。親と子、契約、指定先端を照合する。発効前の状態と境界は元の履歴読取を維持する。
- [支払の探索](../../consensus/core/src/palw_autonomous_income/drain.rs)は確認済みの未払い位置を[同一Consensus内で最大128件](../../consensus/core/src/palw_autonomous_income/drain/progress.rs)保持する。再開時に元の配賦、選択枝、待ち行列と金額を再確認する。支払直後に同じ鍵が使われても元の支払対象を飛ばさない。退避・再起動時は原点から再照会する。
- [入金の受理確認](../../consensus/core/src/palw_autonomous_income/credit.rs)と[再投資の観測](../../rpc/service/src/resident_observation/reuse.rs)も直後の子を照会する。支出許可、成熟、再利用条件、外部形式は維持。[状態再構成側の残件](t13-gc2-handoff-rounds35.md)と[実測手順](../devnet/t13-market-rewards.md#service-payment-path)を更新。長い履歴での決済・再投資は未実証。

#### T13 復元追補45　本文、署名・受領原本と復元の照合

保存・復元30件の内訳は今回の接続25件、既存実装の照合5件。これはコードの対応状況であり、実動合格・公開判断を含まない。[回帰一覧](t13-gc2-regressions.md)のN110は旧受賞者の移行、N111–112は本文、N113–120は署名保全。いずれも実行前。

[本文保存](../../consensus/src/model/stores/block_transactions/cold.rs)はGC2 Prunedの通常書込みと既存受理履歴の定期変換で、512 B〜256 KiBかつ128 B以上削減できる行だけを圧縮。原文、取引ID、EXEC、旧料金と再生予算を元のbytesで扱う。起点以降の認証に必要な完全な情報は保持する。ブロック本文を削除してcheckpointだけに依存する方式は有効化しない。未決と認証に必要な履歴は増え得る。物理容量上限に達した場合は新規書込みを保留する。既存世代の変換量はretention.retainedBodyStorageで取得。論理差分とSSTの実測値を区別する。完全なデータがあっても旧readerへの直接降格は不可。

[独立原本](../../misaka/palw/remote/src/tb1_exposure/signed_original.rs)は旧票、MAD2、P2、最小審査、FastCycle、GC2 freeze・VSS・曝露、復旧承認、Readyと公開shareの署名開始・発行を区別。旧原本を検証して取り込む。中断位置が不明、片系のみ、旧digestのみでは再署名しない。[保管先](../../kaspad/src/gc2_bootstrap/custody.rs)は初期化・再同期・切替・一時領域と分離。保管先全体とバックアップを同時に巻き戻した場合はローカル記録だけでは検知不能。独立保全の確認なしに復旧署名へ進まない。MODEL_RULE_UPDATE専用の未採択票は追加しない。

API review、gpt-6.3-astra high、合成例、完了。入力・出力・出力内推論を記録。

- 本文 `2a8d499814cfdbacbe09583db70a71bd6524b2bf06ac65107a965f0010c2b7d5` 161・2007・145。単一pruning worker、epoch保護、サイズ上限、余剰バイト拒否と原本の計量を採用。
- 署名 `16e9dd893d8a52a6e7e88d787f107e6d291be4e522c45a939a57a6cbf40bd534` 200・4960・677。開始の排他作成と同期、原本照合、旧片系保留を採用。

<a id="rounds37"></a>
### 2026-12-27　RFC-0006・0014・0018　交代時の委任交換と未受付Job（rounds37）

- [委任記録](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/leases/records.rs)は同意と送信試行の保存名を短縮。旧名と新名を照合し、原本や回数の食違いで保留する。[V4委任交換](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/leases/certified.rs)は完了済みの巡回と署名不足の提出で不要な履歴読取を避ける。提出時に元の各署名と委任を照合する。
- [Jobの通常受付](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs)は独立回の共同Ready受理DAAを事前照合。署名済み未受付のV3を再送する前に現任の割当・世代・鍵順を照合する。受理済みJob、合意条件、発効設定は変更しない。[追加手順](../devnet/t13-market-rewards.md#lease-peer-records)は未実行。
- 復元追補45の接続25件・既存照合5件は全行実行前。履歴の再開、本文展開の資源不足、DB版移行を[復元担当の追加指示](t13-gc2-handoff-rounds35.md#review45)に記録。

#### T13 復元追補46　書込み版の保護と旧世代の再開

[通常起動](../../kaspad/src/daemon.rs)と[Factory](../../consensus/src/consensus/factory.rs)の管理DBをv11へ更新。新たに書き得る短縮リンク、UTXO集計差分、圧縮本文を旧バイナリが開かないよう、全網・全モードで書込み開始前に管理情報を同期する。v8、v9、v10の既存DBでは管理版のみ更新し、現用・staging・保留中の移行記録と原本を保持。以前の版に戻す際は更新前の停止済みバックアップが必要。目録は完全行のみの従来v10と、対応形式を明示したv11を受理対象にする。版だけで採択しない。独立採択した原目録、実行版、実DB、checkpoint・root・目録の全件照合を維持。N121–122は未実行。

#### クライアント統合のAPI利用記録追記

既報分と区別して各依頼を一度だけ掲載。合成事例、gpt-6.3-astra、すべて完了。implementはxhigh、それ以外はhigh。数値は入力・出力・出力に含まれる推論。回答は観測・回帰設計の参考で、実行結果や監査の合格判定ではない。

| 担当と工程 | 入力のSHA256 | 使用量 | 採用箇所・判断 |
|---|---|---|---|
| WASM tests | cefaabd503d4890c2952f7a0aaac540599d6e139497c197de2a966e275f42d8c | 163・10748・2703 | 工程別の未観測と再接続を区別 |
| Studio tests | 056743c70b97fa652e391dbbde40ecce3827c64295e8341003cca198964879b0 | 173・4589・1951 | 同一性比較と遅延応答の破棄 |
| Studio review | f3fd1d60255d558f6b6d7d3a1353777f22c76451807873626be1a26c53603046 | 261・6944・330 | 切断、受理点、配分と支払の重複防止 |
| CLI review | 1517956bf00342dec6f07eba63e85cf6d153572eb386c097b918a1ec7aadd9dd | 224・1156・112 | 選択枝再読込、受理と決済の区別 |
| CLI implement | 4b957faa1b92767c72f5f75d5589ad16a9940e92f52598d226fbe888d64217d3 | 233・15567・12545 | 検証済みカーソルをプロセス内で継続、重複受理案は不採用 |
| Wallet review | 378e65b686b5e3d3696f1f93d7d15f632eae1eb9079fa355c4c049f611053510 | 134・2902・170 | 署名原本、入力競合保護 |
| Studio同期 tests | 9a722b1e0baf2190559d0043fe538b79a7b07367e96dee5f7751318c377a6615 | 201・9860・3369 | 遅延応答、空ページ、未知とゼロの区別 |
| CLI履歴 tests | e84fa3274fcaf7b60fda86dcfbd722dfbbf3ab934edc2dbe852253b521f2806b | 220・4486・2129 | ページ境界、巻戻し、欠落、重複、取込変更と上限 |
| Wallet再開 tests | 7d3f20847410e4c200fc59c06ba8dddf73651b2de93cad6adc0fe0e0ace9112d | 131・5732・2246 | 受理ブロック差替え、送信権競合、不完全履歴、中断 |

### 2026-12-27　クライアント clients43　RFC-0001・0015・0016・0019

[操作対応表と検証引継ぎ](t13-client-operations.md) に両作業版、署名・送信・選択受理・用途確認、容量3形式とPOSITION、役務・報酬・後続Job、認可とモデル表示を記録。C01〜C07、D01〜D04、D07、D09〜D11 はソース差分あり、未実測。旧応答で得られない移転効果、復旧・移行、外部履行等は保留。APIは今回の7件を対応表で一度だけ集計。公開条件と合意処理の変更なし。

<a id="rounds38"></a>
### 2026-12-27　RFC-0006・0008・0014　委員会交代と受理済みJob（rounds38）

[常駐読取](../../consensus/core/src/palw_fast_worker_v1/resident_read.rs)を[巡回・受信](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle.rs)と[通信再開](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/continuation.rs)に接続。受信・再開は元の委任、周期、用途、round IDで選択された1組だけを対象とし、同一委任の別Claimの本文を展開しない。巡回は有効な複数回を読み、準備用パケットは必要な期間に限定する。公開に必要な適格dealerと凍結・公開記録、8 MiB上限、通常の完全照会は維持する。

[EXEC候補](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining/execution_turn.rs)を手数料予約前に元の凍結Jobと比較する。別のOriginalや[審査候補](../../kaspad/src/palw_tb1_holder/successor_exchange/minimal_review.rs)への巡回は一時待ちと世代変更を区別する。[引継ぎ手順](../devnet/t13-market-rewards.md#resident-original-continuation)は未実行。長い履歴の再開と資源不足の分類について[復元担当のGoal](t13-gc2-integration-goal.md)を追補46に合わせた。

<a id="rounds39"></a>
### 2026-12-27　RFC-0014・0016　EXEC生成期限と注文の復帰（rounds39）

[生成担当](../../kaspad/src/palw_round_producer/realtime.rs)は未署名の空に限り、同じ親・候補DAAで公開世代または合意インスタンスが変わった場合も、既存の回数・期限内で割当を再確認する。[ログ照合](../../scripts/ops/t13_exec_dispatch.py)に変更前後の観測を追加。公開の発効条件、制御枠、署名予約は変更しない。

[受理履歴](../../mining/src/manager/selected_acceptance.rs)で再編時に受理記録だけに残る親と取消の依存を追う。履歴照合・再投入と[外部POSITIONの選別](../../consensus/src/pipeline/virtual_processor/processor/template/market_window.rs)に生成期限を渡し、更新途中の打切りを避ける。[旧市場の巡回](../../mining/src/mempool/model/palw_carriers.rs)では新着が続いても古い取引を再訪する。[追加手順](../devnet/t13-market-rewards.md#exec-publication-retry)は未実行。生成期限は個別のI/Oを強制中断しない。毎秒生成や決済遅延は未実測。

<a id="rounds40"></a>
### 2026-12-27　RFC-0006・0014〜0016　独立回と役務入金の履歴再開（rounds40）

- [独立EXEC](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining/execution_turn.rs)は未凍結・処理済み回を2件の候補照会から外し、候補DAAで元のJob集合の審査窓とモデル認可を再照合する。[搬送費の見積り](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/job_preflight.rs)後に出力が利用できなくなった場合、同じ公開状態で新規・未予約の試行だけが次候補へ進む。
- [履歴の継続判定](../../consensus/src/pipeline/virtual_processor/processor/gc2_certificate_relay_v1.rs)を[通常Consensus](../../consensus/src/consensus/mod.rs)から[資金選択](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/income.rs)へ接続。型付きの経路・状態再生の継続に限り、新規探索と保存済み出力を別々に通常巡回と交互に処理する。[巡回位置](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/income_scan.rs)は従来の16 KiB内で、再開情報があるときだけv2を保存する。各対象への優先再照会は最大64回。その後は巡回境界で次候補へ譲る。署名済みの許可、元の受理、成熟、選択・仮想UTXOの照合を毎回維持する。
- [支払待ち履歴](../../consensus/core/src/palw_autonomous_income/drain/progress.rs)は128件を維持し、進んだ未完了の位置を新規登録の最大1,024回分まで保護する。64ビット環境の行データ見積りは50 KiBから51 KiB。停止した位置の再読だけで保護を延長しない。
- [実行担当への引継ぎ](../devnet/t13-market-rewards.md#income-walk-turns)。合意規則、発効条件、署名権限の変更なし。履歴の4枠は他の呼出元と共有する。長時間の競合や読取位置の追い出しが続く環境の完了時間、全モデルでの無人継続は未実測。

<a id="rounds41"></a>
### 2026-12-27　RFC-0008・0011・0014・0015　新規Jobの予算不足と再投資後の観測

- [新規Job](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs)は[元の署名操作](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/authority.rs)と同じメッセージ長・署名3件を使い、[5項目の残枠](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs/budget.rs)を支払見積もりと仮原本作成の前に照合する。未署名の不足時だけ当該候補を保留し、最初の不足項目、差額、予約済み件数、再開条件を記録。既存予約は解放しない。復元時の超過・登録済みの不明な署名操作は引き続きエラーとする。
- [釣銭の復元](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/change.rs)は実在する連番と親予約を照合する。同一支払いの入力間で台帳rootのみ共有し、各入力の確認を維持する。[再投資支出の観測](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/income.rs)は通常の巡回を確保し、型付きの継続に限り2件目の枠で優先再照会する。[巡回位置](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/income_scan.rs)は支出の継続情報がある場合のみv3を使い、v1・v2も読む。64回の優先枠で長い履歴の完了を保証しない。
- [Final](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining.rs)は末尾の空ページに継続位置がない場合だけ先頭に戻る。[資料供給](../../kaspad/src/palw_tb1_holder/successor_exchange/resident_mining/supply.rs)は末尾で余った枠を重複しない先頭側の候補に使う。[実行担当への手順](../devnet/t13-market-rewards.md#resident-job-budget)は未実施。発効条件・署名権限の変更なし。

### clients50

2026-12-27。RFC-0001・0015・0016・0019。対象 LLMarket 56909e71ef、Studio a79f6e5e6c と作業差分。[通常操作表](t13-client-operations.md)と[支払・移転の再読込](t13-client-receipts.md)。CLI・SDK の単独移転効果と P2 受領記録、Wallet・WASM・外部 RPC の保護点再確認、Studio の認可・送金照会、署名原本の条件付き復旧を追加。受取出力の生存、保護済み支払、サービス側の認証済み履行を別判定。旧 P2 の予約移行、端末間の排他、外部業者、複数操作の帰属と認可復旧には残件あり。全46項目は未実行。実装全体の完了、実測合格、公開発効は保留。

<a id="rounds42"></a>
### 2026-12-27　RFC-0006・0014・0016・0018・0019　EXECと注文の依存関係

- [重複保留](../../kaspad/src/palw_round_producer/realtime.rs)では支払入力に加え、同じ網・市場・第一支払者の直前nonceをたどる。連続市場の取消は新規指値より前に処理されるので後者を根拠にしない。先行候補が複数ある場合は元順序で通常の検査へ戻す。[読取用の情報](../../consensus/core/src/palw_state_v2/moe3_order/provisional.rs)は署名権・口座残高の根拠に使わない。
- [補充で残った注文](../../mining/src/manager/exec_refill.rs)が前段で実際に保留した指値に依存するとき、[生成担当](../../mining/src/manager.rs)は通常の試行上限・同じ締切内で最大1回、早期除外を外して再選択する。最終的な重複照合は維持する。取引の再選出や同一秒への収録を保証しない。
- [SCHEDULE凍結票](../../kaspad/src/palw_tb1_holder/successor_exchange/schedule/votes.rs)は定足数成立前の他席の票を保存し、現在の名簿で再確認。成立済み原本を優先。[再編時の注文再投入](../../mining/src/manager/selected_acceptance.rs)は検証とpool書込前に世代を再照合。[市場履歴](../../consensus/src/pipeline/virtual_processor/processor/template/market_window.rs)は公開世代が変われば中止し、外部V2の新規ロック容量と予約の確認を既存の払出と分離する。
- [試験手順](../devnet/t13-market-rewards.md#exec-nonce-refill)を追加した。署名、資金、生成権、発効条件、合意の受理順は維持。実測は未実施。

### 2026-12-27　RFC-0006・0014　現任と後継の委任同意を収集する通信枠

[委任V4候補](../rfc/0006-tb1-randomness-and-release.md#certified-lease-v4)の[同意交換](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/leases/exchange.rs)で、自席0からの送信枠を既存の3枠で共有する。[割当処理](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/leases/lanes.rs)は同一取込世代で直前と今回の異なる委任を交互に巡回する際、同一委任が2枠使っていれば新規接続を保留する。切替前から3枠使用中のときは既存の通信を打ち切らず、空き次第ほかの委任も使える。相手の巡回位置は直近2委任まで保持する。任期ごとの専用物理枠を増設しない。

接続、送信途中、応答取得までの占有を確認する。異なる相手が同じ席番号を持つ場合は別の空き枠を使用する。同じ委任と席、または同じIPとポートへの重複要求は開始しない。IPv4射影アドレスは同じIPとして扱う。取込世代、委任、接続先、元の選択親、原本、署名、試行予算は従来の契約で再照合する。送信記録、署名対象、応答の照合には元の席番号だけを使用する。ローカル枠の割当は公開発効や期限、合意条件を変更しない。

実証担当は現任の1席が応答を待つ間に後継の同じ番号の別席が進むこと、同じ相手への二重送信がないこと、再編・取込世代変更・再起動後に試行上限が戻らないことを確認する。送信試行を開始できても期限内の同意、収録、後継の発効は別判定。

### 2026-12-27　RFC-0006・0014　現任・後継の異なる証明起点の履歴待ち

[委任候補の選択](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/leases/native.rs)から[起点照合](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/leases/origins.rs)へ接続。選択状態で認証されたV4の異なる2割当を同じDAAで巡回するとき、先端とは異なる起点の祖先照合または履歴を開く処理が訪問開始前にWouldBlockを返した場合、選択先端・取込世代・仮想候補世代とBlue/DAAを再照合する。一致時にもう一方を同じ巡回で照合できる。対象は同意の収集と送信準備。採用は最大1件。どちらも選べないときは最初の待ちを返し、未処理の通信を候補なしとして破棄しない。

名指しの返信、旧版、単独候補、先端自身の読取、履歴の訪問開始後と署名記録の異常は迂回しない。後の候補の異常を先の待ちで隠さない。委任を決定する証明、原期限、所有者と役務鍵、署名と送信の上限、合意と発効条件を維持する。実証担当は現任・後継を入れ替えて各起点の欠落と復帰、読取中の再編・同期切替、両方の待ちと再開時の通信・署名試行数を確認する。

### 2026-12-27　RFC-0015・0019　役務収入の支出確認と釣銭の復元

[支出の観測](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/income.rs)では同一巡回で最大2件を扱う。[元入力・釣銭の照合](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/income_coins.rs)の4照会に限り、一時待ちの前後で先端、取込世代、公開世代、同期状態を再確認できれば独立した次の支出を照合できる。未確認の支出は残し、この待ちには履歴の優先枠を与えない。両台帳で元入力が消費済み、同じ釣銭が現存し署名済み取引の支払先と金額が一致してから従来の原資・履歴照合に進む。

[署名記録](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/action_journal.rs)の読取を[釣銭の復元](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/change.rs)と再投資の観測で共有する。予約だけの段階と片方だけが残った署名記録を区別し、署名開始記録との対応、原本の検査値・符号化・取引IDを照合。初回の釣銭観測は版、認可、元支払いへの対応を検査し、再編後も上書きしない。保存記録のI/O待ちを個別UTXO待ちとして扱わない。署名と再送条件・支出認可・合意の発効条件は維持する。[実証の引継ぎ](../devnet/t13-market-rewards.md#income-observation-recovery)。

### 2026-12-28　RFC-0014　リアルタイムEXECの時計保留

4c36e442cd。T13の明示設定で、[生成側の時計照合](../../kaspad/src/palw_round_producer/realtime/clock.rs)と[合意側の座標計算](../../consensus/src/consensus/exec_carrier.rs)が同じ exec_round_slot を使う。予定表と選択親の時計で対象外と判定できる枠は許可履歴を開かず保留する。合意インスタンス、親、候補DAA、公開世代が一致するときだけ直近の時計値を再利用する。期限と同期状態は毎回照合し、対象になり得る枠では従来の生成権確認を必ず行う。時計取得不能時は既存の読取待ちに戻す。

[観測と再開条件](../devnet/t13-market-rewards.md#exec-clock-hold)。保護枠、選択時計が進まない区間、権利や収録容量の不足は引き続き供給を制約する。毎秒の連続生成は未達。公開発効条件、生成権、署名、合意時計は変更していない。

### 2026-12-28　RFC-0014・0016　注文の再選択、予約と売り手支払い

- ec483c16a9　[注文の連番と期](../../consensus/core/src/palw_state_v2/moe3_order/provisional.rs)を[EXEC補充](../../mining/src/manager/exec_refill.rs)と[最終候補](../../kaspad/src/palw_round_producer/realtime.rs)で共用。注文の期が一致しない連番で再選択しない。期を持たないPOSITION、UTXOの入力関係、連続板での取消優先を維持する。
- 99522d60ea　[予約の変更](../../consensus/core/src/palw_state_v2/moe3_order/batch/reservations.rs)を注文ごとに4行と買い手用1行で検査し、成功時だけまとめて反映する。連続板では同じ期限走査中の検査済み時計を市場単位で共有する。旧契約、個別の期限、巻戻し順を維持する。性能は未実測。
- 9b33d01652　[売り手支払](../../consensus/core/src/palw_state_v2/moe3_order/batch/seller.rs)をCourt市場v3・v4の清算記録と連続板の約定に結合。CLIの一括注文照会は選択したCourt・P2と注文板を照合し、新方式だけ sellerPayoutScheme に market-seller-v1 を返す。単独の旧市場には変更を遡及しない。同じDAAで旧キーが重なる条件は旧版で引き続き区別できない。公開発効・実支払・既存網での被害有無は未確認。[検証担当への引継ぎ](../devnet/t13-market-rewards.md#seller-payment-tail)。

### 2026-12-28　Codex③　clients52

[前回の全20組](t13-client-completion.md)に[今回の接続先と回帰](t13-client-continuation.md)を追補。RFC-0015・0016・0019 は同じ受理群の署名原本と上場取消、連続板の自己対当防止の明細をSDK・Wallet・WASM・CLI・Studioで照合。0001・0012・0019 は加入時の原予約と再読時の改訂番号を検査。0004〜0011・0015・0018・0019 は採掘・役務の接続世代と同期保留を反映。0020の発効条件は不変。独立復旧と一般移行、認証済みの途中行、外部履行、公開運転と実測には残件あり。

### 2026-12-28　TB1の独立受付、報酬追跡、注文時点の約定

- RFC-0006・0014、1dd0d5b8f5。[保持中のJob](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs)の事前検査で待ちが生じた場合に限り、常駐方式で[過去の入力の有無](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs/ancestry.rs)を再確認する。選択先・取込世代・候補が変わらず、対象の状態を受け取る前に読取待ちとなった場合だけ、その原本を保留して独立候補へ進む。原本・期限・予約と通常の受理検査を維持する。実証では署名前後それぞれで欠落と復帰、照会途中の再編、成功時の追加照会がないことを確認する。
- RFC-0010・0015、48ef4654a2。[有限の採掘系列](../../misaka/apps/cli/src/paid_submission/miner_series.rs)は採掘成功後、PANEL資料の配送中にも指定報酬の追跡を開始する。並行時は全配送の成功後に選択枝を再確認する。配送タスクの異常終了時も別Jobの配送を続け、失敗を返す。実証では配送先の遅延・異常、再編時の追跡と終了結果を確認する。全モデルの報酬再投資と次Jobの無人受理は別判定。
- RFC-0016・0019、a4a9638720。[連続板の注文照会](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue/view.rs)は双方の約定索引と累計が一致する完全な明細で executionSplit を返す。発注時の約定と板に残った後の約定、当初の拘束、自己対当防止の未約定数量を区別する。売手の手取りは累積手数料の差を維持。[RPCで明細を省略](../../rpc/service/src/resident_observation/order.rs)するときは内訳も省く。実証では同一ブロックの追加約定、失効、手数料の端数、欠番、64件超の応答、再編を照合する。途中の口座残高や支払完了はこの内訳から推測しない。[クライアント側の残件](t13-client-continuation.md)も参照。

3件とも回帰定義を追加し、構文と差分のみ確認。合意規則と公開設定の変更なし。毎秒EXECの継続供給、複数操作の途中の口座増減の帰属、Mainnet起動設定との最終統合は引き続き確認が必要。

### 2026-12-28　RFC-0006・0014・0016　EXEC割当の照合と供給待ちの分離

- 8ce705040e。[リアルタイム生成](../../kaspad/src/palw_round_producer.rs)の初回と署名前に、[割当を導く実際の状態](../../consensus/src/pipeline/virtual_processor/processor/palw.rs)で親・候補DAAを照合。公開世代が変わった未署名候補は破棄する。[再収録保留](../../kaspad/src/palw_round_producer/realtime.rs)は同じ合意インスタンス・親・候補DAAで候補が有効な場合だけ維持。読取異常では保留を部分的に解除しない。
- 43bde05bb0。[SCHEDULEの接続順](../../kaspad/src/palw_tb1_holder/successor_exchange/schedule/turns.rs)で未完了の資料交換と不足票取得を優先し、取得済みの応答も相手ごとに再確認する。
- 29d37f1fa3。[注文の再補充](../../mining/src/manager/exec_refill.rs)で必要な親をたどり、無関係な重複の抑制を維持。部分復帰と全面復帰は通常の選択上限と同一の締切を共有する。従来の「再選択最大1回」の記述をこの実装で更新する。
- d6c5d77b93。[複数Jobの事前検査](../../misaka/apps/cli/src/paid_submission/follow_on_capacity.rs)で期限切れの未署名原本に対する将来需要を再照合。配置探索が上限に達した場合は独立して扱える集合に限り再審査する。既存予約、元の期限、署名開始後の扱いを維持する。

[検証担当への引継ぎ](../devnet/t13-market-rewards.md#exec-producer-51)。保護枠、時計、生成権、履歴上の消費、公開条件は変更していない。連続する全ての秒にEXECが供給される保証はなく、現行の64枠周期で最長63秒。実測・型検査は未実施。

### 2026-12-28　Codex③　clients53

[全20組への追補と回帰](t13-client-recovery.md)。RFC-0015・0016・0019の取引順と受理子の交代、0001・0012・0015・0019のWallet送信境界、0004〜0011・0015・0016・0018・0019の役務報酬と後続Jobを接続。独立復旧・一般移行、途中状態の供給、外部履行は依存あり。0020の公開条件は変更せず、実測未実施。

### 2026-12-28　RFC-0006・0014・0015・0016・0019　独立Jobと役務収入

- 2f2ac5b648。[署名済みJobの選択](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs.rs)で搬送予約を通常の支払キーから読んで、使用中・欠落・不一致が確かめられた入力を保留する。読取失敗は当該巡回に返す。予約も署名も置換しない。
- 4a04efd493。[役務収入の探索](../../kaspad/src/palw_tb1_holder/successor_exchange/funding/income.rs)は送信候補のない巡回で先頭1件の原資を調べる。再起動後や本見積時は先読みを支出権限に使わない。
- 9c19a81937。[報酬の照会](../../misaka/apps/cli/src/paid_submission/series_award_receipts/payments.rs)は受賞の選択枝を再確認した後で支払世代を照合する。Studio 3ad92fc まで統合。共同出力の識別情報が欠けた場合は金額を採用しない。

[引継ぎと受入条件](../devnet/t13-market-rewards.md#retained-job-52)。今回の3件に回帰定義7件を追加。型検査と実行は未実施。RFC-0001 §11.5.1の独立復旧には、公開Account・EVMでの申請・取消・確定と費用処理、再編時の復元が残る。通常登録に適用される既存の凍結検査は独立復旧の成立を示さない。§11.6の隔離用契約を公開設定に流用しない。

### 2026-12-28　統合53　任期交代・毎秒EXEC・市場とMainnet起動

- RFC-0006。5a5dcfe679 は選択履歴の一時的な取得待ちで直前の探索位置を保つ。同じ起点と祖先を確認し、過去の該当行も再読する。現任と旧任期の中継は一時待ちの用途だけを外し、世代変化・破損時には結果を使わない。3df6a4319a は独立回で欠落した通信公開鍵の照会開始席を交代する。
- RFC-0014。b645f76330 はEXECの最終照会時に確認できた親・DAA・世代の変化を未予約時の再照会へ渡す。7c70b66379 で[起動・発効処理](t13-mainnet-startup-handoff.md)の共通判定に接続。承認済みGenesis実値、発効審査、毎秒供給の実測は別判定。
- RFC-0015・0016・0019。b82ba18f96 で既存買いの途中約定を前後の選択状態から検査。売りと移転の順序を裏付ける資料がない場合や照合上限を超える場合、個別の増減を推定しない。クライアントは本体 c7ec5ada91、Studio 3daf0d6 まで統合。
- [Codex②の次の担当](t13-codex2-mining-goal.md)は全モデルの無人採掘と報酬循環。①はTB1・独立乱数・毎秒EXEC・市場と最終統合を継続する。実行担当は同一候補の[46項目](../devnet/verification-46.md)で任期交代時の複数席欠落、64件ごとの履歴読取中断、予約前後の世代変更、既存買いへの売りと移転の順序逆転を含める。

### 2026-12-28　Codex③　clients54

[全20組への追補](t13-client-publication.md)。RFC-0007・0015・0016・0019のモデル表示・口座・受理履歴を選択世代と結合。0001・0012・0015・0019の複数ホーム排他と外部履行再照会を更新。独立復旧・一般移行、途中状態、認証済み提供者には残件あり。0020の発効条件は不変。実測未実施。

### 2026-12-28　統合54　TB1の再試行・市場の提出順と失効

- RFC-0006。ef646340d6 は通信鍵の照会開始前の保留と実接続を区別し、完了した照会の即時再登録を抑制する。974e1ae1f1 は分割JOINの交換資料が欠けた時に保管済みの受理控えと証明を再照合する。
- RFC-0014・0016。bad2abe848 はEXEC補充時に署名済みの注文順と本文をまたぐUTXO依存順を照合する。b869c9c5a9 は連続板の署名前見積に他市場を含む失効を反映。95eb76a124 は通常版でHeartbeatの有無にかかわらず市場有効時のPALWとEXECの最終提出を直列化する。推論・資料保管は提出待ちの外で行う。
- 854591eeab と Studio 91582c1 までの[クライアント変更](t13-client-publication.md)を統合。[検証担当への引継ぎ](../devnet/t13-market-rewards.md#market-54)は未実施。制御枠の割当、公開発効条件は変更していない。独立回の継続供給と無人再投資、毎秒の供給実績は別途判定する。

### 2026-12-28　Codex③　clients55

[全20組への追補](t13-client-mixed.md)。RFC-0015・0016・0019の混在移転、0001・0012・0019のFalcon原本・凍結、0004〜0011・0015・0016・0018・0019の役務・受賞・後続JobとStudio起動を更新。適用順が定まらない明細、独立復旧・一般旧資産と外部履行の依存を継続。0020の公開条件は維持。実測未実施。

### 2026-12-28　統合55　独立回・取引の重複・報酬とPOSITIONの表示

- RFC-0006。da721eec04 は接続成功後、同一先端・取込世代での送信前の読取待ちを、元の接続開始から2秒の範囲で保留する。4席の発信枠を相手ごとに占有し、既存の8対話と巡回。再開時に委任・席・宛先・Claim・段階・保存票を再照合する。d65f6863a0 は認証時点BがV4発効前の旧任期を、同じ割当・世代の予約がない場合に限って見送り、後継のBを個別に検査する。公開設定に変更なし。
- RFC-0014。f830ae2680 は一時的に世代を取得できない場合にも直近のEXEC提出記録を保つ。復帰時に親、DAA、合意インスタンス、元の期限と搬送状態を確認する。履歴だけで正規受理を認定しない。
- RFC-0016・0019。e523b4c93d は注文、予約索引、POSITIONの残高と市場の保有量を照合。c96c9ed330 は[クライアント変更](t13-client-mixed.md)を統合。CLIとRPCは同じ受理本文の出現ごとに1回だけ位置を記録する。既存買いへの約定、別口座の移転と委任をそれぞれ元の位置・連番と照合し、金額を確定できた場合に限り表示上の未確定フラグを外す。複数の解釈が残る場合は個別額を保留する。
- RFC-0007・0008・0015・0016・0018。②の 3984d7b612 までを 551c137f74、a5a04a7ade、ca7347336f で統合。通常の新規JobでGenesis・BFT採択と停止を照合し、同一プロセス内の入力一括予約、報酬拘束中の復元、役務配分、実支出と元のJobの再照合を追加した。支払を表示する前に、受賞の選択履歴、取込世代、支払の公開世代と先端を確認する。支払の観測が安定しない場合は受賞を再確認し、支払と再投資の確認を保留する。
- [実証引継ぎ](../devnet/t13-market-rewards.md#market-55)。本体 76877e56b4、Studio 1dff66d。無人受賞要求の発行経路、別ホスト間の資源競合、独立復旧、承認済みの公開実値と発効条件を個別に追跡する。実運転での毎秒供給、自然受賞、再投資、無人後続Jobは未実証。

### 2026-12-28　統合56　起動経路、送信待ち、受賞原資と市場

- [Codex④の引継ぎ](t13-mainnet-startup-handoff.md)の実装 540a8c3476 と記録 1191ab4899 は統合済み。④の変更先51ファイル中、後続差分のある daemon.rs と palw_round_producer.rs で起動設定の照合と候補DAAでのEXEC発効確認を保持。PALW_MAINNET_GENESIS_BONDS は空で、有償運転に必要な承認済み配布値と発効履歴は未投入。
- RFC-0006・0014。f4e05ee6bd は復元後の送信待ち上限で、選択先端の委任終端と4席解放を確認できた待機だけを外す。原本と予算を保つ。db6ee4a36f は市場設定がない通常EXECにもPALW・Heartbeatとの最終提出の排他を適用。元の期限と取得後の選択状態を再照合する。
- RFC-0016・0019。cec26adcaf と 90fc96cb83 は売主の引当と保有量、累積手数料、取消時の約定列を照合し、既存買いへの入庫と別口座の移転を同じ順で再現する。本文位置、各口座の連番、両側の履歴と残高から個別額が一意に決まる場合だけ帰属させる。
- RFC-0008・0011・0015・0016。②の 7d68ffa7f8 までを e9578b757a、69c9e07aaa、990c8fb166 で統合。明示的な有限枠を持つ常駐役務が、同一プロセスのBASE生成者の待機と選択親を照合し、3件分の原資を事前検査して要求する。選択された受賞原資と元の権利を照合後に予約する。Court資料解放後も期限内の未消費権利をPruning・IBDの取得対象に含める。支払入力の排他は同一ホスト・同一ユーザー・同一ロックファイルを利用する稼働中の役務に限る。
- [実証引継ぎ](../devnet/t13-market-rewards.md#market-56)。別ホストの支払権限、曖昧な複数口座の明細、独立復旧、公開用実値と実際の無人運転を引き続き区別する。

### 2026-12-28　Codex③　clients56

[実装、回帰、再開条件](t13-client-execution.md)。RFC-0015・0016・0019の約定入金と他者の注文、0001・0012・0019の入出金・Falcon・旧P2、0004〜0011・0018の採掘登録を更新。既存20組の対応と発効条件を維持。実行検証待ち。

<a id="integration-57"></a>
### 2026-12-28　統合57　独立回の再開と約定時点の入庫

- RFC-0006・0014。fd4fd6638d は保存済みShortFreeze原本を個票数に依存せず検査し、通常の予算と送信待ちへ戻す。f6e72c06dc は毎秒EXECの起床時の先端照会と計測用の再読を減らし、元の選択世代と時計を結び付ける。毎秒生成の実測は保留。
- RFC-0008・0011・0015。②の 5bb0e6c10e までを 2e40a01856、346ff51170 で統合。受賞用資料の取得前に実際のFinalとCourtの状態を照合。生成側の要求枠と支払元の保存記録を照合し、先行Jobの搬送待ちと新規Jobの巡回を分離する。
- RFC-0016・0019。19eeb1b61f、83b2e4d417、e4c238f5d5 は価格・同価FIFOと数量、前状態の注文、買いと売りの約定列、各支払者の連番、元の本文位置を突き合わせる。既存買いに対する今回の約定は新規注文の処理位置で1回だけ入庫する。複数口座を一緒に読み取った場合、片方の残高差だけで成功を判定しない。順序不明、履歴不足、読取上限超過時は個別額を保留する。
- RFC-0018・0019・0020。[③の引継ぎ](t13-client-execution.md)の本体 565cdc27e1、Studio 8e7849d を統合。P2の保存原本と入力予約、現在の受理、外部提供者の履行を別々に判定。独立復旧、一般旧資産、認証済み外部提供者との接続、別ホストの資金権限、Mainnet配布実値は引き続き個別に追跡する。
- [検証担当への追加手順](../devnet/t13-market-rewards.md#market-57)。型検査、実行時の受理・再編、公開再現は未確認。

<a id="integration-58"></a>
### 2026-12-28　統合58　無人採掘、支払予約、EXECと受理順

- [②の納品](t13-mining-cycle-handoff.md)は 854591eeab から 83ad45774b まで24件すべてを 05a697f054 で包含。56ファイル、追加のRust回帰定義40件。GC2 083cac286c、起動設定 1191ab4899 も包含。全6有償モデルの運転には個別の認可済みholderと独立原資が必要。最小検証の直接再投資は適格な決済済みBFT役務収入に限定する。
- b4697e6604 で通常・最小レビューの常駐支払に、加入済みWallet・CLIと共通のPOSIX予約を接続。入力、操作、認可内の位置を一括で確保し、再起動と再送時に元の全組を照合する。加入時は全書込者を止め、旧台帳の全対象を照合してから運転する。未加入ホストは権限分離を維持。CLIの加入だけでは常駐原本の初回読込は済まない。共有予約後かつ原本保存前に中断し、同一原本を再現できない場合は予約を維持。[②の次の担当案](t13-resident-reservations-goal.md)に移行・中断時の残件を記録。
- 4706fa8f32 で現任・後継の通信枠4席を巡回し失効分だけ解放。7d3037d252 でEXEC補充時に変化した候補順で必要な先行取引を再判定。38ba86808e で直接返金の受取人、価格改善分との区別、上場回と売主の残高を照合。返金待ち行の消失だけで着金としない。
- ③の本体 a4f8f5c5c9 まで、Studio a392fa2 までを統合。e8aa341800 は受賞原本と同じ選択先端での公開世代を各試行で再確認。cffa0600f7、3f6d0659c9 はGC2の受理順と署名原本の位置を照合し、旧資料のEXEC省略は不明として扱う。Studioは a77ccfa29b。独立復旧と一般旧資産の移行、認証済み外部提供者との接続、Mainnetの承認済み配布値は別途追跡。
- [検証担当への手順](../devnet/t13-market-rewards.md#market-58)。構文確認のみ。全20 RFCの通常経路完了と公開可否は未判定。

### 2026-12-28　Codex③　clients57

[実装、回帰、再開条件](t13-client-source-order.md)。RFC-0015・0016・0019のGC2受理順と保存原本、0004〜0011・0018の報酬と役務再開を更新。0001・0012の独立復旧・一般移行と外部提供者への依存を継続。0020の公開条件を維持。実行検証待ち。

<a id="integration-59"></a>
### 2026-12-28　統合59　役務通信の継続、委員会照会と市場の受理順

- RFC-0006。075694c7a4 の [通常巡回](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle.rs)と[対話再開](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/continuation.rs)は、選択先端が進んだ履歴待ちで常駐契約の接続を保持できる。保留し直す際に元の取込世代と選択枝の継続を照合し、元の要求期限、送信位置、回、票、Claimを維持。再開時に委任・担当席・鍵・経路・ステージを再確認する。失効した委任の全通信枠を別の回の巡回前に外す。32bad707da の[受付](../../kaspad/src/palw_tb1_holder/successor_exchange/ingress.rs)は対話待ちの再通知を全列合計で40msに最大1回とし、期限が来た対話だけを外す。切離し済みの署名本文は保持。
- RFC-0006・0019。7df0697d1a の [就任意思照合](../../consensus/core/src/palw_tb1/common_role/intent.rs)と[委員会照会](../../rpc/service/src/tb1_committee/generation.rs)。getPalwFenceSchedule の tb1-committee は、選択済みの原契約が就任意思を要求する場合に holderSelectionPolicy を eligibleBondOwnersWithIntent とする。初回で契約を開けず登録も観測できない場合と、有効な規則下で履歴不足の場合は undetermined。旧契約の値を保つ。currentGeneration.candidateIntent の登録、撤回、同意残数、凍結候補、割当、当選鍵登録を別々に観測する。4同意だけでは担保適格性・将来の稼働を判定できない。応答前に先端、取込世代、現用DB、GC2公開世代を照合。選出・署名・公開発効の条件は変更していない。
- RFC-0014。925d492077 の [EXEC](../../kaspad/src/palw_round_producer/realtime.rs)は未署名の空候補の照会を同じ秒内で最大5回に制限し、単調時計の期限後は新たな照会を開始しない。次の秒に前回の締切や回数を持ち越さない。進行中の読取の完了時刻、毎秒の生成と受理は未確認。
- RFC-0016・0019。57060ad4e3 の [POSITION照会](../../rpc/core/src/market_action/effect/assets/sequence.rs)は、再構成したGC2受理順と支払者別の前後通番から不成立候補を除き、実際の移転額と残高を再計算する。旧買いと今回の買いへの不成立取消で約定履歴を落とさない。区間内の競合や欠落、元取引の位置や残高の不一致は個別額を未確認とする。③の[引継ぎ](t13-client-source-order.md) e1e8a8518f を a450582c8f で統合。
- [検証担当への手順](../devnet/t13-market-rewards.md#market-59)。共有予約の加入・中断復旧は②の専用ブランチで進行中。通常の保守停止はT12の運用入口以外の接続も要確認。一般旧資産・独立復旧、外部履行、公開配布実値、全20 RFCの要件単位の完了判定は継続。

<a id="integration-60"></a>
### 2026-12-28　統合60　TB1の計画停止とPOSITIONの選択履歴

- RFC-0006。ed0a5fb608 の[選択状態の照合](../../rpc/service/src/tb1_committee/maintenance.rs)は、保持中の独立回、初回復旧、EXEC・PANEL・ROLEの交換期限と後継の任期を照合する。未完の記録を保守的に扱い、当該席の役務終了を個別に証明できない場合も保留する。保守による期限の延長はない。
- [RPC](../../rpc/service/src/service/maintenance.rs)の shutdown は従来の権限検査後、TB1 holder・待機・引継ぎ用ノードで受付時と1秒の応答猶予後に再読取する。同期、現用DB、取込世代と選択履歴の整合を要求。最初の観測から5秒経過、役務発生、読取失敗で通知を保留。要求の受理後も終了を確認する。
- [監督CLI](../../misaka/apps/cli/src/operator/supervisor/maintenance.rs)では misaka mining stop、drain再起動と終了、初回の対話停止で役務とClaimを再確認。対象には数値loopbackのwRPC、監督と子のPID、起動ごとのID、Genesisと選択先端の一致が必要。補助プロセスの停止に時間がかかる場合も再読取する。設定ファイル経由で役務が不明な場合も照合。最終観測とOS停止の間の変化は排除できない。緊急停止、直接シグナル、起動失敗時の終了は別経路。外部の配備手順すべてを制御するものではない。
- RFC-0016・0019。e131b7e811 の[CLI](../../misaka/apps/cli/src/palw_position/journal/observation/movement.rs)はGC2親とV1・V2の受理列を本文位置から復元した順に照合。整列後のID集合が同じでも入替を未確認とする。[履歴RPC](../../rpc/service/src/resident_observation/action.rs)は照会の成否にかかわらず公開世代・取込世代・選択先端を再確認する。
- [検証引継ぎ](../devnet/t13-market-rewards.md#market-60)と[実装見積もり](t13-integration-status.md)。②の[次のGoal](t13-job-resources-goal.md)は進行中の支払復旧の後続。別ブランチの未納品分は今回の対象外。


### 2026-12-28　Codex③　clients58

RFC 0001、0004〜0011、0015、0016、0018、0019のクライアント差分。市場v2、Falcon受領、失効後の登録結果と転送を追加。採択・公開条件に変更なし。[変更順、受入手順と残件](t13-client-ordered-writers.md)。実行検証は未実施。

<a id="integration-61"></a>
### 2026-12-28　統合61　採掘再開と取引原本の照会、TB1の計画停止

- ③の[実装と引継ぎ](t13-client-ordered-writers.md)を本体 f49671dc36、c97cb6c15f と Studio d98cbb3 に統合。RFC-0004〜0011・0015・0018・0019。[採掘CLI](../../misaka/apps/cli/src/paid_submission/miner_series.rs)は期限切れを記録済みのJobの再採掘を防ぎ、元の配送義務を原本・委任・選択状態の再照合後に再開する。独立した採掘と保留中の配送を別に扱う。
- RFC-0015・0016・0019。[POSITION](../../rpc/core/src/market_action/effect/assets/sequence/consumed.rs)では支払者ごとに一意に特定できた成立分を残高計算に用いる。取消優先と全候補の元位置を確認する。不成立候補を含む順序の追加記録と旧形式の記録を区別し、新しい原本を旧形式の応答だけで確認済みにしない。[Walletの履歴読取](../../rpc/core/src/market_action/client.rs)は失敗時も選択先端と公開世代を閉じて照合する。Studioは接続先別の公開IDを保存できる。原本をブラウザに渡さない。
- RFC-0001・0016・0019。Falconの手数料入力と当時の権限、EVMの署名済み本文の位置と実行結果を区別する。GC2で親以外の搬送元の[受理群を復元する処理](../../rpc/core/src/market_action/sources/membership.rs)は採用元を照合してからV2応答の通し番号と元の添字順を比較する。空群や別の群の同一IDの不採用行を数えない。移行・独立復旧、認証済みの外部提供者との接続は引き続き別途確認する。
- RFC-0006。0214bc8ce6 の[監督CLI](../../misaka/apps/cli/src/operator/supervisor/maintenance.rs)は保護対象で表示用の最新200件のほか、実際の子の担保に対する未決Executor Claimを1件まで照会し、同じ取込世代と公開世代の役務照会で挟む。未決があれば通常終了を保留し、drainでは守備を継続。子の終了確認失敗は再起動の根拠にしない。停止を要求した起動IDと結果を照合する。[RPC](../../rpc/service/src/service/maintenance.rs)は最後の読取後に接続と参加状態、先端の鮮度を再確認する。未決Claimの追加照会は監督CLI側。最終読取と停止通知の間の変更は排除できない。
- [検証手順](../devnet/t13-market-rewards.md#market-61)。②の共有予約復旧は別ブランチで作業中。全20 RFC完了、配布値、公開発効は未判定。

<a id="integration-62"></a>
## 統合62　独立回の期限と市場注文の搬送元

- RFC-0006。9c5c38f79b の[役務期限](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/duty_window.rs)でレビューと凍結済み独立PANELの元の公開窓を照合。親が同じでも仮想子のDAAを巡回と通信再開時に再読込。履歴の一時待ちは別回へ譲る。
- RFC-0014。f0015ed630 の[EXEC候補](../../kaspad/src/palw_round_producer/realtime.rs)で補充と最終除外の走査に元の期限を適用。[テンプレート](../../consensus/src/pipeline/virtual_processor/processor/template.rs)で各走査の直後にも確認。補充側の Recovery::narrow は走査の外で期限を再検査する。毎秒の連続受理は未実測。
- RFC-0016。ae3072c323 の[UTXO受付](../../consensus/src/pipeline/virtual_processor/utxo_validation.rs)で注文と元ブロックを対にする。GC2の既存EXEC付則の発効後は[搬送元照合](../../consensus/core/src/palw_state_v2/moe3_order/batch/sources.rs)でその注文を運んだ検証済みTransactionsの権限だけを使用。取消順と既存の返金を維持。付則前は従来判定。起動値・注文wireの変更なし。付則後の取引結果に影響するため公開採用前に対象履歴の再計算が必要。
- [検証引継ぎ](../devnet/t13-market-rewards.md#market-62)。②の採掘納品は統合済み。[常駐支払復旧](t13-resident-reservations-goal.md)と③の後続変更は今回の取り込み対象外。[②の次のGoal](t13-job-resources-goal.md)に競合・再開条件を追記。

### 2026-12-28　Codex③　clients59

RFC 0001、0004〜0011、0015、0016、0018、0019のクライアント差分。選択済み注文行、返金債務、登録と署名の中断復元、モデル承認を照合。発効条件は維持。[変更順、受入手順と残件](t13-client-indexed-orders.md)。実行検証は未実施。

<a id="integration-63"></a>
## 統合63　EXEC_TXの選択と役務・支払の復旧

対象は 883f7171db から 82bd3561f4、Studio d98cbb3 から 66eb62d。[次会期の確認](../devnet/t13-market-rewards.md#market-63)は未実行。

- RFC-0014・0016。c024d9b3ea の[ローカル選択](../../consensus/src/pipeline/virtual_processor/processor/template.rs)で、GC2のEXEC付則発効後は指値・取消・変更を通常テンプレートの初回と補充から外す。注文はプールに残す。[採掘側](../../mining/src/manager.rs)が期限あり・なしのEXEC_TXを明示し、BASE・Heartbeat・SLICE用のキャッシュから分離する。POSITION移転や旧契約への一律の保留は行わない。受信したブロックの判定は統合62の実搬送元と選択枝に従う。
- 0fb8db9d10 の[再選別](../../mining/src/manager/exec_refill.rs)は元の単調期限を共有。ae28894718 の[予約](../../kaspad/src/palw_round_producer/counters.rs)はリアルタイムTXの処理で既存の共通slot・個別roundを順に非待機で排他し、書込前に再読する。取得競合は未署名の既存再照会枠だけを使う。初回のロック作成以降は結果不明でも再試行しない。共通slotの保存後に個別roundが失敗すれば共通slotが残る。両記録の一括確定や期限内の永続化完了は保証しない。
- RFC-0006。c05bf1dcda の[接続後の巡回](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/continuation.rs)は、書込前の保留が成功した場合と、原期限の経過が確認できた場合に限り、親と世代を再検査し別回へ一度譲る。
- RFC-0012・0015・0018〜0020。54478af51e に[常駐支払の初回移行と中断復旧](t13-resident-recovery-handoff.md)、63538fc9ea と Studio 66eb62d に[注文IDと資金付き返金の照合](t13-client-indexed-orders.md)を統合。CLIとRPCは受理後の行から直前の注文行を絞り、各状態を解放する前にその状態の返金を読む。失敗・撤回でも公開世代を再検査する。82bd3561f4 で[加入時の手数料入力と役務の競合](../../misaka/apps/cli/src/paid_submission/falcon/outbox/inventory.rs)を回帰定義に追加。
- [複数Jobの一括予約](t13-job-resources-goal.md)、外部履行・一般旧資産と独立復旧、契約別認証、公開資格・発効履歴の照合が残る。今回のローカル選択や予約状態を公開発効・合意の根拠にしない。

### 2026-12-28　Codex③　clients60

RFC 0001、0004〜0011、0015、0016、0018、0019のクライアント差分。支払先出力、登録原本、P2と外部履行の中断復元を追加。合意・公開条件は維持。[変更順、受入手順と残件](t13-client-refund-payments.md)。実行検証は未実施。

<a id="integration-64"></a>
## 統合64　候補DAA、元登録、再編と登録復元

対象は b1fea9bee2 から 6675169320、Studio 66eb62d から 3842a4e。[次会期の確認](../devnet/t13-market-rewards.md#market-64)は未実行。

- RFC-0014・0016。802ea509d6 の[注文の再編処理](../../mining/src/manager/selected_acceptance.rs)で、履歴確認からプールの書込権取得までに選択世代が変わった場合、同じ先端への復帰でも変更を保留する。旧契約への巻戻しでも照合。最初の撤回と差替えには同じ書込権を使い、期限付きの再受付では読取・書込待ちにも元の期限を使う。変更を始めた受理記録は記録または復旧まで処理する。処理完了までの所要時間は未実測。
- RFC-0011。3719eed9ed の[最小GC2](../../consensus/core/src/palw_state_v2/minimal_operator/chronology.rs)は登録差分の遷移元と受理点、同一支配履歴の元の親、初回v2 Jobを含む委任元所有者を照合。不整合な差分・復元状態を拒否する。深い祖先の認証は選択履歴に依存する。保存形式と発効条件は維持。
- RFC-0006。f84cae9320 の[常駐役務](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/duty_window.rs)は候補DAAを照合し、親が据置でも新規認可期限に達した試行を停止する。既存原本の再開上限と各役務の原期限を維持する。
- RFC-0005・0007。ecc3849cd1 の[採掘worker](../../misaka/palw/remote/src/tb1_exposure/minimal_producer/preparation.rs)は候補DAAでモデル認可、停止、採択ID、Bond、Court原資を再確認する。読取中に選択状態が変われば再試行。QF1の公開保留は維持。
- RFC-0015・0016・0018・0019。③の a6d9b46d34 と Studio 3ba0fb0 を統合。[返金の支払先出力、登録原本、預託、外部履行](t13-client-refund-payments.md)を参照。後続Jobの未署名期限切れと保存済み登録の識別を両立し、起動時に既存の期限記録と元の割当を照合してから登録を復元する。再見積もりによる署名済み登録の置換を拒否する。
- ②へ[並列Jobの一括予約と復旧](t13-job-resources-goal.md)を引き継ぐ。従来の採掘・報酬循環24件と常駐支払復旧は統合済み。外部履行、一般旧資産、独立復旧、契約別の認証、公開用の資格・Genesis・発効履歴の確定は別途。

<a id="integration-65"></a>
## 統合65　EXECの期限と独立回、最小GC2の選択順

85414ac59d から 6be1fda371。Studio 3842a4e は変更なし。[次会期の項目](../devnet/t13-market-rewards.md#market-65)は未実行。

- RFC-0014・0016。90a635bc7b の[候補選別](../../mining/src/manager/template_pool.rs)は、期限付きEXECのキャッシュ取得、取引プールの読取、再選別と無効取引・attestationの整理に元の単調期限を適用。取得直後も切れた場合は LocalExecTemplateExpired を返す。[通常テンプレート](../../consensus/src/pipeline/virtual_processor/processor/template.rs)でも補助候補取得後に同じ期限を確認し、時間切れを空の候補として採用しない。開始済みの書込・検証を中断しない。期限なしの経路と受信ブロックの検査は維持。
- bc23eeead7 の[生成側](../../kaspad/src/palw_round_producer.rs)は署名roundとRateClockのslotを独立に照合。未署名時は期限切れ・世代変更後に許可履歴を再読しない。署名済み原本は送出直前にも現行の許可と安定した選択状態を要求。提出が成功した場合に限り正規化済み取引の保留を元roundから数える。
- RFC-0006。887e169758 の[常駐通信](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/continuation.rs)は交換段階が接続中に終わった場合、元の割当・予約・認可を確認し、未送信の接続に限り別回へ一度譲る。消費済み試行は戻さない。
- RFC-0011。6be1fda371 の[最小GC2復元](../../consensus/core/src/palw_state_v2/minimal_review/validation.rs)は該当する二役務契約でG14応答、独立席の割当と交代、応答、仮承認、終端の順序を照合する。DAAと合意時刻の据置を許し、同じブロック内の正規の自動割当と裁定を維持する。
- ②の 6c62364109 は 54478af51e に統合済み。[B04の支払・非支払資源の一括予約](t13-job-resources-goal.md)と複数Jobの障害分離を次の分担とする。新規の公開発効や配布設定変更はない。

<a id="integration-66"></a>
## 2026-12-28　統合66　初期BASE復旧、役務原本の配送と市場の再編

- RFC-0012、0020　75a736edbd。審査済みの有償設定で初期担保がなく、他役務、手数料原資、既存履歴がない場合に限りBASE専用で起動できる。署名鍵から既存規則の主体を導出し、選択親の担保0件、Idle、30分と署名直前の選択状態を確認する。仮IDは支出不可。通常担保の登録後は有償設定で再起動する。現行配布設定と公開保留を維持。
- RFC-0006、0008　8de0b5e72c。採掘・審査原本の配送は準備時の台帳個体、選択親、同期世代、公開世代、候補DAAを照合。祖先の履歴照会に失敗したJobは保管通知と試行消費を保ち再照会する。通信期限と元契約の期限を延長しない。
- RFC-0014、0016　1288928041。テンプレートの後処理、定期点検、高優先度の再告知は書込権の取得後に公開世代を照合。再告知は親取引の実体も照合し、世代変更時は該当ページを保留する。番号の効力は同一プロセスの台帳個体内に限る。
- RFC-0016　3454f83dd4。巻戻し前と再適用後に元注文と取消・変更、主体、nonce、約定、返却額、清算量を前向き記録から照合。連続板の部分約定・全量約定・失効を区別。支払・返金に関する全行の再計算は未実施。

④に[モデル認可から初回有償EXECと通常配賦まで](t13-model-first-exec-goal.md)を割り当てた。②の[Jobごとの予約](t13-job-resources-goal.md)と分ける。両者の作業中の変更はこの版に含めていない。[検証引継ぎ](../devnet/t13-market-rewards.md#market-66)を参照。

### 2026-12-28　Codex③　clients61

RFC 0001、0004〜0011、0015、0016、0018、0019のクライアントで注文返金、旧POSITION移行、後続Jobの照合を接続。[変更順、受入手順と残件](t13-client-order-credits.md)。実行検証は未実施。

<a id="integration-67"></a>
## 2026-12-28　統合67　初回有償EXECと売却代金の照会

- RFC-0007・0012・0014・0017・0018。④の[モデル認可と初回配賦](t13-model-first-exec-handoff.md)を f254363fce で統合した。初回配賦の見積と署名付き受付、実際の加算、共同Ready、同じ選択枝での一回消費と再編後の復元を分ける。複数Jobの共有資源と支払をまとめる作業は②。④の[次の担当](t13-codex4-resume.md)はRFC-0005 §12の資格と非報酬評価。公開保留を維持する。
- RFC-0015・0016・0019。③の本体 b3fc458f8e とStudio 25b172b まで取り込み。e71246bbcd、8bdbfe5123、5850d66789、Studio da83a88 で売却・買い差額を保存済みの選択履歴、元の注文、契約別の支払キー、受理されたcoinbase出力に対応付ける。複数注文の一括清算は所有者ごとに手数料を一度だけ算出。照会範囲外と履歴不足は支払不明。③の後続 861b80cb30 以降はこの統合に含めていない。
- [検証引継ぎ](../devnet/t13-market-rewards.md#market-67)。公開用Genesisと発効値、型検査、実機の支払と無人継続は今回の判定外。

### 2026-12-28　Codex③　clients62

RFC・ADR 0001、0004〜0012、0015、0016、0018、0019のクライアント読取・復元を更新。支払キーと元注文、P2の共有予約、保存Claimと選択受理を照合。合意と発効条件の変更なし。[変更順、検証担当の再現手順と残件](t13-client-trade-payments.md)。実行検証は未実施。

<a id="integration-68"></a>
## 2026-12-28　統合68　複数Jobの見積、EXEC時計、同一ブロックの返金

- RFC-0006・0007・0012・0014・0018。d0cd376623 で[②の一括予約](t13-job-resources-handoff.md)を統合。17bcd81784 で[単独見積](../../consensus/core/src/palw_state_v2/fast_jobs.rs)と[複数予約](../../consensus/core/src/palw_state_v2/fast_jobs/resources.rs)の親台帳の確認を共通化。初回配賦の発効をまたぐ見積は選択親の更新を待つ。有効な親で初回枠が欠ける場合は通常枠に振り替えない。受付時の登録開始点と採択ブロックをメモリ集計対象に含めた。合意の最終判定は受付順の台帳上で行い、ローカル予約は合意入力にしない。
- RFC-0014。cdf929d1d0 の[EXEC時計](../../kaspad/src/palw_round_producer/realtime/clock.rs)は合意個体、親、DAA、公開世代が一致し、保存した時刻だけで対象スロットと判定した場合に限り、割当読取前後の検査を共有する。割当は毎回取得。署名と提出の条件は維持。毎秒供給と負荷下の遅延は未実測。
- RFC-0015・0016・0018・0019。79a8b39f30 で[③の上場取消](t13-client-trade-payments.md)を統合。e4ec28fc0d で、元注文と変更の[買い原資の出力](../../consensus/core/src/palw_state_v2/moe3_order.rs)を個別に照合し、受付順、取消行、支払キー、返金先と金額を結合。f0cf1264a8 で[同一ブロックの2取引](../../rpc/service/src/resident_observation/refund_payment.rs)は契約と既存のPOSITION索引の小さい方を上限に照合する。元ブロックが同じ場合は本文を一度だけ検査。旧売却照会の全注文走査は512件上限を維持。履歴不足・一時的な読取容量不足と不整合を分ける。
- [同一会期の検証引継ぎ](../devnet/t13-market-rewards.md#market-68)。実行、型検査、実DB、公開運転の判定は別途必要。

<a id="integration-69"></a>
## 2026-12-28　統合69　交代証書の保全と独立したEXEC取引

- RFC-0006。11e7cc3fc2 で[初回の交代証書](../../kaspad/src/palw_tb1_holder/successor_exchange/handover_votes.rs)を公開前に保存。片方だけを失ったときは選択状態と証書を検査して同じ原本を補う。支払は公開側を必要とし、控えとの不一致を拒否。両方を失って再起動した場合の同一性は保証しない。[受付](../../kaspad/src/palw_tb1_holder/successor_exchange/ingress.rs)では完全受信済みの票・一方向資料も再通知する。通知は全列共通で最短40ms、進捗のない完全受信分は2秒で高速通知を止め、資料を残す。通信鍵の登録本文照合と読取待ちの分離は別途追跡する。
- RFC-0014。4b25964250 の[毎秒EXEC](../../kaspad/src/palw_round_producer/realtime.rs)は直近候補の状態が一時的に読めない場合に、候補による除外を使わず通常選択する。再読でも一時エラーの場合は保留による補充がなく、キャッシュ済み取引とその出力に依存しない取引を含む非空の候補だけを通常検査へ進める。生成権・世代・時刻の検査を維持する。[実測引継ぎ](../devnet/t13-market-rewards.md#market-69)。
- RFC-0005。④の[再開指示](t13-codex4-resume.md)を現存のQF1差分と統合済みの②の資源予約に合わせた。④の未コミット差分は取り込んでいない。

### 2026-12-28　Codex③　clients63

RFC・ADR 0001、0004〜0011、0015、0016、0018、0019。所有者と原本、入金履歴、Claim送出予約、注文・容量・役務の最新照会を接続。合意、発効、公開条件の変更なし。[対象版、復元手順、回帰と残件](t13-client-restart-credits.md)。実行検証は未実施。

<a id="integration-70"></a>
## 2026-12-28　統合70　TB1通信鍵・EXEC・QF1・クライアント

- RFC-0006。9e4ce40a38 の[役務選択](../../consensus/core/src/palw_fast_worker_v1/selected.rs)は選択先端、取込世代、取得可能な公開世代、要求した状態点、読取コールバックの一回性、外側の成功を照合。公開世代を返さない旧アダプタでは同一先端での公開世代変更は検出できない。
- RFC-0006。5c6eddb9f1 で[鍵登録本文](../../kaspad/src/palw_tb1_holder/successor_exchange/channel_recovery/body.rs)のヘッダーと取引ルート、役務取引1件、元の割当、席、用途とコミットメントを確認。現任と独立回では元の署名鍵・用途一覧も照合。明示された過去本文の不在だけが外部照会や保存原本の参照理由となる。先行取得は用途ごとに4席を巡回。[独立回](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle.rs)で履歴待ちがあれば選択状態を確認して別用途へ回す。照会自体の失敗、世代変更、資料不一致は引き継がない。
- RFC-0014。122ed30154 の[直近候補照合](../../kaspad/src/palw_round_producer/realtime.rs)は1件の待ちで次の候補の検査を省かない。候補選択時の保留による除外がなく、未確認取引とその出力に依存しない場合のみ、確認できた候補の重複を手数料とともに除外する。制御枠、生成権、署名期限は維持。
- RFC-0005・0008・0011・0012。3c19ecc897 で④の[評価専用入力とCourt復元](t13-qf1-eligibility-handoff.md)を統合。承認以外の戻り値の通常workerでの自動消費は追跡中。
- RFC-0001・0015・0016・0019。565fb26877 と Studio 76089e5 に③の[clients63](t13-client-restart-credits.md)を統合。共有出力の所有者総額の表示は一度だけにし、移動番号を持たない決済受領の表示も維持。

<a id="integration-71"></a>
## 統合71　非報酬評価の再実行・資料待ち・反証

2026-12-28。LLMarket `f97971e70e`。RFC-0005 §12と0008・0009・0011の適用契約に限定。REVIEW_HOLDを維持。選出・署名条件、公開設定、報酬の規則を変更しない。

- [子プロセス](../../misaka/palw/sdk/src/qf1_cli/mod.rs)は `--worker-evaluation-body` で元の答え・Ticketや長さを渡さずに全件再実行し、4組のroot・件数とTicketを返す。親が元の署名、評価契約、選出と期限、同じ登録資料を照合する。実行失敗は反証に使わない。
- [評価側](../../misaka/palw/remote/src/tb1_exposure/exec_input/evaluation_worker.rs)は `from_evaluation_context` で登録本文を再構成し、署名を検査したバッチに対して `EvaluationWorker::poll` を呼ぶ構成。選択状態のスナップショットを使用し、合意読取ロック外で実行する。不一致を保存して同じ選出と受付点で再開し、渡された開示または選択履歴のLastChunk・Endを再判定する。候補の保存、提出待ち、選択受理、裁定成立を区別する。承認用メッセージは送金や受賞の根拠に使わない。
- [手数料担当](../../kaspad/src/palw_tb1_holder/ready_fees/evaluation.rs)には既存の明示的な原資・料金上限と `panel_material.public_request=true`、元Claimの `original`、専用の `evaluation_filing_directory` が必要。対象は `<claim>/evaluation-<登録ブロック>.filing` のみ。[合意側の事前検査](../../consensus/core/src/palw_tb1/qf1_terminal_carrier/evaluation.rs)で原本、独立席、期限、容量、反証、参照を再検査する。未決の裁定は空きマーカーの候補とし、[選択履歴](../../misaka/palw/remote/src/tb1_exposure/exec_input/terminal_case/observation.rs)とCourt状態を突き合わせる。
- 残件は署名済みの非報酬登録を常駐側で読み、評価を定期的に呼ぶ処理、未取得の資料を要求して受け取るまでの自動化、複数ホストでの再送・支払排他の実証。既存の有償CLIを評価用に流用しない。新しい所有者復旧と合意creditの分担は[統合状況](t13-integration-status.md)を参照する。

### 2026-12-28　Codex③　clients64

RFC・ADR 0001、0003〜0012、0015、0016、0018、0019。価格・予約と選択口座、支払、Original、役務の読取・復元を更新。従来の受付契約、合意、発効条件を維持。[適用順、操作、再現手順と残件](t13-client-selected-book.md)。実行検証は未実施。

## T13のFalcon認可の対象範囲　2026-12-28 ユーザー決定

[②の担当仕様](t13-codex2-asset-recovery-goal.md)を改定。T13は新規Genesisで開始する。従来の進捗表や引継ぎ中のT12資産・履歴移行は今回のT13実装の残件に含めない。T13内での初回登録、支出、鍵更新、独立復旧、未決権利の保全、同一Genesisの再起動・再編・Pruned IBDとD07の検証は維持する。T12の履歴と既存の互換処理は保全する。

<a id="integration-72"></a>
## 統合72　選択済みのQF1評価とclients64

- LLMarket `8c26b2bd01`、Studio `8cf94ac` に[③のclients64](t13-client-selected-book.md)を統合。注文照会、通常支払の消費、Original再送を更新。注文一覧と売却代金の照会で従来のチェックポイント要否を維持した。
- `0e45cdf5c5` で[②のFalconと復旧](t13-codex2-asset-recovery-goal.md)をT13新規Genesisに限定。T12の移行目録や同意をT13の起動条件に含めない。
- LLMarket `0caac4e080`。[常駐役務](../../kaspad/src/palw_tb1_holder/evaluation.rs)は既存のCourt専用ディレクトリまたは資料専用holderの `qf1-evaluation.json` を明示した場合だけ起動する。ファイルは運転者所有でグループ・他者の書込不可。対象は設定した1件の非報酬Originalで、秘密鍵を要求しない。通常のkaspadで実時計を使い、隔離時計は有効にしない。
- 設定は `genesis`、`original`、`public_key`（選出席の公開鍵原本）、`directory`、`executable`（絶対パス）、`model`、`runtime_config`、`tokenizer`、`tokenizer_id`、`descriptor`、`source`（元のUTF-8本文のパス）、`max_tokenizer_bytes`、`max_source_bytes`、`max_job_tokens`、`max_records`、`max_close_bytes`、`max_blocks`、`timeout_ms` を指定する。相対パスは役務ディレクトリ基準。原本と上限は登録時の契約に合わせる。手数料設定の `panel_material.original` と `evaluation_filing_directory` が評価対象、保存先と一致する必要がある。
- [登録読取](../../misaka/palw/remote/src/tb1_exposure/exec_input/evaluation_worker/registration.rs)は選択されたEXECの全登録から集合を照合し、対象だけを復元。[完全再実行](../../misaka/palw/remote/src/tb1_exposure/exec_input/evaluation_worker/replay.rs)は合意セッションとholderのロックを解放してから行う。処理後に再取得した選択枝で、元先端の祖先関係、取込世代、選出、登録、原本、実行入力、期限を再検査する。元の枝を外れた結果から承認しない。終了時は子プロセスを回収する。
- 不一致時の[公開資料要求](../../kaspad/src/palw_tb1_holder/ready_fees/evaluation/openings.rs)は `panel_material.evaluation_opening_fees` に `last_chunk` と `end` の専用outpointを各2件指定した場合に限る。提出原資と分離しLastChunkの回答後にEndへ進む。資料不足では成功させない。直接反証がある場合には新しい開示待ち記録を作らない。
- 一致時は担当別の `.unsigned` に未署名の承認用原本を保管する。正規の承認署名と搬送は残件。[当選者限定の受付規則](../../consensus/core/src/palw_tb1/qf1_original_carrier.rs)では新しい非報酬Originalを受理できない。今回の処理は適用契約で既に受理されたものに限る。REVIEW_HOLD、公開発効、採掘・支出の権限を維持する。

<a id="integration-73"></a>
## 統合73　非報酬評価の承認と契約別の有償Final

2026-12-28。基点 `37fcf7f0ad`、承認 `3c265f1cf0`、[④の契約別認証](t13-credit-finality-handoff.md)を `62be74fcbe` まで統合した `8445f398de`、送信と回帰 `cf76b4b2fa`。Studioは `8cf94ac`。静的照合のみ。

### RFC-0005 §12、0008　選出済みの非報酬評価

- [設定と再実行](../../kaspad/src/palw_tb1_holder/evaluation.rs)は統合72の設定を維持する。承認も行う場合は `qf1-evaluation.json` の `approval` に `receipt`（Originalの受理ブロック）、`duty`（選出された担当の64バイト識別子）、`signing_directory`（席の保管先）を指定する。鍵は既存の単独席読取で公開鍵原本と照合し、手数料鍵の兼用を拒否する。
- [費用設定](../../kaspad/src/palw_tb1_holder/ready_fees/approval.rs)は `ready-fees.json` の `material_only_genesis` と同じGenesisを要求する。`panel_material.evaluation_approval_fees` に承認・元取引参照の順で専用outpointを2件指定する。反証提出・資料要求との重複、再利用、片側設定を拒否する。支出上限、利用権、保護原資と成熟の検査を維持する。
- [承認処理](../../kaspad/src/palw_tb1_holder/evaluation/approval.rs)は完全再実行で一致後のメモリ上の許可を1回消費する。同じ合意インスタンス・取込世代・選択先端・公開世代、元の担当、期限と契約を再検査する。資料待ち、候補、反証と競合すれば保留する。再起動時に未署名記録や保存署名だけから再送しない。原本を再照合して既存の署名が有効なら再利用する。組の片方がプールに残れば同一取引の未収録側だけを送る。[送信時](../../protocol/flows/src/flow_context.rs)にも各取引の選択先端、取込世代と公開世代を再確認する。
- [選択枝での収録確認](../../kaspad/src/palw_tb1_holder/evaluation/observed.rs)は元のEXEC登録、資金参照、証明書、承認本文と署名、coinbaseの対応を再読する。未収録と破損を区別する。履歴欠損では保留。登録署名群の検査結果は同一の担当、元契約、選択状態、本文に限定し1件を保持する。
- [送信条件](../../consensus/core/src/palw_tb1/qf1_terminal_carrier/evaluation.rs)は既存の隔離登録条件、現行規則、公開Final条件、PANEL設定が揃った場合に限定する。公開側は [Original受付](../../consensus/core/src/palw_tb1/qf1_original_carrier.rs)と[終端処理](../../consensus/core/src/palw_state_v2/qf1_terminal_court.rs)に当選者限定の制約がある。公開網に非報酬枠を追加するには対象契約、選出、負担、反証と発効境界の明示的な採択が必要。今回の変更は受付条件を変更しない。実際に適用可能な登録と選出の成立は未実証。

### RFC-0011、0015、0018　有償の確定位置

承認行だけのClaimに経済的な確定位置を与えない。公開Finalで元の認可、予約と担保を確認し、対象契約の順序と逆索引を一緒に記録する。最小GC2の実Finalと供給開始、旧P2、標準G14を区別する。[解放候補](../../consensus/core/src/palw_state_v2/moe3_award/maturity_candidate.rs)は元の位置、親と候補の両方、未決のCourtと後続履歴を再照合する。[復元](../../consensus/core/src/palw_state_v2/qf1_terminal_court/restore/anchors.rs)では同数の別枝、孤立した索引と誤った契約を区別する。[検証引継ぎ](../devnet/t13-market-rewards.md#market-73)。

### 2026-12-28　Codex③　clients65

RFC・ADR 0001、0004、0007、0008、0011、0015〜0017、0019、0020。個別受理、共有予約、原本再開とStudioの診断を更新。合意・発効・原期限を維持。 LLMarket 4ac9ef44f5、Studio d2f1c32。[適用順、回帰、再開条件](t13-client-target-writers.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients66

RFC・ADR 0001、0004、0008、0011、0015〜0017、0019、0020。混在移転、登録履歴、共有予約、期限後の役務と受賞の再読を接続。合意、原期限、発効条件は維持。 LLMarket 3544f81f28、Studio 0e69b58。[変更先、回帰と再開条件](t13-client-movement-paths.md)。実行検証は未実施。

<a id="integration-74"></a>
## 統合74　T13口座の認可と保留取引の再判定

2026-12-28。基点 `8c928cddc5`。[②の資産保全](t13-asset-recovery-handoff.md)を `a3e6413d8f` まで `1137ae2074` で統合。T12からの移行は対象外。復旧搬送のV2は従来の隔離契約に限定する。[次の②](t13-codex2-recovery-history-goal.md)は保存と同期後の再判定、[次の④](t13-codex4-launch-readiness-goal.md)は網設定と起動・発効判定を担当する。

- [③の対象取引照合](t13-client-target-writers.md)と[口座・資金移動の再開](t13-client-movement-paths.md)はLLMarket `3eb4ba3115`・`61f1e406cf`、Studio `d1d0faf` で統合。9ファイルの競合を解消し、選択枝と公開世代の前後照合、売却代金・返金、対象の書込順が特定できる場合のPOSITION照合を併存させた。
- `c56ec1749c`。[口座読取](../../consensus/core/src/pq_accounts/wallet.rs)とプールの認可は停止決議の世代、署名対象の親、決議ID、発効境界を照合する。[保留取引](../../mining/src/evm_mempool.rs)は対象senderとnonceの範囲を固定し、選択状態をプール書込ロックの外で取得する。権限、期限、確定nonce、署名済みの取引と世代を再確認してから失効分を除外する。
- [ブロック候補と観測](../../mining/src/manager.rs)、[pending RPC](../../kaspad/src/eth_rpc.rs)、[P2P再告知](../../protocol/flows/src/flow_context.rs)、[本文要求](../../protocol/flows/src/v8/txrelay_evm.rs)から同じ判定を使う。読取不能や照合中の変更は再試行。RPCで未取得をnonce 0とみなさない。再告知を見送り、本文要求時は現時点で渡せる取引だけを返す。高負荷時の再試行頻度、実ノード間での収束は[次会期](../devnet/t13-market-rewards.md#market-74)に実測する。

<a id="integration-75"></a>
## 統合75　EXECの署名前再照会、再編後の注文、TB1後継委任

2026-12-28。基点 `6c475ebe7c`、実装 `480b94e085`。[次会期の観測](../devnet/t13-market-rewards.md#market-75)。合意の生成権、制御枠、署名条件、原期限、公開設定は維持した。

- RFC-0014。[毎秒EXEC](../../kaspad/src/palw_round_producer.rs) は未署名時に[選択親と担保支払先](../../consensus/src/pipeline/virtual_processor/processor/palw.rs)を照合する。一時的な読取不足は既存の再照会1回を割当照会と共有する。未登録・破損で同じ秒を閉じる。署名予約後の再試行は追加しない。
- RFC-0016。[再編による注文再入場](../../mining/src/manager/selected_acceptance.rs)は入力補完時の親原本を[書込直前](../../mining/src/manager.rs)に比較する。親の消失・交代・到着で判定が変わり得る行だけを末尾に保留し、当該ページでの再検査と二重課金を避ける。通常の新規受付・一括受付・孤児昇格はこの再編用キューを使用しない。
- RFC-0001・0014。[P2Pサービス](../../protocol/flows/src/service.rs)で低優先の[EVM取引告知](../../protocol/flows/src/flowcontext/evm_transactions.rs)を処理する。ブロック到着・RPC受付での告知用の追加照会待ちを除いた。通常2秒、512件で早期処理。待ち行列と処理中は各最大4,096件。PQ設定のある網では[選択状態](../../protocol/flows/src/flow_context.rs)の照会失敗や合意インスタンス交代時に送らず、待ち行列の空き分を戻して2秒待つ。上限超過の告知は破棄し、プールに残る取引は従来の定期再告知に委ねる。入金請求の配信とブロック受理条件は維持する。
- RFC-0006。[現任Jobと後継委任の並行処理](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/turns.rs)でスレッド生成を拒否された場合、未開始の後継処理をJob供給後に同じ巡回内で1回実行する。開始済み処理の待機、エラー、panicでは再実行しない。

### 2026-12-28　Codex③　clients67

RFC・ADR 0004、0008、0011、0014〜0016、0018〜0020。混在移転、PANEL・資料義務、外部履行の再照合を接続。原契約と発効条件を維持。 LLMarket 139bc0ad91、Studio 9d72a44。[適用順、回帰と再開条件](t13-client-shared-writers.md)。実行検証は未実施。

<a id="integration-76"></a>
## 統合76　親の変更を伴う注文受付とクライアントの原本照合

2026-12-28。基点 `03754cff53`、LLMarket `ae32fde5a1`、Studio `0bf6aa8`。[次会期の観測](../devnet/t13-market-rewards.md#market-76)。Genesis・署名条件・公開設定・発効条件の変更なし。

- RFC-0014・0016。[単件・一括・孤児昇格](../../mining/src/manager.rs)の補完時にプール親の有無、署名を含む原本の参照、台帳公開世代を保持する。[書込前の照合](../../mining/src/manager/admission.rs)で変化した行は[入力と手数料を再計算](../../mining/src/mempool/validate_and_insert_transaction.rs)する。検証中はプールの書込ロックを外す。ローカルの受付費用を再徴収しない。元の権限と再確認した権限を両方照合し、再度変化した場合は挿入を見送る。再編キューだけは統合75の期限・予約・再開順を維持する。
- 同じ一括受付で先に入った親を使う子は、親到着前の入力不足を破棄して再判定する。孤児の古い入力はすべて再取得する。入力不足は孤児受付を許可した場合に限り保管対象に戻す。二度目の競合で保留したP2P取引の再到達は将来の再告知に依存する。取り込むブロックの受理規則は変更していない。[受付回帰9件](../../mining/src/manager/parent_admission_tests.rs)。
- RFC-0004・0008・0011・0015・0016・0018・0019・0020。[③のclients67](t13-client-shared-writers.md)の `c0a74d6a2f` と `a5f70c6` を `2ef3b0744e` と `0bf6aa8` に統合。[POSITION](../../rpc/core/src/market_action/effect/assets/sequence.rs)で他の支払人と注文原本の競合を照合する。共同残高の欠落を本人の差額だけで補完しない。[PANEL](../../misaka/apps/cli/src/paid_submission/panel_archive.rs)は選択点・取込世代・再接続・原期限を照合し、資料なしの判定にも適用する。[資料の引渡し](../../misaka/apps/cli/src/paid_submission/series_award_receipts/duties.rs)は長い照会中に記録が変われば保留。[Walletの復元](../../wallet/core/src/utxo/context/market/delivery.rs)は依頼IDと既存記録を照合し、新たな履行判断や再送許可を与えない。

<a id="integration-77"></a>
## 2026-12-28　統合77　同一Genesisの履歴と通常役務の開始条件

- RFC-0020　④の[起動・発効履歴](t13-launch-readiness-handoff.md)を `bc338d062c` で統合。`a5c6984dfe` で現用Factoryの準備時と書込時の発効情報を照合し、別ハンドルの更新後は再openを要求する。T13の独立GenesisとMainnetの有償設定に未承認の値を補わない。
- RFC-0001・0018　②の[同一網での履歴復元](t13-recovery-history-handoff.md)を `a39fdc8a0f` で統合。[取込の切替](../../consensus/src/consensus/ctl.rs)でGC2、Falcon、Court資料、発効履歴を確認する。独立復旧V2は隔離限定。EVM保留取引の挿入・除去時に、同じ世代番号を持つ旧インスタンスと現用のインスタンスを識別する処理は①の確認対象。
- RFC-0005・0006・0014　`89cde7c3ab` でEXECの旧走査から予約・提出まで候補の変更を再確認。予約済みの署名権は再利用しない。TB1は旧委任中も予定された発効境界を候補の時計で照合する。QF1常駐評価は選択先端・取込・公表世代と現用インスタンスの変更時に古い評価の起動を見送る。REVIEW_HOLDを維持する。

[②の次の担当と受入条件](t13-codex2-material-retention-goal.md)・[実証担当への引継ぎ](../devnet/t13-market-rewards.md#market-77)。

<a id="integration-78"></a>
## 2026-12-28　統合78　現用インスタンスとEVMの保留取引

本体 `48bcc796cf`。[daemon](../../kaspad/src/daemon.rs)で現用の合意管理を[MiningManager](../../mining/src/manager.rs)に結合する。[管理側](../../components/consensusmanager/src/lib.rs)で現用インスタンスを照合し、切替・pruningと競合する場合は更新を保留する。挿入、失効除去、テンプレートの手数料と入金請求の再判定、[キャッシュ](../../mining/src/cache.rs)の再使用で別DBの同じ世代番号を区別する。[pendingの応答](../../kaspad/src/eth_rpc/pending.rs)は取込epochも照合する。[P2P](../../protocol/flows/src/flowcontext/evm_transactions.rs)の確定点は送信キュー登録。既に登録した通信の取消しは含まない。PQ未設定網の遅延告知は従来の条件を維持する。eth_getLogs・eth_feeHistoryでpendingをlatestへ変換する既存仕様の扱いは③と確認する。

[全20 RFCの分担と完了判定](t13-rfc-closure.md)に要件単位の判定方法を追加。②の復元、④の発効を通しても①・③の通常呼出側に残件があれば統合完了としない。

<a id="integration-79"></a>
## 統合79　2026-12-28　同期切替、報酬監視、連続注文板

`8b22eee254` → `fdaa680ee8`。②の復旧履歴 `a9b2e96a7f` と④の3網共通化 `54be88967c` を含む。①の次の4表は調査済みの範囲を示す。要件の粒度が異なるので合算して実装率を出さない。

- [0006](t13-tb1-closure-matrix.md)　交代票の署名前と原本保存後に同期状態を照合。合意実体が替わった場合は古い接続通知を破棄する。②が履歴、④が適用版、①が通常運転を照合する。
- [0014](t13-exec-closure-matrix.md)　同じ選択親と公開世代でも取込世代が異なるときは古い生成候補を再利用しない。署名済み上限と読取り予算を維持する。現行64枠でEXEC単独は最長63秒連続。120秒連続の供給は未達。
- [0015](t13-settlement-closure-matrix.md)　資料不足時の再読と報酬監視の巡回位置を保存。署名済み原本と所有者が一致する位置から再開する。最後のJobの後続認証不足と独立原資計画の接続は①に残る。
- [0016](t13-market-closure-matrix.md)　連続板の約定と残量を先に計画し、台帳更新の成功後だけ板へ反映する。拒否で板を捨てず、複数失効はID順で解放する。性能は未測定。

[共通の完了条件](t13-rfc-closure.md)に従って②④へ横断確認を割り当てる。③は0019、①は通常workerと統合後の最終照合を担当。[実証引継ぎ](../devnet/t13-market-rewards.md#market-79)は別判定。

### 2026-12-28　Codex③　clients68

RFC・ADR 0001、0003、0004、0008、0011、0014〜0016、0018〜0020。注文返金、選択口座、後続Jobの親と再編を照合。発効条件は維持。 LLMarket e931f6df27、Studio 945b343。[適用順、回帰と再開条件](t13-client-bid-refunds.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients69

RFC-0019の外部読取・型付き原因・送信予約・選択履歴をRFC-0001、0007、0015、0016と照合。統合版の公開世代検査、支払再確認と③の後続観測を合わせる手順を記録。 LLMarket 722d9d78b8、Studio 10e9de4。[要件、変更先、統合手順、回帰と再開条件](t13-client-acceptance-windows.md)。実行検証は未実施。

<a id="integration-80"></a>
## 統合80　2026-12-28　後続認証の不足、TB1再提示、EXEC予約と市場の履歴

LLMarket `460dfa9ac0` → `0d85abaf0e` → `dd895ef3e3` → `775ee2566a`。Studio `0bf6aa8` → `ee743ab`。T13新規Genesisを前提に既存契約、制御枠、公開発効、REVIEW_HOLDを維持した。

- [RFC-0006](t13-tb1-closure-matrix.md)　役務の開始と再提示で認証済みの起動原本、任期、4席の原資、消費キーと容量を再照合。独立保管先、収録枠、②の復元、④の発効版が照合待ち。
- [RFC-0014](t13-exec-closure-matrix.md)　SCHEDULEの容量は設定されたTB1方針から取得する。現用実体と世代を確認し、古いテンプレート予約を解放する。現行のEXEC連続上限は63秒で、全体の1 BPSは未達。
- [RFC-0015](t13-settlement-closure-matrix.md)　最小検証の後続認証を調べ、確定分と進行中分の不足を分ける。通常のJob巡回を同じターンに一度だけ前倒しできる。個別の署名・役務・資金の検査を維持。運転開始前に最後のJobまで独立して実行できるかの総合判定は残る。
- [RFC-0016](t13-market-closure-matrix.md)　非締切時に連続注文が少なければ既存の索引から失効候補を読む。復元時のDAA超過と早すぎる失効を検査する。締切時・連続注文多数などの全件走査と負荷測定は引き続き対象。
- [RFC-0019 clients68](t13-client-bid-refunds.md) と [clients69](t13-client-acceptance-windows.md) の固定末尾を統合。LLMarket `4a58421d82`、Studio `10e9de4`。①③で競合した7ソースと管理文書2件を解消。CLIとRPCが受理後の板から元の注文を特定し、前後それぞれで返金と期限を照合する。役務報酬の支払いが受賞より後なら支払側の選択親で後続Jobを照合する。外部事業者との実際の受領照合は別途必要。

[次の実証](../devnet/t13-market-rewards.md#market-80)で同一候補の合否を判定する。今回の構文確認は実行を伴わない。

<a id="integration-81"></a>
## 統合81　役務・市場・搬送・後続原資と契約の照合

LLMarket `5332e14bb7` から `a03ce404a4`。③ `dcab64a1d5`、② `f0b4876147`、④ `77d9bf7998` まで統合。Studioは `0e696e6` を `1033151` で統合した。後続の専用枝の変更はこの集計に含めない。

- ① `be7f902590`、`a5c6436831`、`e96861553c`。[TB1](t13-tb1-closure-matrix.md)の原本と先行準備、[EXEC](t13-exec-closure-matrix.md)の中継、[決済](t13-settlement-closure-matrix.md)の後続原資と認証量、[市場](t13-market-closure-matrix.md)の注文期限索引を更新。将来の容量、末尾Jobの資源、注文処理の残る全体走査を追跡する。
- [資料供給と精算](t13-recovery-closure-0010.md)の終了と全額、[契約と発効](t13-contract-closure-handoff.md)の旧認可・旧CLI、[クライアント](t13-client-execution-contracts.md)の未接続を[担当表](t13-rfc-closure.md#handoff-81)で分担。担当別の実装確認件数は全体の完了率に換算しない。

<a id="integration-82"></a>
## 統合82　常駐Jobの準備、役務交代、市場照会

① `c8c4ee57ac` で[準備済み周期と保管余力](t13-settlement-closure-matrix.md)、[役務応募前の入力再確認](t13-tb1-closure-matrix.md)、[所有者別の注文と複数市場の拘束](t13-market-closure-matrix.md)、[資料搬送の事前確認](t13-delivery-preflight-82.md)を接続。後続資源は現見積に基づく診断。実配置の自動収集、全役務の将来枠、末尾までの支払可否を引き続き追う。

LLMarketに② `ad2d1dc6db`、③ `cfb0b566fd`、④ `334fbad491` まで統合し `6aed094fa1`。Studioは `fbc4d31` を `401dd0d` で統合。元の入金と精算履歴、再取得の費用、選択済みnonce、旧CLI生成経路の除外、認証済みスロットと元の試行の対応を含む。[静的な集計範囲](t13-integration-status.md#progress-82)と実機判定を分ける。

<a id="integration-83"></a>
## 統合83　2026-12-28

[静的確認の集計](t13-integration-status.md#progress-83) ／ [実証の引継ぎ](../devnet/t13-market-rewards.md#market-83)

- ① b8a7333b76 で[TB1待機](t13-tb1-closure-matrix.md)、[市場の署名再利用と容量](t13-market-closure-matrix.md)、[通常再送と有界成熟照会](t13-settlement-closure-matrix.md)を修正。追加回帰定義12件。全候補の実稼働、将来収録の保証、最後のJobまでの独立資源は未確認。
- ② 345b9eeba9 と 190a3aae6c を統合。[復元の残件](t13-recovery-closure-open.md)と初回EXECの観測条件を引き継ぐ。
- ③ 627472dc6a と a24b11e604、Studio 623ced0 と b18128a を統合。署名済みGC2の再読とローカル容量の判定を[操作記録](t13-client-certified-attempts.md)で追う。
- ④ 00441f3e8b を含む 61d47d36e9 まで統合。[主担当10 RFCの417件](t13-contract-closure-matrix.md)と[回帰索引](t13-contract-closure-handoff.md)を確認。索引49件は統合先の指定ファイルに各1定義、基点8b22eee254の同じ場所に各0定義。[次の7行](t13-codex4-market-accounting-goal.md)は市場台帳から移管する範囲。実装の重複を避け、各行の接続判定は統合後に更新する。

<a id="integration-84"></a>
## 2026-12-28　統合84

[集計](t13-integration-status.md#progress-84)・[実証引継ぎ](../devnet/t13-market-rewards.md#market-84)。T13新規Genesisの実装。公開値とREVIEW_HOLDは維持。

- ① 78588359f5 は[後続Job](t13-settlement-closure-matrix.md)の原資見積りを選択親の引当後の予算と照合。1b9775a2cf は[TB1](t13-tb1-closure-matrix.md)の起動・復旧期間の容量、[市場](t13-market-closure-matrix.md)の同時上限、[EXEC](t13-settlement-dag-84.md)の署名別の重複判定を修正した。回帰定義14件を追加した。
- ② 88f1c741e6 までを60ec533674で統合。[資料の精算](../../consensus/core/src/palw_state_v2/positive_assignment_funds/settlement.rs)、Court・BMR1の再生、[常駐Jobの原本](../../misaka/palw/remote/src/delivery/runtime/selected.rs)を取り込んだ。選択親での余力試算、実際の搬送予約、署名前の再照合は別処理。
- ③ f29b2f7487 までを95d54742b1、Studio 73a8655 までをae717afで統合。[外部Jobの資料](../../misaka/palw/remote/src/review_delivery.rs)、[支払照合](../../misaka/palw/sdk/src/moe3_settlement/payments.rs)、[CLIの再開](../../misaka/apps/cli/src/paid_submission/manual_job/dispatch/recovery.rs)とStudioの売り手受領表示を含む。未実証。

<a id="integration-85"></a>
## 2026-12-28　統合85　T13新規契約の採択

[27件の要件IDと対応節](t13-spec-decisions-85.md)に従い、`27100e304e` で7組のRFC・ADRとRFC-0020を更新。[集計](t13-integration-status.md#progress-85)の同じIDを実装残へ移した。決定だけで実装確認に加算しない。②の引継ぎは `1320946af4`、③は `df80ef427d` とStudio `a869dd1` に反映。実動・公開は別判定。

各入口は元の受付契約と選択枝から版を解決し、新しい上限・予約・支払を保存・復元時も再照合する。制御枠に市場注文を同載する案は未採択。暫定と正規の速度は[別に測定する](../devnet/t13-market-rewards.md#market-85)。

<a id="integration-86"></a>
## 2026-12-28　統合86　T13の市場設定と発行境界

[会計照合](t13-market-review-86.md)、[EXEC](t13-exec-closure-matrix.md)、[集計](t13-integration-status.md#progress-86)、[次会期](../devnet/t13-market-rewards.md#market-86)。

- `115a41e2b7` と `c17d950513` で④の実装・引継ぎ、`0ef984a91c` で開設履歴を補強。`da1662db13` と `077a3f5b90` は②の `5e3d0b34a5` まで、`1981328f79` とStudio `c76b36d` は③の `eee119ed44` と `dbd4e40` まで。
- `dd7303e270` は明示のTX拡張（Borsh 3/4）、Minimal v7、隔離ラッパーv7。網・Genesis・板をTXと日程へ結合。旧v6・旧600枠と混同しない。発行と実供給の前後、失効済み子の復元、14資源上限と同時予約を接続。資源のホスト横断集計と再試行の累積は未完。
- [現行の上場処理](../../consensus/core/src/palw_state_v2/moe3_order/batch/venue.rs)にはv6用の欠落扱いしかない。RFC-0016 §11.7.2に従い[起動時検査](../../consensus/core/src/config/params/validation.rs)でv7を拒否。独立供給・凍結・価格帯・表示が揃うまで発効しない。[④向けの追加Goal](t13-codex4-listing-goal.md)に実検査への差替えを含める。

<a id="integration-87"></a>
## 2026-12-28　統合87　後続Job・受賞権利・復元・クライアント

T13新規Genesis向けの静的照合。対象はLLMarket `984af4148e..d2ce646c82`、Studio `c76b36d..e3250e7`。[集計](t13-integration-status.md#progress-87) ／ [次回の検証](../devnet/t13-market-rewards.md#market-87)。

- ① `17d89f2fb6` は通常の未署名候補で競合する手数料入力を先送りし、将来分の独立搬送入力と転送計画を照合する。`a51a69cdbf` はGC2のWork消費、復元後の元Attemptとclose・slot、非選択Minimalの全額留保を補強。[決済台帳](t13-settlement-closure-matrix.md#settlement-87)に観測項目と回帰名を記載。窓外の将来役務と最後の報酬決済は未確認。
- ② `ba55d5c465`、`a553f715dd` を `7ff3d760c5`、`4c0c9610e2` に統合。①の `9955561a5f` で[返却先照会](../../rpc/grpc/core/src/convert/message.rs)の誤幅・不正文字を拒否。回帰は `utxo_return_address_requires_a_full_transaction_id`。[要件別の再集計](t13-recovery-review-87.md)と[引継ぎ](t13-recovery-closure-handoff.md)を照合した。追加のCourt処理や資料役務の終端判定は通常の一括反映まで未接続の箇所が残る。
- ③ LLMarket `69ae8ea45f`、`06fb2c9d8c` とStudio `722ffc4`、`6f77a61` を統合。取消の[原本](../../rpc/core/src/market_order/cancellation.rs)、[支払予約](../../misaka/apps/cli/src/market_payout/dispatch/inventory/escrow.rs)、[受領時の再計算](../../misaka/apps/cli/src/paid_submission/falcon/outbox/receipt/estimate.rs)とStudioの表示を含む。外部履行の公開条件と実測は保留する。
- ④の[上場受付](t13-codex4-listing-goal.md)は別作業。発効条件、供給契約、公開設定を本統合で変更していない。

<a id="integration-88"></a>
## 統合88　EXEC供給と④の上場受付

`78e1812cef` → `8a4962a49b`。[RFC-0014の実装と回帰](t13-exec-closure-matrix.md#exec-88)と[④の担当境界](t13-codex4-listing-goal.md#resume-88)。16ファイルをRust構文解析し、新規回帰12件の定義を確認。GPT APIは4件完了、合計6,534トークン。内訳・ハッシュ・採否は作業環境の `../evidence/integrated-operations88/` に保存。型検査・実動・公開判定は未実施。

<a id="integration-89"></a>
## 統合89　後続Job、上場供給、履歴とクライアント

- ① 8cefc42e75 で[後続の原資と利用可能な役務](t13-settlement-closure-matrix.md#settlement-89)を照合。現在の見積もりと将来試算を分離した。
- ④ da7c2ca9de、eea8a71ed2 の[専用上場乱数](t13-listing-handoff.md)を統合。① 09c236eee2 は同時保持容量と未発効板ID、d9d7b96ef1 は選択履歴の照合とGC2の親選択を修正。旧v7候補を再利用しない。公開設定と発効に変更なし。
- ② 63ca6b3ba3 までを b354ad6f1a に統合。[復旧台帳の未接続先](t13-recovery-closure-handoff.md)を維持。③ 1fbfb76168 とStudio 87922df までを b79cebac06 と2d146aa に統合。Genesis由来の規則と後続支払の照合を反映。[追加分担案](t13-codex2-client-evidence-goal.md)は未着手。
- LLMarket 779d05f577 以降のRust 160ファイル、Studio e3250e7 以降のRust 8、TS/TSX 13の構文と差分を静的確認。型検査、ビルド、回帰実行、実DB、署名、資金・公開操作、pushは未実施。次回は[同一会期の46行](../devnet/t13-market-rewards.md#market-89)を維持する。
- 統合①の合成例reviewは主担当、room、carrier、watchの各1件完了。入力787、出力7,880（うち推論1,959）、計8,667、推定0.321496米ドル。ハッシュと採否は作業領域の evidence/integrated-operations89 各担当のnotes.mdに記録。API回答の自動実行と独立監査扱いなし。

<a id="integration-90"></a>
## 2026-12-28　単独統合後の実装

- 3348328632、4f6cd4595b。後続Jobの見積もりとworkerの受付でVSS・上場の既予約分を照合。後続の搬送UTXO、手数料、公開と保管の枠、利用済みと未使用の交換窓を順に突き合わせる。確保できた先頭区間と最初の不足を分ける。受賞監視は同じ高さの枝の差替えでも再確認する。最終Jobまでの支払原資の実拘束は未証明。
- b2895a2b3f、188e372b7d、b4592e2171、1fb6e06056。Job目標、Genesisの分類とv7資源量、GC2同一公開世代、EVM入金、証拠、搬送、TB1とCLIの呼出先を修正。隔離向けの型検査記録は[統合90](../devnet/t13-market-rewards.md#market-90)。
- b467a3558a、fe5e92e746、Studio 5c027d9。v6の注文ごとの仮拘束、解除、約定順と返金を区別。RPCの読取世代、tip、受理と効果を照合し、不一致の明細はCLIが確定扱いで出さない。Studioは注文の署名者、DAA、刻み、残額、後続のmaker受取を照合する。操作履歴への切替時に残高フォームが残った不具合を修正。旧応答で不足する明細を補完しない。
- c9770eae5e。[RFC-0010終端の照合](t13-recovery-closure-0010-terminal.md#close-90)。全額支払には新契約の受付、役務明細・一回消費と実支出の同時保存が残る。

[統合版の対応](t13-integration-status.md#progress-90)。作業中のRustの型検査と実動は固定候補と区別する。
