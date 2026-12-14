# T12 の暗号利用と到達範囲

対象は `573fed01174f9b3a802defc94e383bcf26645829` のソース。行番号はこの版に固定した。[PRINCIPLES](../PRINCIPLES.md) 冒頭、[RFC-0001 §10–11](../rfc/0001-principles-and-governance.md)、[RFC-0006](../rfc/0006-tb1-randomness-and-release.md) に従う。基準版のNative新規署名は ML-DSA-87。2026-12-14改訂により、重要決議の両署名と独立復旧をT12の発効条件に含める。以下は静的な照合であり、配布物、実際の TLS 交渉、外部 Studio、公開台帳の状態は未確認。

| 担当領域 | 通常入口と判定 | 境界・残件 |
| --- | --- | --- |
| 1 Native | `wallet/keys/src/kaspa_pq.rs:33–120,201–232` で鍵導出と署名。`consensus/core/src/mldsa87_primitives.rs:18–108` は鍵 2,592 B、署名 4,627 B、tx 専用 context と portable 検証。`consensus/src/processes/transaction_validator/tx_validation_in_utxo_context.rs:95–133` で PQ_ONLY を適用。 | 旧 ECDSA・Schnorr の sighash や試験コードの存在だけでは新規支出の認可にならない。履歴・旧アドレスの意味を保持する。 |
| 4 PALW | `misaka/pq/signer/src/lib.rs:365,451–510` は目的・context を検査。`consensus/core/src/palw_gc2/panel_v2.rs:237`、同 `attestation.rs:222` と `palw_tb1/mad2_quorum.rs:184–206` は登録、再実行票、MAD2 票ごとに domain を分けて検証。 | GC2 は該当契約のみ。各署名の検査と承認者資格・人数判定を別々に確認する。 |
| 5 TB1 | `misaka/palw/tb1-channel/src/lib.rs:50–56,88–102,120–132,169–192,225–244` は ML-DSA-87 認証、新規 ML-KEM-768、HKDF/HMAC-SHA256、鍵確認後の AES-256-GCM。 | SHA3-512 の事前 context に round・席・方向・phase・sequence・長さ・両公開鍵を含む。本文は AEAD と受領 digest で照合する。用途・roster の呼出元までの完全な照合は別途必要。RFC-0006:353–359 の 65 は旧形式の記録。 |
| 7 Hash | `wallet/keys/src/kaspa_pq.rs:11–16,82` の keyed BLAKE2b-512 によるアドレス導出、`consensus/core/src/hashing/sighash.rs:293` 以降の TransactionSigningHash64 と TB1 の transcript を区別。 | 完全長の owner と domain を保持。`consensus/core/src/config/params.rs:8814–8815,9256–9257,9640–9641,15041–15042` の native PQ は DAA 0、UTXO commitment V2 は None。 |
| 9 Studio・運用鍵 | `scripts/release/misaka-components-manifest.py:86–95` の対象は node、misaka CLI、worker、gateway、rail。`misaka/apps/cli/src/keys.rs:19–45,75–138` は 32 B seed のファイルと stdin を排他選択し、Unix 新規保存時は 0600 を確認。 | 既存鍵読込は権限警告で継続する経路がある。`key_roles.rs:16–21,34–60` は用途別導出の定数と既知解試験。外部 Studio の実装・鍵分離・引渡しはこのツリーから判定できない。 |

## 古典暗号の検索と解釈

次の検索に加え、Cargo.lock と個別の feature、呼出元、拒否分岐を確認した。外部依存の内部実装、配布済みコントラクト、別リポジトリは対象外。

```sh
git grep -inE 'ecdsa|(^|[^[:alnum:]])rsa([^[:alpha:]]|$)|ed25519|ecdh|x25519|schnorr|bls12[-_]?381|bn254|alt_bn128|bn128|secp256k1|ecrecover' 573fed011 -- '*.rs' '*.sol' '*.toml' '*.ts' '*.py' '*.js'
git grep -inE 'blst|substrate-bn|secp256k1|k256|revm-precompile' 573fed011 -- Cargo.lock
```

