# 耐量子性修正・アドレス不変の検証記録

作業開始：2026-12-03、検証確定：2026-12-04（Asia/Tokyo）。本記録は添付ソースに対する実装と検証の記録であり、公開ネットワークのactivation、配備、量子安全性の形式的な証明完了を表さない。

## 1. 対象と固定条件

入力ZIPのSHA-256は `3d5b316f34ea3e0442dd23980e19811a861232bb98aa60ffe882c2b42806ea95`。比較用の元ソースを保存し、別の作業コピーを変更した。既存の過去の実台帳・4ノード検証記録は今回の成功証跡として数えていない。

ユーザー指定のEVM預入LMCのECDSAアカウント署名は例外。**鍵・アドレス導出形式は変更禁止**とし、既存のBIP39復元、keygen seed導出、network/account/change/indexのbyte列、ML-DSA鍵、公開鍵hash、domain、64-byte payload、version、prefix、address codec、標準scriptを保全した。EVMアカウントに帰属するPOSITIONは引き続きそのEOAの認可に従う。

## 2. 実装変更

### UTXO commitment

`crypto/muhash` に `LegacyV1` と `Shake256V2` を追加した。旧方式の要素hash、ChaCha20、lane、empty root、最終hash、4096-byte状態と旧serde/Borshを保存する。V2は完全なcanonical要素からdomain-separated SHAKE256で4096 bytesを直接得る。32-byteの中間圧縮は置かない。最終BLAKE2b-512はV2専用domainを使う。

受理headerのDAAで方式を決める。境界ではselected-parentの完全UTXO viewを旧新両方式で再計算し、元のstored rootとの一致を確認する。過去headerや親のstored accumulatorは変更しない。通常受理、候補生成、virtual更新、fee/Manifest再試行、receipt template、正逆reorg、pruning検査、IBDを同じ判定へ接続した。異方式の結合は空でも拒否する。

V2 accumulatorの永続化payloadは `0x02 || lanes[4096]`。bincodeにはbyte-stringの長さframingが付き、これはDB value全体の長さではない。DB管理版は9とし、v8からはmetadataのみを同期writeで更新する。この移行処理では旧世代・UTXO・current/staging・propsを保存する。通常起動では既存DBの版として8と9だけを許し、0〜7および10以降を拒否する。版不一致を理由とする削除やdowngradeをしない。明示的な `--reset-db` と、移行後の既存世代cleanupは別の処理である。旧unframed BorshのV2書込みは拒否する。旧readerだけでversionを推定せず、新入口ではversioned codecとheader由来の期待方式を併用する。

DB移行はdaemonと直接Factoryを利用する経路の両方で、同期永続化の成功後にのみconsensus writerの起動へ進む。永続化に失敗した場合は中止し、投機的なv9 metadata cacheを残さない。

### ウォレット

共有のランダムmnemonic生成で24語だけを許す。12語の指定はtyped errorで拒否し、walletのcloseやstorage作成より前に検査する。既存12語のparse/import/restore・passphrase・seed導出は保存する。復元が元のentropyを増やすとは扱わず、独立乱数で作った新鍵への通常送金を移行手段とする。

### ML-DSA認証・TB1

MAD2とMiner/Panel/Courtに接続された認証を、既存native txと同じportable ML-DSA-87検証へ揃えた。固定長は既存の共通primitiveとライブラリ型へ結び付ける。MAD2の共通署名検証自身も `f >= 1`、`n = 3f + 1`、定足数下限 `q = 2f + 1`（`q <= 署名数 <= n`）、完全なroster形、署名者重複・範囲・長さを検査する。上流で既に検査していた条件を共通入口でも保証する変更であり、従来の認可迂回を実証したという報告ではない。

TB1の実suiteはML-KEM-768、ML-DSA-87、AES-256-GCMのまま。wire/context/domain/署名対象は変更していない。署名済み非canonical KEM鍵の拒否、過去のreceiver confirmationで新recordを送らせない境界試験を追加した。RFC-0006の65表記を実装の87へ一致させた。

### ビルド互換

