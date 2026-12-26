# T13 隔離Devnetの耐量子認可

[原則](../PRINCIPLES.md)と[RFC-0001 §10・11](../rfc/0001-principles-and-governance.md)、[RFC-0020 §12.7](../rfc/0020-devnet-release-and-migration.md)が基準。2026-12-26時点。実装調査は `0699f924d52fe322c2cdbfa0f093fdd42b63487a`。各行は **部分確認**。テスト名・関数名は追試の起点で、全経路の合格には同じ候補で右欄の実測を要する。T12既存原本の再読、T13新規の隔離試験、公開網への発効を区別する。

以下では C を `consensus/core/src`、A を `crypto/pq-auth/src`、F を `C/config/params/pq_fence.rs`、R を `C/pq_accounts/native/recovery_fee`、P を `misaka/palw` とする。

## 実装

| ID | ソースと照合点 | 残る確認 |
|---|---|---|
| PQ-I01 | A/lib.rs の verify は通常ML-DSA-87、独立SLH-DSA-SHAKE-256s、両署名を区別。C/pq_accounts.rs の LaunchRules::validate_pins とFの checked_t12_fence | 版付きcodec全消費先の未知suite拒否と旧bytes固定 |
| PQ-I02 | A/governance_draft.rs の FrozenDecision::transcript・verify_update と EmergencyPlan::verify_freeze。モデル票は C の MAD2 と別目的 | 正規roster両鍵登録から決定の一回取込、競合journal、undo/redo |
| PQ-I03 | C/pq_accounts/native.rs の digest・verify、A/account.rs の authorizes_spend、A/evm.rs の authorize | Miner、Panel、GC2、BFT、Court、TB1、Marketで選択親の同一policy世代を生成・受付・復元時に再検査 |
| PQ-I04 | R/acceptance.rs の verify・apply、ledger.rs、transport_v2.rs、transport_v2/owner.rs の Ledger と A/account.rs の recover、A/account/recovery_window/signed.rs の Terms::enroll・Selected::apply | ML停止中の通常搬送・限定fee・後継発効・復旧支出 |
| PQ-I05 | misaka/evm/core/src/pq_assets.rs の reviewed_contracts・eligible・register_for_mode。旧コントラクトの詳細は[ID29](t13-routes-23-33.md) | 旧session、permit、relay、bridge、proxy、EOA、強制入金と未審査コード全経路 |
| PQ-I06 | wallet/keys/src/kaspa_pq_wasm.rs の fromMnemonic、C/pq_accounts/wallet.rs、scripts/ops/testnet12_pq_prepare.py の capture と同 follow.py の collect | SDK・Wallet・CLI・Studio・監視RPCで同一の登録、交換、失効、復旧、送金 |
| PQ-I07 | Fの quorum_cost・relay_budget と R/transport_capacity.rs。scripts/ops/testnet12_pq_archive_probe.py | 最大実測、復旧負荷、長履歴、両OSの同一ソース、移行と独立監査 |

## 検証

| ID | 観測入口と部分試験 | 完了に必要な差分 |
|---|---|---|
| PQ-01 | Fの check_candidate_parent・prepare_step と C/pq_accounts/native.rs | RPC、mempool、P2P、block、merge-setで旧EC取引の新規拒否と境界前の再生 |
| PQ-02 | A/account.rs の enroll・rotate、consensus/core/tests/pq_policy_lifecycle.rs、下記の隔離4台での登録・更新 | 実UTXOとEVMで別owner、nonce再利用、旧鍵、世代競合を拒否 |
| PQ-03 | consensus/core/tests/pq_mad2_auth.rs と A/governance_draft/transport.rs の4席・7席 | モデル決定と暗号決定を分けて各定足数未満、重複・矛盾票の永続状態を確認 |
| PQ-04 | A/governance_draft/tests.rs の same_seat_and_message_for_both_signatures_and_separate_emergency_decisions | 別chain・別rosterとモデル票を正規暗号決議へ転用できないこと |
| PQ-05 | A/governance_draft.rs の check_indices、R の isolated_witness_rejects_partial_oversized_unknown_and_mixed_frames | 全codecの長さ上限、改変descriptor、未配布方式、代替受付なし |
| PQ-06 | Fの pq_fence_rechecks_parent_on_each_crossing_and_rejects_foreign_receipts | 専用Fence前、当該block、直後と遅延包含、競合proposalの選択親 |
| PQ-07 | A/freeze.rs の authorizes_mldsa_freeze、R/transport_v2/tests.rs の7席試験、A/account.rs の recover | 停止中もP/tb1-channel、Miner、G14、GC2から後継鍵の支出まで到達し旧ML単独支出は継続拒否 |
| PQ-08 | A/account/recovery_fee/tests.rs の rejects_foreign_or_locked_funds_replays_and_invalid_fees、R/acceptance.rs | Bond、他人原資、任意call、過大feeの拒否と中断再開後の一回課金 |
| PQ-09 | A/account.rs の emergency_recovery_requires_registered_slh_and_successor_possession | 事後登録・別停止決議・無断緩和が同一台帳で所有権を変えない |
| PQ-10 | 4bcb37eeccの旧EC sessionを新規PREAから削除。新規EntryPointのFactory限定、旧selector・ERC-1271の拒否とroot互換を検査 | PQ専用審査済みcodeに結合し全selector・中継経路の境界を実証。旧資産解放条件を維持 |
| PQ-11 | Fの market.rs で元支払者への返金、親EVMキューとsystem opsを照合 | CREATE、tip、bridge、market、返金、旧債務の受取資格と総額保存 |
| PQ-12 | scripts/verify/pq-address-invariance.py で既存アドレス関連35比較、固定値7検査 | 12語の既存復元、24語新規、独立SLHのbackup・別系統復元 |
| PQ-13 | P/remote/src/tb1_exposure の mad2_ballot・gc2_panel_vote、misaka/pq/signer の署名journal | 役務ごとに停止・更新前の旧責任完結と更新後の新規署名を分離 |
| PQ-14 | Fの check_retained_state・check_restored_registry と A/market_cache.rs、A/account/recovery_window.rs の Change::undo | crash、実reorg、pruned/archival IBD後にroot・資産一致、旧署名journal非巻戻し |
| PQ-15 | R/transport_capacity.rs の four_and_seven_seat_recovery_share_the_real_block_mass_limit とFの quorum_cost | 最大同時復旧の実時間・byte・検証量・gas・保存量を採択上限と比較 |
| PQ-16 | Fの precut/scope.rs の選択親逆差分、旧受取権の目録と署名前の照合 | 実未移行EOA、未決旧契約、境界再送、移行中断の供給保存 |
| PQ-17 | scripts/verify/pq-utxo-commitment-reference.py の V1/V2参照値、P/tb1-channel の send_record・receive_record | EVM内部hash、LtHash、TB1合成の実装・発効範囲を区別。認可の検査だけからシステム全体の安全性は判定しない |

## ベクトルの出所と再検査

