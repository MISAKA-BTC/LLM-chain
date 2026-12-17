# T12残実装の統合記録と検証入口

2026年12月9日 JST。対象は既存の `mac-devnet-2b67d21d6` 作業ツリーへ追加したT12ソース。T13の移行・暗号更新と、未採択の600秒Final・6時間Court・7日無人運転は今回の対象に含めない。

**公開KEY06／PLAN6、有限の後続確認Work、I17の成熟時ExecCreditを通常経路へ接続する実装記録である。型検査・Rust回帰・候補ビルド・新差分での実台帳検証は未実施。公開testnet-12への配備・Fence有効化は保留を継続する。** 各段階の確定結果は [PLANS.md](PLANS.md) と [公開までの残作業](PUBLIC_RELEASE_REMAINING.ja.md) に記録する。

## 1. 実装範囲と通常経路

| 残件 | 接続した入口・処理 | 保存・復旧と観測 |
| --- | --- | --- |
| 公開KEY06／PLAN6 | `palw gc2-activation prepare/inspect` → 通常override → `PublicActivationV1` → 同一プロセスの4 DB bootstrap監査 → 通常holder・KEY06・PLAN6・受付 | 明示した前任Params、native public activation row、署名対象のactivation ID。snapshot・rollback・retained Originalで同じscopeを検証し、`gc2-profile-v1` RPCで観測する |
| 初回決済のための後続Work | `mining mine-paid-series --quote` と既存有限worker → 元Original／Claim・selected Award・自身のGC2認証の確認 → ROLE・P2・PLAN6・DEAL2・原資・feeの照会 → 通常EXEC署名・再開 | 既存outboxと非巻戻しjournal、manifest・元入力・実assignmentの固定。native first maturity、実決済、POSITIONを照合する |
| I17 | 明示的な既存 `palw_exec_schedule` → 既存SCHEDULE・RateClock → 正常なGC2経済成熟 → ExecCredit | 元Workと権限を照合し、一度だけnative credit rowを作る。通常delta・restore・reorg検査を使う |
| 資金見積り | `wallet quote-send` → 通常の公開UTXO・拘束・native fee/mass計算 → `wallet send --quote` | 支払元・送付先・金額・元入力・選択点・Params／schedule・上限を保存し、鍵読込前と署名前に照合する |

実装は既存の通常部品を使う。初期の公開設定値、発効DAA、public cohort、資金、未来の署名権をソースの既定値として選ばない。旧契約の元期限、責任、署名、清算、履歴再生を維持する。

## 2. 公開設定の準備

公開capabilityは、実際のT12 network／genesis、P2 manifestとbootstrap commitment、最初の未署名successor、前任assignment／世代、既定日程規則、Court policy、共有供給量を束縛する。旧manifestのframingとIDは変更せず、追加のactivation IDをParams・native row・KEY06 consentに結び付ける。

前任Paramsは実際に使用した設定を明示的に保持する。現在設定からcapabilityを除いた値を「履歴設定」と推測しない。前任から許す差は公開capabilityと、bootstrapより後に発効する初回のI17追加のみ。既存I17の交換・削除、旧Court、common-duty、手数料、blockrate等の変更は拒否する。将来の公開Fenceは発効前のconsensus identityから正規化して除外するが、完全なParams／schedule IDは設定を束縛する。

公開v1は段階的な採択を前提とする。監査する前任状態には通常CommonRole／Court設定と、実際に選択された未署名successorが必要である。これらの値や初回CommonRoleの成立をCLIで作り出すことはない。

### オフラインCLI

以下は実装されたコマンド形式であり、この記録では実行していない。大文字のパスは審査した実ファイルで置き換える。

```bash
misaka --network testnet-12 \
  --override-params-file HISTORICAL_OVERRIDE.json \
  palw gc2-activation prepare \
  --manifest CANONICAL_GC2_MANIFEST.borsh \
  --rules PUBLIC_SERVICE_RULES.json \
  --out NEW_COMPLETE_OVERRIDE.json

misaka --network testnet-12 \
  palw gc2-activation inspect \
  --input NEW_COMPLETE_OVERRIDE.json
```

I17を同じ候補へ明示追加する場合は、prepareに `--schedule-policy INDEPENDENT_I17_POLICY.json` を加える。省略時は前任の設定を保持し、I17を暗黙に有効化しない。

