# 実装計画と進捗

## 耐量子性修正（2026-12-03、今回のソース作業）

入力は添付ZIPのソース。下記の過去のBMR1実測・配備記録は今回の検証証跡として流用しない。

1. アドレスと鍵導出を変更禁止として元ソースを保存し、既存12語復元と4 network prefixの独立固定値を照合する。
2. UTXO要素写像をV1/V2に分離し、V1の全byte契約を保存、V2はfull-input SHAKE256と専用final domainを使う。selected-parent全UTXOの再計算と旧root照合を切替・reorgに接続する。
3. DB v8→v9はmetadataだけを同期更新し、旧行・世代を保存する。V2状態のtagを永続化する。pruning point自身のDAAでimport方式を決め、streamと実表の二重検査を行う。
4. 新規乱数生成を24語に限定し、入力拒否をwalletのclose/storage書込みより前に行う。既存12語のparse、import、鍵導出は維持する。
5. ML-DSA-87の検証backendと固定長検査を揃え、MAD2の共通検証で固定roster/定足数を確認する。TB1 channelの非canonical鍵・再利用確認を追加する。RFC-0006のsuite記載を87に一致させる。
6. 固定Rust toolchainで部品・認証・方式境界・DB・通常pipelineの試験とビルドを実行し、失敗原因を残す。結果は `docs/evidence/pq-hardening-2026-12-03.md` に記録する。

2026-12-04 JSTに実装と選択対象の検証を確定した。Rust試験は重複を除く74件が成功。アドレス関連35ソース比較・7独立固定値、UTXO V1/V2とTB1 contextの参照計算が一致した。kaspad（default EVMを含む）・wallet-core・palw-remote（private-tb1-tirを含む）のcargo checkも成功した。codegenのSIGKILLを受け、17件は同じtest.rsとproduction public APIを使う依存固定の外部projectで実行し、元ソース・検証規則は変更していない。全unit/workspace suite、release build・実台帳・複数ノード試験は完了扱いにしない。TB1とLtHash構成全体の量子安全性の定量的合成評価も未完である。

公開presetの `utxo_commitment_v2` は `None` のまま。公開採用には対象networkの発効DAAの固定、全参加ノードの更新、実台帳replay・複数ノード同期・切替負荷の検証が必要であり、この作業では実行しない。アドレスの変更や旧commitmentの上書きで互換性を解消しない。

## BMR1 最終成果物と4ノード切替

ビルド対象は `e4da2f2d6b834118d8e531dde3e23b0304132dc5`、Linux x86_64 の kaspad SHA-256 は `c06b3e6b60f22d1a2bef92fcebc1f07d3a1fb4dcd17a1e3064df67b56009ae87`。最終バイナリで親 ce4d0ccd から子 a65ac1e5 を選択し、再起動・再投入後も全152,302 UTXOのcommitmentと索引が一致した。最終リプレイの証跡manifest SHA-256 は `48e89aed014c6e730cfda6aacf73c1dbcd38261fc5672bd309e5da85f29bf191`。

配備前調査では全4ノードが旧バイナリで親を選択し、同期未完了だった。4台を協調停止し、旧DB・設定・バイナリと各席の役務を保全した。各サービスを別のappdirに切り替え、実行中のdigestを確認した。

2026-12-02 JST に全4ノードが同期済みを返し、DAA 22,922 で同じ sink `b05eb12f43e4a518…`、ヘッダーの PALW root `c98a570118d58d94…`、UTXO commitment `f19675bae88c98ae…` を返した。全台で障害 heartbeat が selected chain にあり、claim は Final だった。モデル担当3台で Qwen 8K と SmolLM2-1.7B-Instruct を読み込んだ。後者は登録時の変換を再現し、完成ファイルの SHA-256 `23ae215b3f4f8eb1d1438cc8e469493a7332750c01e8e512021e7eb71825b45f`、class ID、inventory root の一致を確認した。

[Hotfix Pre-release](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-full-rfc20-mldsa87-bmr1-22920) のタグは上記ビルド対象 commit を指す。公開後に両 asset を再取得し、配備済み実行ファイルとバイト単位で照合した。DAA 22,923 では全4台が配分 epoch 6、Qwen の利用可能枠 0、次境界 DAA 23,440 を返した。次境界の到達・移行は実測待ち。

## BMR1の配備前検証

| 工程 | 合格証跡 | 現状 |
| --- | --- | --- |
| 成果物の固定 | ソースcommit、差分、Cargo.lock、ビルド設定、コンパイラ、実行形式のSHA256 | ローカル候補 `77bd42164ec6a7562dcf30627e71db6c89e50569` のreleaseビルド完了。SHA256は `625f6aaa4d316835a4164027414bdc3107bf5bc254631c783bb50abd553f0c3f`。報告済みIBM成果物は未照合 |
| 実台帳比較 | 同じ親・merge-set・受理順序・ブロックによる旧版の拒否、修正版の受理、親子の状態差分 | 同じ停止済みcheckpointの独立コピーで旧版の失格と修正版の受理を確認。実heartbeatで対象claimはFinal。通常exposureと元本の拘束解除、他claimの不変、双方のUTXOを照合 |
| 回帰と永続化 | Panel・Producer・Final・Court・slash・期限切れ、再起動・異常終了・reorg・隔離IBDの結果 | 正常再起動・同一ブロック再投入、処理途中の異常終了からの復旧、実差分の正逆適用、隔離2ノードでのcommitment一致を確認。履歴IBDで共通祖先DAA 18,892から旧枝74件を外し、新枝8,295件を選択した時点を確認。履歴IBDも障害点DAA 22,920まで完了。fixtureの索引を修正した後、BMR1対象16件と関連14件は全件成功。追加のexec_v2試験は102件成功、1件失敗、1件ignored。実行ブロックの設定を追加した再試験も102件成功、1件失敗、1件ignored。同じfixtureが過去のEXEC行を新規受付に使い、受付DAA不一致で拒否された。新規受付での拒否と、同じjournalのアーカイブ投影順・所有者を個別に検証するようfixtureを修正。再試験は103件成功・失敗0・資源計測1件ignored。前回失敗ケースの成功を確認し、同じ実行ファイルでBMR1 16件、関連14件、Court・Producer 5件も全件成功 |
| 運用 | DB互換性、復元・混在条件、手動更新手順、明示的な配備承認 | 旧版の失格記録を保持したDBは修正版で再投入しても親に留まった。実台帳の障害直前checkpointからの復元を確認済み。今回の公開段階はHotfix Pre-release。配備・公開は未実施 |

