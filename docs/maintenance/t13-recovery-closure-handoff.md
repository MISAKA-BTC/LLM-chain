# T13　Codex②から統合担当への引継ぎ

**2026-12-28 追補**　[統合85の仕様決定](t13-spec-decisions-85.md)を優先する。採択前に判断待ちとしていた②の25件は実装残に移行した。全役務終了・全額精算は[RFC-0010 §11](../rfc/0010-materials-and-funded-delivery.md#t13-assignment-settlement)に従い接続する。

対象は `codex/t13-recovery-closure`、基点 `8b22eee2546959ab57eea52c2268e6e17d299a8d`。T13の新規Genesisから始める。T12の資産、旧権利、履歴、DB、checkpoint、IBDの移行や目録作成、T12実値待ちは含まない。既存T12の互換処理は保全し、T13内では受理済み契約と未決権利を原期限で復元する。①の担当指定は `5332e14bb7` と `37f6e9dfac` の統合81で照合した。

[5本の要件別集計と全20本の復元](t13-recovery-closure-matrix.md) ／ [未解消ID・入力・担当・再開条件](t13-recovery-closure-open.md) ／ [変更回帰](t13-recovery-closure-regressions.md) ／ [全46項目](t13-recovery-closure-drill.md) ／ [API利用](t13-recovery-closure-api.md)

## 採択後の再集計と現行の引継ぎ

**採択686件のうち静的な実装確認608件、実装残27件、接続待ち51件、仕様決定待ち0件。** 未完78件。対象外94件と復元の横断20行は加算しない。①の統合86から0001の10件を更新した。0001の接続待ち39件は隔離専用31件とその他8件。0009の最大負荷は冷温と両IBDまでの接続を確認できず、①の判定を維持する。実装完了、無人運転、公開準備完了は未判定。

## 2026-12-29　Caseの支出順、選択時の認可、原登録とディスク別の回収

前回 `09fdd7893e` 以降の差分。T13新規Genesisから同一網で追跡する。T12から資産や履歴を移す処理、移行目録、実値待ちは不要。既存のT12のデータ・互換処理は保持する。次の4点は静的に照合した。新たに完了条件を満たした行はない。

| 対象 | 再開時の照合と変更 | ①への接続事項 |
|---|---|---|
| [Caseと支払](t13-recovery-closure-0010-terminal.md) | `d6d2122c74`・`c3a87a0b0e` でBindResultの元資金から全応答の各入力、継続出力、保持中のR2と残額を照合し、Courtの各操作直前と末尾を比較 | 役務交代前の既得分、全口の終了原本、実支出を同じ変更に結び、再編で同時に戻す |
| [登録とCourt](t13-recovery-closure-0009.md) | `acef930879` は署名を含む登録の可変長と両承認を再検査。Originalと供給者の応答原資を選択時・差分・両IBDで再読 | 専用の初回公開、申立人とpayerのStart、拘束全額・実支払・解放を供給。履歴欠測を不履行にしない |
| [認可上限](t13-recovery-closure-0001.md) | `bcc3238c5c` は上記TB1の同じ読取りでownerと同意を数え、選択親と搬送元、受理側のsystem操作を単一の枠で照合 | 未対応のOriginal・Court再参照・QF1・受賞・ヘッダ固有の認可、旧EVMのF003最大量と未定義の価格を確認。未発効を維持 |
| [物理回収と市場](t13-recovery-market-measurements.md) | `7e995eab3b`・`83712ccc06`・`2b78bfdfef`・`a433ae4ca4` はGC再開前に共有inodeと完了記録を照合。各保管先の空き増分、同時負荷時の元資料、両IBDの未決を再計算 | 同じ4台・会期の実機測定、各試行の元資料と全資源の採取、独立監査を要する |

## 2026-12-29　受理済み返金、独立停止、原本供給の引継ぎ

前回先端 `1f93b831a9` 以降、T13自身の再編と両IBDで比較する対象を追加した。下の4件は同じ選択状態での実動確認を要する。

| 入力と変更 | 通常経路での次の操作 | 残件 |
|---|---|---|
| `9e691a16b6`・`770abe2b6c` の[終了と部分返金](t13-recovery-closure-0010-terminal.md) | 未使用はOpen・加入・取消又は失効・支出直前の原本を再生し、元の出力、各口の順序、資金行と契約行の連続更新を確認。利用済みはCaseのFinishから成功対価の支払又は不成功の返金を照合 | ①③と新版の終了原本、支出、各口の残高、元の責任の同時更新を接続 |
| `dd7f485a83` の[別ホストの通知](t13-recovery-closure-0001.md) | 保全原本を通常受信と同じ検査に通し、旧起点から書出先端と選択tipの連続性を照合。世代変更で破棄 | 全署名・外部履行の停止、既払と全原因の照合、独立承認後の復帰切替 |
| `10ac78106a`・`c2c9ff3942`・`5466e12263` の[Court](t13-recovery-closure-0009.md) | 初回の未決を保ち、期限到達までの供給と費用を選択順に再生。別更新の精算前は直前の不成功も照合 | 専用の初回公開、申立、全原資の認証と未払・実支出・解放の一括確定 |
| `14655d2081`・`ec0625a63f` の[資料保持](t13-recovery-closure-0018.md) | 接続前から保持し、排他中に使用台帳を再照合。指定拠点では公開と読戻しを同じ予約で再読 | 全Jobの署名前予約、独立拠点での実測と物理回収 |

## 2026-12-29　隔離専用起動、Courtの残工程、固定資料と初回予算

②の前回先端 `7db19d922d` 以後の実装を `1aeac7d9f1` で確認した。①の `e43e9ab5d0` への統合時には、[全口精算](t13-recovery-closure-0010-terminal.md)に①の成功対価と②の固定資料の両節を残す。実装残と接続待ちの件数は変わらない。

| 要件 | 変更と再開地点 | ①が原本を照合する箇所 |
|---|---|---|
| [0001](t13-recovery-isolated-host.md) | `6414beb597` で認証済み受理列から隔離ログを生成。明示起動時に検査済みactiveへ原本と効果の別DBを渡す | 起動に渡す選択履歴、資格健全性、決議を独立認証する。③の端末登録・通知・資金準備を含め31件は未接続 |
| [0009](t13-recovery-closure-0009.md) | `b6acb3d528`・`37dfda1b7c` で旧分割の進捗・残量を復元。GC2CRT03で親と候補の予約を9軸で照合 | 初回公開・Start・全額拘束、支払と残債移記・解放を同じ選択原本で照合。応答費を流用しない |
| [0010・0018](t13-recovery-closure-0018.md) | `6ab7b9246f`・`062ed1b709` で常駐と独立拠点の往復上限と再送時計を照合。`palw-evidence delivery-job-usage JOB FILE...` が所有者別の予約と実消費を再読 | 全役務と独立拠点、保管・復旧と同時負荷の実測が残る。時刻の異なる読取りを同時点の実測にしない |
| [0010の終了・全額](t13-recovery-closure-0010-terminal.md) | `334c3ce65e`・`1aeac7d9f1` は受付量・保管量・予約量を分離し、加入時と同じ単価・資本・追加上限を終了時に再照合。保持未達で追加枠を復活させない | 署名済み目録と全役務の終端原本、全口の一括確定・実支払・撤回の入口は残る。従来契約の空明細から支出しない |
| [0012](t13-recovery-closure-0012.md) | `d9265b8462`・`d195564951` はモデル指定時にAの予算を再読し、直後の常駐JobのPと、保持窓内の同DAA競合のJを照合 | ①③で後続窓と他の入口の最初のP、同一ブロック内、保持窓外の初回性を確認。選択世代が変われば再読 |

## 2026-12-29　供給の実費・加入時の資本と隔離原本

②の変更は `c076ddbd0d` の後から `9af44044a3` まで。①は下表の接続と[未解消78件](t13-recovery-closure-open.md)を同一の固定候補で確認する。外部の原本や署名がない場合に、新規受理や復帰を許さない。

| 担当・要件 | 実装と復元 | 統合後の確認・未完 |
|---|---|---|
| ①③ [0001](t13-recovery-closure-0001.md) | `7621e4f745`。専用writerで選択枝の直接受理列と認証原本を照合。登録・再開、旧枝撤回、上限到達後の再読を区別 | 後続の `6414beb597` で保管と専用起動を接続。独立認証済みの入力を要する31件を維持 |
| ①④ [0009・0012](t13-recovery-closure-0009.md) | `efcd7e1420`。GC2CRT03限定で応答の原登録、元の2入力、実釣銭、本人と第三者の支払を再構成。原本保持中は両IBDで署名条件を照合 | 固定値2,941 B、キー付き行と差分の追加上限6,049 Bの同時収容を検査。初回公開・申立用の全額拘束と払い戻しに応答用資金を使わない |
| ①③ [0010の加入と交代](t13-recovery-closure-0010.md) | `110ef9c715`・`22557f1b8d`。当初の本人資本と先行R、実Use、退任済み役務、実親と加入原本を照合 | 新規加入の同意・前任・順序を署名した原本が必要。旧op13を拡張解釈しない |
| ①③ [0010の初回応答と精算](t13-recovery-closure-0010-terminal.md) | `70bb502247`・`dbbe04285a`。部分支払後も未提供の予約と他の未払を保護。自ノードの `palw_positive_source_payment_v2` から予約、応答の単価、実入力と出力位置、未払、残高を再読 | ①の `c9770eae5e` と同じCourt再生を先に通す。③は世代変更後に再照会する。提供期限後の照会から配信を再開しない。他役務の終了と全口確定、外部クライアントは未接続 |
| ①③ [0012の初回登録](t13-recovery-closure-0012.md) | `9af44044a3`。開設から共通保持幅未満の選択履歴で通常枠を先に使った初回登録Jを確認。閉鎖済みや移管後の受付位置、元の解除索引と実slotを照合 | `measurement.J.budgetSource` で専用枠と通常枠を区別。同DAAの先行候補が複数の場合、保持窓外や欠落時は保留。最初の準備機会PをJから推定しない |

①の変更を維持するため、終了判定は `dbbe04285a` の形を採る。中間の `70bb502247` 単独では受け渡さない。API利用は[累計66件](t13-recovery-closure-api.md)で、独立監査と区別する。

## 2026-12-29　選択原本と署名前の照合を統合する際の注意

`539c0d5e6e` 後の実装は `4e19a9bf17` まで。以下の条件を満たす前に承認表を埋めたり、新規に署名・支払・復帰を有効にしたりしない。過去の受渡し記録に対する追補。

| 引継ぎ先 | 今回の実装 | 残件と確認方法 |
|---|---|---|
| ①・③　[署名・見積り・再開](t13-recovery-closure-0001.md) | `bbee995e32`・`55d0ab7d42`・`4e19a9bf17`。署名DとF003内数、CLIの申請、鍵交代後の受領確認、子の超過時の外側Revertと再生 | ①のEvmAccountV1と既存FalconにEvmMeteredFalconを併存。新形式の欄位置は実装案、識別子と用途・発効表は未設定。旧二方式の最大内部量、全搬送元のPALW認可を含む総枠、SDK、実測を確認。回帰では消費gas・nonce・ログ・storage、未実行と消費ゼロを分ける |
| ①・④　[署名者の停止](t13-recovery-closure-0001.md) | `659df0186d`・`383c97ce02`・`dfa73c54a9`・`8b01c69f33`・`fad0452e81`。同じUnix保全先の別プロセスで稼働中の発行者と停止を確認。復帰資料は停止中に再照合 | 独立承認一覧は空。共有先を使わない拠点、鍵の網への固定、外部履行、全原因の解消と全履歴・既払の再照合、復帰版の選択適用が残る。照合だけで解除しない |
| ①・④　[分割Court](t13-recovery-closure-0009.md) | `1ecb6895b6`。署名条件と旧分割の混在を拒否。分割の進捗、掃引、放棄と返還の検査を追加 | 認証済みStart、初回公開、専用の全額拘束・実支払・返還の原本を同じ選択差分へ接続する。検査関数の一致だけでは回収・債務消滅を認定しない |
| ①・③　[常駐資料](t13-recovery-closure-0010.md) | `8e99e4ff9a`・`0bc3f71b58`・`659a836e2e`。共通計画と元枠、計測元、選択child・役務・元Claimと4 rootを再読 | 常駐と拠点の重複計上を拒否。未観測の支払は `payment_confirmed: null`。全拠点の自動列挙、独立性、元の保管先での横断照合と実支払の選択確認が必要 |

## 2026-12-29　通常支払と停止中の復元を統合する際の注意

- **Case支払**　`e2856f4a99`・`7efb0e1213` は、[Fullで採用した取引](../../consensus/src/pipeline/virtual_processor/utxo_validation.rs)を [合意側の候補](../../consensus/src/pipeline/virtual_processor/processor/palw_candidate_v3.rs) へ順に渡す。従来は継続出力をロックした後の一覧が空だった。取込時にはこの2ファイルと[合意側の支払検査](t13-recovery-closure-0010-terminal.md)を一緒に維持する。①は再計算時の旧一覧の破棄、実支払と一回消費、同額の入替え、直前の出力番号、部分的な差分、再編と両IBD後の次の支払を照合する。原本を欠く場合の保留を維持する。
- **信頼起点**　[0001](t13-recovery-closure-0001.md) の `3af6072e61`・`2032fb09e2`・`ee7aba2d3d`・`d25e607eef` は、無活動時の保全印と独立配布の検査、停止時の待機、競合後の読取専用再開。保全先が使えず停止印を永続化する前にプロセスが停止した場合、独立保全先での継続検出が必要。別プロセスへの伝達、独立承認付き解除は残る。
- **資料**　[0010](t13-recovery-closure-0010.md) の `28c12fe6d8`・`9d7035689a` はモデルごとに提供経路と予約区間を照合。③は `palw-evidence delivery-model-sources` で実転送・再試行と未観測を別々に確認する。全役務での計画の適用と観測は未完。
- **回収**　[0009](t13-recovery-closure-0009.md)・[0012](t13-recovery-closure-0012.md) の `86a1a3e983` は、既存反証の違反別控除と帰属、分割出力、原本不足を分ける。既存の単独入力とお釣りは新しい専用原資の承認に利用できない。両者の署名済み開始原本、全額拘束、役務費の支払・返還、全原資の一括保存を引き続き接続する。

## 2026-12-29　①への追加差分と再開地点

① `09a8ed59f1` の履歴に② `db8c28ea8b` までを確認した。①が中断時に保存した `49d32fa5c7` と、①のCourt照合 `c9770eae5e` に重なる箇所は仮マージで比較した。②の `2b73c05fd4` はこのCourt照合の2ファイル分。取り込み済みの箇所を二重に適用しない。現在の台帳と受渡し差分は末尾を参照。

| 対象 | 確認した通常処理 | 残る実装と引継ぎ |
|---|---|---|
| [信頼起点](t13-recovery-closure-0001.md) | 同一プロセスの通常起動、署名直前、保留中の観測と再開。署名者ごとに物理所有者の保全状態を再確認 | ②は独立取得、別プロセスと外部署名者への停止伝達、復帰承認を接続。①④は公開値・発効・別経路の固定を別判定とする |
| [供給費](t13-recovery-closure-0012.md)と[Court](t13-recovery-closure-0009.md) | 元の要求座標、G14の応答と支払、最初の立証不能位置を撤回可能な状態で保存。関係のない責任は維持 | 署名済み供給契約と初回公開位置、先頭全額の拘束、実費と受取人を①④と照合し、同じ事件の実支出・解放へ接続 |
| [交代・全口計算](t13-recovery-closure-0010-terminal.md) | 実加入順と退任者、元Use、承認済みFinish、受理時bondの成功対価宛先、Cの初回応答、A・Jの担当と既払いを再構成 | ②は版付き原本・実計量、残るCの全役務、fraud・資本の終端と全額精算用の一括保存・逆適用を接続。未割当の搬送や署名範囲を旧版に足さない |
| [配送と保持](t13-recovery-closure-0018.md) | PANELの再接続で元予約と消費済み量を再読し、配送中の共有実体の削除を防止。削除後は記述子を閉じて空きを観測 | ①③とJob・拠点・共有経路・資料・期限別の需要を同時に照合。全役務の通常適用と全記録巻戻し時の独立確認、物理測定は未完 |

次の候補では同一T13の完全履歴とPruned取込から、同額の別明細、撤回済み支払の再受付、同一DAA内の交代、読取中のGCと再接続後の次の消費を比較する。実測担当は[次会期の46項目](t13-recovery-closure-drill.md)を会期ごとに固定し、別会期の合算を行わない。

### ①の統合時に残す署名経路

`47d116e4f7` と① `09a8ed59f1` の仮マージ `7bc612e6a301e4b487824511f20526fbf9258a19` は競合なし。①の `handover_votes::local_vote` から `crate::gc2_bootstrap::sign_leaf` を呼び、送出時も保留を再確認する。②単独では [prepare_handover_vote](../../kaspad/src/palw_tb1_holder/successor_exchange.rs) 内の `ml_dsa_87::sign` が同じ保留検査を使うようローカルに別名を定義している。①の抽出済み呼出元との結合後、この関数内で別名の参照がなくなるため、①は未使用になった関数内の別名定義だけを除去できる。署名後の原本と送出前の再確認は維持する。

## 統合87以降の取込状況と引継ぎ

①の `a87eaaa3f9` は②の `7441f665ec` まで、`d9820fc21fc10551744cb109a8f960569946d5c2` は②の `6ddf5f6e7a` までを含むことをGit履歴で確認した。選択親の拘束と終端照合 `0d10715cb9`、分割原本の再検査 `f6de80dbeb` は取込済み。②の `35c02138a3` を後者に仮マージした差分は `PLANS.md` と本書のみ。以後は取込済みのコードを再適用せず、この2文書と下記接続条件を引き継ぐ。

| 対象 | 実装と観測点 | 統合時に必要な接続・再開条件 |
|---|---|---|
| [隔離復旧](t13-recovery-isolated-host.md) | `229a3513a9`・`522ec34ef8`。専用DBで登録、元の受理順と当時のUTXO、支払先頭、撤回と通知を照合 | ①は選択ログの独立認証・保管、③は登録、事前原資と通知の読戻し。元の親と本文、順序付きmanifest計算を欠く場合は保留 |
| [認可](t13-recovery-closure-0001.md) | `83799fa1a5`。既存のPQ認可の形状、候補予約と同時検証、起動・復元時の共存を検査 | ①④は新版署名D、全搬送の合算、内部実行失敗時の巻戻しと旧版共存を照合。互換性を確認できない発効は保留 |
| [Court](t13-recovery-closure-0009.md)・[費用](t13-recovery-closure-0012.md) | `937992f3b3`・`899d657703`・`f6de80dbeb`。実EXEC、P2予約、選択履歴、反証、未決原資、放棄前の全part再生 | ①は役務と初回公開、独立した専用全額・実費・既払の署名原本を供給。精算、予約解放と使用済みIDを同一差分で保存 |
| [拠点別配送](t13-recovery-closure-0010.md) | `b06b89ea66`・`2fc1d429b6`。明示した在庫の拠点別割当、送受信の消費、締切と超過後の保留 | ①③は全Job・全資料への適用、署名前の照合、物理的な資源確保と実測を確認 |
| [一回全額支払](t13-recovery-closure-0010-terminal.md) | `0d10715cb9`。同一選択親の全口拘束、閉鎖時点と実支払時点の照合、外部手数料とburnを分離 | 両journalの終端原本と全責任、既払を束ね、現在Rで一口ごとにFull検証と同時確定。旧op12の空receipt拒否は維持 |

## 統合85の採択内容に対する追加差分

- 認可と保護停止は `3655edf40f`・`7f852aa2af`・`fadd097d25`・`2b047442e7`・`172c2ecbdf`。端末での64 bytesのID、署名前の再読、起点の独立固定、同時検証と停止原本の復元を確認する。①④は新規認可量宣言の署名、全経路の資源合算、停止の全署名者への反映と独立した解除条件を接続する。
- [Court](t13-recovery-closure-0009.md)は `2d8a591374`・`193cf549af`・`6b9a2bbd4a`。新規GC2CRT03に明示的に対応した登録と分割反証、G2FAULT3の受信・再照合、停止保持を追加した。旧契約を新規停止の根拠にしない。複数枠の搬送、役務の選択原本、初回の全額拘束と一括反映、独立復帰は未完。公開発効表は空のまま。
- [担保と返還](t13-recovery-closure-0012.md)は `3bc83e2204` の `history::Input::derive` と `Index::apply/undo/restore` に、実際の元原資、公開履歴、期限内の決定、選択位置と既払明細を供給する。①が会計・予約・終端原本を同じ差分に収めるまで実装残。経済の再計算は `2415951bca`・`5830791756`。二者の計算一致は公開承認に含めない。
- [役務交代・終了](t13-recovery-closure-0010-terminal.md)は `7d8b1880d1`・`df6887b5d9`・`f8c8ed4fe8`・`1906bee39d`。本人の追加分、実際の保持期間、分割順、A・C・Jの選択残高、既払、他口との重複、同じDAAでの先後を検査する。新規署名対象と全役務の原本から支払・閉鎖・復元へ至る通常経路を接続するまでは新しい支出を許さない。
- [容量](t13-recovery-closure-0018.md)は `24db5a1fdf`・`8dcedc8763` でプロセス内の同一ボリュームを共用する。独立ホストと実物理回収は別測定。`85e5adf133`・`5d8a8a9474` の[市場測定](t13-recovery-market-measurements.md)は14上限と4台・57条件の原記録を照合する。実測記録は未取得。

## ④・③へ渡す認可と発効の境界

- [0001](t13-recovery-closure-0001.md) の `10.5/事前上限` と `10.5/全入口` を④の `0020/11.2/29` と一緒に確認する。②`4b31ddd968` と④`1a7d318a32` 以降の判定は `pq_accounts::fresh_falcon_profile` に合流。起動・読戻し・CLIの `first_launch_matches` と `uses_genesis_contract` で同じGenesis・採択版・発効境界を読む。T12の既知hashを新規Genesisとは扱わない。未承認の公開設定は補っていない。
- ②`83d78fe046`・`3435bb8fb5`・`d763855246` は元の選択履歴、復旧費と権利、未決の帰属を再読する。通常認可、登録・鍵交代、復旧・取消・失効、後継支出と未決債権は0001の各行を参照。隔離V2の `0e0bdee4ef` は [専用writer](../../consensus/src/consensus/isolated_owner.rs) の `Consensus::replay_isolated_owner` で選択済みの基準親、隔離枝の原本と元のUTXO走査を照合し、登録・進捗・撤回・再開を対象の単一DBに反映する。後継支出は間に操作のないblockを挟む場合も直前の支払を参照する。通常網はこの専用入力を拒否する。31件のうち28件は認証済みの選択履歴・元の資金走査・独立資格・予約の供給元が未接続。3件ではさらに財布やSDKでの登録・backup、通知の受渡し、実原資と4台確認が必要。
- ②`9190f7b388`・`3442356d97` の [RPCとpeer](../../protocol/flows/src/flow_context.rs) の `submit_selected_evm_transaction` から [submit_pq_evm_transaction](../../mining/src/manager.rs) と `checked_pq_admission` へ、raw、世代・import epoch・tip・DAA、ownerとsender、RPC時の残高とnonceを渡す。peerは同じ親のFlatHeadAccount又は選択状態を再読。期限等号は許可し、失効・不活性はInadmissible、過去又は許容幅以上の未来nonceはUnaffordable。RPCの残高検査も維持。世代変更、読取失敗、同じ送信者が検証中、ローカル枠不足はStateUnavailableで再取得する。署名検査と挿入をまたいで予約を保持し、同じ有効な原本の重複で寿命を延ばさない。
- テンプレートの `with_selected_evm_pool` は親のnonce・残高から連続列を選ぶ。`evm_template_fields` は準備済み親で期限と費用を再確認する。②`4d4d957360` の [decode_selected_candidate](../../misaka/evm/core/src/executor.rs) はV1・V2・traceで先行取引の実際の反映後のnonceを使う。V2の重複、署名不成立、gas不足、nonce不一致の従来の分類順を保ち、不一致時にはreceiptとnonceを増やさない。REVERTは通常の消費規則に従う。
- 照合する回帰は `pq_nonce_precedes_verification_on_rpc_relay_and_publication_change`、`busy_pq_sender_is_retryable_without_touching_selected_pending`、`stale_publication_and_lookup_failure_preserve_queue_until_branch_is_known`、`falcon_cutover_preserves_sender_and_nonce_and_replays_once`、`ad2d1dc6db` の `failed_f003_call_pays_before_checking_the_witness`。ノード内の同時検証制限と、採択済みで公開未発効の版別の合意資源上限は別に判定する。

## ①・③へ渡す原本と会計

1. [0009](t13-recovery-closure-0009.md)・[0012](t13-recovery-closure-0012.md) の `f464f4beea`・`e0cf853c0d`・`ced68ddb32` で公開反証、事件と最初の決定、元担保、実回収額、既払分、残額を関連付ける。回収を分割した場合も元版ごとに累積額の差だけを支払う。旧49/51と対象新契約40/60、④のBMR1対象と検証用bond保護を分ける。裁定・没収を戻す時は支払と資格を一緒に戻す。`88f1c741e6` は [分割反証](../../consensus/core/src/palw_state_v2/qf1_terminal_court/split_cases/replay.rs) の原期限・受理点・支払とBMR1の最初の証拠を照合する。再開時の支払済み断片、解放後のundo、圧縮困難な最大資料とTB1同時予約の回帰を追加。`e9931582cb` は同じ登録で最大資料の分割復元と公開応答まで照合する。冷温cacheと両IBDを同条件で追う接続は残る。
2. [0010](t13-recovery-closure-0010.md) の `0d72997dc6` でPosterAのR2、`43e22c6194` で参加原資、`956bbba85f`〜`72148dd927` で `prepare_worker_payment_v2` と収録側の実receipt、元予約、未消費R、出力とfeeを照合した。部分精算後に旧Rは再使用できない。`4e4a30d975` と `be7b04bf79` は受取人ごとの支払行、用途別増減、実入力、返金と継続の出力番号、journalの一回更新を受理・正逆再生・再起動の各入口で照合する。**終了・全額の2件は実装残**。[原本別の不足](t13-recovery-closure-0010-terminal.md)に従い、①はA・Case・P・fraud・資本の終端、未払の帰属と消滅条件を選択履歴に接続する。交代時の新規権限Jと残余Uを根拠なしに追加しない。空receipt、期限到達、保存欠落だけでは解放しない。
3. [共有資料と容量](t13-material-retention-handoff.md) の②`ea348bb8bd`・`8b0858e526`・`94141b0c7f`・`562d0032f9` で `delivery::preflight` と明示した `--delivery-plan` の通信前消費を接続。`f6e081b36b` で①の常駐Job予約 `resident-job-delivery-v1.json` と同じ在庫から、`preview_resident_job` → `bind_resident_job` → `recheck_resident_job` → 選択済みEXECの取得と再実行に接続した。実行時計は明示した `.unix-v1.json` で原本と照合。③の外部Job署名は①`95d54742b1`で計画digestの検査と署名journalへの結合を確認した。`e90d8cad52` で試行別の送受信量を計測する。独立拠点の網羅、全資料種別、外部Jobと常駐workerの試行枠の共用は未完。入力欠落と容量不足を分け、実測と配置が揃った時に再開する。別計画の使用量は合算されない。
4. [0018](t13-recovery-closure-0018.md) の `5a44b957cf`・`d73dfe7358` は `palw_with_material_gc_cut_v1` で読者と未決の参照、再編可能な枝、世代を照合する。削除意図が残る場合も原本を取り直して判定する。`0bbe7eb7af`・`d069bfa37c` のMRF1は旧rawを読める。MRF1未対応版に戻す場合は旧形式の保全世代が必要。実割当と実空きの回復は検証担当が計測する。

②`2837933d38` の [初回EXEC観測](../../consensus/core/src/palw_user_status_v1/exec_observation.rs) は `palw_status_view_v1` のModelAllocationから `palw_model_allocation_with_history_v1` を呼ぶ。③は `models[].firstExec.measurement` と `firstExecPool.models[].measurement` の開設Aと専用枠の初回登録Jを読む。同じDAAでも別blockとBlueの順序を区別する。`a801e14285` で [常駐worker](../../kaspad/src/palw_tb1_holder/successor_exchange/fast_cycle/jobs/measurement.rs) が候補時の親と受付窓、資源待ち、実準備と再読した登録を出力する。①③は同じA・親・offerを突合する。RPC単独では全workerの最初の機会Pは未観測でnull。通常枠先行や原本の保持窓外では消費済みの印だけで初回Jを補完しない。`0012/3.5/測定点` は接続待ち。

## ①へ渡す再開点

- TB1は②`cdb0176585` の [restart_receipts](../../consensus/core/src/palw_state_v2/qf1_terminal_court/restart_receipts.rs) とsplit_dutiesで前任役務・独立回・予約・消費位置を照合する。初代も後継も、通常開始と期限後の復旧が共有する権利は一回限り。欠落時は元世代から再取得する。
- ①`0d85abaf0e` の受付と②`4d7a2180a1` の [check_debits](../../consensus/core/src/palw_state_v2/exec_carrier/restore.rs) でEXECの元hold、消費済みwork・slot、cursorを同じ前後差分から再構成する。PLANと通常受付の同一位置・同一取引は拒否。締切の残枠は元の枝・原期限・全予約で再計算する。
- ②`84ccdeb991` の報酬原本と `dc0a7a2163` の `native_last_round_partial_fifo_restart_and_boundary_reorg` で元Final、未払queue、40回目、部分約定、同時失効と返金を追う。①の将来見込、監視位置、未成熟額は使用可能原資に含めない。再開時に同一root・残高・次の一回消費を再照合する。

## 静的確認と受渡し

実装先端 `bcc3238c5c9fe1dd5dc49b54e7c83f84a891e286`、台帳込みの確認点 `f25ab86d37f49880e5bdc42c67a873dfcfc9f8f9`。基点から380ファイル、追加42,059行、削除1,616行。①との差は2件の仮解消後に200ファイル、追加16,023行、削除1,003行。下表はこの確認点での `git merge-tree --write-tree --name-only` と差分空白検査の結果。

| 相手 | 先端 | 仮マージtree | 判定 |
|---|---|---|---|
| ① codex/t13-integrated | `916ab621674e2fc821c645b57634ff25d02b06d5` | `82ec433233fcd8de4217cb2eeae44c9a8077adc7` | 2件競合、下記の仮解消後に検査 |
| ③ codex/t13-complete-clients | `c004f66e77185b689c7a5f0b2050e7bab1cdafb7` | `78b7ba5708697bbb20ef6494a6e14dad284d8b7b` | 同じ2件を仮解消して検査 |
| ④ codex/t13-contract-closure | `61d47d36e91ba879737944708a9b5dc25ca56c81` | `7ddaecb9f2c245d74cbddde157ed84922078fea8` | 競合なし |
| codex/t13-market-accounting | `556b0d6777a7eee9ee1622e849d203c16dd0c9e2` | `ccb5badc401fe1f2a1eff985050f28d359878ef2` | 競合なし |

①③では次の2ファイルが競合した。①では精算が内容の競合、資料配送が追加同士の競合。相手側のblobが次の元版と一致することを確認し、一時indexでこの2件のみを②の更新版に置き換えた。統合時に相手側のblobが異なる場合はその差分を別途照合する。

- [terminal.rs](../../consensus/core/src/palw_state_v2/positive_assignment_funds/terminal.rs) は相手側が `2b73c05fd4` の `281d2170cc3369f8e9ab879947de22dee7020ed9` と一致。`9e691a16b6` の `6f9e341c739a61ade58d2cd0447cfb9235ea55c1` でCaseの成功対価と未使用時の履歴再生を両方維持する。
- [archive.rs](../../misaka/palw/remote/src/delivery/runtime/sites/archive.rs) は相手側が `1f93b831a9` の `2d191f8e0e391257d822013d13718291cd8e9147` と一致。`14655d2081` の `68d78afeb8ef415419392c3b81ec123fccb3e228` で元の台帳と送信前保持を維持する。

差分のRust 339ファイルと①④の仮マージで内容が変わったRustをrustfmt標準出力で構文確認。①の `916ab62167` にある成功対価の節と②の固定資料・取消・失効の節の両方を仮マージで確認した。Python 4ファイルをAST解析した。回帰索引はRust追加246・変更36、Python追加22、Node SDK 1。全件未実行。台帳の回帰欄でバッククォートに囲まれた7文字以上の英小文字・数字・下線の名前561件に未解決なし。リンク先ファイルの欠落なし。

実マージは①が行う。受渡し先端は `git rev-parse codex/t13-recovery-closure` で取得する。統合後に同じ原本と受理順で再照合する。型検査、ビルド、回帰実行、実DB・ノード、署名、送金、実測、独立監査、発効、配備、pushはこの担当の判定外。①の会期実績をこの変更版の合格判定に含めない。

## 149　統合先への追補

149の復元専用枝 `7f317fb46c`・`d4012cc921` の預託判定をfinish92に反映し、LLMarket `dd1e1ef8e2` とStudio `e937aea` で照合。0001の停止と認可、0009・0012の期限別会計、0010の実支出、0018の保持と発行者保全について[①向けの回帰と残件](t13-implementation-finish92-handoff.md#handoff149)を参照。復元専用枝だけでは後続の統合分を含まない。

## 150　統合先への追補

第150回の復元専用枝 `88ea42f6f8` から `b3c650caf7` までの元残高照合と受取権の復元を、実装枝LLMarket `b9f7bd1897`、Studio `e5afc66` と突合。0001の認可、0009・0012のCourt精算、0010の役務と原口、0018の履歴保全を[①向けの回帰と残件](t13-implementation-finish92-handoff.md#handoff150)に記録。復元専用枝の差分は実装枝に含まれる。

## 151　統合先への追補

第151回は復元専用枝 `ea43da3780`、`680e15f33c` の原資・消込検査を実装枝LLMarket `e422f698c6`、Studio `3e35365` と照合。0001の原本再読、0009・0012の不成功精算、0010の支払区間、0018の復旧履歴を[①への回帰と未接続範囲](t13-implementation-finish92-handoff.md#handoff151)に記録。復元専用枝の差分は実装枝に含まれる。

## 152　統合先への追補

第152回は復元専用枝 `3fa1b073ff`、`9d38bd3d61`、`8f374190ff`、`22df72f9bb` の債権識別と裁定先照合を実装枝LLMarket `43765bcf5a`、Studio `015731d` と突合。0001の有償認可、0009・0012の保管留保と裁定、0010の全口の復元、0018の停止中の履歴照合を[①への回帰と未接続範囲](t13-implementation-finish92-handoff.md#handoff152)に記録。復元専用枝の変更は実装枝に含まれる。

## 153　統合先への追補

第153回の復元専用枝 `6295b8be42`・`808f774a06` と実装枝 LLMarket `51720228ca`・Studio `dd4edd6` を突合。0009・0012の混合原資の実残高、0010の受理差分保持、0001の認可量と0018の独立復帰審査を[①への回帰と未接続範囲](t13-implementation-finish92-handoff.md#handoff153)に記録。復元専用枝を実装枝に仮マージした結果は実装枝のtreeと一致。

## 154　統合先への追補

第154回の復元専用枝 `8d0bceadb4` と実装枝 LLMarket `c339c3fea5`・Studio `84973df`。0009・0012の個別回収から立証者報酬の実出力・期限後まで、0010の終端原本とIBD、0001の全認可列、0018の停止中の保全を[①への回帰と未接続範囲](t13-implementation-finish92-handoff.md#handoff154)に記録。専用枝間の宣言競合を解消。復元専用枝と実装枝の仮マージ結果は実装枝のtreeと一致。

## 155　原資と原本の復元、認可上限と再接続

第155回の復元専用枝 `b99729614e` と実装枝 LLMarket `ce9b31cbdb`・Studio `84973df`。0001・0018の発行版と停止原本、認可予約、0009・0012のCourt支出、外部履行の原資、0010の閉鎖明細を[統合引継ぎ](t13-implementation-finish92-handoff.md#handoff155)に記録。新版の閉鎖原本の初回生成と製品からの自動呼出は未接続。仮マージでは復元専用枝を実装枝に合わせても実装枝のtreeと一致。

## 156　資料の原資と支出、初回履歴と復帰

第156回の復元専用枝 `6281688691` と実装枝 LLMarket `7614e3b4aa`・Studio `bc896e5`。0009・0012の資料手数料の実入力、0010の初回履歴、0001のCase認可、0018の復帰直前の既払確認と再開条件は[統合引継ぎ](t13-implementation-finish92-handoff.md#handoff156)を参照。新版の閉鎖原本、保管履行の認証原本、全額支出までの接続は継続。

## 157　専用拘束の再利用防止、目録、認可と配布衝突

第157回の復元専用枝 `6281688691` と実装枝 LLMarket `26e44087d7`・Studio `bc896e5`。0009・0012の専用出力の一回消費、0010の原目録、0001の票数と認可、0018の配布衝突再試行と再開条件は[統合引継ぎ](t13-implementation-finish92-handoff.md#handoff157)を参照。新版の閉鎖原本、保管履行の認証原本、全額支出までの接続は継続。

## 158　通常手数料、終端の最大量、保存審査と復帰条件

第158回の復元専用枝 `6281688691` と実装枝 LLMarket `291f59e792`・Studio `95cad5f`。0009・0012の通常手数料、0010の閉鎖と個別Fullの最大量、0001の保存審査の認可、0018の復帰条件は[統合引継ぎ](t13-implementation-finish92-handoff.md#handoff158)を参照。新版の署名原本、個別保管履行、全額支出と複合操作の認可は継続。

## 159　不成功時の精算原本、既払復元、Finalと通知再取得

第159回の復元専用枝 `55391811f5` と実装枝 LLMarket `a7b9bfd7f7`・Studio `3ab0b9d`。0009・0012の不成功時の専用入金、0010のop12、0001のFinal認可、0018の復帰時の原本取得は[統合引継ぎ](t13-implementation-finish92-handoff.md#handoff159)を参照。混合原資の実精算、個別履行、全額支出と認可上限の照合を継続。

## 160　混合原資の初回専用入金と役務交代、認可量と原本復旧

第160回の復元専用枝 `9a7836a2a2` と実装枝 LLMarket `99f104164d`・Studio `85cf2c8`。[統合引継ぎ](t13-implementation-finish92-handoff.md#handoff160)で混合原資の初回専用入金、交代前の受取人、Final準備からGC2信用、通知保存の中断復旧を照合。個別保管実績・全原資の決済、MOE3準備全体、停止解除の独立審査は未完。

## 161　供給者の担保と手数料、交代、受賞準備と書込再開

第161回の復元専用枝 `84193b6da2` と実装枝 LLMarket `ed32a225f9`・Studio `85cf2c8`。[統合引継ぎ](t13-implementation-finish92-handoff.md#handoff161)で供給者の期限、交代目録、受賞準備、起動・同期時の書込再開を照合。個別保管実績・全口精算、成熟の認可量、停止解除は未完。

## 162　分割反証の担保回収と支払履歴の再照合

第162回の実装枝 LLMarket `3c861e0831`、復元専用枝 `84193b6da2`、Studio `85cf2c8`。[統合引継ぎ](t13-implementation-finish92-handoff.md#handoff162)で分割反証の初回回収、交代後の残高、成熟時の認可上限、独立復旧の既払を照合。全口精算・保管役務、最大作業量の見積、全writerの再開は未完。

## 163　条件付きUTXOと原資別の会計照合

第163回 LLMarket `24cf4ecbba`、復元専用枝 `84193b6da2`、Studio `1f4e610`。[統合引継ぎ](t13-implementation-finish92-handoff.md#handoff163)に条件付きUTXOの既存受付・支払・復元と回帰を記載。新版Open・交代署名と全口支払、履行原本による留保の解放、全認可と全writerは未完。

## 164　ネイティブ市場と実受領の照合

第164回 LLMarket `630116b3a9`、Studio `28ab79e`。[実装入口・回帰と判定](t13-implementation-finish92-handoff.md#handoff164)。既存の所有者別市場台帳とnative署名を使用。支払原本を再照合し、取込中や照合不足で残高を増やさない。通常市場にEVM操作は不要。D07と既存契約は維持。

第165回 LLMarket `a1131f3cb2`。[Courtの支払と保管留保](t13-implementation-finish92-handoff.md#handoff165)に原資別の検査と残件を追記。

第166回 LLMarket `bf77736578 6a1e02d39e 885064acd5 dddff1f24c 805f0f5d41`、Studio `1013f81`。[採掘POSITIONの直接付与](t13-implementation-finish92-handoff.md#handoff166)で0001・0015・0016・0019・0020の追加条件と旧契約を区別。

第167回 LLMarket `585d235911 b4a564f73f 200a8c53fd a03412955d c7edb73bd5 31dc1c2b28 3fcdf0f9e5`。[原資と選択点の照合、世代別未了数、認可と復旧、直接付与後の売買](t13-implementation-finish92-handoff.md#handoff167)。0001・0009・0010・0012・0016・0018・0020に対応。19行の要修正判定を維持。

第168回 LLMarket `5c45d0c73d 44cac30e9c 566a7660ac b124b89887 a290dcc6c8 b3b09cb65e ee50e8d05a ff634b97d5`、Studio `51e6fdc fbdfcbe`。[A・C・Jの共通復元、提供者別の留保、認可上限、支払停止、売却後の直接付与照合](t13-implementation-finish92-handoff.md#handoff168)。0001・0009・0010・0012・0016・0018・0020に対応。19行の要修正判定を維持。

第169回 LLMarket `eced34900f d03b8511ea fb1308b777 e9ff87ba04 65954c1871`、Studio `59a809a`。[精算原本逆照合、Court支払・保管照会、G14計上、復旧許可とWallet配分](t13-implementation-finish92-handoff.md#handoff169)。0001・0009・0010・0012・0016・0018・0020に対応。19行の要修正判定を維持。

第170回 LLMarket `a2bde2f1e6 fd80b4c598 44cb948785 106808e543 451f87c018 b0aaab5bf5`、Studio `59a809a` 維持。[共通出力検査、C役務枠、Court保管原資、認可・復旧、Wallet残高](t13-implementation-finish92-handoff.md#handoff170)。0001・0009・0010・0012・0016・0018・0020に対応。19行の要修正判定を維持。

第171回 LLMarket `1badf4f491 a9fabcd7c7 cf5648729c 9a1d6ebd72 1116f48394 69d8709a0f f8df532319 1d1a8f0efd`、Studio `59a809a` 維持。[交代時の原本、Case使用量、旧保管者、認可・復旧、Wallet宛先](t13-implementation-finish92-handoff.md#handoff171)。0001・0009・0010・0012・0016・0018・0020に対応。19行の要修正判定を維持。

第172回 LLMarket `1f75b92a3c 4cf55694b4 c18dcef6af 98868d84e9 f52a67f8dc dae55c41db`、Studio `59a809a` 維持。[署名済み提出履歴、未決応答予約、返金、EXEC上限、独立復旧](t13-implementation-finish92-handoff.md#handoff172)。0001・0009・0010・0012・0018・0020に対応。19行の要修正判定を維持。

第173回 LLMarket `18781c37d3 8afdd56d95 bcd113cf0c 5ad021b9a9`、Studio `e99ccd4`。[C口の原料金・実拘束と余剰、資料料の釣銭、EXEC候補、復旧承認の共通区間](t13-implementation-finish92-handoff.md#handoff173)。0001・0009・0010・0012・0018・0020に対応。19行の要修正判定を維持。

第174回 LLMarket `988720dc27 e92d3331f1 5b7ec026fb 42c34eaf59 e6f0e45294`、Studio `e99ccd4`。[Wallet遅延購入、Court検査量、資料保持、GC2実効順序、復旧の保全記録](t13-implementation-finish92-handoff.md#handoff174)。0001・0009・0010・0012・0016・0018・0020に対応。19行の要修正判定を維持。

第175回 LLMarket `4a90b145a9 31b035e0fd 9ebc83e2be 932f0a4f81 5ee3b694a8 e84bb2a585`、Studio `e99ccd4`。[WalletとCourtのFinal、C口支払と資料の留保、認可と復旧](t13-implementation-finish92-handoff.md#handoff175)。0001・0009・0010・0012・0016・0018・0020に対応。19行の要修正判定を維持。

第176回 LLMarket `b5fd97d09d b8fc51d70c e9ff408cd2 e01ac3e765 cf8f74c761 d7c0165629 c9d22554ad`、Studio `e99ccd4`。[拘束出力と候補、資料期限と復旧](t13-implementation-finish92-handoff.md#handoff176)。0001・0009・0010・0012・0018・0020に対応。19行の要修正判定を維持。

第177回 LLMarket `edcd5219dd 47d1ca9cbf 2293e34e4c 1b3db294e8 c6849e50a8 769867bae0 1f38ea9425`、Studio `e99ccd4`。[支払位置・Court不成功履歴・認可量・発行元と成熟時の残高検査](t13-implementation-finish92-handoff.md#handoff177)。0001・0009・0010・0012・0016・0018・0020に対応。19行の要修正判定を維持。

第178回 LLMarket `dba3e3241c 82aebe1aa2 e1d5175355 bf2034a33d 63a0c9d61e`、Studio `e99ccd4`。[原契約の返金期限、資料対価の位置、認可量と復旧履歴](t13-implementation-finish92-handoff.md#handoff178)。0001・0009・0010・0012・0016・0018・0020に対応。要修正19行の判定を維持。

第179回 LLMarket `6b00fa347c ec14545529 2384dd1bbb 9272dd1034 2c78f6fbaa`、Studio `e99ccd4`。[先代の原予約、保管料の留保、SCHEDULEの見積、署名停止とWalletへの付与](t13-implementation-finish92-handoff.md#handoff179)。0001・0009・0010・0012・0016・0018・0020。要修正19行を継続。

第180回 LLMarket `bfc8f04ff4 7431dd35ec b0a04c3788 fa035f911d dfce1c21e8 379555656d`、Studio `5760f2d`。[A・C・Jの元出力、Courtの加算と払出し、認可引当て、署名停止と残高再読](t13-implementation-finish92-handoff.md#handoff180)。0001・0009・0010・0012・0016・0018・0020。要修正19行を継続。

第181回 LLMarket `cbc39c0215 9cb8ed4249 0497a1afcc 790639affa af8790a505`、Studio `5760f2d`。[A・C・Jの拘束原本、Courtの署名済み配分、認可合算、送信停止と売り予約中の直接付与](t13-implementation-finish92-handoff.md#handoff181)。0001・0009・0010・0012・0016・0018・0020。要修正19行を継続。

第182回 LLMarket `e7749b42b9 fef882411b 002f2e5a8e a8e4af20fb b2b8e6f792`、Studio `5760f2d`。[支出位置とR2、返金履歴、認可の事前検査、P2払出しと直接付与時の予約復元](t13-implementation-finish92-handoff.md#handoff182)。0001・0009・0010・0012・0016・0018・0020。要修正19行を継続。

第183回 LLMarket `28b55ceeb8 4c42afded5 e7feffc890 a4791e23b4 90343f3f4e 57118afcef`、Studio `5760f2d`。[登録と実原資の再生、配送原本、SCHEDULEと隔離P2の復帰](t13-implementation-finish92-handoff.md#handoff183)。0001・0009・0010・0012・0018。要修正19行を継続。

第184回 LLMarket `bafe14242b 879ad5f6ec 1dde2edefe 8da65d8fdd 241809cf01`、Studio `5760f2d`。[署名の集約、交代と終了、解放後の支払原本、SCHEDULEの初回と復旧writer](t13-implementation-finish92-handoff.md#handoff184)。0001・0009・0010・0012・0018。要修正19行を継続。

第185回 LLMarket `2ab7a56b2d ef433f15b2 ecfed8e311 2fc4c50514 c0cfc35023`、Studio `5760f2d`。[支払前のP、資料解放の再試行、TFO2の実検証数と復旧後の初回発行](t13-implementation-finish92-handoff.md#handoff185)。0001・0009・0010・0012・0018。要修正19行を継続。

第186回 LLMarket `b1561a7dd3 bbd86108ff dc8bcff5f0 55bcfc03bb 595d5e845d`、Studio `690996f`。[C口の全要求、解放後の留保、TFO2、復旧後の選択履歴とWallet購入待ち](t13-implementation-finish92-handoff.md#handoff186)。0001・0009・0010・0012・0018。要修正19行を継続。

第187回 LLMarket `de65ed8707 b0261b68df 6f976a2bf5 2f9b5f582c 553f183a9a`、Studio `9bd839f`。[J交代、C口の数量、GC2履歴下限、TFO2、復旧審査とWallet購入](t13-implementation-finish92-handoff.md#handoff187)。0001・0009・0010・0012・0018。要修正19行を継続。

第188回 LLMarket `8a3abd13c0 e395fdcc8c 17b14682c6 fae497468c c7cbe966b8`、Studio `0a3d95b`。[A口の留保、継続原資、放棄と返金、VSS、復旧とWallet補填](t13-implementation-finish92-handoff.md#handoff188)。0001・0009・0010・0012・0018。99行は実装確認78、要修正18、検証のみ1、外部待ち2。R07の範囲は放棄記録と未使用額の同時返還。

第189回 LLMarket `6e78b0760e 2cd93db66b c1e30207ae d0de6e2372 da7cadf7ec de63b706d6 8c86093d87 c983120619 e9a2e1d5d3`、Studio `0a3d95b`。[A・J返金、役務交代、要求期限、認可、隔離Archival、Wallet付与順](t13-implementation-finish92-handoff.md#handoff189)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。R03・R04は承認表の空欄と容量不足時の発効保留を含む静的判断。

第190回 LLMarket `47d9ed14b0 a7ad5f414c 6c235057c4 6972e79566 83d2e0cd15 a6bd8920fb 093e2bf62c`、Studio `0a3d95b`。[J口履歴、全口の終了枠、資料費、隔離復旧、Wallet付与時刻](t13-implementation-finish92-handoff.md#handoff190)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第191回 LLMarket `eea706fb61 2439d9284c 240dabf3ae 9a6ec3e54d 6eb491cde7 85db5a0cf0`、Studio `0a3d95b`。[交代の原資・供給観測・終了原本・隔離復旧・Wallet付与の途中復元](t13-implementation-finish92-handoff.md#handoff191)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第192回 LLMarket `7d56114a78 08caba6a7e 82ca7c9e36 c817f07ff8`、Studio `0a3d95b`。[Open受付の全差分・保管料控除・供給者の2口・独立復旧の固定世代](t13-implementation-finish92-handoff.md#handoff192)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第193回 LLMarket `75041ad2d8 9e50560693 2d748c7c7b 98bf8c9306`、Studio `0a3d95b`。[J口のR2・Case支払・供給者の提供点照合・独立復旧候補](t13-implementation-finish92-handoff.md#handoff193)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第194回 LLMarket `1b8a37b939 e6eafb2923 cb4ae0f1c6 feffb2ebcf c9add75a2a`、Studio `0a3d95b`。[J口の支出と未結合候補・供給開始原本・復帰後の支払履歴](t13-implementation-finish92-handoff.md#handoff194)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第195回 LLMarket `7676c68345 762a7c3136 25505514fd f9f1ff7790`、Studio `0a3d95b`。[A・Jの既払と重複本文、明細外の返金、選択確定前の発行許可撤回](t13-implementation-finish92-handoff.md#handoff195)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第196回 LLMarket `1b99faf572 0653f66ca7 aaf9cfe0a9 962d2314f1`、Studio `0a3d95b`。[全額支払差分の復元、保管不成立、返金と送信中の発行停止](t13-implementation-finish92-handoff.md#handoff196)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第197回 LLMarket `1798c6ada7 8c6ada2d20 7fc26fed55 60e437e98b`、Studio `0a3d95b`。[受領票の順序、保管確認、提供者の登録と未払履歴](t13-implementation-finish92-handoff.md#handoff197)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第198回 LLMarket `8d03436cd9 02ab10a795 87ae16f422 d0036e25e3 c209e4e823`、Studio `0a3d95b`。[手数料入力、保管確認点、Jの部分支払、継続供給と復旧時の保護点](t13-implementation-finish92-handoff.md#handoff198)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第199回 LLMarket `e5264514b5 e9e8345e3e 31961e1e12`、Studio `0a3d95b`。[Open原本、交代枠、同期切替と退役再開](t13-implementation-finish92-handoff.md#handoff199)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第200回 LLMarket `490deb16a5 0a6ac8b57b 69f517d801 4033886c12`、Studio `0a3d95b`。[J支払の復元、個別担保回収と世代別の既払照合](t13-implementation-finish92-handoff.md#handoff200)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第201回 LLMarket `287924a0ca 81a42e228f 2812de807d fcb3976c2b 0f33e52f00 c93eabc257`、Studio `0a3d95b`。[CaseとJの支払履歴、復元上限、分割申立てと復旧許可](t13-implementation-finish92-handoff.md#handoff201)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第202回 LLMarket `ef609c3ab1 bf48beee4d 34e1e1f337 3e7bd04e23 a21c074294 1b0ed32003`、Studio `0a3d95b`。[Caseの署名再照合、資料要求と応答の認可上限、立証者の事前登録と復旧](t13-implementation-finish92-handoff.md#handoff202)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第203回 LLMarket `94bb55a8fb 151c235ec5 722ddb29d3`、Studio `0a3d95b`。[A・C精算の原本共有と手数料入力、GC2支払履歴、復旧審査の排他](t13-implementation-finish92-handoff.md#handoff203)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第204回 LLMarket `654ab2764c 1226d6571b 2a7ec2733e`、Studio `0a3d95b`。[Court投票・成熟・解除の認可計算、GC2失敗時の担保履歴、後継発行元の保全](t13-implementation-finish92-handoff.md#handoff204)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第205回 LLMarket `40c0617319 473462b55a d097d6ac8d`、Studio `0a3d95b`。[未消費返金とA・C後継登録、無配当の裁定と担保回収、選択履歴の一時保留](t13-implementation-finish92-handoff.md#handoff205)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第206回 LLMarket `35b0fc6690 9f0d2af668`、Studio `0a3d95b`。[署名付き取消の後継原資、許可中の撤回とnative市場の確認範囲](t13-implementation-finish92-handoff.md#handoff206)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第207回 LLMarket `38759e2848 d84daf284c 46e663bc03 ff2ff65f61 a90020b02b 34c7a6a262`、Studio `0a3d95b`。[A・C・Jの拘束照合、保管解除後の履歴、再認証と発行者の復元](t13-implementation-finish92-handoff.md#handoff207)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第208回 LLMarket `5763632421 6897429e45 9f158b89e4 d01f8c9f53`、Studio `0a3d95b`。[Fullの元予約、Publishなしの復元、原本認証と履歴再試行](t13-implementation-finish92-handoff.md#handoff208)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第209回 LLMarket `d44300a2cc 48ed67f786 d5a40ebe78 eac58f8099 5054b3755a`、Studio `0a3d95b`。[R2支出の原資別復元、J初回登録、資料要求順と停止中の移設](t13-implementation-finish92-handoff.md#handoff209)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第210回 LLMarket `c39496a707 4b09598f23 16e5969955 f88e11526c`、Studio `0a3d95b`。[未使用Aの返金根拠、J役務料、資料回答期限と停止中の既払原本](t13-implementation-finish92-handoff.md#handoff210)。0001・0009・0010・0012・0016・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第211回 LLMarket `b5fc09eac6 3feff006bd cb3414c4a9 59458b77f1 bcebd8b2e6`、Studio `0a3d95b`。[Jの継続署名、資料費と契約原資、復帰起点、初代Jobの復元](t13-implementation-finish92-handoff.md#handoff211)。0001・0006・0009・0010・0012・0015・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第212回 LLMarket `5fadb2c768 407b2cb259 b579ba1e7f`、Studio `0a3d95b`。[交代前の試行と継続提出、応答枠の既払照合、復旧時の未払予約](t13-implementation-finish92-handoff.md#handoff212)。0001・0009・0010・0012・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第213回 LLMarket `67cf8bbd5f da7e884819 e2f9c39f21 8adf76cce2`、Studio `0a3d95b`。[再試行と資料要求の順序、立証者留保、復旧起点の内部ルート](t13-implementation-finish92-handoff.md#handoff213)。0001・0009・0010・0012・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第214回 LLMarket `900abca7d6 ecd9d46f08 bb1442c7d9 68958ffdb7`、Studio `0a3d95b`。[C口返金と履歴件数、立証者の実支払、復旧区間の署名対象](t13-implementation-finish92-handoff.md#handoff214)。0001・0009・0010・0012・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第215回 LLMarket `0b0330e262 4a2014195b 531375e10e 8e76ebb6bf`、Studio `867deae`。[C口の内訳、保管原本、復帰後の既払記録とEVM非搭載時の起動条件](t13-implementation-finish92-handoff.md#handoff215)。0001・0009・0010・0012・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第216回 LLMarket `768821a6bb fed2eb0dba d8a0823966 6751900662`、Studio `867deae`。[J口の一括保存と役務料、旧報奨と再開後の支払](t13-implementation-finish92-handoff.md#handoff216)。0001・0009・0010・0012・0018。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第217回 LLMarket `e9baf5ffde 5fdf0b0400 d546608825 1d440eb561 7d233694de 65b951554a`、Studio `867deae`。[役務料と分割支払、失敗時の原本、復旧時の受理位置とTB1初代履歴](t13-implementation-finish92-handoff.md#handoff217)。0001・0006・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第218回 LLMarket `a0e74bed35 7f248657a6 c326d62f1b bd392b1abb 807c4d5662`、Studio `867deae`。[EVM未発効時の同期と市場復元、受領票の実検査量、供給原資と復旧時の支払履歴](t13-implementation-finish92-handoff.md#handoff218)。0001・0009・0010・0012・0016・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第219回 LLMarket `c0726d2bb0 ccc45e7531 37198f4cf4 82a0b7a98a bd91bcf10d`、Studio `867deae`。[受付票の同時保存と復元、保存下限後の供給取引、独立承認間の支払照合](t13-implementation-finish92-handoff.md#handoff219)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第220回 LLMarket `2248c4e535 99f8e0cf0b 569ec63efd c22b5b5c1c`、Studio `867deae`。[原資別の拘束・予約、受付票の連続性と保管料留保](t13-implementation-finish92-handoff.md#handoff220)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第221回 LLMarket `760f1aeeb1 189c1ff2e7 18183cbec0`、Studio `867deae`。[A・Jの役務原本とGC2支払の受取先](t13-implementation-finish92-handoff.md#handoff221)。0009・0010・0012・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第222回 LLMarket `4d4e990474 4161fced3f 54d83dbf22`、Studio `867deae`。[受付票の復元、Aの通算と供給担当の継続](t13-implementation-finish92-handoff.md#handoff222)。0009・0010・0012・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第223回 LLMarket `d118f78a90 621a3731b4 188b0febfb 689d809170`、Studio `867deae`。[受付票の上限、供給枠と独立した停止理由](t13-implementation-finish92-handoff.md#handoff223)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第224回 LLMarket `ad8065ef14 f4ca4bea4f f71a335a96`、Studio `867deae`。[選択履歴の取引位置、供給の原期限と停止原本の再取得](t13-implementation-finish92-handoff.md#handoff224)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第225回 LLMarket `2527c2ff49 5f3c8a5005 6815988db3 f9bf68f735 0b7deb6194`、Studio `867deae`。[Caseの原資、応答料の残枠と再編時の未払予約](t13-implementation-finish92-handoff.md#handoff225)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第226回 LLMarket `4400d228cb fe8303dcd6 1e7ef1c64c 594cfe96bd`、Studio `867deae`。[初期C・後継登録、保管解放後の応答料と書出後の支払位置](t13-implementation-finish92-handoff.md#handoff226)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第227回 LLMarket `17fe242087 1c7de53d08 ba9fe5fadd dbdbd02477`、Studio `867deae`。[拘束原資の原本復元、G14以降の提供費と復帰後の決済](t13-implementation-finish92-handoff.md#handoff227)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第228回 LLMarket `0a33203c29 26af0b974e b757232f58`、Studio `867deae`。[登録料金原本の同期、公開後の実入金と復帰前の通知照合](t13-implementation-finish92-handoff.md#handoff228)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第229回 LLMarket `8ba19d8b4e f634e1e053 94a6860ee3`、Studio `867deae`。[選択履歴の同期、公開履歴の下限と再編後の障害原本保存](t13-implementation-finish92-handoff.md#handoff229)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第230回 LLMarket `91d88bd670 bf1110a829 aa828b33ce 167340bde8 55eeb71374`、Studio `867deae`。[C口の実取引、公開時の原資と復帰時刻](t13-implementation-finish92-handoff.md#handoff230)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第231回 LLMarket `a8ec7ecb6a a4bb99c003 72407e6fd2 0178f38d8c 72d111634c`、Studio `867deae`。[請求と初回応答、下限前の公開、再受理後の支払と隔離PQの発効条件](t13-implementation-finish92-handoff.md#handoff231)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第232回 LLMarket `0074368dda bfc7fc7790 8fe62a893d`、Studio `867deae`。[旧Joinの全体、下限前の両公開、再受理時の未払予約](t13-implementation-finish92-handoff.md#handoff232)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第233回 LLMarket `206c93d460 6046d60102 61fed32004`、Studio `867deae`。[現在Rの署名期限、既入金後の支払、再停止時の保護点](t13-implementation-finish92-handoff.md#handoff233)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第234回 LLMarket `e5aa80890b 5cf727b1c2 951a9a4016`、Studio `867deae`。[部分支払の受領書、下限後の給付、独立承認の原期限](t13-implementation-finish92-handoff.md#handoff234)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第235回 LLMarket `cbe0c88dc5 5dcbba660e 6df1c8b716 ecc883a72e f899a274f9`、Studio `867deae`。[取消と検査明細、下限上の給付、停止中の原本再取得](t13-implementation-finish92-handoff.md#handoff235)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第236回 LLMarket `995866da29 bb13c663d7 3987b14902 4a9444d4fc`、Studio `867deae`。[Caseの使用量とP確定履歴、退役済みFirst、支払再予約](t13-implementation-finish92-handoff.md#handoff236)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第237回 LLMarket `536f6331eb 48922c9e04 aa01499fbf 842da8b974 0ded7e6bb0`、Studio `867deae`。[交代前の提出量と署名、Firstの実入力、不成功時の役務残高、停止中の未払予約](t13-implementation-finish92-handoff.md#handoff237)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第238回 LLMarket `de79040780 fdfb713538 6377e5f96e 313014a051`、Studio `867deae`。[資料要求の署名、部分支払、保存下限後の裁定と再編時の既払](t13-implementation-finish92-handoff.md#handoff238)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第239回 LLMarket `4f2608002d 98955e43c6 e337f979b2 b3f29f8785 cb960f67c6 7bc2b77068`、Studio `867deae`。[C口の取引IDと原見積、P登録鍵、J初回、First署名と復旧世代](t13-implementation-finish92-handoff.md#handoff239)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第240回 LLMarket `7687c734db 68f1efa01c f1d013e826 d2e8973858`、Studio `867deae`。[選択Cの実費と独立再計算、旧裁定の一括払、復旧原本の読取条件](t13-implementation-finish92-handoff.md#handoff240)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第241回 LLMarket `7ccd254c3f 0ee4e85380 364528ffdc 351302e9d6 e83442e349`、Studio `867deae`。[Case受付順と未払候補、回収時の拘束、復旧時の再計算結果](t13-implementation-finish92-handoff.md#handoff241)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第242回 LLMarket `d7a9f897bb beaa04dc78 ceb8ecc0ad 8f20893f4b ac1f48c09c 867c1dd688`、Studio `867deae`。[未払の自動選択とR2の再開、Firstの発効順、再編前の払出列](t13-implementation-finish92-handoff.md#handoff242)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第243回 LLMarket `a93270beed ece9654969 8e16716d25 e6136f52af`、Studio `867deae`。[C口の精算原本取得、P2席の担保解放と共有親の払出列](t13-implementation-finish92-handoff.md#handoff243)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第244回 LLMarket `616d16d045 b813dd82a4 57717f5672 3832b86da0 7dfbec8a54 79d99c886e`、Studio `867deae`。[C口の外部手数料、P2解放履歴と保存中断時の原本復旧](t13-implementation-finish92-handoff.md#handoff244)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第245回 LLMarket `edd2519ddb 779d80fc85 3959f41c83 9dfd81bfb4 34c663458c`、Studio `867deae`。[C口登録と部分払い、旧First原資の保護と通知復元](t13-implementation-finish92-handoff.md#handoff245)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第246回 LLMarket `adbb8436c6 32a78d337c b928a52d58 6da7bbb87e`、Studio `867deae`。[C口の複数単位精算、別Claimの原資保護と旧版通知の再取得](t13-implementation-finish92-handoff.md#handoff246)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第247回 LLMarket `f187070318 03e73cda29 5d7a1c8a59 2a5b1e1144`、Studio `867deae`。[交代前後の提出上限、供給者担保と連続復旧の共通履歴](t13-implementation-finish92-handoff.md#handoff247)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第248回 LLMarket `47e3823447 68a7094147 6a21c7b0f1 8bc8461a38 fb68a88f4e`、Studio `867deae`。[資料ごとの支払、保存下限後の精算と旧世代の復旧設定](t13-implementation-finish92-handoff.md#handoff248)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第249回 LLMarket `1439f788be e37d954fc3 b3b8c2bc22`、Studio `867deae`。[既払時の継続出力、裁定前の費用、復旧時の親列とEVM非搭載時の起動条件](t13-implementation-finish92-handoff.md#handoff249)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第250回 LLMarket `ca0342839d 34e070b001 22347b25fb 9f8846d8d8 f0e51577d7`、Studio `867deae`。[未使用A口の返金見積と実入力、GC2の保存下限後の実費、初回復旧時の時計](t13-implementation-finish92-handoff.md#handoff250)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第251回 LLMarket `89b43e36c8 a62eb73b30 8d13a20175 dc0aa134c0`、Studio `867deae`。[未署名返金案と選択履歴、GC2下限の支出、停止中の配布競合](t13-implementation-finish92-handoff.md#handoff251)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第252回 LLMarket `5640b60fc7 52fcf7bae4 c8983e1d6a c52b11a28b d3112c4683`、Studio `867deae`。[A口後継登録と支払履歴、J口請求上限、GC2保持原本、復旧直後の支払列](t13-implementation-finish92-handoff.md#handoff252)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第253回 LLMarket `b480d65ac7 6a1c6a57c0 25febfc7a9 8765db62cf`、Studio `867deae`。[A口の返金履歴、交代後の両行、GC2の実入力、復旧時のV1未決拘束](t13-implementation-finish92-handoff.md#handoff253)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第254回 LLMarket `3fe054d496 35d0be8393 34f8d88bc5`、Studio `867deae`。[A/J受理票の復元、保存下限前の資料費、復旧時の共通親](t13-implementation-finish92-handoff.md#handoff254)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第255回 LLMarket `009647610e e02cb4a9ef a5301c2bdd 5d5c489409`、Studio `867deae`。[返金の元決定と登録入力、解除後の応答枠、再受理した未決依頼](t13-implementation-finish92-handoff.md#handoff255)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第256回 LLMarket `bf915c8234 d4475a965b 96fd20f4ea d609110db2`、Studio `867deae`。[Caseの原本と交代順、資料費の実入力と釣銭、復旧時の審査対象](t13-implementation-finish92-handoff.md#handoff256)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第257回 LLMarket `08defe02ef e0a04f1f3d bbb558d592 fa30d768c3`、Studio `867deae`。[閉鎖原本と役務交代、C口登録料、Claim間の釣銭](t13-implementation-finish92-handoff.md#handoff257)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第258回 LLMarket `6bb77709fa 4e2212a545 0c0cb71ba8 b6da940470`、Studio `867deae`。[交代直後の原資と役務、既払A、未使用の釣銭と再受理V1](t13-implementation-finish92-handoff.md#handoff258)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第259回 LLMarket `7becef8183 6dac54b330 ec0069c945 d199e0d892`、Studio `867deae`。[支払原本と提供者、他Claimの釣銭、復旧時の原本](t13-implementation-finish92-handoff.md#handoff259)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第260回 LLMarket `c5366fbd30 4fb0ef8219 56710b3fa2 f15294ef4d`、Studio `867deae`。[通常経路と復元時の支払順、未消費の釣銭、保存再試行](t13-implementation-finish92-handoff.md#handoff260)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第261回 LLMarket `bf2b415c16 fb8cde11e4 d77c912078`、Studio `867deae`。[資料解放・釣銭の生成時点と過去のC口精算](t13-implementation-finish92-handoff.md#handoff261)。0001・0009・0010・0012・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第262回 LLMarket `de94fbe271 b978459c69 0e695933b7 b4c442c235 e8bd19644a`、Studio `867deae`。[原資別の役務料・既払Cの開示・給付留保と停止原因](t13-implementation-finish92-handoff.md#handoff262)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第263回 LLMarket `a568e90409 9f01f6fac8 898554f6ec d60624a8ec b270a5bf2f`、Studio `867deae`。[役務観測・釣銭の原本・未発行枠・既払履歴と再停止](t13-implementation-finish92-handoff.md#handoff263)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第264回 LLMarket `6d6520de81 50a104366b 869851d8c6 f408edf794 b3cbe99da8`、Studio `867deae`。[採択親、Aの返金、Court不成功と合意処理終了時の権限](t13-implementation-finish92-handoff.md#handoff264)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第265回 LLMarket `0ca290cbdc 84a9922d0b b1ec4fe69a 68b3a7caa8 9e06bb16ca`、Studio `867deae`。[市場の受領UTXO、原資の一意性、Aの実費、立証者報酬と通知原本](t13-implementation-finish92-handoff.md#handoff265)。0001・0009・0010・0012・0016・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第266回 LLMarket `2e990fe554 fef4f18efd 6d92220bcc 2cb909c6b5`、Studio `867deae`。[市場とCourtの入金、資料費、立証者報酬の帰属、J口と独立復旧の原本](t13-implementation-finish92-handoff.md#handoff266)。0001・0009・0010・0012・0016・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第267回 LLMarket `5c9ec60bb5 59012a8ef8 2839caa81c 5b76b22c62 842d21871b e446b8d8f6`、Studio `867deae`。[精算出力の受理順、JのFull明細、立証者留保と旧復旧記録の支払](t13-implementation-finish92-handoff.md#handoff267)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第268回 LLMarket `3d9a91d609 a3655d31d2 9792337f1b 21338a1ab2`、Studio `867deae`。[AとJのOpen原本、保管契約と復旧時の既払](t13-implementation-finish92-handoff.md#handoff268)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第269回 LLMarket `ece270b13b ade456252f 15610335c9 dc87886f12`、Studio `867deae`。[未発行枠、交代前の原本、Jの支払と復旧時の入力](t13-implementation-finish92-handoff.md#handoff269)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第270回 LLMarket `73966044c6 2ef6e10410 c6f485dcb5 b9169dc76d`、Studio `867deae`。[native市場の範囲と初期署名、保管量、復旧時計](t13-implementation-finish92-handoff.md#handoff270)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第271回 LLMarket `99b11e48dc 799e648928 96bf7c04aa 8077cb2f5e 6945e7de13`、Studio `867deae`。[途中のR2、期限後の納入、復旧時の署名原本](t13-implementation-finish92-handoff.md#handoff271)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第272回 LLMarket `c39c4d4fc0 9d2a931d1b 96647b6c2a 0fb3001567`、Studio `867deae`。[交代元の保管量と途中支出、供給枠、復旧予約](t13-implementation-finish92-handoff.md#handoff272)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第273回 LLMarket `533dc4ceac 2483a68337 13360c922f fd9878321f`、Studio `867deae`。[交代後の予約と既払、直接納入、復旧原本の重複区間](t13-implementation-finish92-handoff.md#handoff273)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第274回 LLMarket `ac51d072bf f157c2852d 9e64fe33ba 4e6f7463e9`、Studio `867deae`。[試行記録の控除、Cの支払直後、直接納入の保存下限、復旧時のDAA](t13-implementation-finish92-handoff.md#handoff274)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第275回 LLMarket `50ba16cbad edab6b476b 6ede394a82 73748d884a a7b085f916 f43c70f8c7`、Studio `867deae`。[交代前の提出量と原期限、同時支出、差替、復旧時の留保](t13-implementation-finish92-handoff.md#handoff275)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第276回 LLMarket `6b8921454c a95dc1b440 3667fbe4b1 1b3731874a 3b3db18b64`、Studio `867deae`。[投票と支払順、手数料原資、保存下限の差替、旧契約の留保](t13-implementation-finish92-handoff.md#handoff276)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第277回 LLMarket `bab79b8432 9549838585 c72f5894d6 1e1783cebc 0df6fe665f 9f66ab62c3`、Studio `867deae`。[Pの登録・解除、登録取引の全入力、直接納入の支払、分岐後の未払予約](t13-implementation-finish92-handoff.md#handoff277)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第278回 LLMarket `bec13c86cd c2add254c4 99d661105a 09b50a0644`、Studio `867deae`。[P撤回、同時登録と釣銭、差替費用、復旧予約の原資](t13-implementation-finish92-handoff.md#handoff278)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第279回 LLMarket `cd12dfa493 bca63f907f 076649ec55 236ac3a0b6 0aa08c7a8c`、Studio `867deae`。[退任者のJ支出、同時受付の搬送原本、差替費用の再利用防止、署名時点の釣銭](t13-implementation-finish92-handoff.md#handoff279)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第280回 LLMarket `43f4da43cb 8790581de3 d982f328bd b34a99c174`、Studio `867deae`。[A口の各支払前後、容量不足申告の両費用、原本再取得と停止中の読取審査](t13-implementation-finish92-handoff.md#handoff280)。0001・0009・0010・0012・0018・0020。99行は実装確認80、要修正16、検証のみ1、外部待ち2。新規交代の署名原本、提供者別の全期間履行と独立承認経路は未完。

第281回 LLMarket実装末尾 `65ec919fdf`、Studio `867deae`。[有償native PQの履歴・占有状態、A口の実支払とJ口の順序、GC2解決時の両費用、復帰後の元予約照合](t13-implementation-finish92-handoff.md#handoff281)。RFC-0001・0009・0010・0012・0015・0016・0018・0020。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部待ち2。EVM非搭載の有償PQ起動、交代の新契約と全額精算、全期間履行、独立配布・承認は未完。

第282回 LLMarket実装末尾 `5cd07d6493`、Studio `867deae`。[Court交代時の実提出量、共通通し番号と一回消費、GC2の保存点、復旧審査の停止原因](t13-implementation-finish92-handoff.md#handoff282)。RFC-0001・0009・0010・0012・0018・0019。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部待ち2。全口閉鎖、個別保管の全期間履行・失権と独立承認後の復帰は未完。

第283回 LLMarket実装末尾 `49ddc0012f`、Studio `867deaeae5`。[個人別予算の再読、A口の支払、資料解放、復旧時の支払順](t13-implementation-finish92-handoff.md#handoff283)。RFC-0001・0009・0010・0012・0018・0019。[99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、承認・外部入力待ち2。全口精算、保管者別の全期間履行・失権、独立承認後の復帰は未完。

第284回 LLMarket実装末尾 `88b8dcb5ad`、Studio `867deaeae5`。[初回構成と共通R30・R05の回帰](t13-implementation-finish92-handoff.md#handoff284)。RFC-0001・0009・0010・0012・0018・0019。[99行](t13-implementation-finish92.md)の実装確認80、要修正16、検証のみ1、承認・外部入力待ち2を保持。最小GC2で両追加契約の発効予定と継承債務がなければ14行を条件付きで分離し、85行中80行が静的確認済み。

第285回 LLMarket実装末尾 `f7bebdf065`、Studio `867deaeae5`。[選択UTXOと独立復帰の再照合](t13-implementation-finish92-handoff.md#handoff285)。RFC-0001・0009・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。

第286回 LLMarket実装末尾 `1ce79e82ec`、Studio `867deaeae5`。[最小GC2の回収・解放と復帰時の停止原因](t13-implementation-finish92-handoff.md#handoff286)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。

第287回 LLMarket実装末尾 `edd047f276`、Studio `867deaeae5`。[供給者の実支払・原資選択、未発行枠の返却と独立復帰](t13-implementation-finish92-handoff.md#handoff287)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。

第288回 LLMarket実装末尾 `c7c8d2f18e`、Studio `867deaeae5`。[供給者の支払条件、受理後の拘束と独立復旧時の停止](t13-implementation-finish92-handoff.md#handoff288)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。

第289回 LLMarket実装末尾 `bebe02a190`、Studio `867deaeae5`。[供給者の候補入力・役務費・発行枠の履歴と独立停止の保全](t13-implementation-finish92-handoff.md#handoff289)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。

第290回 LLMarket実装末尾 `f98137d646`、Studio `867deaeae5`。[原本の再取得、最小GC2の回収・支払と独立復旧の履歴照合](t13-implementation-finish92-handoff.md#handoff290)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。

第291回 LLMarket実装末尾 `6c78f319a0`、Studio `867deaeae5`。[最小GC2の受理原本と立証者支払の復元、独立復旧の最終同期](t13-implementation-finish92-handoff.md#handoff291)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。

第292回 LLMarket実装末尾 `88c39bfbeb`、Studio `867deaeae5`。[過去の部分受理、供給者支払、補填と返金、独立承認原本の分割読取](t13-implementation-finish92-handoff.md#handoff292)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。

第293回 LLMarket実装末尾 `7e20536b74`、Studio `867deaeae5`。[初回申告と担保回収、取込世代の再検査、復旧時の支払履歴](t13-implementation-finish92-handoff.md#handoff293)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。

第294回 LLMarket実装末尾 `4e59a0f453`、Studio `867deaeae5`。[最小GC2の釣銭、部分受理の全入力、独立復旧後の通常更新](t13-implementation-finish92-handoff.md#handoff294)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。

第295回 LLMarket実装末尾 `e476072dfb`、Studio `867deaeae5`。[最小GC2の差分欠落、停止中の再試行、既払の時点](t13-implementation-finish92-handoff.md#handoff295)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。

第296回 LLMarket実装末尾 `5cb740a0ed`、Studio `867deaeae5`。[取込時の供給者支払復元と復旧原本の原資照合](t13-implementation-finish92-handoff.md#handoff296)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。

第297回 LLMarket実装末尾 `15f28d838c`、Studio `b5d33419d0`。[Courtの再評価と独立復旧後の接続](t13-implementation-finish92-handoff.md#handoff297)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。

第298回 LLMarket実装末尾 `7ca6c92165`、Studio `b5d33419d0`。[欠落した支払履歴の再読と中間出力の照合](t13-implementation-finish92-handoff.md#handoff298)。RFC-0001・0009・0010・0012・0015・0018。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。

第299回 LLMarket実装末尾 `fec9068014`、Studio `b5d33419d0`。[再編の差分復元と復旧前後の観測](t13-implementation-finish92-handoff.md#handoff299)。RFC-0001・0009・0010・0012・0015・0016・0018・0019。[全99行](t13-implementation-finish92.md)は実装確認80、要修正16、検証のみ1、外部2。両追加契約が適用外なら85行中80行が静的確認済み、R30・R05は継続。

第300回　[初回対象の別集計](t13-implementation-finish92-mainnet.md)と[①への引継ぎ](t13-implementation-finish92-handoff.md#handoff300)。両追加契約が適用外なら85行中、実装確認80、要修正0、検証のみ2（R30・R66）、承認・外部入力待ち3（R05・R19・R63）。99行・全契約の採択686件・復元20行の原判定を維持。配布版固有処理の実装と承認後の復帰実証は未了。