- ECDSA、secp256k1、ECRECOVER は EVM 用途に残る。`kaspad/Cargo.toml:128–137` は既定で EVM を含み、`misaka/apps/cli/Cargo.toml` の evm-send は任意。`misaka/evm/contracts/pq-account/src/MisakaPqSmartAccount.sol:870–882,1353–1367` に session 署名からの復元処理がある。契約名から PQ 限定とは判定できない。
- BN254 の別名 alt_bn128 と署名復元は `misaka/evm/core/src/pq_assets.rs:115–119` の保護経路で 1, 6, 7, 8 を拒否する。公開 preset は `params.rs:8825,9279,9651,15059` で evm_pq_launch が None。T12 全体の拒否を意味しない。
- BLS12-381 は `consensus/core/src/palw_staged_work_commitments_v1.rs:913–915` で BeaconProfileDisabled。Cargo.lock:1355–1360,8112–8121 にある blst と substrate-bn の依存だけでは合意認可への到達を判断できない。
- RSA は `vendor/tonic/src/transport/service/tls.rs:31` のエラー文と `bridge/src/prom.rs:1914` のパス試験。X25519 は `vendor/libcrux-platform/src/lib.rs:33,88` の CPU 対応判定。Ed25519、ECDH は上記検索の該当なし。TLS ライブラリ内での使用可否は未判定。

## CI の判定範囲

`.github/workflows/ci.yaml:619` と `scripts/ci-gates.sh:470,516` から `bash scripts/ci/pq-ci-guard.sh` を実行する。完全な checkout、Cargo、cargo-deny 又は cargo-audit が必要。今回の修正ではホスト向け通常依存の secp256k1・k256、ML-DSA-87 の必須試験名と合格、仕様、multisig 公開漏れ、SHANGHAI 固定を検査し、検査不能時も失敗とする。kaspad は --no-default-features、misaka-cli は既定構成を使う。T12 配布構成の EVM 経由での到達性は上記の個別判定に従う。

`bash scripts/ci/test-pq-ci-guard.sh` は一時ディレクトリで Cargo 出力を模擬し、取得失敗、空出力、禁止依存、試験ゼロ件、誤公開、検査対象欠落時の終了判定を確認する。実バイナリや暗号実装の試験結果には含めない。

## 12月14日　候補差分と未確認経路

比較元はDevnetの `573fed011`。実装差分の確認点は `4b1966793d075bd14822afad405af6888e7a07e1`。実網値・発効記録・配布物は未設定。試験の合否と照合には同じcommit、feature、選択親、実効profileが必要である。以下は公開可否の判定に使う残件表で、全行が未完了。

| RFC-0001 | 実装した範囲 | 発効までに必要な証跡 |
|---|---|---|
| PQ-I01・PQ-05 | `pq_accounts::LaunchRules::validate_pins` と `config::params::pq_fence` で固定契約、委任先、復旧名簿、旧新Params・scheduleを検査 | 次版suiteの固定codec、全消費先と未配布方式の拒否 |
| PQ-I02・PQ-03/04/06 | `governance_draft` で4席中3席と7席中5席、用途別の同一本文と両署名を検査 | MAD2の実際の両鍵登録、正規決定の一度限りの取込み、競合署名journal、undo/redo |
| PQ-I03・PQ-01/02/13 | 既存Native署名、PQ所有者、EVM取引の世代・枝の固定を調査 | 実効世代の全用途への接続、旧鍵による新規認可の拒否、通常役務と旧契約の再生 |
| PQ-I04・PQ-07/08/09 | `EmergencyPlan` から承認済み停止と後継の関係、世代、事前登録SLH鍵を検査 | 隔離用の分割票と限定費用の検査結果は末尾を参照。通常ノードの搬送、永続化、後継口座による支出と二重請求防止は未確認 |
| PQ-I05・PQ-10/11/16 | 保護対象のEVM実行で未審査コード・生成を制限。正のtipが無資格宛なら両gas規則でブロック実行を拒否。旧注文の精算照合を追加 | session・permit・relay・管理者・旧契約の全経路、権利ごとの所有者同意、二重移行防止、凍結後の供給照合 |
| PQ-I06・PQ-12 | 別リポジトリのStudio `a79f6e5e6` → `e99f8ce61` でproducer seed生成をUUID二つからOS乱数32バイトへ変更。既存鍵の上書きを拒否 | 12語復元、24語新規、独立鍵、Wallet・CLI・SDK・RPCの登録、送金、採掘 |
| PQ-I07・PQ-14/15/17 | 選択親、復元状態、境界前後の照合と署名サイズの下限を確認 | 実DB、再編、再起動、両IBD、4台の根・資産、共有容量、旧履歴の信頼起点、LtHash・EVM内部hash・TB1の評価 |

