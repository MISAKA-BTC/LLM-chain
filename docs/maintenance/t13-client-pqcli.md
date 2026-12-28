# T13 D07 認可の CLI 接続と受領確認

**2026-12-28 [clients51 の実装と引継ぎ](t13-client-completion.md)**　旧版の複数ホーム未対応の記載を更新。Unixの共有予約に加入したCLIは所有者と操作種別ごとにCarrier・EVM nonce・所持原本の枠を保護する。異なる公開世代の過去資産を合成しない。未登録端末と巻戻しの排他、独立復旧の発効は未解決。 実行検証は別担当。以下の旧記録は各対象版の時点を示す。

2026-12-27、clients43/pqcli。LLMarket HEAD `56909e71efc5052f6462d2f4ecb2be73b00ad9a4`、比較元 `7713ee77590bc897b4c396756b69edbe231a9558`。担当開始時に falcon.rs、account.rs、native.rs は比較元と一致。新規 outbox.rs と outbox/receipt.rs を含む作業ツリーで記録した。Studio HEAD `a79f6e5e6c09ea08572041616bb26358af71d4ad`、比較元 `f11b07895d3341028cbd174ff9c8920728421845`。Studio、wallet_auth.rs、合意処理、公開設定の編集なし。

根拠は [RFC-0001 §§10–11](../rfc/0001-principles-and-governance.md)、[ADR-0001](../adr/0001-principles-and-authority.md)、[RFC-0019 §§5–7](../rfc/0019-clients-rpc-and-diagnostics.md)、[ADR-0019](../adr/0019-clients-and-cause-preserving-diagnostics.md)、[PQ 管理表](t13-pq.md)。発効点は読取先が広告する値だけでは決めず、既存の reader_launch と選択ヘッダで照合する。以下は Unix の `misaka wallet falcon` からの経路。隔離版 `wallet native-pq` は従来の feature、genesis と loopback の制約内で status、account、review-emergency、receipt に限定する。

| 操作と入口 | 要求・確認 | 署名、復元後の結果と回帰 |
|---|---|---|
| D07 [status --owner](../../misaka/apps/cli/src/paid_submission/falcon.rs) | op 243 の直親・root と paid-pq-account-v1 または paid-native-pq-account-v1 の先端・owner・DAA・内部アドレス・世代・鍵・二署名条件を別表示。head と parent の時点を区別。既存の activation、registerFrom、spendFrom に従う | 凍結中にも normalActive、旧権利の予約、depositLocked、positionOrSettlement を読める。発効前の selectedPostState は null。署名なし。既存 selected_falcon_quote_binds_nonce_balance_and_authority |
| D07 [account --operation register または rotate](../../misaka/apps/cli/src/paid_submission/falcon/account.rs) | wallet auth assemble の LMCAUTH1 原本を既存 pq_account_command で照合。通常登録は空き、旧権利、旧POSITIONと未決済、管理署名を確認。交代は既存鍵と新鍵所持、世代と保護条件を照合。独立の ML-DSA-87 fee、Mass、上限を確認 | --out に SignedStage を保存。--resume で原本を照合し、receipt の expectedAuthority と policyObservation を比較。キャリア受理だけで管理効果を断定しない。account_restore_never_reinvokes_the_signer_or_renews_an_attempt |
| D07 prepare、register | 登録開始後の LMCFKEY2。管理者の二署名と Falcon-padded-512 の所持、旧結合、期限を確認。高保護口座は通常 Falcon 経路から除外 | 所持署名と fee キャリアの記録を分離し、--resume は --secret と排他。世代交代・休止・根の相違で新規送信を保留。missing_or_consumed_account_grant_never_allows_dispatch |
| D07 call --quote-only、call、call --submit | LMC-EVM2。nonce・期限・wei・最大ガス費・サイズを整数で確認。送信先 eth_getBlockByHash と同高 eth_getBlockByNumber の32バイトIDを認証済み直親に対応付け、eth_chainId・pending nonce も再照合。確認不能なら送信しない | 見積りに秘密鍵・署名・保存なし。通常署名を authorize で自己検査。署名だけの出力は外部受渡し用で CLI の送信権を発行しない。--submit 時の未消費権は同一 --resume --submit でのみ再開。falcon_quote_never_takes_a_secret_or_submits、evm_destination_must_include_the_reviewed_parent_and_exact_height、falcon_response_id_must_match_the_exact_original |
| D07 review-emergency --owner と --freeze または --recovery | 認証済み直親で LMCFRZ01 バイナリの固定 roster・世代・発効境界、または凍結済みの LMCAUTH1 tag 2 の旧資格・新鍵所持・同一の保護条件を既存検査器で再照合 | 読取のみ。後継発効・独立搬送料・受付結果は不明。送信、凍結決定、通常署名への代替なし。receipt_and_emergency_inputs_cannot_authorize_dispatch |
| D10・D11 [receipt --owner O --operation ID --remember](../../misaka/apps/cli/src/paid_submission/falcon/outbox/receipt.rs) | 手数料キャリアは共通 service_acceptance で選択履歴、元ブロックと署名列、同じ先端での現行認可を確認。EVM は保存した生バイトの Keccak ID に対する GetEvmTxInclusionStatus と GetEvmTransactionReceipt の64バイト受理ブロック、index、選択所属と再読を照合 | 送信記録、保留、包含、受理、実行成功・revert を分離。--remember は接続先・原本ごとに前回成功時と比較。旧受理ブロックの撤回を確認して removed または reaccepted。古い応答や資料欠落を撤回にせず、前回記録を保全。pending_included_accepted_and_reverted_remain_distinct |