### 実台帳と回帰試験の追加記録

- DAA 22,920の途中で強制終了した隔離ノードを同じDBで復旧し、実heartbeatを再適用した。停止後のPALW状態と差分は正常終了のコピーとバイト単位で一致した。UTXO全152,302件を再計算し、総額1,007,724,449,593,467,540 sompiとcommitmentの一致を確認した。
- 履歴IBDでは、DAA 19,187から19,192までの選択チェーン198ブロックについて、受理された199件のトランザクションの順序が両ノードで一致した。区間末尾の実ブロック、selected parent、merge-set、ヘッダーのPALW rootとUTXO commitmentも一致した。続いて実ブロック本体21,728件を処理し、22,760と22,850の各境界の親子を照合した。受信側は22,920のheartbeatを選択し、両ノード停止後にPALW状態・差分が正常リプレイとバイト単位で一致した。各DBから全UTXOを再計算し、commitmentの一致も確認した。
- 障害ブロック処理後のUTXOインデックスをリプレイ側・隔離IBD側の各DBから読み、両方のvirtual parentと流通量を照合した。流通量は152,298件、1,007,522,006,053,923,528 sompi。全UTXO総額との差額202,443,539,544,012 sompiは市場のsink 4件と一致し、activation sinkは0件だった。
- 修正候補でPanel 74件、資産会計36件、モデル登録・状態遷移18件の回帰試験が成功した。ノード側reorg試験の初回ビルドはEVM限定のテストモジュール参照と署名型の不一致で失敗し、試験本体は未実行。EVM有効での再ビルドはテスト側の237件のコンパイルエラーで終了した。現行署名型との不一致と変数のスコープを診断用の13ファイルで修正し、元の67個の依存ライブラリを使ったテスト対象全体の型検査が成功した。報酬決済・reorg試験本体は元のソースと一致し、EVM有効ノードの隔離試験で2回成功。reorg後の枝Bは支払済み500,000,000 sompi、未払0、poster引落600,000,000 sompi（報酬と手数料）。元の枝への復帰、同一claim再適用、coinbase決済後も報酬と引落は各1回だった。Courtの停止・期限切れ・二重返却防止とProducer期限の追加5件は成功。
- Qwen2.5-1.5Bの8K用PALW資材で実際のCPU整数推論を実行した。20トークンの入力に対して数字4と終端を生成し、1スレッドと2スレッドで各生成ステップのトークンと整数logitが一致した。
- 障害ブロック受理後、Courtの外部申立て予約が21/21から20/21に減った。対象モデルの登録は承認済みで、ready席は1/7、対象bondのProducer担保不足額は0。新規Claimに必要なモデル配分枠は1,000,000単位、利用可能枠は0だった。再登録・再承認は行っていない。

## 既存の公開準備計画

以下は各見出しの計画に限定した決定である。

## 保存容量管理とTestnet公開完成条件（2026-11-25）

- 作業目標はPALW実装完成、Pruned Node対応、Testnet公開準備。DAA 8602のS3台帳、実受賞、決済途中の状態と対応する復元世代を保存する。
- 容量はピアのDB、Court journalと差分、期限付き資料、ログ、snapshot世代ごとに計測する。共有extentを含む論理量と実ディスク消費を区別し、低容量時は実走を停止する。キャッシュ削除の反復で実走を延長しない。
- pruning・重複排除・圧縮・世代交代は保存台帳と短時間fixtureで検証する。state root、未決着の資料と原期限、pruned IBD、再起動、reorg時の復元、報酬UTXOと決済frontierを照合する。
- Codex単独でTFO3の残決済、TB1、FOW1、QF1、MAD2、MOE2を順次接続する。同じS3の受賞から残決済を実証し、公開対象の通常経路がすべて接続されてから最終総合試験を実施する。途中で新たな長時間試験を開始しない。
- 公開有効化、QF1のREVIEW_HOLD解除、VPS配備はそれぞれ別途承認を要する。

## Testnet公開準備計画の実装・検証順序（2026-11-27 ユーザー改訂）

`testnet-launch-execution-plan.md` の今回の実装では、主担当が Step 1 と全体の統合を進め、Step 2・3・4 は各 1 体のエージェントが並行してコード実装まで担当する。3 担当ともビルドと試験実行は行わない。主担当は各 Step の実装が済んだ時点で `docs/devnet/palw-release-readiness.md` に変更内容と未検証項目を記録する。途中の短時間検証を求める従来の記述には、この計画に限り本節を優先する。

検証用バイナリの作成と試験実行は、Step 5 までの実装がすべて揃ってからまとめて行う。ビルド前に devnet の実空き容量と必要な作業領域を確認・確保し、同じ実装版で各 Step の短時間試験、統合試験、継続負荷試験の順に行う。結果・終了コード・実測値を各 Step の記録に追記し、該当する合格条件を確認した時点で検証完了とする。