### 旧注文と凍結資産

1. 親までの受理順で注文と全支払脚を照合する。照合履歴がなければ `MarketCloseV1` を作らない。未処理注文、返金、売却代金、その他の未精算のいずれかが残る場合は保留する。
2. `CheckedFence::check_selected_transition` は境界を越える際、親ヘッダー、PALW状態と上記照合を確認する。親から子へのMarketSettle、MOE3繰延返金、coinbase待ちの市場支払いを `check_pq_market_drain` で照合する。市場と同じ先頭バイトの支払行は保守的に支払いまで待つ。既存支払いを変更しない。
3. 状態の読取り、履歴からの照合値生成、可逆な発効記録の保存を通常ノードへ接続するまで、T12の起動設定は旧launch指定単独での発効を拒否する。凍結対象と旧契約の責任は別に照合する。凍結で支払いが済んだことにはしない。
4. EVM棚卸しの `pq_legacy_mapping_inventory --audit-evm` は選択ヘッダーと残高、解釈済みストレージを検査する。署名した本人の同意、Native出力、外部の履行記録は別途必要である。

### 隔離検査の実行範囲

Macでは固定版の依存成果物を読み取り、別の出力先でRust試験を実行した。EVM 105件成功、ベンチマーク2件とfixture生成1件を除外。棚卸し2件、署名・復旧10件成功。署名試験全体420.78秒は鍵生成・署名を含む。単一署名検証の時間ではない。境界とpinの6件は中間版 `c7aeca4d1` で既存coreの公開型を用い、非公開フィールドをcarriage経由で読む外部検査。世代・親状態の検査を強化した後のcoreはRust 1.93.0で型検査済み。新しい境界の実行結果に中間版の6件を算入しない。Studioは `misaka-studio-runtime` の実際のライブラリでproducer seedの合成入力3件成功、274件は選択外。いずれも実ノード統合の合格には含めない。

3席・5席の両署名だけでそれぞれ103,257・172,095バイトを要する。500,000 Massの枠へ収まるかは、鍵・本文・検証量、競合するCourt・TB1・GC2と実際の予約を含めて判定する。署名の大きさだけから容量合格を出さない。

### 独立レビュー後の変更

- `121f9f53b` で通常決議を `verify_update` に限定した。事前登録する緊急計画はnetwork・Genesis・旧policy・世代・独立鍵名簿・費用等の制限・後継を結合する。署名だけの判定を外部へ公開しない。認証済み計画を通常台帳から供給する接続は未完。
- `cf15070fc` で新Params IDに、結果のIDとscheduleを除いた記述子のハッシュを含める。旧行は書込当時のIDを再導出する。親世代から1だけ進め、選択親の状態rootと台帳の発効記録を読み取る。境界で返金台帳を読めない場合は保留する。記録の書込み・取消しと起動への接続は未完。
- `e4a4dbf87` で親が精算を要求するときに空のsnapshot高速経路を使わない。履行漏れは通常の不一致判定へ渡す。
- `c0452a604` で自ノードがtipを指定し得る候補を載せる際、選択親のsnapshotで手数料の受取資格を確認する。これはローカルなテンプレートの予防検査である。受理時は実際の正のtipを検査する。実行エラーは通常・Manifest経路とも受理ブロック全体を選択対象から除外し、DAG履歴は保持する。これはコード追跡による判断で、複数ノードでの観測は未了。

固定した実装の差分は `573fed011..4b1966793`。37ファイルの内容と公開候補の作業ツリーを照合した。Macの検査ログは作業領域 `devnet-audit-573fed011-1214/pq-t12` の `integrated.log`、`evm-producer.log`、`verify4.log`、`inventory.log`、`studio-runtime.log` に分けて保存した。LinuxではEVM有効の型検査と関連回帰をまとめた `pq-4b1966793.log` の終了値、対象ケース名と件数を照合する。旧候補の待機ジョブは未実行で統合し、合格には数えない。

### 12月14日 20時06分　通常中継の下限

`4b1966793` の `quorum_cost` と `relay_budget` を、基準版の通常Mass計算器とT12パラメータで実行した。入力1件は既存の両署名付き支出witness長37,083バイト、出力0件、payloadは表のサイズ分だけとした。署名と取引の内容はダミーで、台帳に送信しない。中継上限は480,000 Mass、1バイト当たりのtransient Massは4。各搬送に同じ入力を置くと、可変部分の上限は82,739バイトになる。