元のlockfileにある `libcrux-platform 0.0.4` は、指定Rust 1.93.0でCPUID intrinsicの3呼出しにE0133が発生した。同版をvendorとして保存し、3箇所だけ明示的unsafe blockと根拠コメントを追加した。CPU判定、並行処理修正、暗号算法、鍵導出を変更せず、暗号依存のdowngradeも行っていない。元crateのchecksumと変更範囲は `vendor/libcrux-platform/README.compat.md` に記録する。

## 3. アドレス不変の証跡

[address-invariance.json](pq-hardening-2026-12-03/address-invariance.json) に35件のソース比較と7件の独立固定値を記録した。鍵導出のproduction全文、復元関数、payload/domain、prefix/version/codec、標準script、送金のreceive/change経路は一致した。変更した認証helperではアドレス関連関数を個別に比較し、署名検証backendだけの差分であることも確認した。

4つのnetwork addressは、元から同梱されていたNIST ACVP keyGen公開鍵とPython標準ライブラリから計算した期待値である。修正後Rustの出力を新しい期待値として登録したものではない。既存12語のBIP39 seedとkeygen seedにも独立固定値を置いた。追加したRust試験でも同じアドレス固定値を照合する。

```sh
python3 UPDATED_TREE/scripts/verify/pq-address-invariance.py \
  --original ORIGINAL_TREE --updated UPDATED_TREE \
  --output address-invariance.json
python3 UPDATED_TREE/scripts/verify/pq-utxo-commitment-reference.py --check
```

## 4. 実行結果

Rustはリポジトリ指定の1.93.0、依存関係はlockfile固定で検証した。元のdevelopment profileでの大規模crateのcodegenはSIGKILLとなったため、後続の検証では次のpackage別設定をコマンドに追加した。テストのbuild jobsは1、checkは2または4。後半の実行ではdebug情報とincremental buildも無効化し、codegen unitsを256にした。個別の引数・環境・終了コードは [verification-results.json](pq-hardening-2026-12-03/verification-results.json) と各ログに記録した。リポジトリのrelease/profile設定自体は変更していない。

```text
--config profile.dev.package.kaspa-consensus-core.opt-level=0
--config profile.dev.package.kaspa-consensus-core.debug=0
--config profile.dev.package.kaspa-consensus.opt-level=0
--config profile.dev.package.kaspa-consensus.debug=0
```

<!-- VERIFICATION_RESULTS_START -->
**今回実行した選択対象のRustテストは計74件成功、最終実行で失敗0・ignored 0。** 過去の試行で成功した同じテストを重複加算していない。

| 対象 | 成功数 | 確認した内容・証跡 |
| --- | ---: | --- |
| UTXO accumulator | 18 | 旧方式の固定値・codec互換、V2の固定値、追加削除、方式混在拒否。[ログ](pq-hardening-2026-12-03/logs/muhash-tests.log) |
| ウォレット | 32 | bip32 8件、PQ CLI 5件、wallet keys 19件。新規12語拒否、24語生成、既存12語復元、署名、固定アドレス。[ログ](pq-hardening-2026-12-03/logs/wallet-tb1-final.log) |
| TB1 channel | 7 | 正常通信、署名・context検証、非canonical KEM鍵とconfirmation再利用の拒否。同上のログ |
| UTXO設定・identity | 5 | 未設定・never・genesis・発効DAA、fork/schedule fingerprint、既存5networkの固定値、旧UTXOをV2差分で消費。[ログ](pq-hardening-2026-12-03/logs/isolated-pq-verified.log) |
| UTXO通常pipeline・IBD | 2 | 境界を跨ぐ枝のselected-parent交代、履歴の保存、全DB ownerを解放したcold reopen、再開後の次ブロック受理、不正scheme・不正staging tableの拒否。同上のログ |
| DB互換 | 4 | 実RocksDBでv8→v9のmetadata移行、旧行・世代の保存、永続化失敗・retry、直接Factory経路、未知版の拒否。同上のログ |
| MAD2認証 | 2 | 公開admission入口でf=1/2、YES/NO、q〜n、署名・roster・slot・context改ざん等の拒否。同上のログ |
| 従来署名の拒否 | 4 | 既存のPQ script policy integration test。従来opcode・scriptの拒否。同上のログ |
| **合計** | **74** | 成功した最終実行のみを集計 |