## 再開と検証担当への引継ぎ

1. [送信記録](../../misaka/apps/cli/src/paid_submission/falcon/outbox.rs) は `~/.misaka-account-v1/<operation>`。genesis、完全な owner と世代または nonce で操作を特定。ID は標準エラーと送信結果から回収する。送信先の digest、契約 ID、元の選択ヘッダ・親・両 root、DAA、承認条件と原本を固定。fee 入力は共有 grant_inventory で予約し、POSITION 旧予約も照合。秘密鍵を送信・保存しない。再開の fee 検証ではローカルの payer 資料が必要。receipt は鍵不要。
2. 次の[全46項目](../devnet/verification-46.md)の同一会期で、発効前・境界・後、登録、交代、旧鍵、保護口座、nonce 競合、凍結、旧権利予約を固定。CLI・Studio・Wallet・WASM・RPC が読める同じ owner、tip、profile の世代と残高を比較する。同期保留、同じ URL への再接続、同じ tip の import 世代変更では読み直す。
3. review、署名予約、署名保存、ready、dispatch、attempt、ack の各境界で停止。無送信を示す未消費 ready の場合だけ既存署名を一回送信可能。応答なし、ID 相違、権利消費直後の停止では新規署名・再送なし。--out 消失時に保存済み原本だけを再出力できること、二つの再開が競合しても送信が一回以下であることを照合。旧ファイルのみの場合は未送信と推測しない。受付応答、選択受理、再編、再受理、以前の受理ブロックが取得不能な場合を個別に比較する。

## 残件と判定

D07 は部分実装。現行の Snapshot に復旧申請、取消、元期限、後継発効、独立支払、旧権利別の原額・移行先・成立履歴がない。status の legacyAmounts、legacyMigrationReceipt、recoveryReceipt、recoveryWindow は null。版付きの選択親・root・owner・元世代・受付時契約・nonce・決議・撤回位置を伴う明示的な拡張と独立搬送の発効が必要。後継の決定や復旧・移行の実送信、旧鍵しかない資産の権利付与はこの経路に含めない。旧 RPC の不完全な必須行は照合不能。旧署名の紛失、所持署名完了から fee 署名保存前までの中断など、同一の送信可能原本がない場合は保留。別端末やバックアップ巻戻しを跨ぐ排他は未実装。

静的確認は呼出元・保存形式・差分・空白。全回帰、型検査、ビルド、実署名、送金、公開発効、配備は未実施。実測合格・公開発効の判定なし。