入力は上限付きの通常ファイルとして一度読み、その実バイトからSHA256を記録する。prepareは通常のParams生成・override・検証を通し、前任設定を含む完全なoverride JSONを新規保存する。既存の出力は上書きしない。inspectは完全な正規exportと照合し、未知のキーや部分的なoverlayを完全な公開設定として受け付けない。

`rules` JSONはsnake_caseで次を必須とする。未知のフィールドを拒否する。

| フィールド | 内容 |
| --- | --- |
| `version` | 対応するPublicServiceRules版 |
| `first_assignment` | 採択対象の実際の未署名successor |
| `predecessor_assignment`、`predecessor_generation` | 実際の前任 |
| `default_rules_version` | 採択済みの既定日程規則版 |
| `court` | 全フィールドを指定する既存 `winner_clock::Policy` |
| `shared` | `positions`、`total`、`ordinary`、`retained_bytes`、`io_available`、`transport_available` |

`total`／`ordinary` は既存SharedSupplyの6軸の順序をそのまま使う。数値や軸の意味をCLIが独自に変更しない。CourtとSchedulePolicyの厳密なschemaは各native型を再利用する。出力にはactivation／profile／Params／schedule／identityの各ID、元入力のSHA256、canonical activation bytes、審査対象の復号値を含める。

このCLIはNodeへ接続せず、鍵・署名・支払・DB監査・有効化を行わない。

### 通常Nodeのbootstrap監査

通常の `--override-params-file` に加え、次の一対を必須とする。

```text
--palw-gc2-bootstrap-inputs=ABSOLUTE_INPUTS.json
--palw-gc2-bootstrap-inputs-sha256=EXACT_INPUT_SHA256
```

監査だけ行う形式は `--palw-gc2-bootstrap-audit-only` を加える。実際に4つの異なるnative DB、元の署名journal、保存material、必要なcaptureを読み、前任Params／schedule・bootstrap commitment・責任・実保存資料を照合する。入力schemaは既存version 1のSourcesを使用する。DB等のパスはcanonicalで、元journal baselineには別の内容pinを指定する。

通常起動は同一プロセス内での監査成功後だけ内部proofを設置し、holderと書込みconsensus DBを開く。過去の監査JSONや別プロセスの成功では代替できない。再起動・初回IBDのため、前任4状態と元の保持証跡を利用可能なまま保存する。

audit-onlyは対象DB・journal・materialを書き換えず、proofを設置せずに正常終了する。通常ログやhost resource ledgerは初期化され得る。入力の `inventoryReport` を指定すれば新しい監査出力を作成・fsyncし、既存ファイルは上書きしない。繰返し使う入力ではこのフィールドを省略してstderrへ出すか、別の出力先を持つ入力を新たにpinする。

drill salt／keyring exportと公開bootstrap指定を同時に使う組合せは、drillの鍵出力処理より前に拒否する。

## 3. 有限の後続確認Work

既存 `mine-paid-series` のmanifestに任意の `follow_on` を追加する。元Originalの保存済み通常packet、正確なClaim、認可済みのローカル `until_daa` を指定する。`require_exec_credit` は既定falseで、trueの場合だけ実際のnative credit receiptを完了条件に加える。

各jobには既存の登録・採掘認可と `role_inputs` を指定する。公開入力はowner grant、PANEL specs、PLAN draft、policy、service funding、PLAN／DEAL／通常C1用fee、受理証拠用PLAN／DEAL packet、4 dealer Bondである。秘密鍵ファイルは署名前見積りの入力として開かない。

最初のjobは実際の `successor_of` を指定する。後続jobは例えば `"assignment": {"successor_of_job": 0}` とし、job 0が耐久保存した実assignmentの後継を通常resolverで探す。自己・未来参照、重複selector、64件超過を拒否する。未来のcohortやcertificateをローカルで生成する指定ではない。

manifest内の相対パスはmanifestの所在を基準にする。既存認可JSON内部のパスは通常CLIと同じ作業ディレクトリを使い、そのディレクトリと入力内容も再開時に固定する。

```bash
misaka --network testnet-12 \
  --override-params-file REVIEWED_OVERRIDE.json \
  --rpc AUTHORIZED_RPC \
  mining mine-paid-series \
  --manifest AUTHORIZED_FINITE_JOBS.json \
  --outbox EXISTING_OUTBOX \
  --checkpoint REVIEWED_CHECKPOINT \
  --quote
```