| 対象 | payload下限 B | compute Mass | transient Mass | 必要な搬送数の下限 |
|---|---:|---:|---:|---:|
| 4席中3席の両署名 | 103,257 | 160,518 | 562,072 | 2 |
| 4席中3席の既存停止形式 | 89,395 | 146,656 | 506,624 | 2 |
| 7席中5席の両署名 | 172,095 | 229,356 | 837,424 | 3 |
| 7席中5席の既存停止形式 | 148,981 | 206,242 | 744,968 | 2 |

両署名の列は署名本体だけ、停止形式の列は現行のヘッダーと席番号を含む。この表の時点では専用RECOVERY_FEEは未計測。後続の隔離検証は末尾を参照。実際のフレーム、釣銭、storage Mass、検証負荷、共有予約を加えて再判定する。現行の分割受付対象は `palw_chunked_object_kind_admitted_v1` で限定される。上記の搬送数を、復旧票の分割収録や定足数の成立実績としない。実測ログは `relay.log` に保存した。

Studioは同じRuntime試験バイナリを隔離HOMEで再利用し、鍵生成3件を含むネットワーク・市場・worker・報酬表示関連29件が成功、248件が選択外（`studio-related.log`）。同じ3件を加算しない。

### 12月14日 20時25分 JST　発効前の精算と枝ごとの認可

Devnet基準 `573fed011` から `a38d8ee5f181bff343228a85f1be96fc52d41742` までの変更52ファイルを公開候補と照合した。以下はMacの独立した検証用バイナリによる部分試験。配布物の合格判定は保留。

| 境界 | 実装と確認点 | 未確認 |
|---|---|---|
| 正のtip | `c8c182978`。両gas規則、成功とrevert、同じ宛先と別の宛先を検査。2件目の未登録宛で先行成功分を含むブロック実行全体を拒否し、元の口座状態を保存。登録済みの対照では支払いとnonceが一致 | 実DAGでの合流、再編、テンプレート切詰め、4台の結果 |
| 旧注文 | `e758b3b8a`、`a38d8ee5f`。オフライン用の `Consensus::t12_pq_market_close_at_tip_v1` から保持中のtipと差分を読み、受理履歴、親coinbase、繰延返金、売却代金、手数料、MarketSettleを確認。末尾の市場支払いが子に未受理なら保留 | 旧T12 archival DBでの全走査と選択枝が変わった場合の再評価。旧注文の価格・手数料の算定は当時のUTXO-valid判定に依拠 |
| 発効記録 | `74fc4654f`。親・子・profileを固定した準備結果を使い既存の表212に一度だけ記録する。試験は記録から組み立てた差分のBorsh往復、適用、復元、継続、二重適用拒否、取消し、親root不一致拒否 | 通常Nodeの `pq_t12_step` は未設定。全資産、凍結台帳、事前登録資格の認証と公開設定が揃うまで有効化しない。実DBでのrestartと両IBDは未実施 |
| 両署名と復旧 | `b7d21a828`、`9581c6834`、`f06d2f15b`。署名済みの席ごとの分割収集、再送、本文と全署名の再検査。限定費用は親の通常UTXO、同一所有者の釣銭、全取引、期限とSLH署名を検査 | 搬送・予約・永続journal、実際の親状態からの復旧権限、費用のwireと原子的な適用は未接続。試験用の分離署名形式に新しい支出権限はない |

検証ログは作業領域 `devnet-audit-573fed011-1214/pq-t12/` に保存。依存ライブラリは固定したMacの既存ビルドから読み取り専用で再利用し、Rust 1.93.0の出力を隔離した。最初の合意コア試験ビルドは異なる依存成果物の混在で失敗。positive-accountingを同じcontractに対して作り直し、serdeと整合するbincodeを使用して再実行した。

| ログ | 結果 |
|---|---|
| `pq-auth5.log` | 認可13件成功。442.28秒 |
| `merge.log` | EVM 106件成功、3件ignore。1.62秒。依存コアは基準版 |
| `core5/results.log` | 隔離構成の合意コア15件成功。21.49秒 |
| `core5/boundaries-confirmed.log` | 同じ実行ファイルでParams ID、MAD2初回登録、注文、EVM精算138件成功。1.73秒 |
| `next-normal/summary.log` | 通常構成の認可・合意コア・txscript・EVMのメタデータ検査。66.04秒。Node本体は対象外 |
| `binaries-a38d8ee5f.sha256`、`check-a38d8ee5f.log` | 上記3試験バイナリのSHA-256と変更ファイルの照合。リリース用ハッシュは未確定 |