GPT API は pqcli 担当 tests、GPT-6.3 Astra high。合成例のみ。プレビューと送信時の SHA256 は `9756418a63cb93dfcc898b6c69d9e4d0be44e32b29dcde56d8ef749b44c64a2d`。完答、入力116、出力7,052（推論3,699を含む）、計7,168、推定0.283008米ドル。証跡は `../evidence/clients43/pqcli/{request,preview,answer,meter,usage.json}`。送信権欠落、接続先・genesis 不一致、返却 ID 相違、見積と再開の無署名を回帰条件に採用した。回答コードの実行・独立監査への計上なし。

## clients51　Falcon 支出、既決の凍結、旧 POSITION 受領

2026-12-27。専用ブランチ `codex/t13-complete-clients` の LLMarket `79663c7f69693ff20e50f08080cf0cbb59b5d91b` と Studio `4a7c01ef3bcaef6707a5604246c0b8cffc78a7d5` が開始点。以下は上記 clients43 記録への追加分。Studio 本体は別担当。根拠は RFC-0001 §§10–11、ADR-0001、[RFC-0015 §9.2](../rfc/0015-dag-blocks-and-settlement.md)、[RFC-0016](../rfc/0016-position-market-and-rewards.md)、RFC-0019 §§5–7、ADR-0019。全46項目での D07、D10・D11 と市場の D03 に関連する。合意書込、ネットワーク設定、権限は変更していない。

| 入口 | 要求と照合 | 再読込、状態と未実行の回帰 |
|---|---|---|
| [wallet falcon call](../../misaka/apps/cli/src/paid_submission/falcon.rs) `--owner O --manifest FILE --quote-only`、署名のみ、`--submit`、`--resume` | LMC-EVM2 の既存 nonce、expires、value、gasLimit、maxFee、priorityFee に `recipientOwner` を指定。送信先はネットワークと完全な owner ID から導出。認証済み親と選択先で双方の登録世代と凍結、通常支出境界、残高と最大費を照合。protocol、予約・固定 contract、0 wei、他の送信先との併記を拒否 | 既存 outbox に送信先 owner と登録行を結合。旧 destination と calldata の原本・操作 ID は維持。新規署名直前・送信直前・応答後に接続を再確認。期限も原本と照合。応答喪失時は同一 ID の receipt へ。再読込の signedCall は原本の nonce、送信先、wei、calldata サイズ。口座の増減を受領証にしない。回帰 `legacy_call_selects_only_the_canonical_writer_and_exact_deadline` |
| 同コマンドの [legacyPosition](../../misaka/apps/cli/src/paid_submission/falcon/migration.rs) | `legacyPosition` に model と recipient の完全な ID を指定。value は32バイトのゼロ、他の送信先指定は不可。移行済み市場、writer の発効、当該 EVM holder の旧持分が親と先端で一致する場合に既存 action 4 を構成。契約上、実行時残高の全量を指定した native 受取先へ移す | 見積りの observedWhole は受領額を保証しない。元の nonce、署名、受取先を保持。完了の確認は下記 receipt。データ欠落、受取先変化、期限相違で再作成しない。上記回帰を共用 |
| [外部 RPC](../../rpc/service/src/service/pq_account.rs) と [RPC Core](../../rpc/core/src/pq_account.rs) | GetPalwFenceSchedule の別 view `paid-pq-assets-v1` または `paid-native-pq-assets-v1`、key は `TIP:OWNER:BLOCK`（各128桁hex）。承認済みの各 Reader のみ。選択枝、import epoch、consensus instance、block、DAA、内部アドレス、凍結、旧持分、当該ブロックの全 writer ログ順と決済 seq、model、account、receipt index を照合。選択ブロック処理後の stateRoot と、そのヘッダの親向け headerPalwRoot、headerEvmRoot を分離 | 同じ tip と公表世代で v1 と拡張を再読。応答128 KiB、持分256行以内。超過や不完全な読みは保留。旧アカウント v1 の形式は維持し、拡張なしは不明。回帰 `selected_position_migrations_follow_all_writer_logs_including_other_owners`、`selected_pq_detail_separates_freeze_boundary_from_owner_recovery_and_reorg` |
| [wallet falcon status](../../misaka/apps/cli/src/paid_submission/falcon/account.rs) `--owner O`、`--at BLOCK`、[Wallet](../../wallet/core/src/utxo/context/authority.rs) と [WASM](../../wallet/core/src/wasm/utxo/context.rs) | 現在の authorization.assetDetail と CLI の historicalAssetDetail。Wallet の observe_pq_account、observe_pq_account_at と WASM の observePqAccount、observePqAccountAt は pinned contract、owner、後者は受理ブロックを入力。結果の assetDetail が対象時点。指定履歴が得られなければエラー | 通常の登録、鍵交代、nonce、支出境界は現在の選択先で表示。明細の legacyPositions、freeze、positionMigrationReceipts は明記した block に限定。DAA、世代、整数額を文字列で返す。再接続時は同じ契約と完全な ID で再要求。読み取りが送信権を生むことはない。回帰 `receipt_and_emergency_inputs_cannot_authorize_dispatch` と上記 RPC Core の回帰 |
| [review-emergency](../../misaka/apps/cli/src/paid_submission/falcon/account.rs) `--owner O --freeze FILE` | [記録済み決議](../../consensus/core/src/pq_accounts/wallet.rs) は元の signedParent、roster 世代、固定席順、発効 DAA、decision と署名群を照合。未決時は従来の直親に対する候補検査 | 署名群が同じ決議と一致しても個々の原本の包含は不明。発効前・以後で normalActive を切替。再編時は選択枝の決議へ戻る。回帰 `selected_stop_rechecks_roster_generation_and_survives_only_its_branch` |
| [wallet falcon receipt](../../misaka/apps/cli/src/paid_submission/falcon/outbox/receipt.rs) `--owner O --operation ID --remember` | 原本を元の DAA・genesis・chain・suite、発信者、nonce と再照合。現在凍結中でも履歴を読む。包含と receipt の同一性を再確認。成功した移行は、原本の calldata、tx ID、index、writer ログ、決済行の受取先と数量まで照合 | Filled だけが creditedRecipient、creditedWhole と creditedAtoms を返す。Refused は requestedRecipient と拒否コードを残し受領額は null。旧応答の positionMigrationReceipts は null。不一致時は前回の履歴を保持し再送しない。回帰 `falcon_migration_requires_the_original_transaction_index_and_recipient` |