[公開ACVPデータ](https://github.com/usnistgov/ACVP-Server/tree/master/gen-val/json-files)のうち、[ML-KEM鍵生成](https://github.com/usnistgov/ACVP-Server/blob/master/gen-val/json-files/ML-KEM-keyGen-FIPS203/internalProjection.json)と[カプセル化](https://github.com/usnistgov/ACVP-Server/blob/master/gen-val/json-files/ML-KEM-encapDecap-FIPS203/internalProjection.json)は各tgId 2・tcId 26。[SLH鍵生成](https://github.com/usnistgov/ACVP-Server/blob/master/gen-val/json-files/SLH-DSA-keyGen-FIPS205/internalProjection.json)はtgId 10・tcId 91、[SLH署名検証](https://github.com/usnistgov/ACVP-Server/blob/master/gen-val/json-files/SLH-DSA-sigVer-FIPS205/internalProjection.json)はtgId 29・tcId 405。公開試験値専用で鍵運用には使わない。各入力のGit blob、連結順、長さ、SHA256を `scripts/verify/pq-acvp-fixtures.json` に固定した。

`python3 -B scripts/verify/pq-acvp-fixtures.py` は収録値を検査する。対応する原本がある場合は `--json-files /path/to/ACVP-Server/gen-val/json-files` で再抽出値も比較する。ML-DSAは既存の `crypto/txscript/src/mldsa87_acvp_vectors.json` を使用する。ML-KEM-768の通常実装とportableは同じlibcruxに属する。共通の標準値との一致と、異なる実装同士の直接相互運用は分けて報告する。

## 隔離Macでの実測

2026-12-26、arm64、rustc 1.93.0。候補 `2555a101d22ac6cb0ac801ee4f575252e2c59780` の `../evidence/rust-02` で17試験合格。対象外のP2SH multisig 1件は無視。ML-DSA-87は鍵生成3、署名3、検証4ベクトルを既存試験で照合。SLH-DSA-SHAKE-256sは鍵生成と口座検証器での外部署名検証、文脈違いと両署名不足の拒否を確認。ML-KEM-768は鍵生成、指定の乱数での暗号文・共有秘密の一致、復号を確認。TB1通信8試験を含む。試験時だけfips205とsha3を最適化したため、配布版の速度や最大負荷は未判定。

`python3 -B scripts/verify/pq-acvp-openssl.py` は公開試験値だけを使う。OpenSSL 3.6.3でML-KEM-768の復号、SLH-DSAの承認と文脈変更時の拒否、ML-DSAの承認2・拒否2がRustの結果と一致した（`../evidence/openssl.log`）。別実装による共通ベクトルの照合まで。相互に生成した署名や暗号文の直接交換、実運用の鍵更新や独立復旧、専用Fenceの実台帳合格を意味しない。

### RustとOpenSSLの直接交換

固定版 `6e8a4d45cff3e2708851e5e4b4ae3f8eea21891c`、同一Mac、OpenSSL 3.6.3。実鍵・実台帳を使わず、ML-DSA-87とSLH-DSA-SHAKE-256sについてRust生成署名をOpenSSLで、OpenSSL生成署名をRustで検証した。NULを含む文脈と異なる文脈、口座の両署名条件を含む。ML-KEM-768は公開試験鍵を使い、各実装が独立に生成した暗号文を相手側で復号し共有値の一致を確認した。

`../evidence/interop01` の `settings.json` と `rust/results.jsonl` が実行条件と結果。通常の対象回帰と明示実行の2件を合わせて37件合格、P2SH multisig 1件除外。直接交換のみの再現にはPython 3、対応アルゴリズムを持つOpenSSLとUnix環境が必要。

```sh
cargo --config 'profile.test.package.fips205.opt-level=3' --config 'profile.test.package.sha3.opt-level=3' test --offline --locked -p misaka-pq-auth -p misaka-palw-tb1-channel --test signature_interop --test kem_interop -- --ignored
```

`measure.py` と `timings.json` に各3回の実測を保存。KEM交換は各0.05秒、最大RSS 20,201,472 B。2方式の署名交換と両署名検査は各2.57秒、最大RSS 20,267,008 B。各試験コマンドに対する `/usr/bin/time -l` の値で、PythonとOpenSSL起動時間を含む。全プロセス合算メモリ、ノードの処理上限、実運用の鍵更新、独立復旧、専用Fence前後の資産保全は未測定。

## 2026-12-26 Native PQの発効前検査

[隔離試験の実測と再現手順](../../PLANS.md#t13-isolated) に4台の再起動結果を記録。短窓GenesisのNativePqV1はDAA 64に事前固定し、EVM PQは無効。4台とも採掘停止後・DB再開後に選択DAAと仮想DAAが0で、9出力の金額と内容が一致した。設定の誤り6件の拒否と、復旧鍵順序のparamsへの結合も確認した。PQ-14とPQ-16の発効前の観測に限る。専用Fenceの通過、既存資産の移行、失効後の旧責任、独立復旧、reorgと両IBDの合格は未判定。

## 2026-12-26 NativePqV1の境界と再起動

[実測と手順](../../PLANS.md#t13-isolated) に中断理由、再送と再接続、分離した保存点とビルドを記録。下表は同じ隔離Genesisを使った4台の結果。Blue 127の後に待機上限で停止し、冷間複製を使って再開した。

| Blue | 選択DAA | 仮想DAA | Native発効を報告した台数 |
|---|---|---|---|
| 127 | 63 | 63 | 0/4 |
| 128 | 63 | 64 | 4/4 |
| 129 | 64 | 64 | 4/4 |
| 130 | 64 | 65 | 4/4 |
| 131 | 65 | 65 | 4/4 |

最終ブロックは親DAA 64。採掘停止と全DB再開を経て、親状態、親の状態データのSHA256、9出力の内容と総額が一致。専用時計、1台のheartbeat、起動用RPC復旧を使用した。PQ-14とPQ-16の一部であり、EVM PQは無効。旧資産の移行、独立復旧、Reorg、剪定点からの状態取込、全経路共通の専用Fenceは別途検証が必要。

### 口座照会の分離

`paid-native-pq-account-v1` は隔離用のNativePqV1を検査してから読む。既存の `paid-pq-account-v1` は従来のFalconプロファイルを要求する。4台の冷間複製で同じ未登録ownerを照会し、選択ブロック・親状態、network、内部アドレス、残高、保留中の権利、DBの同一性を確認した。CLIの登録・更新は共通の二署名済みpacketと手数料検査を使用する。未登録口座の照会、オフライン署名の往復、実台帳での認可は個別に判定する。


### Native口座の登録・鍵更新と再起動（PQ-02・14の部分確認）

2026-12-26、隔離devnet-1の同じGenesis。macOS上の4台は別々のArchival DBを使い、1台の専用時計付き採掘で進めた。起点は上のBlue 131。ノードとCLIは `4d1a0bc8e8`、試験は `3fc3c4522b`、読取検査は `e313315cad`。EVM PQは無効。登録・更新の管理署名はML-DSA-87とSLH-DSA-SHAKE-256s。更新では新鍵の所持署名も検証した。

| 操作 | 収録Blue | 受理Blue / DAA | 親状態を確認したBlue | 世代 | 支出の両署名条件 | 手数料 sompi | 釣銭 sompi |
|---|---:|---:|---:|---:|---|---:|---:|
| 登録 | 132 | 133 / 66 | 134 | 0 | 任意 | 691,875 | 9,999,308,125 |
| 更新 | 135 | 136 / 67 | 137 | 1 | 必須 | 1,155,312 | 9,998,152,813 |

- 取引ごとに4台の選択本文、署名を含むハッシュ、受理一覧のroot、親状態と選択後の口座、手数料原資を照合。登録は専用出力41を使い、更新は登録釣銭だけを使用した。元の担保8件と主口座1件の計999,999,920,000,000,000 sompiは内容も一致。
- 当該試験の通常手数料について、`dns_finality::split_normal_tx_fees` のvalidator 1,000 bps切り捨て、service 0の残額と、観測したworker出力622,688・1,039,781 sompiが一致。残る184,718 sompiの最終分配、成熟、PALW自然受賞はこの観測では判定しない。
- 時計の進行71回を各4台で記録。採掘担当を停止し採掘なしで再起動、残る3台の自動再接続を確認した。その後3台も再起動し、各段階で口座、受領記録、残高が一致。4台のDB識別子も起点と一致した。ノードが異なるホストで独立に運転されたとの評価はしない。
- 保存時の親を変えた両操作の再開を拒否。更新後に1台の読取専用CLIで元の2つの管理命令を再検査し、既登録と無効な鍵更新の理由で原資の読込前に拒否した。新たな署名・送信はない。再起動後の旧鍵による実支出、EVMのnonce再利用、ML停止・独立復旧、Reorg・IBDはこの試験の範囲外。

停止済みのローカル記録で再検査する。旧来の試験資金を再使用しない。

```sh
python3 -B scripts/drills/paid_native_pq_account_readback.py ../db/account02
python3 -B scripts/drills/paid_native_pq_account_replay.py ../db/account02 --cli ../evidence/wallet01/native/bin/misaka
```

前者は公開観測記録の整合を検査する。後者は固定CLIで2つの管理命令を再構成し、所有者、署名domain、支出条件、SLH署名、世代、鍵、所持署名、登録署名の転用を変えた12件を理由付きで拒否した。いずれも台帳実行や再送は行わない。


### 登録後のIBDと支出認可（PQ-02・14の部分確認）

隔離会期の `account02` を配信元とし、`4d1a0bc8e8` の同一バイナリで実行した。初回 `accountibd01` は `f8c8e37a6c` で実動、`bc4403557e` でログを再検査。2回目 `accountibd02` は `3c3cf3e3c1` で実動、`36fa3bf8bd` で記録検査の負例を追加。各回の判定を分けた。

| 照合対象 | 初回 | 2回目 |
|---|---|---|
| 新しいDB | Archival 1台、Pruned設定2台 | Archival 1台、Pruned設定2台 |
| 接続前の受信側 | 3台ともGenesis | 3台ともGenesis |
| 同一試行で処理完了した本文 | 各137 | 各137 |
| 4台の同期時と再接続後 | 選択・仮想DAA 68、鍵世代1、受領記録と資産が一致 | 同じ |
| 全台再起動後、接続前の検査 | 先端 | 先端、両受領記録、口座、UTXO、担保と報酬 |
| 手数料の釣銭 | outpointは実行時のみ照合 | 取引IDと出力番号も保存し再照合 |

剪定深度74,920に対し剪定点はGenesisのまま。全履歴を持つ相手からの浅いIBDを確認した。剪定済みの相手、剪定点からの状態取込、長い履歴での復帰は未検証。再起動時はピアIDが変わり得るため、同じ接続期間ではピアID、再起動をまたぐ比較では停止済みDBのIDENTITYを使用する。実記録のメモリ上の複製で早期接続・保存点・鍵世代・釣銭等の変更14件を拒否した。

元ownerのNative出力はアドレス索引とページ形式の両方で0件。実資産による旧鍵支出の拒否は未確認。別の使い捨て鍵と合成入力では、CLIが登録後のML-DSA-87署名、更新・復旧後の両署名をそれぞれ受理した。witnessは順に7,291、37,083、37,083 B。旧世代の署名対・各片方の転用、SLH欠落、出力額・入力・domain変更等の計31件を拒否。CLIが入力されたポリシーを検査した範囲であり、台帳上の復旧権や選択された現行世代との照合は別の検証を要する。

```sh
python3 -B scripts/drills/paid_native_pq_ibd_readback.py ../db/accountibd02 --source ../db/account02 --port-base 44350
ulimit -S -s 65520
python3 -B scripts/drills/paid_native_pq_spend.py --cli ../evidence/wallet01/native/bin/misaka --scratch ../db
```

### 空枝からNative登録・更新済みの枝へのReorg（PQ-14の部分確認）

隔離した同一GenesisのBlue 127で分岐した。3台が保持する空枝の先端はBlue 131、DAA 65。1台が保持する登録・更新済みの先端はBlue 137、DAA 68である。接続前に各台の選択枝、旧原資、口座、親状態を照合した。4台ともArchival設定で、本試験中は採掘・署名・取引送信を行わなかった。

| 観測対象 | 3台が選択した空枝 | 切替後の4台 |
|---|---|---|
| 選択経路 | 共通点から4ブロック | 共通点から10ブロック。旧枝の3台は旧先端を非選択として保持 |
| 口座 | 未登録 | 世代1、両署名。登録・更新は元の受理ブロックで各1回 |
| 手数料用出力 | 当初の10,000,000,000 sompi | 当初と登録時の釣銭は消費済み。更新後の釣銭9,998,152,813 sompi |
| 元の担保・財源 | 9出力 | 同じ9出力、合計999,999,920,000,000,000 sompi |

3台それぞれについて旧先端からの除去順と追加順を照合し、共通点から受理IDの根を再計算した。接続後、全台を再起動して接続する前、再接続後の各段階で一致した。両枝の先端の状態根・UTXO commitment・直接の親を元の保存点から再検査した。実走時の記録をメモリ上で変更した19件を拒否。全台の記録から同じ根を除いた4通りを含む。

`accountibd02` と `accountreorg01` の各3段階、各4台の観測を比較した。ピアIDの一意性とArchival設定を個別に検査し、これらと観測時刻を除く保存点・口座・資産・受理記録等が一致した。比較対象は保存した観測項目に限る。DB全体、登録・更新を含む側の巻戻し、未決の有償JobやCourtの巻戻し、独立復旧は未確認。

```sh
python3 -B scripts/drills/paid_native_pq_reorg_readback.py ../db/accountreorg01 --source ../db/account02 --base ../db/cross05 --empty ../db/emptyfork01 --port-base 44750
python3 -B ../evidence/accountreorg01/compare.py
```

### Native登録・更新の両受理を含む枝の巻戻し（PQ-14の部分確認）

共通祖先はBlue 131・選択DAA 65。選択DAA 67のBlue 136までの保存済み本文を通常のブロック検証で再生した。Blue 136は更新の受理点であり、後続のBlue 137が記録した親状態と、Blue 136自身のヘッダーが記録する親状態を区別した。切替前に3台の選択後口座を照会し、登録・更新の両方について、署名済み本文、受理順と受理IDの根を照合した。

| 対象 | 再生した3台の接続前 | 4台の接続後・再起動後の接続前・再接続後 |
|---|---|---|
| 選択点 | Blue 136、DAA 67 | Blue 141、DAA 70。切替対象3台は旧先端を非選択として保持 |
| 登録・更新 | Blue 133・136で受理、世代1 | 選択経路で両取引の受理なし。未登録、通常認可は有効 |
| 手数料用出力 | 元の出力41は消費済み。更新の釣銭9,998,152,813 sompi | 元の出力41が10,000,000,000 sompiで復元。両釣銭とも不在 |
| 担保と主口座 | 元の9出力とworker報酬622,688・1,039,781 sompi | 元の9出力のみ。旧枝のworker報酬2件は不在 |
| 未承認取引 | 孤立分を含め0件 | 各観測点で0件 |

3台それぞれの除去5件・追加10件を共通点から照合。切替後の各段階で仮想親は空枝の先端だけであり、状態根・UTXO commitment・親状態のデータ・Wallet・手数料出力索引が空枝と一致した。全台停止後の接続前検査では各台の接続数0を確認した。旧枝の中間受理根を3台同時に変更、空枝のヘッダーや経路を4台同時に変更、釣銭の残留、資金の重複、DB・起動引数の差し替え等を含む28件を拒否。

登録・更新の費用付き管理取引を対象とした。復元された原資は再使用していない。署名journalの再編時の動作、旧鍵での実支出、有償Jobの負債とCourt、独立復旧、剪定済み状態からの取込、異常終了は別の試験が必要である。

```sh
python3 -B scripts/drills/paid_devnet_archival_readback.py ../db/longfork01 --extended-from ../db/cross05
python3 -B scripts/drills/paid_native_pq_undo.py ../db/accountundo01 --source ../db/account02 --base ../db/cross05 --prefix ../db/prefix02 --extended ../db/longfork01 --port-base 45250 --prefix-port 45150
PYTHONPATH=scripts/drills python3 -B ../evidence/accountundo01/mutate.py 45250
```

### 独立復旧の接続状況（PQ-I04・PQ-14）

`b8375d8bb3` の静的照合。RFC-0001 §11.5〜11.6の通常搬送は **P0・未接続**。今回のNative専用会期では停止命令を送信していない。停止前の通常更新や、合成UTXOでの署名受理を独立復旧の合格には数えない。

| 入口 | 確認した範囲 | 次に必要な通常経路と検証 |
|---|---|---|
| `consensus/core/src/config/paid_native_pq.rs` の `install_paid_native_pq` | 専用Genesis、発効点、復旧roster・世代を固定 | 後継plan、事前のowner同意・取消資格、独立した役務鍵と支払資格、検証量・Massを全consumerで照合 |
| `consensus/core/src/pq_accounts.rs` の `pq_freeze_certificate` と `pq_freeze_delta` | LMCFRZ01は旧停止専用。停止情報は不変 | `crypto/pq-auth/src/governance_draft.rs` の停止と後継の別決議を選択親、前世代、固定plan、発効DAAに結び、停止済みsuiteを再開せず後継だけを有効化 |
| `consensus/src/processes/transaction_validator/tx_validation_in_utxo_context.rs` と `misaka/apps/cli/src/paid_submission/falcon/account.rs` の `current` | 通常認可の停止時に一般支出と当該CLI経路を拒否 | 事前登録の独立資格による限定支払いをmempool・template・合意・保存に接続。停止中もWalletから状態と申請を観測 |
| 同validator配下の `isolated_recovery_v1.rs` と `isolated_recovery_v2.rs` | 専用の受理関数の呼出元は試験。復旧feeの `transport_v2.rs` に投票・後続適用、費用と状態のapply・undoがある | 正規の包含・受理時に署名、原資、nonce、票、効果を同時確定。失敗・再起動・Reorg・両IBDで二重課金と片側だけの確定を拒否 |
| `crypto/pq-auth/src/account.rs` の `recover` | 旧SLHに加えて後継両鍵の所持を要求。ML停止時の独立復旧を満たさない | `account/isolated_recovery.rs` の事前同意・旧資格・後継所持の照合を起点とし、申請・待機・取消・失効・確定を§11.5.1どおり接続。枝から外れた待機起点を引き継がず、署名journalを保全し、後継世代の通常支出まで確認 |

未採択の後継suiteや待機幅をこの会期の設定に追加しない。試験用の直接適用、既存署名条件の緩和、公開Fenceの変更は行わない。

### 所有者の復旧申請と待機期間（PQ-I04・PQ-14の部分確認）

`40f87091d6` の `crypto/pq-auth/src/account/recovery_window.rs` はRFC-0001 §11.5.1の凍結済み1世代を扱う隔離用の状態遷移。事前登録した条件の識別子と正の待機幅・最大期間を使う。入力の正当性と選択親・同ブロックの受理済み操作を確認する責任は呼出側にある。

| 操作 | 受理条件と結果 | 回帰で確認した境界 |
|---|---|---|
| 申請 | 元世代・条件・次nonceが一致し有効な申請がない場合に、資格確認後にnonceを消費。受理位置と受理DAA＋待機幅を保存 | 待機幅・期限・最大期間、世代・nonce・DAAの桁あふれ、別枝で再受理した場合の起点 |
| 取消・失効 | 取消には該当の申請IDと受理位置、取消資格を要求。期限を超えた申請は参照時に失効し、次nonceで置換可能 | 確定との順序、期限を過ぎた操作の拒否、nonceを再利用しないこと |
| 確定 | 実行可能DAAから期限まで両端を含む。再認証後に申請を消費し後継の世代を一度だけ進める | 実行直前、両端、期限後、資格の取り違え、二重確定 |
| 適用・巻戻し | 処理位置と変更前後の状態を照合。取消・確定後も最後の位置を保存 | 同じ鍵への確定後に別枝の変更で戻す操作、取消後の逆順の再申請、重複適用・巻戻しを拒否 |

`40f87091d6` 時点の `Authority` の試験実装は操作と位置の照合のみ。実際の独立資格・後継鍵所持の署名検証、選択枝の祖先確認、通常支出と鍵変更の排他、限定fee・イベントとの一括保存、再起動・IBD・実ノードのReorgは未接続。旧署名の流用、稼働中のwire・DB・Fenceの変更はない。**P0継続**。証跡は `../evidence/ownerwindow01/`。

#### 限定手数料の接続前に照合する値

[限定復旧手数料V1](../rfc/proposals/RFC-Isolated-T12-PQ-Recovery-Fee-V1.ja.md)の `R` は `AUTH_RECOVER/V1`、`A` は委員会の有効化に拘束される。`consensus/core/src/pq_accounts/native/recovery_fee/ledger.rs` の `OwnerView::preview` は従来の所有者本文と別に支払者を照合する。同階層の `transport_v2.rs` は票と決議の適用を扱う。次版の申請・取消・確定については、各本文と署名対象、許可する手数料用途、支払資格、費用上限と失効条件を定めてから接続する。既存の2種別での読み替えは行わない。

下表は独立資格を持つ本人Oと別の支払者Pで1操作ごとに仮の費用2を引く場合の**算術例**。手数料の採択値や台帳試験の結果には使わない。各行で残高合計＋徴収累計は30。取消と確定はそれぞれPの申請支払い直後から別々に試す。

| 状態 | 申請の次nonce | O・Pの次の支払nonce | O・Pの残高 | 徴収累計 | 鍵世代 |
|---|---:|---|---|---:|---:|
| 初期 | 7 | 11・21 | 10・20 | 0 | 1 |
| Oが申請費用を負担 | 8 | 12・21 | 8・20 | 2 | 1 |
| Pが申請費用を負担 | 8 | 11・22 | 10・18 | 2 | 1 |
| Pが取消費用も負担 | 8 | 11・23 | 10・16 | 4 | 1 |
| Pが確定費用も負担 | 8 | 11・23 | 10・16 | 4 | 2 |
| Pの申請支払い後に失効 | 8 | 11・22 | 10・18 | 2 | 1 |

接続後は申請認可・費用認可の片方が失敗した時、どちらを先に検査してもUTXO・釣銭・全nonce・申請・世代・索引・徴収額が不変であることを確認する。再編で申請ごと外れた場合は初期行まで逆順に戻す。再受理時はその枝の新しい受理位置で待機幅と元の期限を再検査する。署名journalは巻き戻さない。

### 独立復旧の実署名（PQ-I04・PQ-14の部分確認）

`c45807c80a` の `crypto/pq-auth/src/account/recovery_window/signed.rs` はNative口座1世代の隔離用SLH後継を扱う。RFC-0001 §11.5.1の申請待機に接続した。`AUTH_RECOVER/V1` と通常の支出署名は従来の契約に限定する。以下の署名対象、資格の条件とdomainは今回の隔離用で、公開profileや取引形式に追加していない。

| 段階 | 照合対象 | 隔離試験で使う署名 |
|---|---|---|
| 平時の同意 | network、genesis、plan、後継policy、現owner・世代・鍵commitment・AND条件、独立の取消鍵、待機幅、最大期間 | ML-DSA-87と登録SLHの両署名、別のSLH取消鍵の所持署名 |
| 申請 | 選択状態の登録ID、停止・後継決議、暗号世代と発効DAA、口座世代、申請nonce、期限、新SLH鍵のcommitment | 登録SLHによる本人認可と新鍵所持。取消資格も健全であること |
| 取消 | 申請ID、申請を受理したブロック・操作順・DAA | 独立の取消鍵。後継停止や本人復旧資格の喪失後も取消可能。共通依存の障害なら停止 |
| 確定 | 取消と同じ申請・受理位置、元の期限、後継ACTIVEと本人・取消資格を再確認 | 確定専用の新鍵所持と復旧鍵の再署名。申請時の署名は再使用不可 |

各署名のdomainは `MISAKA/isolated/owner-window/` 以下で分離。復旧鍵の確定時再署名、取消鍵の事前所持確認と確定時の健全性確認は本実験での選択。受理前に知り得ない申請の包含先は申請署名に入れず、受理後の操作を元の位置に拘束する。ホストは同一の選択親と受理済み操作から資格・元口座・決議・有効性を取得し、`Selected::apply` で仮状態に適用する。変更記録を外部から順方向へ再使用する入口は設けない。

**P0継続**。実台帳での障害前の登録と復元、鍵の生成元と保管の分離、決議・祖先の選択状態からの取得、手数料・予約・公開イベントとの一括保存、後継口座からの支出、実ノード間での再起動・再編・IBDの確認が残る。

#### 通常搬送に接続する前の確認

`../evidence/ownerproof01/boundary.py` で固定版から各入口と寸法を抽出した。以下は所有者用の有償試験を追加する前の静的確認。既存の通常経路は変更していない。

| 入口 | 固定版での観測と接続条件 | 受入試験 |
|---|---|---|
| `consensus/src/pipeline/virtual_processor/processor.rs` の `validate_mempool_transaction_impl` と `processor/template.rs` の `validate_block_template_transaction` | 事前検査時点で原資・世代・資格と申請位置を照合し、候補順に再検証する。事前検査で台帳に書かない | 選択親や先行取消を変更し、古い合格で受理されないこと。候補破棄後に課金とnonce消費が残らないこと |
| `consensus/src/processes/transaction_validator/tx_validation_in_utxo_context.rs` の `check_registered_inputs` と `C/pq_accounts.rs` | 停止中は通常の登録済み支出を拒否する。限定用途・支払認可・本文認可・原期限・資源検査を満たす新しい搬送規則が必要 | 従来の一段階復旧、委員会決議、通常支出との混同を拒否。通常の上限やAND条件を維持 |
| `utxo_validation.rs` の `pq_authority_carriers` → `processor/palw_candidate_v3.rs` → `C/palw_state_v2.rs` の `pq_authority_change` 呼出部 | 現行リストは受理済み本文の複製で、口座変更に成功した場合だけ行を書く。手数料と申請を一体で検証するには、実際の入力・支払者・受理位置も含む同一の検証済み取引が必要。本文だけをこのリストに追加しない | 同じブロックの先行操作を含めて照合し、認可失敗時の費用・UTXO・全nonce・索引・イベントの変化がゼロであること |
| `consensus/src/model/stores/palw_state_v2.rs` の `insert_delta_batch`、`set_tip_batch`、`set_pruning_snapshot_batch`、`load_pruning_snapshot` | 選択状態の差分、原登録の根拠、未消費申請と元位置を保持。隔離票専用の `isolated_recovery_v2.rs` やローカルログは所有者資格の根拠にしない | 障害前後の一括性、逆順undo後の別枝再生、Pruned・Archivalの一致を検査。資料不足時は取得・再検査まで保留 |

署名だけで平時登録64,211 B、申請・確定は各59,584 B、取消29,792 B。既存の限定費用witnessと同じ32,488 Bを仮に足すと申請・確定は各92,072 B、取消62,280 B。既存の標準上限120,000 Bとの比較は概算で、旧費用形式は新操作を許可しない。本文全体、鍵、入力・釣銭、Mass、検証量を含む収録可否は未判定。

### 停止と後継有効化の後に所有者が費用を支払う試験（PQ-I04・PQ-14の部分確認）

2026-12-26、隔離試験版。RFC-0001 §11.5.1に対応する申請・取消・確定を、`TransactionValidator::accept_isolated_owner_window` と `R/transport_v2/owner.rs` の `Ledger::open/apply/undo` に接続した。選択親に対して障害前の同意、支払許可、初期nonce、鍵の有効性と両決議の祖先関係を照合する。登録を取得できない場合は拒否する。登録と資格の供給元はこの試験では模擬した。

- 7席から停止・後継の各5票を受け、各決議を1回適用。計12取引で100,000,000 sompiから98,800,000 sompiへ移り、支払nonceは12になった。障害前の同意にML-DSA-87とSLH-DSA-SHAKE-256sの両署名を用い、取消鍵の所持も別に確認した。
- 所有者と支払者が同一の例で、DAA 84に期限96の申請を受理した。所有者nonceは7から8、支払nonceは12から13になった。DAA 87に同じ申請から取消と確定を別々に試した。各分岐で支払nonceは14、所有者nonceは8、釣銭は98,600,000 sompi。申請以降の費用は各分岐で計200,000 sompi。後継鍵は確定時だけ有効になった。
- 申請・取消・確定のタグは順に `PQWREQ01`、`PQWCAN01`、`PQWFIN01`。支払用の `PQWFEE01` は `MISAKA/isolated/native/owner-window-fee/v1` で所有者署名を含む未署名取引に拘束する。V2の費用計算と容量検査を共有し、既存の決議・一段階復旧とは別の入口で処理する。通常入口では16,384 Bのスクリプト上限で拒否された。
- 本文を固定して費用署名だけを変更した場合、所有者の所持署名が不正な場合、Court予約で容量が不足する場合、再送、祖先欠落、原資欠落、釣銭の出力先衝突では残高・口座・索引の不変を確認した。逆順違反や親・ブロック・位置の違うundoも拒否した。正順の巻き戻しでは申請中、次いで両決議適用直後の状態に戻った。

| 操作 | compute mass | transient mass | 検証量 | 予約寸法 B |
|---|---:|---:|---:|---:|
| 申請 | 103,183 | 369,892 | 381 | 92,494 |
| 取消 | 73,459 | 250,996 | 254 | 62,770 |
| 確定 | 103,315 | 370,420 | 381 | 92,626 |

予約寸法は取引の推定シリアライズ長とBorsh長の大きい方で、3つのバイト枠それぞれに計上した。検証量は試験設定での計上値。試験名は `paid_owner_window_after_both_seven_seat_decisions`。再現条件と証跡は [PLANS](../../PLANS.md) に記録した。

**P0継続**。通常のmempool・候補生成・ブロック受理、障害前の実登録と鍵保管の分離、第三者負担、費用・予約・口座・索引の永続化、後継口座からの支出、実ノードでの障害復旧・再編・IBD、SDKを含む確認が残る。公開発効は行っていない。

### 有償の所有者復旧をRocksDBから再開（PQ-I04・PQ-14の部分確認）

2026-12-26、`5f2acc5be9`。上の試験を、申請受理直後に書き込みプロセスが終了する場合まで拡張した。対象は `private-integration-config` の `consensus/src/model/stores/isolated_recovery_v2.rs` と同名ディレクトリ、`R/transport_v2/owner.rs`。一つの隔離DBに所有者1名・支払者1名を置き、直に受理するブロックごとに復旧操作を一つだけ扱う。書き込み担当は選択状態を固定してから、書き込み完了または破棄まで排他する前提。

| 時点 | 処理と再検証 | 実測したWriteBatch長 |
|---|---|---:|
| 最初の投票前 | `register_owner` が登録時点の枝、同意、支払許可、初期nonceと、公開鍵・両署名・取消鍵所持署名を記録。秘密鍵と現在の健全性は保存しない | 67,119 B |
| 申請 | 費用・UTXO差分・先頭位置・所有者操作と待機開始位置・期限・累積手数料・検証量を同じバッチに記録。支払nonce 13、所有者nonce 8、残額98,700,000 sompi | 7,961 B |
| 取消 | 申請を消費し、後継を設定しない。再読・逆適用で元の待機状態を復元 | 7,805 B |
| 確定 | 同じ申請を起点に別途実行。後継世代1と新鍵を再確認し、逆適用で申請中、さらに決議直後へ復帰 | 7,877 B |

表はRocksDBに渡すバッチの論理長。ネットワークの送信量、WALの物理使用量、ブロックの予約寸法とは単位の対象が異なる。

1. 参照用・障害試験用の別プロセスで同じ固定入力から登録・7席の決議2回・申請を実行した。障害試験用は申請の `db.write` 成功直後に終了コード73で終了し、DBの通常の終了処理を飛ばした。親はコード73を確認し、両DBを開き直した。
2. `restore_enrollment` は元の選択状態で確認した登録内容と署名を再照合する。`resume_owner` は検証済みの有効化とその時点の隔離原資から、元の選択親・署名付き取引を使って各操作を再実行する。保存した行は照合専用。期待した操作の集合、受理位置・前後関係、差分と申請情報の全バイト、最終位置、隔離原資の全件を比較してからメモリ上の口座と操作索引を返す。
3. 登録署名の破損、枝・支払許可・初期nonceの違い、行の欠落・破損・余分な行、1 sompiの残高差、同じ本文で異なる支払署名、1 B不足する申請バッチを拒否した。古い決議専用の読取・逆適用から申請を飛ばせないこと、破棄したバッチでDBが変化しないことも検査した。障害試験用DBで取消と確定を順に試し、最後に元の有効化直後の口座と残高へ戻した。

**未実証**。登録時点・支払権限・健康状態・選択履歴・有効化済み状態と再生元の取引は試験ホストが供給した。実ノードの通常受付、登録の枝変更、第三者負担、複数操作・競合書き込み、予約台帳・公開イベントとの一括確定、書き込み途中の停止・電源断、後継鍵による支出、Reorg・IBDは残る。RFC-0001 §11.6の既存V1や公開条件は変更していない。

### 所有者申請の枝変更と登録前までの巻き戻し（PQ-I04・PQ-14の部分確認）

2026-12-26、`4e256c7164`。RFC-0001 §11.5.1に従い、旧枝の申請を外して同じ署名済み取引を別の位置で受理する場合を検査した。対象は隔離用の `Journal::resume_owner`、`Journal::detach_registration`、`TransactionValidator::accept_isolated_recovery_v2` と `accept_isolated_owner_window`。1ブロックに復旧操作1件を直接受理する前提は維持した。

| 入力 | 隔離試験で確認した結果 |
|---|---|
| 署名付きの初期登録、最初の原資・nonce、元の選択状態と決議に関する12取引 | 全取引を受理順に再実行し、保存した行・前後関係・先頭位置・隔離原資の全件を照合。中間票の欠落・書き換え、順序の入れ替え、同一txidで異なる署名、余分な行を拒否 |
| 元のDAA 84での申請を外し、同じ取引をDAA 86で再受理 | 申請ID・txid・期限96を保ち、待機起点と釣銭のDAAは86、確定可能になるのは87から89へ変更。申請後の支払nonce 13、所有者nonce 8、費用100,000 sompi |
| 旧位置の取消署名、確定署名、新鍵の所持署名を新位置に流用 | 正しい手数料署名でも拒否。新位置の正しい確定取引はDAA 87・88・97で拒否、89と96で各々独立に受理。DBには89の結果だけを保存 |
| 登録自身を含む枝の切替 | 所有者の操作が残る場合は拒否。逆適用後に元の登録・決議を再検証し、登録・決議行・先頭位置の削除と原資の復元を1バッチにまとめる。予約が1 B不足した場合やバッチ破棄時はDB全行不変。完了時は元の100,000,000 sompiと無関係な行を維持 |
| 別の登録 | 前の同意と取消鍵所持署名を新しい待機条件に流用できない。新条件に対する両署名と所持署名を検査し、投票前の登録だけの巻き戻しも照合 |

支払署名は `A/account/recovery_fee.rs` の `checked_fee` で絶対期限を固定し、受理DAAを実行時に検査する。取消と確定の署名は `signed::settlement` が申請IDと受理ブロック・順序・DAAに結び付ける。旧登録の署名原本と外部署名journalは選択枝のDBと分離する。

前節で試験ホストから受け取っていた有効化済み状態と有効化後の残高は、今回から初期登録・元の原資・署名付き取引に基づいて再計算する。選択履歴と各時点の資格・支払許可・予約容量は引き続き試験ホストが供給する。実ノードでのDAG選択、通常のmempool・ブロック受理、他の台帳との原子的な切替、IBD、後継支出は未検証。

### 復旧確定後の後継鍵による送金（PQ-I04・PQ-14の部分確認）

2026-12-26、隔離用の固定版 `073ea6d874`。RFC-0001 §11.5.1 の二段階復旧後の送金を、`R/transport_v2/owner/spend.rs`、`TransactionValidator::accept_isolated_successor_spend`、`Journal::attach_spend`・`resume_owner`・`detach_spend` で検査する。試験用の選択状態は旧方式が停止中で、後継方式と依存先が健全なときだけ有効な後継口座を返す。既定の実装は後継口座を返さない。旧方式の署名を通常の認可に戻す処理はない。

- 署名対象はネットワーク・Genesis・計画・元口座と鍵・事前同意・確定履歴・後継世代を含む口座情報と、入力ごとの既存の native SIGHASH_ALL に結び付ける。隔離専用の署名ドメインは `MISAKA/isolated/native/finalized-owner-spend/v1`。各入力の固定長欄に `PQWSPN01`、64 Bの公開鍵、29,792 Bの署名を置く。通常の16,384 Bの上限を維持する。
- 検証器で入力と出力、重複、成熟、時刻、手数料、Massを検査する。元口座の未拘束の通常UTXOのみを消費し、各入力の署名検証量と既存予約を合算する。復旧作業の支払許可を通常送金の認可に使わず、支払人と所有者の復旧nonceを維持する。
- 直接受理した1ブロック1件を単一の書込担当が扱う。署名込みのハッシュと入力順の原資を含む照合用の行、先頭位置、UTXO差分を一括保存する。再開時には登録から両決議、申請、確定、送金までを元の署名付き取引で照合する。送金を逆適用するまでは元の確定を外せない。

試験 `paid_owner_window_after_both_seven_seat_decisions` は94.00秒で合格した。DAA 84の申請保存直後に子プロセスが終了コード73で停止し、再起動で中断なしの状態と一致した。DAA 87での確定後、DAA 90で98,600,000 sompiから別の宛先へ30,000,000 sompi、元口座に釣銭68,500,000 sompi、手数料100,000 sompiを計上した。保存バッチは1,259 B。DBを開き直して2出力と復旧状態を照合し、逆適用で元の1出力に戻った。登録前までの逆適用後は100,000,000 sompiに戻った。

申請中・取消後、旧公開鍵、署名ドメイン違い、出力順変更、後継資格なし、履歴・世代違い、選択原資なし、Court予約による容量不足を拒否した。DBの保存行破損と送金を省いた再開も拒否した。選択枝・健全性・未拘束判定を試験ホストが供給する。実ノードの通常受付、複数入力・連続送金、Reorg・IBD、再度の独立復旧、全用途の資源実測と公開採択は未確認。

### 後継口座の連続送金と枝の切替（PQ-I04・PQ-14、型検査まで）

2026-12-26、隔離版 `557954782c`。前節の1件単位の `attach_spend`・`detach_spend` を削除し、追加・逆適用・枝の切替を `Journal::resume_owner` から `reconcile_spends` に統合した。DBの既存のキーと照合行、署名ドメイン、通常の入力長上限は変更していない。

- 旧枝の原本と各受理時点の選択状態を渡し、登録から両決議、所有者申請、確定、送金までを検査する。変更を指定しない再開は読取専用。変更時の `SpendSwitch` は維持する先頭の送金件数、置換先の受理位置と署名付き送金、書込上限を指定する。分岐点の原資は共通部分の再計算結果だけから取得する。
- 旧枝の残りも全件照合し、DBの先頭位置、照合行の集合と内容、全UTXOの一致を確認する。新枝は各親・位置・受理DAAの順序と署名、消費原資、出力の重複、既存ブロックIDとの衝突を検査する。同じ送金が別ブロックで再受理される場合は同一outpointでも受理DAAを含む全項目で比較する。
- 登録の逆適用と同じ `stage_funds` で最終状態間の差分だけを求め、中間で消費される釣銭を残さない。照合行・先頭位置・UTXOは単一の書込バッチに入れる。試験ホストは選択状態と書込担当をコミットまたは破棄まで固定する。書込エラー時は両枝の資料を保持して再開状態を照合する。

`paid_owner_window_after_both_seven_seat_decisions` に追加した試験の期待値は次のとおり。今回の版では実行していない。

| 段階 | 期待値（sompi） |
| --- | --- |
| 共通のDAA 90 | 98,600,000から30,000,000を送金し、釣銭40,000,000と28,500,000を作成 |
| 同じ2入力の送金 | 旧枝DAA 91、新枝DAA 94。18,400,000を送金し、50,000,000が次の原資。検証量254、253しか空きがなければ拒否 |
| 旧枝DAA 92と新枝DAA 95 | 旧枝は10,000,000と釣銭39,900,000、新枝は9,000,000と釣銭40,900,000。どちらも4出力合計98,300,000。各枝の出力先、金額、受理DAAを独立の期待表で比較 |
| 書込前の失敗 | 重複入力、署名の入替、親の不一致、照合行の欠落・混入、容量1 B不足は拒否。破棄した場合もDB全行不変 |
| 再開と逆適用 | 別DBの書込直後に終了コード74で停止。親が再計算し、正常系と全行を照合。旧枝、共通部分、確定直後へ順次戻し各時点の全行を比較 |

試験ホストが履歴、稼働資格、各ブロックの予約を供給する。選択DAGと連動した実ノードのReorg、Pruned・Archival IBD、公開発効、長期運転での再生コストは未確認。

### 選択親の未拘束原資の照合（PQ-I04・PQ-08、型検査まで）

2026-12-26、隔離版 `5d005ec41a`。RFC-0001 §11の限定復旧費用と後継支出について、委員会決議・所有者操作・後継鍵送金の各検証器が `RecoveryFunds` を必須引数として受け取る。通常の入力上限、署名対象、DB形式、採択済みの役務決済の権限は維持する。

| 照合対象 | 実装と拒否条件 |
| --- | --- |
| 選択親と受理位置 | `pipeline/virtual_processor/utxo_validation/recovery_funds.rs` の `from_prefix` が `UtxoProcessingContext::selected_parent` とヘッダのハッシュ・DAAを取得する。選択親・受理ブロック・受理DAAのいずれかが違う場合や、役務原資の投影が不完全な場合はローカルの状態不足として扱う |
| 全入力の現物 | `isolated_native_inputs` から手数料計算前に `RecoveryFunds::check` を呼ぶ。親UTXOと処理中の `mergeset_diff` の合成結果に対し全入力のoutpoint、金額、スクリプト、受理DAA、coinbase属性を照合する。認可時の `Selected::ordinary_funds` との一致も引き続き必要 |
| 拘束と責任 | `BondSpendFilter::rooted` を通常処理の2か所と共有する。DNSとPALWの拘束、残るburn債務、GC2の新規元本、Escrow・暫定拘束・保護原資・役務・立証者・Caseの原資、別途預かった予約集合は拒否する。特定の役務決済への許可は復旧に流用しない |
| 市場と報酬 | 適用中の外部市場の予約スクリプトを入力・出力から除外する。市場対象のcoinbaseは `ExitGate::holds_coinbase` で当該ブロック分と未確定分を除外する。対象の報酬確認情報を取得できない場合も原資には使えない |

追加試験では、署名と口座側の未拘束判定を保ったまま、委員会の支払原資をBondに、所有者申請の原資を保護対象に変更する。後継送金では2番目の入力だけに拘束・予約・burn・新規元本・暫定拘束を設定し、既消費の入力、別の受理DAA、別の親・ブロック、投影不良も検査する。所有者申請の拒否時は台帳と原資を比較する。実行結果は未取得。

この段階の試験は合意実装のコンテキストに試験用の親・ヘッダと原資を与える。実ノードの受理ループからの呼出し、DNSの新規宣言を含むビュー、Bridgeの予約集合、報酬確認情報の供給と再編後の再取得は未接続。通常のmempool・公開網に新しい受付権限を加えていない。

### 復旧費用の拘束とウォレットの復旧通知（PQ-I04・PQ-08・PQ-14の部分実装）

RFC-0001 §11.6。固定版 `8245a77988ba0451d61d3af70820b35c1f855258`。仮想先端・署名テンプレート試行・実ブロック候補が `processor/selected_funding.rs` の `populate_selected_funding` で同じ選択親から拘束を組み立てる。仮想先端には実ブロックの受理位置を割り当てない。新規宣言をTB1手数料の例外から外し、GC2・Fastの適用差を維持する。mergesetの全体を複製せず、ブロックを順に読み、取得不能なら投影を中断する。実候補のPALW状態と選択親・ブロック・DAAが揃うまで限定復旧の原資には使えない。

`utxo_validation/recovery_funds.rs` では受理済み差分を反映した実際の入力について、MOE3の予約・役務・失効に伴う引落しと、EVMの預入ロック出力を除外する。これはBridge全体の残高照合を完了するものではない。DNSの宣言を含むビュー、報酬確認範囲、受理ループから限定復旧検査への接続と実行検証が残る。

RFC-0001 §11.5.1。固定版 `89245cffed59cd27e0bef32e609bb36fb2ab3e3c`、通知の保存と初回照合を追加した版 `f788308b76443badee3ff8843601c381808c4352`。CLIの先端照合は `603169bac3e93d8880dc625c78edd2109a4b0ef3`。隔離構成の1所有者を対象とする。申請・取消・確定の永続記録には既存の署名済み原本とcheckpointを使う。署名domain、wire、DBの行と鍵は変更していない。

| 工程 | 入力・出力と条件 |
| --- | --- |
| 履歴の検証 | `Journal::resume_owner` が登録・決議・操作の署名を元の選択状態で再検査し、保存行、後継送金、残高、先端を照合する。支払履歴の変更バッチを返す場合は通知を取り出せない |
| 公開項目の抽出 | `OwnerHistory::take_notices` に同じ選択ビューとヘッダを渡す。直近の支払位置が当該先端か祖先であることを確認する。元世代・停止決議・後継policy・鍵commitment・nonce・申請位置・実行可能DAA・元期限・取消または確定位置を含む。秘密鍵・資格の原本・署名は出力しない |
| ファイル保存 | 台帳書込から分離した観測処理で `Snapshot::stage` に所有者専用ディレクトリを与える。同じディレクトリに一時保存・同期し、ホストが再取得した正規先端を固定して `Staged::install` を直列に実行する。hash・DAAの不一致時は旧ファイルを保持する。通知失敗を合意に返さない |
| ウォレット | `scripts/ops/t13_owner_notices.py` がローカルの完全な履歴を1回読み、所有者別の前回記録と比較する。選択DAAだけが進んだ場合も再取得する。異なる枝に移った申請は旧通知を撤回して再通知する。確定・取消のない申請は期限当日まで有効。期限超過で失効する |
| 出力障害 | JSONLの全行の出力とflushが成功してから前回記録を置き換える。中断時は再試行可能。出力後、置換前の中断では同じ行を再度出し得る。ファイルがない場合や壊れた場合は空の枝とみなさない |

通知用CLIの例。信頼できる隔離ホストの最新ファイルを使う。`identity.json` はウォレット側で保持する `network`、`genesis`、`owner` の3項目だけを持つJSONで、各値は小文字の16進128桁。`selected.json` は選択先端の独立した観測値で、`tip`（小文字の16進128桁）と `daa`（整数）だけを持つ。通知ファイルから転記しない。通知ファイルと先端のどちらかが欠落した場合や両者が一致しない場合は、出力と前回記録の更新を保留する。CLI自身は署名検証や正規枝の決定を行わない。ホストは最新の先端を固定して観測し、未確定時には先端情報を利用不可にする。

```sh
python3 -B scripts/ops/t13_owner_notices.py owner-notices.json wallet-cursor.json --identity identity.json --selected selected.json
python3 -B -m unittest discover -s scripts/ops -p test_t13_owner_notices.py -v
```

共通fixtureは `consensus/src/model/stores/isolated_recovery_v2/notice.json`。Pythonで12件合格。旧ファイルと別枝の先端、同一hashと異なるDAA、欠落した先端情報を拒否し、ホストと一致する過去の先端には戻れた。合成例では同じ申請をDAA 84から86へ移した場合、実行可能DAAを87から89へ変更し、元期限96とnonce 7を保持した。4プロセス同時実行で通知1件、再起動後0件。24件の申請から空の選択枝に移った場合は24件を逆順に撤回し、再開時は無通知。ファイル欠落・途中切断では前回記録を維持した。Rustの `wallet_snapshot_format` と `paid_owner_window_after_both_seven_seat_decisions` にファイル置換・別枝・未確定バッチ・署名履歴の確認を追加し、試験構成の型検査まで実施した。

未確認事項はRust実行時の一致、実ノードでの履歴再生と最新先端への追従、通知の自動配信、標準ウォレットUI、複数ノード・IBD・障害復旧。試験ホストの呼出しとCLIを実ノードからの自動通知実績に含めない。

### 候補本体と後続の受理時点での原資検査（PQ-I04・PQ-08、型検査まで）

`4ec0d06785`。RFC-0001 §11.6と[復旧票搬送V2](../rfc/proposals/RFC-T12-PQ-Recovery-Transport-V2.ja.md)の原資条件を対象とした。通常の受付追加と発効は別判定。

- `utxo_validation/bond_declarations.rs` は選択親から既存のGC2順または通常の受理順に各ブロックを読み、DNSのInsertだけを親のコピーに適用する。通常経路の既存の発効点を維持する。後続ブロック取得失敗で途中の集合を返さない。実際の台帳に書くBond変化は引き続き受理済み取引から求める。
- `verify_expected_utxo_rules_from_body_v1` と `calculate_utxo_state_with_funded_candidates_v1` から隔離構成の `recovery_preflight` を呼ぶ。前者は自身の宣言を含め、後者は各本体の直前までに受理したUTXO差分を使う。入力が市場対象のcoinbaseなら選択親の `ExitGate` を参照し、未確認の報酬を取り除く。通常決済の例外は使わない。
- 原資の可否は観測用。復旧専用形式の送金を通常の署名省略や通常決済に通さない。実受理点を持たない仮想・生産試行では独立した手数料消費を認めない。収録と受理が異なる操作を既存の直接受理journalへ書き込まない。原資が足りても所有者・支払者・委員の認可と不可分の適用が必要。
- 追加試験はDNSの重複・下限・読取途中の欠落と、実際の隔離署名試験における第2入力の消費・原資拘束・受理点不在、128件の並列処理境界をまたぐ除外位置の保持。型検査だけでは動作、資源量、実台帳の同一性を判定できない。