隔離環境では、従来どおり実際の隔離profileと既存のprivate CLI設定を指定する。公開T12用設定を隔離genesisへ流用しない。

`--quote` は元Claim、実assignment、必要な公開ファイル、native PLAN6／DEAL2受理、資金・fee cap、実際に受付可能なEXEC closeの見積りを返す。まだ作られていない将来の公開入力は、必要なパスと通常の準備入口として示す。ファイルの存在だけをnative受理と数えず、本文のsource blockと実際のaccepting blockを分けて認証する。

通常運転では同じ認可を用い、運転担当が `--quote` を外して既存workerを動かす。署名前に元の入力・選択点・上限を再確認する。再開時は既存の署名済み登録を通常resumeへ先に渡し、fresh jobの停止判定で既存の責任を捨てない。待機中も元の登録期限とEXEC窓を検査する。

新規受付の停止は元Claimのnative first maturity・終端・ローカル期限で判定する。job数、証明書数、受賞だけを決済完了と数えない。完了には実際のfilled settlementと対応するPOSITIONのnative会計を要する。I17 creditは別のnative receiptとして記録する。

### 資金の署名前見積り

`wallet quote-send` は支払元を公開アドレスで指定し、native ML-DSA-87の脚本長、通常のUTXO選択、拘束・成熟条件、手数料、compute／storage／transient massを計算する。

```bash
misaka --network testnet-12 \
  --override-params-file REVIEWED_OVERRIDE.json \
  --rpc AUTHORIZED_RPC \
  wallet quote-send \
  --from AUTHORIZED_PAYER \
  --to REVIEWED_RECIPIENT \
  --amount REVIEWED_AMOUNT_IN_BILI \
  --maximum-fee-sompi APPROVED_FEE_CAP \
  --out NEW_UNSIGNED_QUOTE.json
```

送金時の `wallet send --quote NEW_UNSIGNED_QUOTE.json` は、その時点の通常見積りと完全一致することを鍵読込前と署名前に照合する。古い選択点、入力、金額、Params、上限の変更は拒否し、再見積りを要する。`--yes` の既存broadcast条件と、元の支払権・用途・上限を維持する。見積りを作ることは支払承認ではない。

## 4. 現行容量の成立性

通常の新規targetと、その後に開く3つの確認Workを順番に登録する経路には、既知のmaterial容量不足がある。採択済み確認仕事量6・深度2に対し、現行targetの1 Workあたりの重みは2であるため、少なくとも3つの別の認証Workと、元Awardを含む2つ以上の後続EXECアンカーが必要になる。

P2独立性から1 poolには最低9 full replayが必要である。署名済み契約の固定部分だけでも1 poolは180,577,897 B、4 poolは722,311,588 Bで、640 MiB（671,088,640 B）を51,222,948 B超える。実descriptorからの投影はさらに大きい。元の保持期限中に先行資料を解放する根拠はなく、現行profileに一律6時間後の解放はない。

これは上記の新規順次経路に対する下限で、あらゆる過去の登録・future anchor構成を否定する一般証明ではない。資金追加だけでは解決せず、資料枠だけの増加でも同時役務の検証容量を満たすとは限らない。新しい数値・保持条件は今回採択していない。通常のnative quoteが拒否した場合は要求量・予約・上限を示し、既存義務を保全する。

計算と独立reviewは [成立性の追記](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/independent-review/follow-on-material-20261209T103851Z/ADDENDUM.ja.md) と [修正選択肢・未採択](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/independent-review/follow-on-material-20261209T103851Z/CORRECTIVE_OPTIONS.proposal.ja.md) を参照する。実際の新規4 poolの成功／拒否実験とは区別する。

### 4.1 POSITIONまでの容量経路を追加（2026-12-09）

上記の不足に対し、既存P2を維持する明示的な後継capacity descriptor、旧4相と新8/12/16相の共存、長い新規Court予約、KEY06規則版2・PLAN6の世代別policy、通常quoteのP2全需要計算、有限後続Workの同一親合算を実装した。[実装記録](T12_POSITION_CAPACITY_IMPLEMENTATION.ja.md)を参照する。

37 Rustファイルの構文解析と静的レビューまで完了し、型検査・Rust回帰実行・候補ビルド・新候補native quote・実POSITIONは未実施。容量値は既定Noneのままであり、新しい1 GiB・period8/16等の例を稼働中の契約へ適用していない。

