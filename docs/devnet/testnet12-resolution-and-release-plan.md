# Testnet12 障害の解決と公開までの実行計画

**12月17日 20:55 JST　初回公開の確認範囲を改訂**　[短時間確認と公開後の実測](../maintenance/testnet12-release-checks-1216.md#t12-quick-1217)。今回の公開判定から長時間実測待ちを外す。従来の記録・試験合否と合意規則を維持する。公開操作は未実施。

## 無人連続運転を妨げる要因

公開候補の計画には、役務ごとの処理時間、期限別の共有枠、資金拘束・資料・配送待ちの流入と解放を含める。末尾の未決Courtによるpinは原契約の解除・裁定まで追う。 [状態遷移と依存](testnet12-cycle-dependencies.md)・[モデル別実測](testnet12-model-throughput.md)・[公開枠と累積義務](testnet12-public-capacity-evidence.md)

## 2026-12-12 14:55 JST　隔離35932d9e終了、新規Claim 0/2

会期は12:54:47から全体上限7,200秒まで。設定作業は1,363.795秒（上限3,000秒）、資本実効待ちは4,759.245秒。DAA 1452の資本、同一台帳のPreflight（1回目で許可）、通常worker 11本の起動を確認。初回Job `7f2d667a…` の実推論は17.147秒、元Ticketは自然落選し送信取引は0。後継の実推論開始は0。新規Claim・G14完全再実行・4台Final・受賞・報酬拘束は各0。600秒の推論開始間隔は未測定。[通常Minerの計測](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/ordinary-workers/timing/events.local-paid.miner-0.5032-86f7ebfa72b759402e4d8cff55ab95de.jsonl)・[起動許可](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/lifecycle-admitted.json)・[セットアップ実測](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/setup-timing.json)

4台の共通枝にROLE Ready 16/16とBlue 3172があり、同ブロックのROLE freezeが欠落した。指定費用を持つnode-3には署名意図が保存されず、node-1の空heartbeatは親の出現から241 msで同位置を消費した。前回成功時は1.891秒。後継KEY・HCR・EXECに必要なこの遷移を優先して修正・検証する。両EXECの指定Blue 2962→3642の実生成時刻差は761.148秒。隔離の100倍上限下でも、通常heartbeatの120秒＋猶予20秒を62秒刻みで満たすには3刻みを要する。候補の時計見積もりにはこの140秒を使い、固定した処理速度を実走で評価する。[ROLE両会期の比較](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-freeze-3172-comparison.json)・[4台の履歴](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/exec-window-control-01/read-history.log)

最後の資源標本はDAA 1939／Blue 3887。会期は元の時間上限で終了コード1、8ノードは各0で終了しDBを保全した。追加genesis 1回の承認枠は消費済み。旧会期の署名・資金・元期限を引き継ぐ再実行は行わない。ROLE V2は今回無効。次の新規会期は修正版の一括検証後、対象版・発効条件・費用と時間上限を特定して判断する。[会期終了](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/exec-window-control-01/exit.json)・[ノード終了](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/native-close-1797054888127218000.json)

## 2026-12-12 13:57 JST　配布前の停止DB照合と次の検証版

Seat5・Seat7の停止DBは2台合計1,903ファイル・13,079,634,641 B。各ファイルの内容が停止時manifestのSHA-256と一致し、照合前後で稼働中の公開ノードのPIDは一致した。[Seat5の照合票](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/linux-stopped-db-hash-01/seat5-verify.json)・[Seat7の照合票](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/linux-stopped-db-hash-01/seat7-verify.json)。公開候補を用いたDB移行・復元は今後の検証項目。

隔離運転中の `1c2f9459d` を親に、次回検証用ソース17ファイルを `96177e8df6889d615ec69c0062dddb4df3366e29`（tree `f82c4a11b2020b85c5464c7cc74743e6ba680258`）でローカルに固定した。[検証用Gitリポジトリ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/release-sources-s2kx4gzg/candidate.git)のrefは `refs/heads/codex/t12-release-observation`。4台のROLE台帳行からのroot再計算・再起動後の照合、分岐変更後の計測、署名済み受領記録とTCP接続別バイト数の観測、停止DBの独立コピー照合を含む。PythonのROLE・fleet・計測回帰は合計14件通過。Rust一括ビルド、物理搬送の実測、新規ROLEの実解除は未実施。稼働中の会期は起動時のバイナリ・設定を使用する。

## 2026-12-12 13:15 JST　隔離 35932d9e の初期配賦完了

固定版 `1c2f9459d3fa435eb52ca5c002548467aa8bf708` の追加1回は12:54:47 JSTに開始済み。4席の初期KEYが選択枝に入り、321件の異なる出力を確認した。合計410.615 BILI、分割手数料0.8025 BILI。運転スクリプトが予定の8台のholderへ切り替え、全8台が同じ時計値に応答した。モデル資本実効化、2件の推論開始・Claim・Final・受賞、600秒間隔はこの時点で未確認。[起動記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/exec-window-control-01/launch.json)・[配賦](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/initial-setup/execution/all-321-allocations.json)・[段階記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/stages.ndjson)・[8台の応答](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-exec-window-01/runtime-eight-1797047687349469000/active-fresh-eight-ack.json)

次の担当はこの運転の終了記録と通常workerの計測を引き継ぐ。署名前に固定したこのgenesisではROLE解除V2は無効。解除V2の検証には発効済みの契約、元期限前後の4台のrootと拘束額、再起動・IBD・reorg後の照合が別途必要。[固定版の検査範囲](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/private6/offline-verification.json)

### 公開前に残る3項目の実行先

| 項目 | 現時点の成果 | 合格に必要な次の証跡 |
| --- | --- | --- |
| [ROLE解除V2](testnet12-role-v2-verification.md) | 次候補の隔離Node・CLI・復旧レビューで同一の発効記述とSHAを指定できるようにした。旧8 BILIはDAA 2033〜2035の4台で照合済み | 固定ビルド、発効済み新規契約で期限前後の解除額と4台のroot、restart・IBD・reorg |
| [Court・共有枠・経済容量](testnet12-public-capacity-evidence.md) | 公開・隔離の計測元と単位を整理。次候補の公開GC2検査CLIでcalendar幅・位置別上限・Minimalサービス間隔を出力する変更を追加 | CLIのビルドと実出力、同じ選択親での競合、実搬送と6時間保持のピーク、実受賞後の会計 |
| [Linux配布・公開DB移行](testnet12-linux-db-migration.md) | IBM・host95の停止DB計1,912ファイルの名前とサイズが目録と一致。先行候補1c2向けLinuxビルドの入力を照合 | 最終ソース固定後に通常Node・CLIをビルドし、DBの各ファイル内容、移行・復旧、配布SHAを照合 |

<!-- t12-fence-sync-72005980 -->
## 2026-12-12 12:27 JST　追加隔離 72005980 の記録

**公開判定は保留。** 別承認の隔離1回を `7d6dfb8b1cdf4e8f262e309959c6b185d39a650e` で使用。旧台帳と旧8 BILIを保全し、独立した鍵・DB・テスト資金を使用した。8ノードと4観測者はMac Studio上で1人が管理する。初回・後継ともにJoint Readyを選択枝と署名要求で照合。初回の有償推論は1件完了し、Ticketは自然落選した。後継EXECでは同居ノードのheartbeatが指定Blueを先に使用し、最後の受取先手数料の署名前に安全停止。2回目の推論開始なし。Claim・完全再実行・G14 Final・自然受賞・報酬拘束は各0件。600秒間隔は未測定。4台一致のDAA 1818／Blue 3642で8台とも終了。今回の承認枠は使用済みで、再開・署名の使い回しは行わない。次の隔離1回に限り条件付きで別途承認済み。下記の条件が成立するまでは新genesisを作成しない。 [実走と停止の照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fence-sync-control-01/result.json)

新規ROLE解除V2を検証用 `de92771df828be922470233c14d0acbacf97d192` で固定し、同じ38ファイルの差分を作業ツリーに反映した。Rust対象483件中480件合格、失敗0件。手動容量計測3件は未実行。旧8 BILIは元の拘束を維持し、公開網の発効DAAは未設定。今回の隔離実走は従来版のためV2の現物検証には数えない。 後継EXECの競合対策を別の検証コピー `86d8a07a676158d26e92893e18ac40f4f1d125e9` で固定し、2ファイルを反映。関連12試験が通過。実ノードでの再検証は未実施。 後継のVSS通信後の待機を含む統合版 `1c2f9459d3fa435eb52ca5c002548467aa8bf708` の同じ43ファイルを元の作業ツリーで照合した。通常Mac版ノード・CLIはROLE版 `de92771df` でビルド済み。統合版は運転スクリプト663件、実装に関連する13件、隔離時計12件、保存済みのMetal 3件が通過した。新genesisでの追加1回はビルド、回帰、実モデルの短縮確認が前提。現時点で未使用。 [検証範囲](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/exec-window-control-01/scope.json)

[初回復旧と321件の照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fence-sync-control-01/checkpoint.json)・[実走の段階記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fresh-eight-fence-sync-01/runtime-eight-1797038263820667000/stages.ndjson)

- 起動前の39試験が通過。DAA 9のブロック伝播は3台で20.857〜21.006秒。120秒の再同期待ちで通過し、DAA 40で起動時の4台と再照合した。DAA 51／Blue 104で復旧取引・割当・commitmentが4台一致。復旧手数料554,025 sompi。初期KEYの4台確認はDAA 67、70、73、77。
- 321件の署名記録と送信結果の取引ID、送信額、確定記録の手数料を照合。配賦410.615 BILI、分割手数料0.8025 BILI、計411.4175 BILIで上限412.22 BILI以内。DAA 103でモデル資本201.65333013 BILIの予約を確認。初期設定の作業時間は資本実効待ち開始まで1180.597秒。初期設定上限3,000秒、実効待ちも含む全体上限7,200秒。設定済みの無人切替でHolderサービスを8台に接続した。
- 経過時間は実時計、チェーンは隔離用の加速時計。推論間隔は同一bootの実推論開始2件から測る。EXEC締切の間隔や単体試験を代用しない。外部入金、旧資金の転用、公開有効化、VPSへの配備、QF1解除はいずれも行わない。

### 初回と後継の実測

- 実効化はDAA 1452。開始許可後に通常worker 11本を自動起動。初期設定は有償運転への移行まで1,225.576秒、資本実効待ちは3,226.192秒、閉鎖までの経過は5,382.985秒。初回復旧後の手動操作なし。停止時の4台の選択点とcommitmentは再照合済み。8台の終了コードはすべて0、管理プロセスは異常を検出して1で終了。DAA 2034の役務終了境界に未到達。部分照合でClaim候補なし。未決責任、資料保全、拘束残高の完全な終了確認はできていない。新旧DB、元の鍵、署名journal、資料を保持する。
- [4台の選択履歴・VSSの席別照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fence-sync-control-01/vss-live.json) はBlue 2630〜3610の981ブロック。初回PANELの2698を含む。初回EXEC・PANEL・ROLEは各交換60/60、選択受理16件ずつ。初回Joint Readyは2924。後継KEY 4席は3208〜3211、HCR 3214、権限移行3266。後継PANELは3330までに交換57/60、行12・交差45、Ready受理13件。ディーラー順に3・4・4・2席で3列が適格。後継EXECは60/60で16件受理。後継のJoint Ready搬送4件のうちMiner登録の準備元と一致したのは3605。後継ROLE 60/60、Ready窓は停止後。席別の時刻・余裕と制限付き警告を記録し、正確な再試行回数は未計測。
- 初回はBlue 2962／DAA 1478、証明2976。Job `ba13f31c…` の有償推論は11:32:54.724〜11:35:14.533 JSTで、同一ホストの単調時計差139.808633秒。Ticket `e7c590b1…` は元target以上。Originalは送信なし。PANEL締切3010の採掘ログまで約36.521秒しかなく、5本の監視workerが3011で未受付終了を記録。当選時でも同じ所要時間では間に合わない。固定入力再生・実当選・公開時計の判定を分ける。
- 後継は親 `00f28686…` の出現から785 msで同じノードのheartbeat `1af01c12…` がBlue 3642を占有。Miner登録と受取先3件、手数料0番と2番の署名は保存済み。1番の手数料は署名直前の親不一致で拒否。登録グループの封印・送信なし。元期限、署名束縛、親照合を維持する。初回と後継の指定Blueの採掘ログ差895.104秒、初回推論から後継位置まで870.114秒。いずれも開始間隔の合格証跡には使えない。
- 実走の8台合計RSSは標本最大6,819,512,320 B、空き最小26,368,086,016 B。Metalの完了3区間は12.03〜12.89 MH/s、先頭当選nonceはすべて上位半分。初回EXEC〜Blue 3610の同一DAAの隣接324組中322組はヘッダ時刻差235〜245秒、中央値239.650秒。隔離時計の指示間隔と実効進行を区別する。PoW、合意と元日程は変更していない。

### 後継EXECの競合修正と次の判定

- [反映差分とSHA-256](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/wait-applied.json)・[関連12試験](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/guards5/execute.log)。`kaspad/src/palw_heartbeat_miner.rs` と `kaspad/src/palw_heartbeat_miner/exec_close_wait.rs`。隔離時計有効時のpaid Devnetで、通常の空テンプレートかつ同じ選択親・全親で準備済みのEXEC指定Blueに限り、ローカルの空heartbeatの探索を1回だけ最大4秒待つ。初回の親からグループ包含までの計測3.559秒に基づく。適格な非空テンプレート・親変更・終了通知で早期復帰し、再構築する。公開網、他ノード、親変化時の拒否、送信排他、署名前照合、難易度、合意期限を維持。外部競合、遅延による不成立は残る。
- 次回は時間不足を見逃さない。通常ノード・CLIのビルド、実モデルと資料の固定入力再生、署名・包含、G14再実行、後継VSSと推論開始の全時間を評価する。今回の初回推論が受付残時間を超えたため、開発・試験profileで `misaka-palw-tir-exec` のみ最適化レベル3を検証する。検証規則、参照TIR、算術検査は維持。次回の新規費目上限や公開発効日は変更していない。

### ROLEの検証範囲

- [変更38ファイルとハッシュ](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/promoted.json)・[差分](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/test4-candidate.patch)・[試験結果](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/test4/evidence/result.json)。検証用の独立コピーを使用。利用者の元ブランチとindexは変更なし。差分のSHA-256は `28a662b26e3fb455efbe9f8025ac70490c8ae4ca8853486bead7618a78618173`。
- RFC・ADR 0006と0012に沿い、受理時の版情報に割当あたり207 Bを予約。元の期限、席ごとの係争、未履行の役務、実回収と残額を照合し、1遷移最大4席を解除する。旧契約、他の役務と旧履歴のrootを維持する。旧契約には当時の確定手順を使う。
- 新規境界8件、公開・既存互換34件、共通役務41件、公開条件48件、履歴等349件。最初の試験で分かった初回予約前の原資行の有無、隔離用容量と公開設定の排他、FastFinal600の発効点、没収設定を検査するための成熟条件を試験入力に反映。発効前後の混在、回収済み元本の保全、繰り返し適用、undo/redo、Borsh状態復元とroot照合を確認。テストバイナリSHA-256は `6076d9dcd29263ca47cf6b9eb54aac927784f17b4accce5e64e54df3ab2e38f9`。
- 新版の実4台の確定・再起動・IBDは未実証。係争のため除外された席以外で、元の期限列の先頭4席すべてに未決の供給責任が残ると、後続席の処理はその解消まで遅れ得る。通常のLinux配布物作成と公開は未実施。

### 次の隔離実走の準備

- [通常Mac版のビルド](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/ordinary4b/verified.json) でnodeとCLIの埋込commitとSHA-256を照合。最初のビルド中に空き容量の監視で停止した。未完了のリンク出力を圧縮して復元ダイジェストを確認。休止中のRust試験実行ファイルとCargoキャッシュをAPFSで透過圧縮し、前後の内容・属性を照合した。再ビルド成功。最新の統合版での通常ノード、Linux配布物の合格は別途必要。
- [変更43ファイルの照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/pace-applied.json)・[13試験](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/guards6/execute.log)・[運転用の試験](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-v2-integration-01/checks6/checks.json)。13件は先の12件を含む。新規に完了した隔離VSS通信の処理時間を500 msの待機枠へ算入し、25 ms以上休む。失敗・重複・無通信時の待機は維持。隔離ビルドは既存の推論用TIR、ML-DSAとそのSHA3の最適化を検証。元の検証手順と依存版を維持する。
- [時計の差分](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fence-sync-control-01/staged62/clock.patch)・[12試験](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fence-sync-control-01/staged62/tests.log) は単一周期での9件を含む。前回の開始審査には約42秒を要した。隔離上限100倍、1回最大62,000 ms、全8台の応答とプロセス同一性を条件に固定する。更新判定の間隔は開始前1.2秒、承認済みの有償運転マーカーと8台のPID・manifest・genesisを照合後は一律0.62秒とする。途中のJob・当落・進行による調整なし。総時間、期限、時計の上限、難易度は維持。実際の推論開始間隔は有償推論の同一bootの単調時計で測る。

### これ以前の実走と判断の記録

<!-- /t12-fence-sync-72005980 -->

<!-- t12-c320-role-v2 -->
## 2026-12-12 09:26 JST　隔離実走 c320e23a の停止と新規ROLE解除の採択

**公開判定は保留。** 固定版 `7d6dfb8b1cdf4e8f262e309959c6b185d39a650e` で承認済み新genesis 1回を使用した。隔離8ノードの起動時は4観測者の選択点が一致した。DAA 9／Blue 19で接続を再確立する間に、4台一致を待つ20秒の制限に達した。観測3台へのブロック伝播は採掘側の記録から21.461〜21.540秒後。最終的な4台一致は未確認。273.302秒で8台とも終了し、初回復旧の署名、初期配賦、推論開始、Claimは各0件。600秒間隔は未測定。旧台帳・鍵・journalを保全した。停止時の債務の全件照合は未完了。[停止記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/holder-priority-control-01/result.json)

初回のDAA 40以上103未満に進むための署名前の読み取りに限り、同じ4台の再同期を1観測あたり120秒まで再試行する。初回境界の保存前に起動時との識別情報も再照合する。署名後の挙動、他の20秒制限、元の契約期限、初期設定3,000秒・全体7,200秒は維持。追加10試験に合格。停止したランは再開しない。次の新genesisは別途承認が必要。[観測修正の照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/holder-priority-control-01/recovery-wait/validated.json)・[追加試験](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/fence-sync-control-01/observer.log)

新規ROLE限定の解除案を採択。初回・後継の受理時に発効境界で版を決める。新規分は専用期限索引に登録し、元の期限が過ぎ未決責任がない場合に限り、1遷移で最大4席の残額を一度だけ解除する。旧契約と旧8 BILIの拘束を維持し、公開DAAは設定しない。通常公開候補でも同じ確定処理を通るため、適用契約での解除と履歴互換の実証を要する。[4台の履歴照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/role-release-review-7d6dfb8b1-01/README.ja.md)

<!-- /t12-c320-role-v2 -->

### 前回までの記録（2026-12-12 08:27 JST）

Mac Studioの実走版 `ead948754` は、モデル資本の実効化、Preflightの開始許可、通常worker 11本の無人起動、正規後継のKEY・HCR・権限移行まで到達した。新規Claimと推論開始はともに0件。初期セットアップ中は一度手動復旧を要した。4台一致のDAA 2053／Blue 4119で、8ノードと全workerが終了した。旧genesisの承認済み実行枠は使用済み。 [実走結果と停止証跡](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/panel-exec-recovery-01/two-job-result.json)

修正版 `7d6dfb8b1cdf4e8f262e309959c6b185d39a650e` はMacの隔離ノード・CLI・証拠処理のビルドと1,109件の回帰を通過した。SmolLM2の固定入力再実行は125.474秒で、出力・仕事量・Root・Ticketが一致した。保存資料343,216,384 Bの先頭・末尾を読み戻した。Qwen2.5拡張1件は対象外。新genesisでの実走、通常の公開用Linux配布物、ROLE拘束の解除は未検証。 [統合検査記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-holder-priority-verification-01/offline-verification.json)

## 1. 実走で見つかった問題を解消する

| 問題 | 修正・対応 | 次に確認する合格証跡 |
| --- | --- | --- |
| 初回のPANEL必須Blue 2698が欠落 | 同一ノードのheartbeatと通常ブロック送信を排他し、署名前と送信前に選択親を再照合する。4台のPreflightで元契約に必須の履歴を確認し、欠落や元EXEC期限切れでは停止する。 | 元の欠落履歴を拒否した回帰を再利用。新ランで初回・後継ともに実際の必須ブロック、PANEL Ready、Joint Readyと推論開始を対応付ける。外部からの分岐や遅延も観測する。 |
| 後継PANELのVSS交換が29/60で期限切れ | 最も早い元期限の用途から処理し、5回に1回は最長待機の用途へ譲る。署名定足数・暗号・元期限・通信上限を維持する。 | 用途・席ごとの交換完了時刻、待ち時間、再試行、期限余裕を記録し、正規のReadyとJoint Readyを確認。保存ファイル数と選択枝の受理を対応付ける。 |
| CPUとMetalでnonceの探索が重複 | 同じ候補に対する探索範囲を分離し、難易度・合意時計・検証規則を維持する。保存候補3件の24ビットPoW生成・検証に成功。M1 Maxの単体計測は2¹⁸で29.824、2²⁰で32.189 MH/s。 | 8ノード稼働中に候補更新、探索領域、CPU/GPU実行、ブロック進行、I/O・メモリ・空きを記録。バッチ設定は単体計測と運転時の応答時間を基に起動前に固定する。 |
| 初期設定で手数料の署名後に担保照会が失敗 | 選択点・委員担保の照合を署名前へ移し、署名済みパケットの検証と送信時の再照合を維持する。元の署名意図と同一TxIDを引き継ぐ。 | 初期設定から手動復旧なしで進み、承認済み費用内で署名・確定が一度ずつ記録されること。結果不明時はjournalと台帳で状態を確認して安全停止する。 |
| 元期限後もROLE責任8 BILIが残存 | 下記の確定経路と互換性を別作業として解決する。過去台帳と拘束を保持する。 | 元契約を使った4ノードの確定状態、解放額、残債、state root、一回性と再起動・再編成・履歴再生の一致。 |

旧ランの2つのEXEC締切ブロックの生成時刻差は892.598秒。600秒との差は292.598秒。これは台帳の進行速度を診断する値であり、推論開始間隔の計測値はまだない。次回は両Jobの実推論開始イベントを実時間で測り、DAA・Blueと締切ブロックの生成時刻は別に記録する。 [後継の交換記録](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/panel-exec-recovery-01/successor-exchange-counts.json) ・ [Metalでの固定入力検証](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-holder-priority-verification-01/metal-devnet-offline/result.json)

### ROLE拘束の確定経路

- RFC-0006・0012に照らし、対象lot、元の解放時点、未決Court・未履行義務、帰責と再編成の条件を先に表にする。事前判定が示す解放候補と、選択ブロックの確定時に実際に計上する処理を比較する。
- 元規則が許すlotだけを、決定論的な順序で確定経路から一度だけ解放する。必要な保持、未決責任、会計、undo/redo、履歴再生とIBDを照合する。既存台帳のstate rootを変え得る場合は、採択された版付き発効境界と互換経路を確定してから適用する。旧台帳の8 BILIを遡及的に解除したり、次の原資に数えたりしない。
- 次の隔離実走の準備とは並行して進める。公開候補に同じ不具合がある場合は、適用契約で元の解放規則が成立する証拠が出るまで公開判定を保留する。適用範囲はRFCと固定版の通常経路で判定する。実装変更を採用した場合は、その版を固定し、影響する再生・会計と公開配布物を同じ版で検証する。 [ROLEの4台照合](/Users/wata/Downloads/palw-testnet-work/mac-candidate-verification-bBMwdB1P/native-local-publish-verification-01/role-sweep-final.json) ・ [TB1の役務契約](../rfc/0006-tb1-randomness-and-release.md) ・ [担保・責任](../rfc/0012-bonds-budgets-and-slashing.md)

## 2. 次の隔離実走は新しい1回の承認で行う

1. **起動前に固定する。** 新genesis、独立鍵・DB、新規テスト資金、元の費目上限、セットアップ3,000秒、全体7,200秒、通常経路、停止条件を承認と結び付ける。今回の旧資金・旧署名・元期限は保存する。前回の承認枠を新genesisへ流用しない。
2. **準備は時計が進む前に終える。** モデル・runtime・資料、worker入力、宛先、容量、実行環境、runnerの設定と観測先を確かめる。25項目は準備漏れを防ぐ確認表として使う。固定版の回帰と保存済み証跡を再利用し、静的に確定できる項目を先に除く。現物でしか確認できない項目はこの1回の実走に集約する。
3. **元期限内の同一枝で起動する。** 4台でDAA 1452の資本実効化を確認し、通常Minerの見積もり、採用モデル、署名権限、支払元、予約容量、Mass、検証量、必須履歴と元期限を照合する。初回と後継の役務は実選出を使う。正式運転中はコードと設定を固定する。
4. **無人で連続2件を最後まで追う。** 同一ランの異なる新規Job・Claimごとに、推論開始、四Root・TRACE・Ticket、資料保全、登録・伝播、選出Panelの完全再実行、4台一致のG14 Final、自然受賞、報酬拘束、次Jobをひも付ける。同一Miner・同一bootの単調時計で実推論開始時刻と間隔を測る。600秒は比較参考値に限り、合否に使わない。手動介入したランは無人合格から除外する。無当選、遅延、期限切れ、手動介入、途中停止はそのまま記録し、未観測は未達・未測定とする。証拠保全期限までの運転と、資本・責任・資料の終了状態を別に記録する。

## 3. 公開候補の固定と公開

- **公開前の3条件**。同じ固定版の通常ノードビルド・関連回帰・通常MinerからPreflightへの接続、4ノード同一選択枝での起動条件、新規Claim 2件の無人連続運転。この3条件を対象版・profile・証跡で照合する。ROLE拘束の未解決事項は上記の適用範囲を確認する。
- **配布版を固定する**。通常のLinux node・CLI、公開profile、発効状態、SHA-256、起動設定、容量、切替・復元手順を同じ候補に結び付ける。先行版 `e8e76898e` のSeat5隔離起動はその版と環境の証跡として再利用する。新しい候補のLinux動作は候補の成果物で判定する。公開有効化・VPS配備・QF1解除は該当する個別の承認を確認する。
- **公開後に実証する範囲**。独立operator、第三者の公開反証、24時間・7日間の無人運転、分散環境の自然当選率・長期経済循環、障害復旧等の統合実証、RFC完全適合の最終認定。必要な計測・自動判定と安全停止の機構は公開候補に含める。

## 次のCodexへの指示

最初に `AGENTS.md`、[最新の実装記録](../../PLANS.md)、[残作業表](testnet12-release-remaining.md) を読み、最新HEAD・未コミット差分・固定版のビルドと実行証跡を再確認する。元作業ツリーの変更を上書きせず、検証用コピーに固定する。追加genesisの承認が得られるまでは、署名・入金・起動に進まず、ROLE解放経路の設計と次回Preflightの準備を進める。実走後は合格・失敗・未測定を分けて記録し、公開サービスの配備は対象版・構成・承認が揃ってから行う。