`cargo check --locked` は、consensus library、および **kaspad・wallet-core・palw-remote** の対象で成功した。後者はkaspadのdefault EVM機能とremoteの `private-tb1-tir` を含む。[consensusログ](pq-hardening-2026-12-03/logs/consensus-check.log)、[node・wallet・remoteログ](pq-hardening-2026-12-03/logs/node-wallet-check.log) を参照。これは型検査と依存関係のビルド確認であり、release実行形式のリンク・起動・稼働台帳の検証ではない。

独立したPython参照計算でも、アドレス関連の35ソース比較・7固定値、UTXOのV1/V2固定値、TB1 contextを照合した。UTXOの固定値は [vectors.json](../../consensus-vectors/pq-utxo-commitment/vectors.json)、TB1の旧新期待値の再現は [tb1-context-reference.json](pq-hardening-2026-12-03/tb1-context-reference.json) に記録する。

### 実行できた範囲と再現方法

full core unit harnessおよびEVM/private機能を統合したconsensus integrationのcodegenはSIGKILLとなり、これらの全体試験は完了していない。そこで上表の最後の5対象・計17件は、リポジトリ内の**同じtest.rsを直接参照する外部Cargo project**から、通常のproduction public APIに対して実行した。テスト本体のコピーやassertion変更、検証規則の無効化は行っていない。外部projectはEVM/private integration機能を要求しない。EVMを含むノード側の確認は上記のcargo checkに限られる。

[pq-isolated-tests.py](../../scripts/verify/pq-isolated-tests.py) は元workspaceの依存関係・patch・toolchainを継承する。元lockfileから除外対象を整理した後、新しい依存version/source/checksumや不許可の依存edgeが増えていないことと、元testファイルのhash不変を機械検査した。[provenance](pq-hardening-2026-12-03/isolated-provenance.json)、[lock検査結果](pq-hardening-2026-12-03/isolated-lock-check.json)、[使用lockfile](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/pq-hardening-2026-12-03/isolated-Cargo.lock) を同梱する。

以下はリポジトリrootを `REPO` とした再現例。offline実行には、lockfileで指定する依存と必要なnative build toolsが事前に必要である。

```sh
REPO=/path/to/LLM-chain-main
PQ_TEST_PROJECT=/tmp/lmc-pq-tests
python3 "$REPO/scripts/verify/pq-isolated-tests.py" generate \
  --repository "$REPO" --project "$PQ_TEST_PROJECT" --include-txscript
cd "$PQ_TEST_PROJECT"
cargo metadata --offline --filter-platform x86_64-unknown-linux-gnu \
  --format-version 1 > metadata.json
python3 "$REPO/scripts/verify/pq-isolated-tests.py" check-lock \
  --project "$PQ_TEST_PROJECT" --metadata "$PQ_TEST_PROJECT/metadata.json"
RUST_MIN_STACK=33554432 cargo test --offline --locked -j1 --tests -- --test-threads=1
```

検証機ではclang 18.1.1・cmake 3.31.6と、固定依存から構築したRocksDB静的libraryを使用した。RocksDBの再利用元とSHA-256は [rocksdb-native-cache.json](pq-hardening-2026-12-03/rocksdb-native-cache.json) に記録する。リポジトリへnative binaryやtoolchainは追加していない。

### 途中の失敗と対応

- TB1の旧context期待値は下記の独立参照計算で原因を特定して訂正し、7件すべて再実行した。
- cold reopenの初回fixtureがgenesisの新規作成フラグを引き継ぎ、既存genesisの再登録で失敗した。通常のFactory Existingと同じ `process_genesis=false` を再開時に指定した。productionのgenesis検証は変更せず、再開後の次ブロック受理とselected parentも確認した。
- 最初の外部project実行では、大きい `Params` を値で渡す固定値試験が未最適化buildの標準test thread stackを超えた。同じtest binaryを32 MiBのstackで再実行して5件成功し、続いて17件すべてを同条件で実行して成功した。assertionや対象network数を減らしていない。
- 最適化codegenのSIGKILL、旧fixtureの失敗、stack overflowを含む途中の記録も `docs/evidence/pq-hardening-2026-12-03/attempts/` に保存した。成功件数には含めていない。