Linux 95の旧候補 `pq-a38d8ee5f` は後続候補に置換した。実網の発効DAA・署名・配備は未実施。

### 12月14日　限定費用と分割搬送の隔離検証

対象は `0683c9fe4b9c8ba73aa42edde51442204cfa81ec`。[限定費用V1](../rfc/proposals/RFC-Isolated-T12-PQ-Recovery-Fee-V1.ja.md) と [分割搬送V1](../rfc/proposals/RFC-Isolated-T12-PQ-Recovery-Transport-V1.ja.md) を隔離用に採択。公開網の発効値は未設定。

- `crypto/pq-auth/src/governance_draft/transport.rs` で目的、決議、manifest、断片順と全票を照合する。決議の消費キーは署名集合、手数料負担者、取引IDに依存しない。
- `consensus/core/src/pq_accounts/native/recovery_fee/transport.rs` が選択親の停止記録、登録済み計画、世代、前提状態、受理窓と予約を確認する。停止と後継は別の決議で、各決議の全断片と支払取引を一つのブロックの入力として検査する。
- `TransactionValidator` の隔離用入口は署名、費用、UTXO差分を確認し、全検査後に一度だけ変更を公開する。誤った停止記録、再停止、断片欠落・破損、予約不足、重複を拒否し、取消し後に再適用して同じ差分を確認した。通常の署名欄上限は16,384 B。限定形式は先頭入力だけ32,488 B。

| 4席中3席の合成入力 | 停止 | 後継有効化の予約 |
|---|---:|---:|
| 受付窓と実際の検査DAA | 50〜55、51 | 61〜70、62 |
| 発効予定DAA | 60 | 75 |
| 取引の計上量 | 7,784 B | 32,981 B |
| 断片2個の合計 | 89,659 B | 89,659 B |
| 一時Mass | 389,688 | 490,476 |
| 一時Massの残量 | 109,912 | 9,124 |
| storage Mass | 80 | 80 |
| ML・SLHの検証回数 | 1・3 | 0・14 |

通常支払にML単独を許す試験口座を使用。後継では選択済みの停止票3、後継票3、支払1のSLH検証を受付と再照合で各1回行う。署名処理の予算係数は試験値。既使用分、TB1、Court、GC2に各100を確保した。Courtを15,000にした入力では後継を拒否し、差分を残さない。台帳上の実消費、実際の通信量、独立operatorの参加は未測定。

7席中5席では3断片149,385 Bの再構成と署名検査に成功。署名本体の一時Mass下限595,840が上限500,000を超えるため、同一ブロックの収録は不成立。別の容量試験では512 Bの本文と2断片を用い、停止629,252、後継730,040の一時Massでいずれも拒否した。7席構成では復旧可能と判定しない。通常上限と定足数は維持する。

| ローカル証跡 | 観測結果 |
|---|---|
| `private10/results.log` | Rust 1.93.0で対象ソースと既存依存を用いた隔離用取引検証器35件成功、153.50秒。実験用の鍵で署名。旧候補の同一試験は重複加算しない |
| `capacity10/results.log` | 同じコアを使い容量モジュールを直接検査。3件成功。512 Bの合成本文で上限・予約・期限・不正断片を検査したため、上表の署名済み取引とは計上量が異なる |
| `pq-auth9.log` | 同一の認可ソースで分割票2件成功。停止と後継の検証は3票で83.65 / 83.22 ms、5票で142.71 / 136.51 ms。単発測定 |
| `normal10/summary.log`、`guard-0683c9fe4.log` | 通常構成の認可・合意コア・txscript・EVMのメタデータ検査とCI検査用fixtureが成功。通常ノード全体のビルドと実行は含まない |
| `proof-0683c9fe4.sha256` | 試験用バイナリ、実行ログ、引数、照合記録のハッシュ。配布用バイナリは対象外 |

ここで確認した入力は、呼出元から渡された全断片と選択状態。公開前には実ブロックからの抽出と再取得、既存予約との結合、MAD2名簿、署名journal、費用・決議・全票の一括保存、reorg、restart、Pruned・Archival IBDでの再検査が必要。メモリ上の取消し試験だけでは実DBの復旧を確認できない。