確認担当は承認済み発効条件を備えた次会期に、既存の全46行計画へ次の観測を追加する。

1. 同一の profile、tip、owner を指定。発効前、発効点、交代直後、凍結直前・直後で CLI・Wallet・WASM・外部 RPC の登録、境界、旧持分、決議を比較する。指定した過去ブロックの凍結を現在の支出資格に流用しない。
2. 異なる owner のログに続いて同一 owner の移行成功・拒否を同一ブロックで読む。10,000 whole の受領は 1,000,000,000,000 atoms。拒否、revert、欠落では入金を加算しない。成功後の残高のみで受取先・移行完了を推測しない。他の受取先、同一 index の別 tx、古い tip、同一 tip の import 変更を混ぜた応答は保留にする。
3. 既存署名の保存直後、送信権消費直後と応答喪失後で再開し、再署名・再送の有無と receipt を比較。再編時は旧受理ブロックの選択解除を確認した場合だけ撤回または再受理を記録。履歴欠落・接続断・同じ URL への再接続では再読込する。

### 未接続と発効条件

- [Mainnet の承認済み記述子](../../consensus/core/src/config/params/pq_fence/mainnet.rs) は `APPROVED = None`。通常入口を実装したが公開未発効。新しい決議・復旧申請・移行権利を生成する機能はこの照会に含めない。
- LMCFRZ01 は ML-DSA-87 停止決議に限る。`review-emergency --recovery` は旧 LMCAUTH1 tag 2 の再検査で、独立 owner 復旧の検証・搬送ではない。旧命令の新鍵所持には停止対象の署名も必要。隔離用 recovery_window と recovery_fee だけでは通常受付できない。合意側には network/genesis、owner、登録世代と旧資格、停止対象と後継 suite の承認・発効、申請 ID・nonce・受付位置と DAA・原期限・取消・成立、後継鍵所持、独立 payer の制限付き原資・上限と消費を同じ選択履歴で保存、復元する版付き契約が必要。読取は TIP、BLOCK、owner、旧世代、request ID と両 root を結合し、status、receipt、Wallet の同一世代で再読する。供給前は independentRecovery の判定、手数料、取消、後継発効とも不明。
- 今回の action 4 は既存の EVM holder の旧 POSITION 引換のみ。RFC-0001 §10.6 の一般の旧 EOA、token、未決権利、UTXO の移行ではない。事前目録の選択基準点と root、旧権利 ID、原額、旧所有者の同意と新 PQ 所持、世代・nonce・期限、保全・凍結・移行の別、実際の受取先と受領額、受理位置の版付き照会が必要。予約アドレスから権利を推定しない。migrationComplete は不明。明細は選択状態と実行済みログを持つノードの応答に依存する。独立した receipts trie の再構築は未実装。複数端末間の Falcon 操作排他は共有予約に加入したUnixホームに限定する。
- 静的に呼出元、契約、保存形式、差分を照合。型検査、ビルド、回帰実行、実 DB、署名・支出、4ノード実測、公開発効・配備は未実施。D07 全体の完了、実測合格、公開発効の判定なし。