全workspace・core/consensusの全unit suite、追加したprivate helperおよびT12 armingのunit test、release build、実ノード起動、実台帳replayは未完了または未実行である。公開APIの選択試験の成功をこれらの成功に読み替えない。
<!-- VERIFICATION_RESULTS_END -->

TB1の初回試験で、旧ML-DSA-65用のcontext hash期待値が残っていたことを発見した。元のencoderと修正後encoderは同一であり、PythonのSHA3-512で2592-byte鍵の正規入力を計算すると実装出力へ、1952-byte鍵へ戻すと旧期待値へそれぞれ一致した。productionのwire/domainを変更せず、独立計算を伴うfixture訂正とする。

### 配布物の整合性

元ZIPが記録していた170ファイルの実行属性を維持した。[zip-file-mode-preservation.json](https://github.com/MISAKA-BTC/LLM-chain/blob/e26eb19452da7ee0a88d34316dd4f8c2e82b3a87/docs/evidence/pq-hardening-2026-12-03/zip-file-mode-preservation.json) に比較条件を記録する。最終の差分一覧・全file hash・patch適用検査・ZIP再展開照合・配布物SHA-256は、別添 `PQ-hardening-verification.json` を確認する。patchは元ZIPに相当する独立コピーへの適用を検査し、ZIPは全entryの内容と実行属性を完成ソースと照合した。

## 5. 公開有効化と残る評価

`Params.utxo_commitment_v2` は**すべての既存公開presetで `None`**。PALWの包括的armingもこれを有効化しない。ソースを入れ替えただけで既存チェーンのUTXO hashが変わる設計ではない。有限の発効DAAを設定するhard forkには、対象network・全ノードの更新と実測を伴う協調切替が必要である。

公開activation前に、実台帳replay、大規模集合の全再hash費用、境界付近の複数候補・reorg、PALW bond/slash/fee/ManifestとEVM deposit/withdrawを組み合わせた境界、隔離IBD・複数ノードの同一commitmentを検証する。今回のfixture試験を稼働ノードの検証として数えない。orderly cold reopenとprocess crashを区別する。

DB9へ更新後に旧binaryを同じDBへ戻さない。切替前の整合したbackupを使用する。v9番号を手で8へ戻す操作、UTXO再計算を旧headerへ上書きする操作は移行手段ではない。

V2は既知の256-bit要素圧縮を除くが、SHAKE出力長・lane数・最終64-byte幅だけでLtHash構成全体の量子bit強度は確定しない。TB1の量子・適応的侵害・並行session・native安定性を含む定量的合成評価も未完のままである。**本修正を「EVM例外以外の全システムについて、量子安全性の証明・公開運用検証が完了した」とは表明しない。**

## 6. 仕様と根拠

- [RFC-0001 §9](../rfc/0001-principles-and-governance.md#9-ネットワークと基盤identity)：アドレス固定、新規entropy、EVM例外、保証範囲。
- [RFC-0006 §3・§11](../rfc/0006-tb1-randomness-and-release.md)：TB1 suiteと合成評価の限界。
- [RFC-0018 §9](../rfc/0018-storage-pruning-and-ibd.md#9-utxo-commitmentとpalw状態root)：正規要素、domain、発効、移行、DB、IBD。
- 対応するADR-0001・0006・0018：選択理由と互換性の帰結。
- [NIST FIPS 204](https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.204.pdf)、[FIPS 203](https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.203.pdf)、[FIPS 202](https://nvlpubs.nist.gov/nistpubs/FIPS/NIST.FIPS.202.pdf)：採用した署名・KEM・SHAKE標準。標準部品の採用はcustom protocol全体の安全性証明ではない。
- [BIP39](https://github.com/bitcoin/bips/blob/master/bip-0039.mediawiki)：元entropyとmnemonic、seed復元。24語への新規生成ポリシーは本修正、復元のbyte契約は既存のまま。