元targetが旧R11で先に受理された場合、全4poolを新clockと仮定した8相案は使えない。旧4相2件＋新16相3pool＋dealer2枠の回帰ソースと、元targetの旧verificationを保った算術例も追加した。実際の選択状態から全TB1・dealer・metadata・資金を含む通常見積りを行う工程が残る。

## 5. I17の境界

既存SCHEDULE／RateClock／ExecCreditの有効化は明示する。GC2の遅延決済では、認可されたモデル・Bond、元Workの消費、selected EXEC close、正確なfirst maturityを通常のnative経路で検査し、一度だけcreditのexpiry rowを保存する。再観測によるexpiry延長、成熟済みWorkの走査による後付け発行、現在の権限から過去の適格性を推測する処理は追加しない。

SCHEDULEが無い既存I16経路は従来の動作を保つ。新しいpublic activation rowを読む場合だけ、その有界な実バイトの検証・heap費用を課す。旧Noneのauthorization read boundを一律に増やさない。

## 6. 検証・引き継ぎ

統合後のRust差分73ファイルは、2026年12月9日にすべてRustfmt parse-onlyを通過し、処理前後のソースbytesも一致した。これは型検査ではない。[構文解析記録](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/t12-remaining-implementation/consolidated-parse-only.json) と [レビュー対象の全差分・入力manifest](../t12-candidate-88501446/rdc-p2-live-blue3710/release-followup-20261209/default-schedule-execution/t12-remaining-implementation/review-candidate/review.json) を参照する。原作業ツリーのHEADとindexは維持し、今回の追加差分は保存済み基準manifestに対して切り出す。

静的レビューでは通常featureへの到達、呼出し側、型付き保存形式、署名対象、同じ親・予約からの日程判定、元契約との境界を照合する。Rustfmtのparse-onlyはソースを書き換えずに構文を読むもので、型検査・テスト成功とは別の記録にする。

用意した回帰は、公開descriptorと前任設定の差分制限、None／将来Fenceのidentity、KEY06親proposalとconsent scope、PLAN6、snapshot／rollback／wire framing、通常起動引数、GC2 first maturityとcreditの一回性、有限jobの認可・期限・資金・quote、wallet quoteのnative fee/mass・古い入力拒否を対象とする。

ビルド許可後の一括検証対象は次のとおり。ビルドごとにソースcommit、入力digest、Cargo.lock、toolchain、features、target、埋め込み40桁commitと成果物SHA256を記録する。

| 工程 | 対象と判定 |
| --- | --- |
| 通常経路の型検査 | `kaspa-consensus-core`、`kaspa-consensus`、`kaspa-rpc-service`、通常 `kaspad`、`misaka-cli`。公開機能をprivate featureなしで確認 |
| 対象回帰 | 上記新規境界・異常系と、既存のGC2・TB1・Court・MOE3・exec_schedule・保存／復旧・Params／fork試験。実行した件数と既存ignoredを記録 |
| 隔離互換 | 同じソースの既存private Node／paid-devnet CLI構成で型検査・必要な回帰。公開用成果物とfeature／digestを区別 |
| 候補作成 | Macの必要なNode／CLIとnative Linux x86_64 muslの通常Node／CLI。EVM・PQ・overflow条件を維持し、重い処理を主担当が直列化 |
| 既存T12の保全 | 同じ最終Linux候補で保存済み正規履歴、更新、cold restart、復旧と既存資産・未決責任を再照合 |
| 新規経路 | 運転担当が管理する既存隔離4台で、同一ClaimのOriginal・G14・GC2・Final・受賞・成熟・MOE3・POSITION、保持期限、restart・reorg・IBDを実測 |

`bc45dc21e16bc110792a96fb3c28e9d124d7dcfa` の既存型検査・Rust回帰・Mac／Linuxビルド・正規T12履歴の更新と復旧は比較基準であり、この追加ソースの合格証跡には流用しない。

[AGENTS.md](AGENTS.md)「testnet-12 有償Claim・G14・Final Goalの実行規則」は、全実装・試験準備の統合後に対象ソースとビルド範囲を提示し、そのビルドへの明示許可を得ることを要求している。この規則は `cargo check`／`cargo test`／補助ツールも含む。公開配備・Fence採択はその許可とは別である。

隔離4台の時計・署名・送金・ノード操作は、利用者の指定に従い進行中の切替を開始した運転担当へ統一している。このセッションはソース実装・独立レビュー・許可範囲の検証を担う。