GPT API は clients51/wallet 担当 review、GPT-6.3 Astra high、合成例1件。プレビューと送信の SHA256 は `7f92c74afd50fe9eedb585eb41bded5819dc3372053d8d42675156a7f729623c`。完答、入力199、出力1,148（推論272を含む）、計1,347、推定0.047512米ドル。控えは専用 LLMarket の git-dir 配下 `clients51/wallet/{request,preview,reply,meter}`。別 view、tip・root・owner 照合、nonce と送信前後の再検査、独立手数料・移行資料欠落の保留を採用。payer と owner の一律不一致条件は採択根拠がなく不採用。回答の自動実行や独立監査への計上なし。

### clients55　署名控えと受領の撤回

[原本の照合、世代と回帰](t13-client-mixed.md)。送信権を発行しない控えからのreceipt、原署名時点のAccountとFalcon世代、旧POSITIONの移行明細、再編前の記録を照合。独立復旧・一般移行の合意要件は引き続き未接続。実行判定待ち。

### clients56　撤回記録の読取

[実装、回帰、再開条件](t13-client-execution.md)。Falconの手数料と操作予約を変更せずに照合。保存済みのAccount・EVM受領をStudioから読み、撤回、繰返し不在、再受理を区別する。独立復旧と一般旧資産の本体への依存は継続。実行検証待ち。


### 2026-12-28　Codex③　clients58

管理原本と公開手数料、凍結境界、受理元の署名バイト列、撤回後の同一実行と移行記録を照合。独立復旧と一般旧資産は引き続き本体契約に依存。[変更順、受入手順と残件](t13-client-ordered-writers.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients59

Falconの所持確認が完了し手数料署名が未着手の場合に限り、明示的な --continue-funding を追加。既存の --resume で再署名しない。EVM送信観測を保持。[変更順、受入手順と残件](t13-client-indexed-orders.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients60

StudioでFalconの口座と操作IDを接続設定別に保存・再照会。EVMスキップを選択実行と区別。独立復旧・一般旧資産は本体契約に依存。[変更順、受入手順と残件](t13-client-refund-payments.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients61

Falconの移行受領と撤回履歴を選択子・元操作で照合。Studioで設定済みの凍結・復旧候補を読む。[変更順、受入手順と残件](t13-client-order-credits.md)。実行検証は未実施。

### 2026-12-28　Codex③　clients63

Falconの所有者別検索、Account・EVMの送出消費、旧POSITIONの署名前数量と実行後の受領、凍結決議と後継候補を区別。独立復旧の搬送・発効は本体の契約に依存する。[対象版、復元手順、回帰と残件](t13-client-restart-credits.md)。実行検証は未実施。
