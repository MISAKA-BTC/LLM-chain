# Testnet-12 公開前の確認表

12月20日 [Mainnet必須機能の統合表](testnet12-mainnet-integration.md)。公開Testnet12で初回配賦DAA 33,520の両枠予約と最初の有償Finalを優先し、後続の経済・市場・認証を同じ網で実証する。両更新とも未配備。

12月20日 [隔離v4の支払元分離](../evidence/palw/testnet12-fence-30835-rc1/tb1-split-1220.json)。新規委任の席別原資と共同搬送原資を分離。旧台帳Blue 741は上限3件、模擬分離後12件、2席の再編後6件。運用197件合格。新規隔離4台で分割4件受理。Blue 92で再起動後にHolder 4席と69出力を照合。Blue 293・DAA 146で初回復旧、4鍵登録、計9件の会計を4台照合。Blue 628で共同Ready成立。共同用の不確定予約1件を保全、ROLE Ready支払い上限12件。隔離台帳のBlue 878でROLE Ready 16件と4台の定足数成立を確認。隔離版 `7a95936a64` でBlue 902・DAA 450のROLE freezeを4台で確認。支払いは1件、250,000 sompi。Blue 908・DAA 453で短期freezeを1件収録。統合版 `9c6c51e718` で隔離4台を再起動。Blue 909でrelease、910でROLE publicationと後継日程導出を確認。Blue 912で後継鍵2/4。追加4台をIBDし、Blue 922で4/4、923で前任認証を8台で確認。旧候補が残るためef4193a1c6で選択枝の検査を追加。後継開始と無人4世代は未達。公開署名・配備なし。

12月20日 [ROLE入口の支払元検査](../evidence/palw/testnet12-fence-30835-rc1/tb1-role-bound-1220.json)。隔離4台はBlue 741・DAA 370で正常停止。3席の予約により3ディーラーへのReadyは最大3/必要9件。`721ebd4ad5` は原資上限と短期freeze重複候補の検査を追加。原本保全、4世代と公開署名は未達。

12月20日 [共同Readyの候補選別検査](../evidence/palw/testnet12-fence-30835-rc1/tb1-producer-1220.json)。`fded1ab5af` の隔離4台でBlue 627・629・630の追加支払い候補は計0/36。`fb11a5c381` で再編の受理履歴を照合。支払済み役務の復元と無人4世代は未達。配布・公開署名保留。 同じ隔離版の再接続で3台が各333・334・338本文をIBDし、4台一致。合流後は支払い1件・役務未成立が再現。

12月20日 [再編後の追加支払い保留](../evidence/palw/testnet12-fence-30835-rc1/tb1-joint-fee-guard-1220.json)。`c4c5718ef9` はHolderの署名前・送信前検査を追加。単体3件と型検査を確認。4台の実動と支払済み役務の回復は未達。公開保留。

**12月20日 P0未解決**　[実測](../evidence/palw/testnet12-fence-30835-rc1/tb1-isolated-joint-1220.json)。受理済み候補の再登場0/12。合流後の支払い1件、共同Ready記録なし。363件の回帰と公開合否を区別する。

**12月20日 隔離支払**　[検査記録](../evidence/palw/testnet12-fence-30835-rc1/tb1-isolated-admission-1220.json)。350件合格。4席の登録、支出後DB復元、短履歴の新規同期、VSS再開を確認。支出の再編、二重払いの実証、4世代継続、公開条件の採択は未達。

**12月20日 隔離4台**　[実動証跡](../evidence/palw/testnet12-fence-30835-rc1/tb1-isolated-runtime-1220.json)。4席のローカル署名・費用委任、短い履歴での再起動・DB復元・新規同期・再編、未使用17出力の照合を確認。実支出、長履歴IBD、4世代無人運転、公開署名と独立Fenceは未完了。 隔離DAA 141・Blue 283で4台の実候補（DAA 141・Blue 284）の署名前検査に合格。復旧取引の受理は未成立。

**12月20日 隔離用委任**　[検査記録](tb1-generation-1220.md)。`841b52a4c4` で公開用v3と隔離用v4の分離、合成鍵2署名と再読込を確認。実台帳の委任、費用支払、資料保存と復元、世代受理は未実証。

**12月20日 09:13 JST**　[隔離規則読込](tb1-generation-1220.md) `82f71f332e` は世代規則6件、関連187件、個別計測3件、ノード・CLI型検査、Python関連20件が終了0。実行ファイルと実台帳の統合検査は未実施。

**12月20日 09:00 JST**　[TB1構造採択後の再検査](tb1-generation-1220.md)。`3f9728138d` は運用741件、TB1ドリル73件合格。同じRustソースのremoteライブラリ317件合格・4件除外。5時点の予約を4台照合。初回署名は保留。保管先を分けた無人設定、委任・保管、隔離実台帳4世代、再起動・再編・DB復元・IBD、資産保存・二重支出防止と公開条件採択は未完了。

**12月19日 09:26:10 JST**　[履歴再開時の合流元](testnet12-mad2-first-1217.md#anchor608)を公開4台で照合。選択DAA 32,263で委員未登録・認可0/7。公開署名・再送・配備なし。

**12月19日 09:24:01 JST**　[初回登録の手数料入力](testnet12-mad2-first-1217.md#fees607)を公開4台で前後照合。選択DAA 32,263で委員未登録・認可0/7。公開署名・再送・配備なし。

**12月19日 09:18 JST**　復旧・候補74件と運用側116件成功（一部重複）。現地の幅736の再検査は未成立。[公開範囲と日程の確認](testnet12-palw-sessions-1218.md#status605)。

**12月19日 09:11 JST**　MacでノードとCLIの型検査、Rust抽出7件に合格。Linuxと実際の署名・受理は未検証。[TB1復旧候補の検査](testnet12-palw-sessions-1218.md#recovery602)。

**12月19日 08:58 JST**　読取・登録関連の59件と65件に合格。登録審査と収録は別判定。[公開4台の検査](testnet12-mad2-first-1217.md#review597)と[残りの配備計画](testnet12-palw-sessions-1218.md#rollout598)。

**12月19日 08:51 JST**　MacでCLI型検査と対象19件が成功。保存269ヘッダーと公開候補4台分を照合。改変10件を拒否。Linux未検証・未配備。[EXEC・PANELの検査](testnet12-palw-sessions-1218.md#exec595)と[初回登録の追跡](testnet12-mad2-first-1217.md#audit591)。

**12月19日 08:41 JST**　Macでノード関連34件と締切関連4件、ノード2構成・CLIの型検査に成功。新候補のCLI全回帰、Linux、公開収録は未検証。[次回候補と残りの配備](testnet12-palw-sessions-1218.md#close590)と[初回登録の追跡](testnet12-mad2-first-1217.md#audit588)。

**12月19日 08:28 JST**　MacでEVM付きノード2構成の型検査、Heartbeat関連19件とMAD2回帰468件が成功。Linux未検証・未配備。[登録の追跡とモデル署名前の照合](testnet12-mad2-first-1217.md#prior585)。

**12月19日 08:17 JST**　通常CLIのPANEL公開後に必要な子を最短4個に訂正。関連180件成功。4世代の反復2条件に共通する固定幅なし。[登録の追跡](testnet12-mad2-first-1217.md#audit582)と[配備計画・TB1の試算](testnet12-palw-sessions-1218.md#timing581)。

**12月19日 08:03 JST**　MacのCLI通常525件成功、既定除外2件。台帳照合関連12件成功。実機で4つのエラー時に部分出力なし。[初回登録の追跡](testnet12-mad2-first-1217.md#audit576)と[公開4台での一括検査](testnet12-palw-sessions-1218.md#batch577)。

**12月19日 07:56 JST**　[初回登録の検査](testnet12-mad2-first-1217.md#roots574)に本文と受理rootの再計算を追加。MAD2関連460件成功。4台で過去の合流と先着の2区間を照合。公開での登録実績には含めない。

**12月19日 07:48 JST**　選択DAA 32,225で7モデル×4台の個別CLI検査28件が台帳復元結果と一致。先端変更の初回は除外。[初回登録の追跡](testnet12-mad2-first-1217.md#audit571)と[残りの配備と分割条件](testnet12-palw-sessions-1218.md#rollout571)。

**12月19日 07:37 JST**　[公開4台の照合](testnet12-mad2-first-1217.md#audit563)はDAA 32,222で一致、認可0/7。[MacのCLI](testnet12-palw-sessions-1218.md#materials560)は通常524件、追加2件成功。旧Testnet11試験で入力違いの初回失敗を別記。

**12月19日 07:29 JST**　MAD2回帰458件成功。旧宣言の取り違え6件と入力変更等22件を拒否。Linux版の追加配備なし。[委員登録](testnet12-mad2-first-1217.md#audit561)と[有償Jobのモデル条件](testnet12-palw-sessions-1218.md#materials560)。

**12月19日 07:17 JST**　TB1回帰109件と復旧要求65件成功。合流を含む222区間の反復では両案とも第2世代の候補なし。[公開4台の照合](testnet12-mad2-first-1217.md#audit553)と[残りの配備とTB1検査](testnet12-palw-sessions-1218.md#rollout553)。

**12月19日 07:09 JST**　MAD2の回帰457件成功。実台帳2区間を再現し、資料の改変5例と同一IDでの署名込みハッシュ変更4例を拒否。実際の初回登録は未了。[公開状態と台帳再現](testnet12-mad2-first-1217.md#audit548)と[第2回の条件](testnet12-palw-sessions-1218.md#terms546)。

**12月19日 07:00 JST**　Mac CLI通常実行524件成功、既定除外2件のうちQwenの読込1件も別実行で成功。初回委員の読取検査29件成功。公開網での採掘認可と有償Jobは未実証。[公開4台の照合](testnet12-mad2-first-1217.md#audit539)と[配備計画・有償EXECの条件](testnet12-palw-sessions-1218.md#rollout541)。

**12月19日 06:42 JST**　MacのCLI型検査3構成、抽出した資金検査1件、Pythonの公開前検査30件が成功。CLI全体の試験実行とLinux実機は未了。[初回委員の再照合](testnet12-mad2-first-1217.md#audit533)と[2モデルの検査](testnet12-palw-sessions-1218.md#models531)。

**12月19日 06:29 JST**　MAD2回帰455件成功。隔離でBFTの2分岐と資本配賦6点を照合し、改変10例を拒否。公開の委員登録・Jobは未実証。[公開4台の照合](testnet12-mad2-first-1217.md#audit526)と[配備計画と隔離結果](testnet12-palw-sessions-1218.md#capital527)。

**12月19日 06:15 JST**　合流元を含む履歴検査56件、TB1回帰107件と追加の証跡再現が成功。新日程は4台で未署名検査のみ。実登録・採掘・後継移行は未確認。[初回委員の再照合](testnet12-mad2-first-1217.md#audit522)と[TB1の4世代試算](testnet12-palw-sessions-1218.md#shift519)。

**12月19日 06:05 JST**　Macの型検査2構成と対象24件が成功。Linux未ビルド・未配備。同時生成時の登録成立は未実証。[初回登録](testnet12-mad2-first-1217.md#audit516)と[残りの配備計画・競合検査](testnet12-palw-sessions-1218.md#siblings515)。

**12月19日 05:56 JST**　TB1通常版の投票時点・専用枠を含む回帰が成功。役務の実行、4席登録・3席承認、実際の後継移行と本番用の容量確保は未確認。[初回委員の照合](testnet12-mad2-first-1217.md#audit513)と[TB1の解放時点・収録枠](testnet12-palw-sessions-1218.md#worker512)。

**12月19日 05:45 JST**　隔離票8組の検査、移行中の資本配賦防止を確認。公開票、認可、実配賦は未達。[初回登録の追跡](testnet12-mad2-first-1217.md#audit507)と[定足数・市場移行の検査](testnet12-palw-sessions-1218.md#quorum506)。

**12月19日 05:36 JST**　オフラインの提案と開示、投票期限、保存復元を確認。手数料付き提案の収録、実投票、認可は未達。[4台の照合](testnet12-mad2-first-1217.md#audit505)と[登録後の提案検査](testnet12-palw-sessions-1218.md#opening504)。

**12月19日 05:29 JST**　運用版の回帰452件合格。登録・提案・投票の実収録は未達。[初回登録の照合](testnet12-mad2-first-1217.md#audit501)と[後続の費用検査](testnet12-palw-sessions-1218.md#model503)。

**12月19日 05:24 JST**　公開4台で選択DAA 32,172が一致。TB1運用検査99件合格。未署名案の反復試算で次世代継続0件。実際の役務交代は未検証。[更新計画と4台の履歴](testnet12-palw-sessions-1218.md#handover500)。

**12月19日 05:18 JST**　[旧BASEの4台照合](testnet12-palw-sessions-1218.md#roles498)はヘッダー15件と候補5件が一致。稼働構成0件、追加受領未達。送信前の再確認はMac対象9件合格、Linux実動未検証。[初回登録](testnet12-mad2-first-1217.md#audit499)は認可0/7。

**12月19日 05:08 JST**　[実履歴検査](testnet12-mad2-first-1217.md#pair495)で登録時の担保・署名・復元を確認。公開収録、旧Claim 15件の各2件目の監査受領、決着、BASE市場移行、全モデル認可は未合格。[更新計画](testnet12-palw-sessions-1218.md#plan497)。

**12月19日 04:54 JST**　[04:48の公開4台](testnet12-mad2-first-1217.md#audit492)は選択DAA 32,160で一致。初回委員未登録、採掘認可0/7。[TB1の後継側による世代開始と署名再開](testnet12-palw-sessions-1218.md#incoming494)を第2回の候補に追加。Macの対象14件合格。Linux未ビルド・未配備。

**12月19日 04:40 JST**　[公開4台](testnet12-mad2-first-1217.md#audit490)は選択DAA 32,157で一致。初回委員未登録、採掘認可0/7。RC3発効済み。[残りの更新計画とTB1後継鍵の検査](testnet12-palw-sessions-1218.md#ordinary489)を更新。次のLinux配布版は未ビルド。

**12月19日 04:28 JST**　[初回登録の差分・全件照合](testnet12-mad2-first-1217.md#audit486)は公開4台で選択DAA 32,153まで一致。委員未登録、認可0/7。 [TB1の未署名検査](testnet12-palw-sessions-1218.md#window485)は4台で成立。後継の時刻条件は未解決。既存RC3で観測し、配備・発効・署名・再送なし。

**12月19日 04:20 JST**　[公開4台の履歴](../evidence/palw/testnet12-fence-30835-rc1/tb1-rc3-history-478.json)を04:15に選択DAA 32,148まで照合。RC3発効済み、初回委員未登録、採掘認可0/7。[残り2回を目標に2〜4回の配備を想定](testnet12-palw-sessions-1218.md#rollout354)。[TB1の2世代試算](testnet12-palw-sessions-1218.md#cadence479)で進み方による締切のずれを確認。日程未採択。第2回のLinuxビルドは未開始。

**12月19日 04:08 JST**　[初回登録と先着ブロックの記録](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-474.json)。公開4台で選択DAA 32,146が一致。本文53件と受理ID 64件に元の取引はなく、委員未登録、採掘認可0/7。 [空のHeartbeat採掘中の新着監視](testnet12-mad2-first-1217.md#late475)は修正済み・未配備。元の親のままの初回登録は未解決。

**12月19日 04:05 JST**　[公開4台の履歴](../evidence/palw/testnet12-fence-30835-rc1/tb1-rc3-history-471.json)は03:59に選択DAA 32,143まで一致。委員未登録、認可0/7。[1.7Bの通常有償Jobの容量検査](../evidence/palw/testnet12-fence-30835-rc1/smol-ordinary-limits-473.json)で入力1〜415トークンのうち1のみ下限検査を通過。CLIの事前検査修正725b03a223は未配備。

**12月19日 03:50 JST**　[RC3の4台・7モデル照合](../evidence/palw/testnet12-fence-30835-rc1/mad2-models-470.json)。選択DAA 32,140で初回委員未登録、採掘認可0/7。 RC3改変19件拒否、旧版の拒否15件を含む再現確認、MAD2関連447件合格。署名・送信・配備なし。

**12月19日 03:46 JST**　[初回登録の4台照合と送信記録の検査](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-468.json)。選択DAA 32,139、委員未登録、認可0/7。本文38件・受理ID 43件で元の登録・同意取引の一致0件。手数料入力2件を確認。送信直前の再検査 a7371258e9 は未配備。 初回登録・子の送信記録11件合格。Mac型検査は検査用依存を再利用。Linux統合検査待ち。

**12月19日 03:36 JST**　公開4台でTB1の未署名検査が一致。[新しい日程](../evidence/palw/testnet12-fence-30835-rc1/tb1-native-preview-459.json)はDAA 32,134、[短い日程](../evidence/palw/testnet12-fence-30835-rc1/tb1-native-preview-462.json)は32,135。初回委員未登録、認可0/7、追跡残高一致。署名・送信・採択なし。最初の指定Blueへの到達は実履歴で19/20、13/14起点。全18位置と世代交代を確認するには発効後の履歴が不足。TB1回帰90件成功。

**12月19日 03:29 JST**　[RC3の履歴再生と再照合](../evidence/palw/testnet12-fence-30835-rc1/tb1-rc3-trace-456.json)。公開4台は選択DAA 32,133、Blue 131,043、追跡残高一致。初回委員未登録、採掘認可0/7。[次の統合配備計画](testnet12-palw-sessions-1218.md#rollout354)に初回登録の競合とTB1日程の検査を追加。4台での未署名プレビューは未成立。既存3案は実履歴の448起点で全位置の一致0件。Python回帰85件成功。

**12月19日 03:19 JST**　[4台の初回登録・分岐・手数料照合](../evidence/palw/testnet12-fence-30835-rc1/mad2-frontier-448.json)。RC3の選択DAA 32,129、委員未登録、認可0/7。 Python 45件、MacのRustモジュール8件成功。Linux統合回帰と配備は未実施。

**12月19日 03:07 JST**　[4台の初回登録照合](../evidence/palw/testnet12-fence-30835-rc1/mad2-dispatch-438.json)。RC3、選択DAA 32,124で委員未登録、採掘認可0/7。担保所有者4件の同意を確認。登録・同意取引をIBMに一度配置した後、別ノードが先に子を生成。両入力は未使用。再署名・再配置・再送なし。 [読取検査](../../scripts/ops/test_testnet12_enrollment_audit.py)と既存の配置・受理検査の計36件成功。公開登録は未合格。

[12月18日 23:40 JST　旧監査の役務照合](testnet12-palw-sessions-1218.md#roles370)　[3台の観測](../evidence/palw/testnet12-fence-30835-rc1/audit-roles-370.json)で追加候補5件、該当役務の稼働0件。

[12月18日 23:37 JST　旧BASEの再実行](testnet12-palw-sessions-1218.md#base369)　[Macの結果](../evidence/palw/testnet12-fence-30835-rc1/base-replay-369.json)で15件とも3種類のrootが一致。追加監査の公開受領は未確認。

[12月18日 23:34 JST　即時受賞の時計と旧BASE監査](testnet12-palw-sessions-1218.md#award368)　[即時受賞の時計](testnet12-mad2-first-1217.md#award368)を確認。CLI単独試験成功、配布版未反映。

[12月18日 23:17 JST　旧Panel報酬と担保](testnet12-palw-sessions-1218.md#income367)　[旧報酬の再検査](testnet12-mad2-first-1217.md#income367)で予約48件一致、改変19件を拒否。

[12月18日 23:04 JST　1.7Bの配賦と担保](testnet12-palw-sessions-1218.md#owner366)　[配賦・出金保留の検査](testnet12-mad2-first-1217.md#owner366)を追加。Mac回帰393件成功。

[12月18日 22:57 JST　Linux配布記録の検査](testnet12-palw-sessions-1218.md#receipt365)　[途中計測と試験](../evidence/palw/testnet12-fence-30835-rc1/linux-receipt-365.json)で運用側386件成功。実際の配布物は未確認。

[12月18日 22:50 JST　MAD2の署名前検査](testnet12-palw-sessions-1218.md#room364)　[実測](../evidence/palw/testnet12-fence-30835-rc1/mad2-heartbeat-room-364.json)でMac回帰384件と履歴1,554本文を照合。公開での収録は未確認。

[12月18日 22:41 JST　TB1初回復旧の取引競合](testnet12-palw-sessions-1218.md#exclusive363)　[次候補の回帰追加](../evidence/palw/testnet12-fence-30835-rc1/exclusive-scope-363.json)を記録。332件は予定。進行中の候補は327件。

[12月18日 22:28 JST　TB1の未署名復旧案](testnet12-palw-sessions-1218.md#preview362)　[2案のRPC結果](../evidence/palw/testnet12-fence-30835-rc1/tb1-native-preview-362.json)を照合。TB1回帰139件合格。署名や発効の判定は未了。

[12月18日 22:17 JST　TB1の後継準備と有償承認の時間](testnet12-palw-sessions-1218.md#successor361)　[実測と仮定の区別](../evidence/palw/testnet12-fence-30835-rc1/tb1-successor-trace-361.json)を確認。MacのTB1回帰67件合格。

[12月18日 22:10 JST　提案・投票の接続準備と変更出力](testnet12-palw-sessions-1218.md#channels360)　提案と投票の事前接続、変更出力の限定照合を含むMac回帰372件合格。

[12月18日 22:02 JST　モデル提案・投票の応答消失時の照合](testnet12-palw-sessions-1218.md#resolve359)　[受け渡し後の照合](testnet12-mad2-first-1217.md#resolve359)を含むMac回帰364件合格。

[12月18日 21:56 JST　初回提案と署名依頼の保全](testnet12-palw-sessions-1218.md#terms358)　[手数料の署名依頼と原本](testnet12-mad2-first-1217.md#terms358)の検査を含むMac回帰360件合格。

[12月18日 21:48 JST　モデル操作に向けた登録履歴の再確認](testnet12-palw-sessions-1218.md#receipts357)　[登録後の照合手順](testnet12-mad2-first-1217.md#receipts357)を追加し、Mac回帰353件に合格。

[12月18日 21:42 JST　初回登録前の照会](testnet12-palw-sessions-1218.md#inputs356)　[手数料の照合手順](testnet12-mad2-first-1217.md#inputs356)を追加。Mac関連348件合格。

[12月18日 21:35 JST　初回登録の接続準備](testnet12-palw-sessions-1218.md#once355)　[接続手順](testnet12-mad2-first-1217.md#once355)の模擬試験を含むMac回帰341件成功。公開実機の合格判定は保留。

[12月18日 21:28 JST　VPSビルドと4台配備の見通し](testnet12-palw-sessions-1218.md#rollout354)　[実機検査](testnet12-mad2-first-1217.md#service354)を含む予行は3台、9回で59.615秒。Mac関連334件成功。

[12月18日 21:18 JST　初回登録前の照合](testnet12-palw-sessions-1218.md#recheck353)　[切替中断時の処理](../../scripts/ops/test_testnet12_mad2_install.py)を修正し、Macの関連327件成功。

[12月18日 21:11 JST　停止中の設定反映](testnet12-palw-sessions-1218.md#install352)　[設定反映の回帰](../../scripts/ops/test_testnet12_mad2_install.py)を含む321件成功。実際の設定反映と起動は未了。

[12月18日 21:07 JST　停止保存後の検査](testnet12-palw-sessions-1218.md#stopped351)　[停止後の検査](../../scripts/ops/test_testnet12_mad2_stopped.py)を含む313件成功。旧保存DB2台で予行。今回の停止後の実測は未了。

[12月18日 20:53 JST　切替記録の復元](testnet12-palw-sessions-1218.md#capture350)　[模擬4台の切替記録](../../scripts/ops/test_testnet12_mad2_cutover.py)を含む305件が成功。別途、強制終了2件と復元3件を検査。

[12月18日　切替直前の資産確認](testnet12-palw-sessions-1218.md#funds349)　[読取処理](../../scripts/ops/test_testnet12_mad2_window.py)を含むMAD2関連296件が成功。

[12月18日 20:37 JST　起動検査の短縮](testnet12-palw-sessions-1218.md#native348)　[変更箇所の回帰](../../scripts/ops/test_testnet12_mad2_native_fleet.py)を含む288件成功。実4台・統合版の検査は未了。

[12月18日　初回設定のVPS検査](testnet12-palw-sessions-1218.md#native347)　MacのMAD2関連287件、周辺136件が成功。実4台の新旧比較は未了。

[12月18日 20:20 JST　初回発効候補の観測](testnet12-palw-sessions-1218.md#window346)　Mac回帰355件、共通観測64件成功。停止機を含めた4台照合と最終切替は未実施。

[12月18日 20:11 JST　監視設定と7モデルの照合](testnet12-palw-sessions-1218.md#watch345)　Mac回帰349件、対象15件。通常版3台の一致と1台の停止を確認。統合版の4台照合は未実施。

[12月18日 20:05 JST　CLI検査前後の資産照合](testnet12-palw-sessions-1218.md#balances344)　Mac回帰340件中、対象33件。3台の報酬出力4件と準備金4件が一致し、4台での配布判定は不合格。

[12月18日 19:58 JST　通常版の4台照合と配布の予行](testnet12-palw-sessions-1218.md#artifacts343)　Mac回帰329件合格。通常版の4台照合・上書き拒否を確認。[統合版の比較](testnet12-mad2-first-1217.md#transport342)は4台復帰後。

[12月18日 19:50 JST　4席の呼び出しと投票手順](testnet12-palw-sessions-1218.md#transport342)　モデル処理はMac313件合格、呼び出しの追加試験7件合格。通常版3台の結果一致と1台の停止を実機確認。統合版との比較は未実施。

[12月18日 19:39 JST　初回登録と提案の手数料照合](testnet12-palw-sessions-1218.md#index340)　Mac306件合格。3台の索引と仮想UTXOの一致を確認。統合版での初回登録とBFT投票は未検証。

[12月18日 19:29 JST　4席の同意と初回登録依頼](testnet12-palw-sessions-1218.md#enroll338)　Mac回帰300件合格。所有者3台に4件を割り当て、審査4席が揃うまで署名せず、予約後に起動世代が変われば収録を依頼しない。公開受理は未確認。

[12月18日 19:24 JST　初回署名後の復旧](testnet12-palw-sessions-1218.md#resume337)　Mac回帰295件合格。隔離署名記録の再開は各2回成功。4台で検査コード読込、稼働3台で手数料入力一致。統合版実機試験は未実施。

[12月18日 19:14 JST　初回手数料検査と通常版CLI](testnet12-palw-sessions-1218.md#fees336)　Mac回帰283件とCLI比較の模擬6件が合格。通常版実機3台で読み取り検査。Linux統合版の実物との比較は未実施。

[12月18日 19:04 JST　Linux回帰と初回登録の事前検査](testnet12-palw-sessions-1218.md#inbox335)　Linux327件合格。運用側のMac回帰277件と親交代1件が合格。実バイナリ・復帰・実機切替は未確認。

[12月18日 18:56 JST　初回登録前の切替・復旧準備](testnet12-palw-sessions-1218.md#cutover334)　Mac関連272件合格。起動設定・退避容量を4台で確認。実際の停止保存・切替・発効は未実施。

[12月18日 18:50 JST　初回配賦の受理確認](testnet12-palw-sessions-1218.md#receipt333)　Mac回帰250件合格。既存の紐付け取引に対する改変10件を拒否。Linuxリモート採掘32件はコンパイル中。

[12月18日 18:38 JST　Linux回帰](testnet12-palw-sessions-1218.md#coverage332)　基本101件、Wallet 72件、統合追加122件に合格。6群の試験名・件数・ログSHA256を再照合。P2Pは65ページ復元。 [試験結果](../evidence/palw/testnet12-fence-30835-rc1/linux-coverage-332.json)

[12月18日 18:35 JST　初回配賦の記録と復旧](testnet12-palw-sessions-1218.md#assignment331)　Mac回帰235件成功。Linuxの合意処理42件成功。P2P転送試験中。配賦の公開実証は未完了。

[12月18日 18:21 JST　1.7Bの登録者担保と配賦](testnet12-palw-sessions-1218.md#producer329)　MacのMAD2関連225件と採掘候補関連10件に合格。統合版での4台照合と実効化は未検査。

**12月18日 18:08 JST**　[登録後の提案・集約票の受け渡し](testnet12-palw-sessions-1218.md#model328)。Mac回帰221件成功。IBMでの隔離切替2段階成功。Linux回帰用ビルド中、公開用入力は未配置。

**12月18日 17:58 JST**　[初回登録の受け渡しと復旧](testnet12-palw-sessions-1218.md#dispatch327)。Mac回帰213件成功。IBMの一時領域で上書き・再配置を拒否。Linux回帰用ビルド中。4台での実登録は未実証。

**12月18日 17:46 JST**　[初回委員の任期と決定後の4台照合](testnet12-palw-sessions-1218.md#decision326)。Mac回帰202件成功、隔離票全4通り一致・変更24例を拒否。Linux回帰用ビルド中。実際の4台での受理は未実証。

**12月18日 17:36 JST**　[1.7Bの提案・開示・集約票の費用と紐付け受理の確認](testnet12-palw-sessions-1218.md#fees325)。Mac回帰195件、IBMで隔離入力の正常1件・拒否2件を確認。統合版での実費と署名・受理は未確認。

**12月18日 17:21 JST**　[4台に1.7Bの投票資料を配置、隔離鍵の3席全4通りを検証](testnet12-palw-sessions-1218.md#ballots324)。Linux型検査成功、回帰用ビルド中。公開稼働3台で選択DAA 31,913一致。MAD2未登録、投票0件、採掘認可0/7。

**12月18日 17:09 JST**　[初回登録の署名保存と手数料予約](testnet12-palw-sessions-1218.md#fees323)。監視4台、稼働ノード3台で選択DAA 31,909一致。委員未登録、認可0/7。運用側8d2e3b224cは隔離検査済み、公開署名と送信は未実施。

**12月18日 16:52 JST**　[4台の初回切替予行とLinux統合版の開始](testnet12-palw-sessions-1218.md#build322)。seat5停止中。稼働3台の選択DAA 31,902、MAD2未登録、認可0/7。実署名・配備・投票は未了。別DBのRC2で初期同期中の停止時に異常終了。

**12月18日 16:34 JST**　[VPS 4席の監視と1.7Bの紐付けを確認](testnet12-palw-sessions-1218.md#seats321)。手数料469,687 sompi。公開4台の選択DAA 31,895、委員未登録、採掘認可0/7。次は初回発効と4所有者同意の同時収録を準備。

**12月18日 16:03 JST**　[参加用Linux RC2を公開](testnet12-palw-sessions-1218.md#main320)。main 8924d9f1a2、配布元 26398fcac8。7件の取得・照合と2台への接続を確認。初期同期は検証中。公開4台は7ad4e4638、DAA 31,883一致、採掘認可0/7。

**12月18日 15:48 JST**　[MAD2の実親と候補の照合](testnet12-palw-sessions-1218.md#cross319)。検査用バイナリを公開4台に配置、通常版の設定と過去の親による試験設定を確認。稼働版は変更なし。DAA 31,879、委員未登録・採掘認可0/7。

**12月18日 15:37 JST**　[4席・135Mと手数料の期限](testnet12-palw-sessions-1218.md#fee318)。選択DAA 31,874で4台一致。135Mの24候補とも認可待ち。TB1の手数料検査を修正、未配備。

**12月18日 15:28 JST**　[公開Testnet12の作業は全工程で継続承認済み](testnet12-palw-sessions-1218.md#grant318)。4台で選択DAA 31,871、MAD2未登録、採掘認可0/7。担保所有者の同意と合意上の受付条件は維持する。

**12月18日 15:17 JST**　[TB1の受付量と後継開始](testnet12-palw-sessions-1218.md#room317)。4台の本文1,954件一致。運用62件・ドリル66件成功。公開台帳の取引を含む側枝の先送りは禁止のまま。

**12月18日 14:57 JST**　[TB1の位置・容量と4台同時照会](testnet12-palw-sessions-1218.md#paired316)。4台で961ヘッダー、3台で通常版983本文が一致。TB1関連57件、外部採掘候補の照会5件成功。候補の公開実証は未実施。

**12月18日 14:45 JST**　[公開4台復帰と135Mの照合](testnet12-palw-sessions-1218.md#pruning315)。Linux 26398fcac8の3成果物を検証し保存。028f065004のMac対象22件成功。統合325件は未実行。

**12月18日 14:22 JST**　[TB1再合流とHeartbeatの選択確認](testnet12-palw-sessions-1218.md#merge312)。単体3件、合意処理8件、関連回帰9件、Python 41件。合意処理はMacの対象試験。統合314件は予定で、Linuxの同一候補による確認、DB互換と資産保護の総合判定は未実施。

**12月18日 13:42 JST**　[TB1のBlue通過と有償受付](testnet12-palw-sessions-1218.md#cuts311)。Mac型検査、判断関数3件、Python 59件、改変拒否4件を確認。統合予定306件は未実行。仮想状態処理全体での再合流と4台実動は未検証。

**12月18日 13:18 JST**　[外部採掘の復旧とTB1の必要位置](testnet12-palw-sessions-1218.md#restart310)。Mac差分検査327件成功、4件未実行。運用18件、TB1関連27件成功。統合予定303件の一括実行は未完了。

**12月18日 13:01 JST**　[外部採掘の認可と再送](testnet12-palw-sessions-1218.md#quorum309)。Mac差分検査319件、運用検査18件成功。4件は未実行。統合版の検査予定は基本173件＋追加122件。

**12月18日 12:41 JST**　[TB1の後継世代と容量](testnet12-palw-sessions-1218.md#rolling308)。初回・後継の予約見積もりと履歴を検査。回帰84件成功、変更入力9件を拒否。実I/Oと公開実証は未確認。

**12月18日 12:29 JST**　[TB1の候補BlueとROLE交代](testnet12-palw-sessions-1218.md#role307)。履歴548通りで時刻判定が一致。統合版では基本173件に重複のない107件を追加し、計280件を予定。

**12月18日 12:13 JST**　[TB1の必須位置とBASE合流](testnet12-palw-sessions-1218.md#cuts306)。MacのCLI回帰60件成功。統合検査はremote 9件を含む計274件を予定。合流・受信10件、ログ照合13件、抽出したRust検査9件成功。

**12月18日 12:00 JST**　[TB1日程と有償Jobの復旧](testnet12-palw-sessions-1218.md#resume306)。追加35件を含む273件は検査予定。Mac抽出18件、TB1関連89件、検査ログ照合12件成功。統合版の成績と分ける。

**12月18日 11:43 JST**　[未配備の統合候補](testnet12-palw-sessions-1218.md#candidate305)。0b6b8eaadaのMac型検査と抽出Rust試験4件が成功。期限判定の比較25,200件で差異0。Linux統合回帰・DB互換・資産保護・4台実証は未確認。

**12月18日 11:28 JST 方針更新**　[依存関係と達成条件](testnet12-palw-sessions-1218.md#dependencies)で管理する。以下の固定回数は旧計画の記録。単独でP0のTB1・MAD2・全7モデルの認可とP1の有償経路を先行調査し、修正を集約する。進行中のLinux成果物を再利用し、次の配布版は統合候補の確定後に一括作成する。MAD2限定初回の発効点は独立。

**12月18日 11:26 JST**　[第2・3・6回の有償Final期限](testnet12-palw-sessions-1218.md#clock304)。公開設定の16 DAAと親状態の観測を初回・交代検査に反映。試験日程は3地点で容量確認、公開履歴ではBlue欠落で0/274。関連84件成功。3台でDAA 31,780、認可0/7。4台の再検査は復帰待ち。公開変更なし。

**12月18日 11:15 JST**　[第2・3・6回の送信経路](testnet12-palw-sessions-1218.md#routes303)。通常版の更新確認後に合流したBASE 277件は稼働3台で採掘認可不足により仕事を拒否。267件がBlueに加算。生成元は未特定。関連回帰79件成功。ビルド先を除く3台で選択DAA 31,776一致。公開変更なし。

**12月18日 11:05 JST**　[第2・3・6回のBlue合流](testnet12-palw-sessions-1218.md#blue302)。過去817件の加算のうち811件はBASE側枝。停止後の観測でも106件。生成元の切り分けと隔離再現を続ける。公開3台は先端差の後31,772で再一致。ビルド対象VPSのみノード停止、復帰処理を確認。全Linuxビルドの資源配分をAGENTS.mdに明記。

**12月18日 10:56 JST**　[第2・3・6回のTB1復旧検査](testnet12-palw-sessions-1218.md#shared301)。公開3台でDAA 31,769、委員未登録、採掘認可0/7。4席の共用担保は仮予約可能。容量検査を通った仮日程は過去434開始位置の全件で必須のBlueが欠ける。Linuxビルド・4台復帰と並行し、選択履歴と生成条件を検査する。回帰67件成功、公開変更なし。

**12月18日 10:40 JST**　[第3・6回の135MとTB1](testnet12-palw-sessions-1218.md#paid300)。公開3台の2地点で採掘候補24件とも認可待ち。台帳複製上の1 MISAKAの報酬枠は委員候補を除く19/20件で確保可能。登録者の初回配賦には有効YESと市場を確認する。31,762の3台でTB1初回復旧なし、手数料候補5件未使用。4台復帰後にTB1とMAD2の共用担保を照合。QF1は既設Fenceにより有効、今回の変更なし。

**12月18日 10:23 JST**　[第3・5回の7件照合](testnet12-palw-sessions-1218.md#models299)。稼働3台で選択DAA 31,756が一致。委員未登録、採掘認可0/7。初回候補135Mの登録者担保は採掘下限未満。別の適格な採掘者、G14、資本と権限を照合する。旧Qwen 2Kの同一ID認可と休眠1.7Bの復帰は未確立。MacのCLI47件成功。Linuxの配布版と4台復帰を待って再確認する。今回の修正は未配備。

**12月18日 10:09 JST**　[第3回の署名復旧](testnet12-palw-sessions-1218.md#cli298)。b342f8b985のMacノード回帰26件成功。0c3e53928bの所有者同意と手数料署名は単体14件、別プロセス15試行で復旧条件を確認。CLI結合回帰は実行中。修正は未配備。

**12月18日 09:55 JST**　[第3回の初回委員登録の再送防止](testnet12-palw-sessions-1218.md#submit297)。b342f8b985の単体5件とdb309404b2の関連145件成功。Macノード結合回帰は再ビルド中。次候補、未配備。公開3台で側枝の取引が選択子で受理された過去の実例を確認。09:52に公開3台の選択DAA 31,744が一致、委員未登録、採掘認可0/7。

**12月18日 09:32 JST**　[公開履歴と初回境界の再生](testnet12-palw-sessions-1218.md#replay296)。3台の保存状態で通常版3遷移を再現。仮の境界追加後に子ヘッダーを再計算し、状態復元・差分の巻戻しと再適用に成功。実発効・実DB再編は未検証。公開3台は31,737、認可0/7。

**12月18日 09:17 JST**　[4席の所有者と拘束の照合](testnet12-palw-sessions-1218.md#consent295)。公開3台の担保4件と初期設定の所有者・運営者の組が一致。登録後の4台検査に署名と拘束の独立照合を追加。隔離試験を含む141件成功。公開同意・発効・実拘束なし。

**12月18日 09:09 JST**　[第3回の手数料とMass](testnet12-palw-sessions-1218.md#quote294)。31,727・31,728の3台で登録と同意の手数料合計1,211,324 sompiを試算。2件単独ではMass上限内、関連130件成功。4台復帰後の再検査を監視中。公開署名・支出・委員登録なし。採掘認可0/7。

**12月18日 08:56 JST**　[第3回の事前確認と第5回の受理判定](testnet12-palw-sessions-1218.md#receipt292)。31,723で公開3台一致、委員未登録、採掘認可0/7。登録と担保同意の同時収録、直後の受理と4席の照合を追加。模擬試験を含む116件成功。第2回のLinux配布版作成中。4台復帰・公開登録・発効は未完。

**12月18日 08:46 JST**　[第2回のLinux検査](testnet12-palw-sessions-1218.md#linux291)。26398fcac8で101件とWallet 72件成功、検査側105件成功。08:45配布版作成開始。公開3台31,719一致、seat5復帰・候補配備・MAD2発効は未完。

**12月18日 08:34 JST**　[公開3台の登録経路と135M実行](testnet12-palw-sessions-1218.md#r291)。初期3件、別途BFT採択が必要な4件を照合。135Mの登録IDでローカル推論・再実行一致。委員未登録、公開採掘認可0/7。第2回のLinux回帰用ビルドと第3回の準備を継続。

**12月18日 08:17 JST**　[公開PALWの12回計画](testnet12-palw-sessions-1218.md)。第1回完了。Mac 310件成功、4件除外。31,706で採掘認可0/7。第2回のLinux回帰用ビルド中。有償1モデルの決済・無人後継は第8回、全体は第12回を目標。

**12月18日 08:05 JST**　[公開採掘の認可とリモート採掘の修正](testnet12-public-cycles-1217.md#remote289)。公開3台で31,704一致。MAD2未登録、採掘認可0/7。リモート修正未配備。TB1の試験値修正後の再検査中。

**12月18日 07:49 JST**　[BASE候補の親状態と署名](testnet12-public-cycles-1217.md#authority288)。公開3台で17件すべて採用履歴と親状態一致。署名有効、MAD2未登録。作成元は未特定。

**12月18日 07:42 JST**　[公開3台の実履歴とBASE拒否](testnet12-public-cycles-1217.md#history287)。選択20件・合流元16件と報酬5出力一致。BASEの17候補は採掘認可不足。作成元未特定。Linux回帰用ビルド中。

**12月18日 07:34 JST**　[Linux型検査と試験件数の照合](testnet12-public-cycles-1217.md#types286)。26398fcac8の9パッケージ型検査成功。稼働3台は9回一致。seat5は回帰用ビルド中、未配備。

**12月18日 07:07 JST**　[Linux統合候補の開始と履歴復元](testnet12-public-cycles-1217.md#linux286)。26398fcac8でseat5を計画停止し型検査開始。残る3台は31,684で一致。Chromeの移行と復元は合成記録で確認。未配備。

**12月18日 07:02 JST**　[履歴保存と公開4台の照合](testnet12-public-cycles-1217.md#storage285)。通常版7ad4e4638は配備済み。DAA 31,682で4台の読取一致。MAD2未登録・認可0/7。Wallet 26398fcac8はMac 72件、WASM 13工程、Node保存とChromeの履歴移行成功。実口座移行・次候補配備は未実施。

**12月18日 06:15 JST**　[公開4台復帰、Linux回帰とWallet実測](testnet12-public-cycles-1217.md#recovery283)。7ad4e4638で4台一致。Linux 59e2243f3eは追加分込み101件、Wallet 58496a119bはMac 70件・WASM 13工程成功。4台で報酬5件がWalletの選択対象。次回統合候補は未配備、公開支出とMAD2は未実施。

**12月18日 05:41 JST**　[Walletの成熟度と履歴走査](testnet12-public-cycles-1217.md#wallet282)。361570f0b9のSDK3種類で表示修正確認。公開2,005件の走査は時間超過。履歴の時刻取得を128件単位にまとめ、件数不整合、通知、残高、再接続と実機走査を再検査する。

**12月18日 05:15 JST**　[公開手数料の配分と保存額](testnet12-public-cycles-1217.md#pool280)。6取引の報酬出力5件と品質プールの計算が一致。3台観測、中継保存DB、Mac回帰5件。4台復帰後の再照合待ち。

**12月18日 05:11 JST**　[公開6取引と確定3期間の照合](testnet12-public-cycles-1217.md#accrual279)。稼働3台の受理履歴一致。中継保存DBでは対象検証者0、判定時の出力0と整合。個別決済と4台復帰後の照合は未完。

**12月18日 05:01 JST**　[資産保護・市場同期・廃止時の復元](testnet12-public-cycles-1217.md#assets278)。59e2243f3eのMac対象10件、市場とモデル廃止の隔離検査成功。公開支出・全資産の実証は未完。Linux回帰用ビルド中、未配備。

**12月18日 04:56 JST**　[Linux型検査と公開3台の実測](testnet12-public-cycles-1217.md#linux276)。候補59e2243f3eは8パッケージ型検査成功、回帰用ビルド中、未配備。seat5計画停止。残り3台は連続17先端と履歴一致、全件Heartbeat。4台復帰と通常採掘は未確認。

**12月18日 04:22 JST**　[中継で一時的に容量が不足した場合の再試行](testnet12-public-cycles-1217.md#pressure274)。59e2243f3e はMac回帰32件とLinux入力検査・停止復帰の模擬7件成功。Linux本体と公開負荷での復旧は未確認、未配備。

**12月18日 03:52 JST**　[中継の実履歴66,584件と再読込をMacで確認](testnet12-public-cycles-1217.md#replay273)。47f5a1bea9 は中継と同じ論理上限で成功、回帰41件成功。Linux・他処理と同時の復元・公開実機の履歴整理は未確認、未配備。

**12月18日 03:04 JST**　[中継の実履歴で先端から60,839件を復元後、DAA 18,400で容量不足](testnet12-public-cycles-1217.md#replay271)。96b0b3f67cは未配備、T12-PRUNE-268は未解決。MAD2の候補4席と手数料候補3件を同じ選択点で再確認。

**12月18日 02:33 JST**　[通常版4台の観測と次候補の回帰](testnet12-public-cycles-1217.md#prune-268)。公開7ad4e4638は4台同期。履歴整理の修正96b0b3f67cはMac対象30件成功、Linux・実履歴未検証、未配備。MAD2の所有者確認待ち。

**12月18日 01:40 JST**　[通常版7ad4e4638を4台に配備、31,560通過と更新後31,564一致](testnet12-public-cycles-1217.md#ordinary-31560)。中継設定ID修正済み。中継の履歴整理延期、MAD2未登録・認可0/7、実取引と全6有償モデルの公開検証が残る。

**12月17日 23:55 JST**　[公開Testnet12の全機能検証と段階更新](testnet12-public-cycles-1217.md)へ移行。通常版の切替を第1回として、検証済み修正を統合し、各Fenceで資産保護・二重支払い防止・合意安全性・DB互換性を確認する。長期実測と全6有償モデルの実証は並行追跡し、最終完了条件に含める。

**12月17日 23:02 JST**　[停止DBの互換・再起動・復帰4件が成功](testnet12-sessions-1216.md#t12-1217-265)。通常版の選択DAA 31,560通過と切替直前の実機保存は未確認。

**12月17日 22:58 JST**　[Linux通常版プレリリース](https://github.com/MISAKA-BTC/LLM-chain/releases/tag/testnet12-ordinary-31560-rc1)を公開。[ビルドと4台再同期の記録](testnet12-sessions-1216.md#t12-1217-264)。通常更新の目標31,560は未到達。配備とMAD2発効は未実施。

**12月17日 21:03 JST　通常版4台の条件付き配備承認**　[対象・条件・旧版の起動先照合](testnet12-sessions-1216.md#t12-1217-258)。31,560通過、Linux候補・短時間検査・復元準備の合格待ち。未配備。MAD2発効・公開署名・支出は未承認。

<a id="t12-quick-1217"></a>
## 公開Testnet12の確認範囲（2026-12-25 改訂）

最終工程は[正規G14の完全再実行と有償Final](testnet12-final-sessions.md#first-public-final)。下段の過去の必須表は以前の計画と実測を保持する。PQ除外は継続。未実施を合格と数えない。[実行記録](testnet12-sessions-1216.md#t12-1217-256)。

| 段階 | 公開までに残す確認 |
|---|---|
| 配備準備 | Linux通常版の生成、ソースと実行物のSHA256、必要な短時間回帰、CLI・Wallet・RPC・WASMの互換。旧DBに対する開閉・再起動と復元、資産と選択点の照合。既存の合格結果は影響範囲を確認して使用 |
| 通常更新 | 公開操作の承認、4台の直前保存と復元余力、選択DAA＋100の実通過、同一実行物と設定の照合。旧契約・予約・期限を保全して同期、状態root・UTXO・会計・RPCを比較 |
| MAD2と公開確認 | 独立した境界と実親の確認、同意・承認、正規の初回登録発効、対象モデルの採掘認可。更新後に4台の同一選択枝、進行、合意・基本動作を確認 |
| P0完了・公開 | 有償Claimに対する正規選出席の完全再実行・G14承認と、公開4台での同一Final成立 |

**公開後に実測する項目**　全7モデルへの展開、TX-09の生成・POSITION購入と売却の各最大10秒、実出金、二重払い・競合支出・再編・枯渇復帰、複数モデルのCourt・GC2同時負荷。初回Final後の連続2 Claim・自然受賞・拘束・成熟・決済・無人後継の一貫実証。長履歴の再同期、長時間回帰、負荷・長期運転。既に走っている検査は結果を記録する。短時間の重複支出拒否・保護確認は維持する。資産消失や不整合など、判明した障害を放置して公開しない。

**12月17日 20:02 JST　公開保留**　[TX-09の出金保護と選択履歴の照合を修正](testnet12-sessions-1216.md#t12-1217-255)。Mac・Linuxの合成回帰は各32件成功。実支払い・同時負荷は未測定。

**12月17日 19:03 JST　公開保留**　[MacのT-N1支払権とFinalの検査が成功](testnet12-sessions-1216.md#t12-1217-253)。通常設定での支払い試験とLinux releaseを継続中。

**12月17日 18:29 JST　公開保留**　[Mac候補CLIで旧4台からDAA 31,400の親状態を復元](testnet12-sessions-1216.md#t12-1217-252)。保存済みの671,889 Bと一致。誤ったrootでファイル生成を拒否。Linuxの実行物は未確認。

**12月17日 18:20 JST　公開保留**　[旧公開4台で過去の親状態を再取得、選択DAA 31,401で報酬会計を再照合](testnet12-sessions-1216.md#t12-1217-251)。Mac・Linux各16件成功。更新後の照合は未実施。

**12月17日 18:10 JST　公開保留**　[Linux合意ライブラリ生成とMac起動前の容量確認](testnet12-sessions-1216.md#t12-1217-250)。通常release継続中。隔離35の模擬5件成功、実会期は回帰待ち。

**12月17日 18:07 JST　公開保留**　[隔離会期の32.18 GB開始条件を撤廃](testnet12-sessions-1216.md#t12-1217-249)。空き29.66 GBで事前容量検査成功。予測不足による整理を停止。回帰合格待ち。

**12月17日 17:53 JST　公開保留**　[Macの共有領域と隔離35の開始余力](testnet12-sessions-1216.md#t12-1217-248)。当初の候補だけでは約2.15 GB不足見込み。追加候補110件の参照検査完了。回帰中、未削除。

**12月17日 17:36 JST　公開保留**　[現行設定と合成FirstEnrollmentのCLI照合](testnet12-sessions-1216.md#t12-1217-247)。Mac 26件成功。Linuxは入力照合済み、通常release待ち。オフラインの旧期限表示から登録可否を判定しない。

**12月17日 17:31 JST　公開保留**　[Mac候補CLIと旧公開4台のMAD2読取検査](testnet12-sessions-1216.md#t12-1217-246)。誤設定と古い選択点の拒否24件、関連回帰60件成功。Linux実行物・登録成立は未確認。

**12月17日 17:23 JST　公開保留**　[Mac回帰の終了見込みと隔離開始条件](testnet12-sessions-1216.md#t12-1217-245)。Linuxは型検査合格、配布用ビルド中。公開までの作業枠は今回を含め最短3回、30〜60時間。

**12月17日 17:07 JST　公開保留**　[復旧用のDBと台帳を同一停止時点に固定](testnet12-sessions-1216.md#t12-1217-244)。模擬回帰はMac・Linux各24件成功。実機の復元と再起動は未検証。

**12月17日 17:03 JST　公開保留**　[4台の容量と停止時の復旧用保存](testnet12-sessions-1216.md#t12-1217-243)。全台で稼働中の保存を拒否。Mac・Linux模擬各19件成功。実際の停止、保存、復元、更新は未実施。

**12月17日 16:56 JST　公開保留**　[Linux修正版8パッケージの型検査成功](testnet12-sessions-1216.md#t12-1217-241)。43分01秒、終了0。通常releaseを開始。修正版のLinux回帰・実履歴復旧は未完了。

**12月17日 16:48 JST　公開保留**　[MAD2切替後の稼働確認](testnet12-sessions-1216.md#t12-1217-240)。模擬回帰はMac・Linux各38件成功。配備・発効・実登録は未実施。

**12月17日 16:39 JST　公開保留**　[Walletと4台の同時照合](testnet12-sessions-1216.md#t12-1217-238)。旧版の選択DAA 31,364で16接続成功。候補への更新後に再実施。

**12月17日 16:35 JST　公開保留**　[Linux残り54件の試験準備](testnet12-sessions-1216.md#t12-1217-237)。先行回帰の合格後に実行。隔離35はMacのノード回帰待ち。

**12月17日 16:31 JST　公開保留**　[復旧の待機と旧公開4台の再観測](testnet12-sessions-1216.md#t12-1217-236)。選択DAA 31,361でMAD2認可0/7。起動・同期・MAD2等の検査はMac・Linux各113件成功。配備未実施。

**12月17日 15:53 JST　公開保留**　[継続承認と残り3回の作業見積もり](testnet12-sessions-1216.md#t12-1217-standing)。新規隔離会期の都度承認は不要。Linux基準版50/104件、Mac修正版の送信回帰138件成功。隔離前の新候補回帰を開始。MAD2 0/7。前回の隔離はFinal 1/2、受賞・決済0/2。

**12月17日 14:34 JST　公開保留**　[第1回の終了確認と第2回の進捗](testnet12-sessions-1216.md#t12-1217-stop34)。隔離34は上限時間で停止。8台正常終了、全資料保全。残り最短3回に第2回の候補検証を含む。追加隔離会期の未使用枠0。

**12月17日 14:10 JST　公開保留**　[隔離34の4台Final、原資要求の失効と残り会期の見積もり](testnet12-sessions-1216.md#t12-1217-award)。1/2件がFinal、受賞・決済0/2、追加承認残0。Linux基準版の回帰と復旧は未完了。MAD2認可0/7。

**12月17日 13:47 JST　公開保留**　[今回を含む残り4セッションの計画](testnet12-sessions-1216.md#t12-replan-1217)。plan34は1件目が自然落選。Linuxはメモリ下限で中断後、13:46に同じソース・既存キャッシュで再開。MAD2の起動前照合を含むMac・Linux回帰各50件成功。

**12月17日 12:41 JST　公開保留**　plan34でDAA 41の切替後、48のTB1復旧を4台で照合。モデルと4席の紐付けを確認。無人合格0/2、承認残0。Linuxの対象回帰はビルド中。[隔離の検査記録](testnet12-sessions-1216.md#t12-1217-1241)。

**12月17日 12:29 JST　公開保留**　修正後のplan34は隔離8台で開始。承認残0、無人合格0/2。統合版WASMの6検査が終了0。旧公開4台とのWallet接続16回を照合し、選択DAA 31,270で一致。Linux回帰はコンパイル中。[検査範囲と実測](testnet12-sessions-1216.md#t12-1217-1229)。

**12月17日 12:18 JST　公開保留**　plan33はROLE切替に伴う接続交代で初回復旧の署名前に停止。無人Claim 0/2。修正後の新規隔離1会期のみ別途承認され、plan34は162入力を照合して待機。旧公開4台で先行版Walletの再接続を確認。統合版のWASMとLinux回帰は進行中。[実測と承認範囲](testnet12-sessions-1216.md#t12-1217-1218)。

**12月17日 11:58 JST　公開保留**　plan33の隔離8台が起動し、承認残0。無人合格0/2。Macは失敗2件を含む再検査26件成功、元の終了コードは欠測。MAD2起動準備の模擬回帰は両OS各44件成功。Linux統合版の回帰・ビルドと履歴同期、停止DB復旧の実測待ち。[記録と判定範囲](testnet12-sessions-1216.md#t12-1217-1158)。

**12月17日 11:40 JST　公開保留**　新規隔離1会期のみ承認。plan33は162入力を固定しMacの解放待ち。復旧の回帰は両OS各33件、MAD2先端観測は各25件成功。旧公開4台のDAA 31,251で履歴8分類は0。Linux統合版の実復旧、無人有償2件、公開配備と通常切替・MAD2発効は未完了。[実測と再開条件](testnet12-sessions-1216.md#t12-1217-1140)。

**12月17日 11:15 JST　公開保留**　Linux 846fca09eの型検査成功、回帰をコンパイル中。旧版4台の稼働プロセスとRPCをDAA 31,242で照合。中継の旧checkpoint設定を更新・復旧用起動処理で修正、公開側は未変更。通常切替・MAD2の実発効は未確認、PQは対象外。[実測と残件](testnet12-sessions-1216.md#t12-1217-1115)。

**12月17日 11:02 JST　公開保留**　PQを除外。通常版の `--release-100` とMAD2関連の回帰は両OS各66件成功。切替起点は未設定。旧版4台はDAA 31,236で一致、採掘認可0/7、隔離Claim 0/2。[公開範囲と実測](testnet12-sessions-1216.md#t12-1217-1059)。

**12月17日 10:59 JST　ユーザー決定で今回の公開範囲を変更**　通常版の切替・MAD2限定初回登録の発効と公開4台の更新後確認まで。PQ専用Fence・移行・復旧は別途扱う。09:29の範囲指定と以降の旧判定に優先。公開保留。[対象と残件](testnet12-sessions-1216.md#t12-1217-1059)。

**12月17日 10:53 JST　公開保留**　PQ旧市場の全履歴は未確認。公開4台・停止DB 2世代でBlue 1と2はヘッダーのみ。部分記録では代替不可。隔離Claim 0/2、直近の公開認可0/7。統合版846fca09eを検査中。[履歴の照合](testnet12-sessions-1216.md#t12-1217-1053)。

**12月17日 10:36 JST　公開保留**　旧版4台はDAA 31,228で一致、認可0/7。隔離のClaim 0/2。Linux先行版で試験リンク失敗。統合版846fca09eの型検査を開始。実復旧と3つの切替・発効は未確認。[記録と見通し](testnet12-sessions-1216.md#t12-1217-1036)。

**12月17日 10:19 JST　公開保留**　plan32は無人推論2回、開始間隔609.143616秒。両方落選しClaim 0/2、8台停止・DB保全。Linux回帰とMacのWASMをコンパイル中。公開4台の採掘認可0/7。[実測と残件](testnet12-sessions-1216.md)。

**12月17日 10:12 JST　公開保留**　plan32は1件目で推論し抽選落選、Claim 0/2。後継Jobの準備に移行。2件限定のためこの会期だけで合格できない。公開の旧報酬68行は台帳から再出力して一致。[実測と対象版](testnet12-sessions-1216.md)。

**12月17日 09:52 JST　公開保留**　72c77186e のLinux型検査は終了0、86件の回帰をコンパイル中。PQ設定・接続の修正は846fca09eで検査待ち。旧台帳の報酬68行を確認。[実測と対象版](testnet12-sessions-1216.md)。通常版、MAD2、PQの発効後4台確認はいずれも未了。

**12月17日 09:34 JST　公開保留**　[通常版・MAD2・PQの実発効と4台確認](testnet12-pq-execution-1217.md)まで今回のGoal。公開4台はDAA 31,203で採掘認可0/7。隔離会期は配賦321/321を確認しDAA 1,452を待機、無人Claim 0/2。Linux統合版を検査中。[観測記録](testnet12-sessions-1216.md)。

12月17日 06:03 JSTに指示書のハッシュ不変を確認。対象26件、更新後の公開版で解消確認済み0件。**RC1のソースFence、Linuxビルド、初回回帰と旧DBの隔離移行は確認。追加の採掘認可と有償受領履歴の再編試験で各1件失敗。隔離同期再開は本文送信で失敗。b65eeb3b0の単体4件は成功。[03e8bfcfeのLinux型検査](../evidence/palw/testnet12-fence-30835-rc1/linux-types-0512-1217.json)は終了0。回帰のコンパイルは07:33にOOM。8dcf31d76は起動前に撤回、72c77186eは先行実行待ち。未配備。** [5セッションの判定と次の作業](testnet12-sessions-1216.md)

[09:12の証跡](../evidence/palw/testnet12-fence-30835-rc1/ledger-1217.json)。4台で会計点・選択子の親状態を照合、旧市場2行の保全候補を算出。全資産、復旧計画、旧注文の精算は未確認。MAD2の旧identityを照合、SmolLM2の登録者は一致、コンテナは未結合。Linux先行版の追加回帰は資源下限で停止、統合版の型検査中。隔離8台は初期配賦中。

[実行物、終了コード、原ログのSHA256と運転標本](../evidence/palw/testnet12-fence-30835-rc1/isolated-start-0859-1217.json)。08:56に隔離8台を起動し初期設定中。Linux候補の型検査・回帰86件・release・実履歴の本文同期と復旧は未完。[初回登録の復旧方針](testnet12-mad2-first-1217.md)を採択。公開旧版4台はDAA 31,189、採掘認可0/7。

[06:10の分割転送試験](../evidence/palw/testnet12-fence-30835-rc1/loopback-0610-1217.json)。合成データでMacのP2Pループバック65頁、圧縮後507,228,536 Bの送受一致、通信予約544件返却。実履歴での320 MiB超・本文復旧・公開参加は未達。

[05:53の追加確認](../evidence/palw/testnet12-fence-30835-rc1/exec-court-0553-1217.json)。RC1の決済・Courtほか32件成功、次候補での追試37件は待機。公開4台は選択DAA 31,122で一致、初回委員未登録・期限超過、採掘認可0/7。隔離会期はメモリ不足で未起動、Claim 0/2。

## 最小構成での公開前判定

12月16日の利用者改訂を適用する。**現在の判定は公開保留**。30,835 は選択 DAA 30,735＋100 の通常版切替目標。[17:03:04〜06 JST の旧版4台](../evidence/palw/testnet12-fence-30835-rc1/selected-30835.json)で到達を確認。合意規則の発効点ではなく、到達で自動更新しない。旧指示で認められた未達3項目も今回の公開前判定では必須。通常版の公開有効化・VPS 配備の承認範囲は [RC1](../evidence/palw/testnet12-fence-30835-rc1/manifest.json) に限る。新規の署名・原資・合意発効・QF1 解除には流用しない。

| 必須項目 | 最小構成と合格条件 | 判定 |
|---|---|---|
| Linux 型検査・回帰 | d423c70c4 の通常 node・CLI、EVM、関連テスト対象を同一ソースで確認。対象試験名、件数、失敗・除外と終了コードを記録 | 通常 release 成功。[Linux Pythonの初回1エラーと再試験143件成功](../evidence/palw/testnet12-fence-30835-rc1/linux-light-1216.json)。12 GiB未満の一時領域からディスクへ試験用ディレクトリを変更。Rust対象49件とNode・CLIの型検査が終了0。追加の検証スクリプトは[3090ec050でLinux対象254件成功](../evidence/palw/testnet12-fence-30835-rc1/archive-mad2-0311-1217.json)。後続Rust版176b03e0dは空きメモリ不足で型検査中断、[35fef09fcの初回中断](../evidence/palw/testnet12-fence-30835-rc1/linux-check-0336-1217.json)。[再試行はOOMで停止、03e8bfcfeは型検査中](../evidence/palw/testnet12-fence-30835-rc1/settlement-and-build-0440-1217.json)。全テストの実行は未実施 |
| 既存 DB の移行・復旧 | 保存済み DB に隔離差分を重ね旧版→候補→再起動→旧版。選択点、親状態、会計、義務、元期限を照合 | [DAA 24,338 の4試行成功](../evidence/palw/testnet12-fence-30835-rc1/linux-offline-1216.json)。現行 DB の復旧準備は別判定 |
| Fence と4台 | 起動前の同一 profile・選択枝、実行環境と SHA、同期、認可・配賦、既存契約と予約、現行 DB の復元余力。切替後も4台の同じ選択点で state root・UTXO・会計・役務と進行を再取得 | [17:46 JSTの旧版4台](../evidence/palw/testnet12-fence-30835-rc1/preflight-30851.json)でDAA 30,851と停止時保存の概算余力を確認。[21:59のDAA 30,944](../evidence/palw/testnet12-fence-30835-rc1/preflight-30944.json)もMAD2未登録、選択親の履歴8分類0件、認可0/7。[03:28のDAA 31,068](../evidence/palw/testnet12-fence-30835-rc1/preflight-31068.json)でも4台一致、認可0/7。通常CLIで初回登録期限超過を確認。現行DBの停止時保存、復元照合、RC1切替後の検証は未実施 |
| 1有償モデルの無人運転 | SmolLM2-1.7B の通常 Node・Miner・Panel で同一会期の初回と後継を追う。異なる新規 Claim 連続2件、各 EXEC、独立完全再実行、4台同一 G14 Final、自然受賞・拘束・成熟・決済、POSITION、後継の実開始を照合。未受賞・人手介入を含め全試行を記録 | [検証台帳](../devnet/seven-model-autonomy.md)。初回のMac一括回帰は2件失敗。[再試験を含むRust 1,890件成功](../evidence/palw/testnet12-fence-30835-rc1/mac-regression-ibd-0506-1217.json)、ノード既定除外3件。容量条件を通過し同一genesisで初期設定中。新会期は0/2件。[次回生成分の6原票照合](../evidence/palw/devnet-seven-1216/follower-origins-1217.json)は模擬試験のみ。2 Job の許可や推論2回だけで合格にしない。BASE は復旧専用。600秒は計測値 |
| 二重支払い防止・資産保存 | 同一原資の競合・再送・再編で有効支出は最大1件。旧枝支出0。発行、残高、拘束、返金、burn、決済、POSITION を同じ親・同一原資で照合 | [同一DAAの親子2点](../evidence/palw/testnet12-fence-30835-rc1/ledger-30867.json)で4台のvesting保存則と残高が一致。[DAA 31,069](../evidence/palw/testnet12-fence-30835-rc1/accounting-31069.json)でも照合。EXEC有額は模擬試験。[二重支払い・再編など追加11件](../evidence/palw/testnet12-fence-30835-rc1/award-replay-1217.json)成功。初回メモリ不足。[有償受領の再編試験](../evidence/palw/testnet12-fence-30835-rc1/archive-mad2-0311-1217.json)で同一DB再起動後の枝交代に失敗。時間切れとなったOPV手数料試験は追試待ち。[繰延拘束の役務額、POSITION、GC2証明書重複の照合](../evidence/palw/testnet12-fence-30835-rc1/settlement-and-build-0440-1217.json)は合成例で確認。新規有償取引での実動は未達 |
| Court・GC2・TB1 | 有効な受付契約で共有枠と上限、元期限、VSS、反証・裁定、再編時の巻戻しと再適用、既存予約の保護を最小件数で確認 | LinuxでCourtの期限・予約と再起動、GC2の再編、TB1の共有枠とVSS境界の対象回帰成功。新会期の実動は未達 |

追加の大規模 DB・モデル複製は作らない。既存 DB、モデル、検査済みバイナリを再利用し、復旧に必要な停止時保存は省略しない。更新箇所に関係する同期中断・再開、役務復旧と短い履歴の再編確認は公開前に残す。未解消の障害は再現、修正、独立レビュー、同一候補の回帰、実動の順で再確認する。

17:22 JSTの比較。seat5 の現行DBは観測時847ファイル、6,181,629,528 B。保存にはこれに30 GiBと640 MiBを加算する。旧保存世代とサイズが一致する SST は最大405,514,961 B、同一パスでは262,344,709 B。ハッシュ未照合の上限でも不足3,543,391,832 Bを補えない。Macでの圧縮保存後も、復元時の同一SST再利用量は更新後の圧縮整理で変わる。当時は容量不足。公開DB・バックアップを保全した。

### 4台の再確認と初回登録の期限

12月16日17:46 JST。[選択点・起動前確認](../evidence/palw/testnet12-fence-30835-rc1/preflight-30851.json)。4台とも既存版 2b67d21d6 の実行中SHA256、profileと宣言のハッシュ、Linux x86_64、glibc 2.39 が一致。DBの実ファイル長を合計し、停止時保存の下限と作業余力を加算した。下表は稼働中の概算。空きの増加理由は未確認。今回の作業で公開DBやバックアップを削除していない。

| ノード | 空き GB | 最低必要量 GB | 差 GB |
|---|---:|---:|---:|
| IBM | 183.64 | 19.61 | 164.03 |
| seat7 | 123.02 | 19.44 | 103.59 |
| seat5 | 174.21 | 39.08 | 135.13 |
| relay | 80.56 | 20.14 | 60.43 |

DAA 30,851、Blue 126,352 の観測前後で peer・import 世代が変わらず、同じ選択点、親状態、UTXO commitment、委員、TB1・MAD2の観測値が一致した。TB1初回復旧・準備は absent。実担保額で候補24件、暫定席との一致4件。初回委員未登録、7登録で有効なYES・採掘認可なし。mad2review07 は終了1、no_mad2_authority_before_original_expiry。未確認の資産保存や各UTXOの適格性まで合格としない。

[RFC-0007](../rfc/0007-bft-model-admission.md)の元の排他的終端は24,618＋4,096＝28,714。[RC1の初回登録](../../consensus/core/src/palw_tb1/mad2_first.rs)には従来の前提と別個の発効指定が必要で、[選択親と未登録の確認](../../consensus/core/src/palw_state_v2/mad2_first.rs)を要する。通常版の切替で有効化されない。発効を跨ぐ直前の選択親についてblock、DAA、Blue、state rootが指定と完全一致する必要がある。通常更新のDAA＋100や以前の観測点を転用しない。初回境界の記録が確定するまで[CLIの登録](../../misaka/apps/cli/src/mad2_enrollment.rs)は保留する。採択と発効、所有者の同意、4席の適格性・署名、実取引と選択枝への登録は今回の観測外。原期限と既存契約を維持する。

12月16日18:13 JSTの[4台再観測](../evidence/palw/testnet12-fence-30835-rc1/preflight-30861.json)で、既存版の選択DAA 30,861、Blue 126,393、親状態・UTXO commitment、TB1・MAD2・7登録が一致。4台の停止時保存の概算余力は18:16時点で最小88.33 GB。mad2review08 は同じ原期限超過で終了1、認可0/7。切替も停止も行っていない。

12月16日18:31 JSTまでにDAA 30,865の[公開前再照合](../evidence/palw/testnet12-fence-30835-rc1/preflight-30865.json)とDAA 30,867の[4台の会計・Court照合](../evidence/palw/testnet12-fence-30835-rc1/ledger-30867.json)を実施。上記はすべて旧版の読取。初回委員の失効した登録窓は通常更新で復活しない。

### 現行仕様による公開判定

[RFC-0020 TX-09](../rfc/0020-devnet-release-and-migration.md#tx-09) は公開前に複数の採択済みモデルが同時に Court・GC2 の共有枠を使う正常区間の実測を要求する。単一モデルへの今回の実走限定は維持し、既存の[TX 記録](../devnet/testnet12-exec-tx.md)と保存された市場観測を調査したが、RC1に適用できる同時実測は確認できず未達。全6件の負荷試験を開始したり、単一試験から合格を推定したりしない。TX-01〜08、生成権100枠の一回性、生成・POSITION暫定売買の各最大10秒、安全な出金、枯渇・復帰、資産保護も元の条件で照合する。新profileの最大許可負荷・最遅反証と復旧の実証前に受付枠を拡大しない。

### 公開後の Testnet 検証（全件未検証）

- [ ] 全6有償モデルの同時運転、各モデルの無人後継・決済継続、停止・異常・期限超過の分離。BASE 復旧は別判定。
- [ ] 大規模 Court 並列負荷、GC2・TB1 の共有容量と実期限、長期間の資料保持・取得、実時計での反証機会。
- [ ] 大容量 Archival IBD、長履歴の中断と再開、Pruned との長期間の収束と世代交代。
- [ ] 24時間の独立無人運転。欠測、再起動、手動介入と障害を明記。
- [ ] 7日間の独立無人運転。再投資、次世代 ROLE、長期会計の一致を照合。
- [ ] 大規模な性能・容量測定。同条件の変更前後で RAM・実ディスク・I/O・遅延・処理量を比較。安全性と実測改善を確認できなければ不採用。

以下の監査項目には公開後の追跡も含む。大容量検証の実施時期は上表に従う。

公開版 `2b67d21d6`、保護会期 `573fed011`、隔離試験版 `4b6bd224d`、隔離候補 `a1c82e84a`、予約観測の後続差分 `06190165b`、Mac検査版 `a6b51e477` の結果は分ける。
[各差分・失敗・再試験・測定値](testnet12-feedback-1216.md) と [通常経路と依存関係](../devnet/testnet12-cycle-dependencies.md) を参照。
同一成果物で残件を照合し、差分で影響がないと確認した証跡だけ再利用する。項目数は進捗率を表さない。

## 通常更新で利用できる範囲

今回のFenceは通常ノードのソースを固定した段階。更新後も同じ台帳・profileを維持する。下記の観測は更新後に再取得する。

| 機能 | 根拠と利用上の制約 |
|---|---|
| 既存ネットワーク・照会 | 旧版で4台同期。DAA 30,778で会計・Courtを照合。30,835、231d92efd800…で選択親、親状態、UTXO commitmentとprofileが一致。RC1起動後の同一性と進行は未確認 |
| 有償採掘の入口 | [DAA 30,835 の登録と履歴](../evidence/palw/devnet-seven-1216/history-30835.json)で7モデルとも有効なYESなし、採掘認可false。役務候補が存在しても正規の初回委員登録は未成立。通常更新後もこの状態では新規有償Jobを開始できない |
| EXEC・Panel・G14・PALW | 既存契約での役務や過去Finalは新規採掘と分ける。新規Claimの4台Final、自然受賞、報酬拘束・決済、次Jobへの無人移行は未実証。600秒は計測上の参考値 |
| 台帳復旧・継続運転 | 移行、再起動、空DBの両モード同期、中断と再編、既存役務・報酬・会計の継続、更新後24時間・7日間の実証が残る |
| 配布物 | Wallet、WASM SDK、Studio、CLIはノード更新だけではクライアントに反映されない。4b6bd224dでSDK-024の過大Massを12回とも異常終了なく拒否し、許容額の対照12回を照合。再配布後の実画面と送金経路は未確認 |
| 変更範囲 | PQ検査、PANEL・Court・TRACEの一部最適化や共通化を収録。PQ移行、新規合意発効、QF1解除を伴わない。候補全体の性能向上は未判定 |

[記録と証跡の所在](testnet12-feedback-1216.md) の14:29を参照。

## 公開計画の3条件

[公開計画 §3](../devnet/testnet12-resolution-and-release-plan.md#3-公開候補の固定と公開) の3条件を同じ固定版・適用profileで確認する。以下の26件はこの判定に影響する確認事項であり、監査票の件数から残り時間は算出しない。

| 条件 | 現状と残る判断 |
|---|---|
| 通常Linuxノードのビルド、関連回帰、通常MinerからPreflightへの接続 | [Linux node・CLIのハッシュと旧DB複製4試行](../evidence/palw/testnet12-fence-30835-rc1/linux-offline-1216.json)を確認。[同一候補のLinux対象回帰と型検査](../evidence/palw/testnet12-fence-30835-rc1/linux-light-1216.json)は成功。通常Minerの実動は未完 |
| 4ノードの同一選択枝での起動条件 | 未完。旧公開版での4台一致報告と区別。認可、資金、期限、予約容量、同期、ROLE拘束と元の解放条件を再確認 |
| 無人の同一ランで異なる新規有償Claim 2件 | 未達。推論開始から4台Final、自然受賞、報酬拘束、次Jobまでを2件とも照合。plan32は12月17日08:56〜10:17 JSTに実施。両方落選して0/2 |

## 優先監査4件と公開後の追跡

| ID | 確認済みの範囲 | 解消確認に必要な証跡 |
|---|---|---|
| T12-MAD-020 | 原役務終端28,714、未登録で経過。[旧版4台のDAA 30,948](../evidence/palw/testnet12-fence-30835-rc1/preflight-30948.json)で1席20,165,333,013 sompiの候補24件中、4席の異なるoperator IDと未使用出力、別の手数料候補を確認。独立運営・署名・実拘束は未確認。[DAA 30,961の別観測](../evidence/palw/testnet12-fence-30835-rc1/fee-candidates-30961.json)で登録用元出力2候補と同意用1候補の金額・スクリプト・選択親での成熟が4台一致。実際の2入力の選定・署名・支出可否は未確定。[DAA 31,087](../evidence/palw/testnet12-fence-30835-rc1/preflight-31087.json)で委員登録なし、7登録の有効YES・採掘認可は各0件。[DAA 31,116で未登録を再確認](../evidence/palw/testnet12-fence-30835-rc1/producer-facts-0539-1217.json)。別途、31,113と31,117で手数料の選択点を照合。新RPCは未配備 | 採択手続きに従う回復・発効、正規の登録と投票、モデル認可と停止の選択履歴。旧期限は延長しない |
| T12-IBD-001 | DAA 2120の単独Archivalで2回再起動。現行17件は一致。履歴2件は別経路で確認。[RC1実機](../evidence/palw/testnet12-fence-30835-rc1/join-1216.json)で空DBから37頁再構成。中断後の再試験は全ヘッダー取得後に隔離送信側の宣言不足で失敗。[3宣言指定後](../evidence/palw/testnet12-fence-30835-rc1/join-declarations-progress-1216.json)にstaging確定、本文処理中。[同じ選択点の送信側](../evidence/palw/testnet12-fence-30835-rc1/pruned-control-24338.json)は旧記録と一致。Pruned受信側の再照合は待機中。[混在試験の入力照合](../evidence/palw/testnet12-fence-30835-rc1/mixed-preflight-1216.json)成功、実接続0/2方向。[再起動判定の27件成功](../evidence/palw/testnet12-fence-30835-rc1/monitor-0115-1217.json)。[実機の本文同期](../evidence/palw/testnet12-fence-30835-rc1/replay-0205-1217.json)は[6時間で時間切れ](../evidence/palw/testnet12-fence-30835-rc1/timeout-0233-1217.json)。直前の仮想DAA 19,149、目標24,338。[保存済み37頁の単独判定](../evidence/palw/testnet12-fence-30835-rc1/header-transfer-0244-1217.json)は旧上限内で、320 MiB超の実履歴は未実証。[RC1で125行の復元・再読込](../evidence/palw/testnet12-fence-30835-rc1/kernel-wallet-0454-1217.json)成功、実ノードの本文同期は未完了。[予約拒否の検出修正と実ログ再判定](../evidence/palw/testnet12-fence-30835-rc1/mac-regression-ibd-0506-1217.json)は容量不足による中断を確認。[予約記録の照合と隔離維持の観測準備](../evidence/palw/testnet12-fence-30835-rc1/ibd-quarantine-0523-1217.json)は完了。実機の再開待ち | 混在peerと同一履歴でPruned・Archivalの初回・差分同期、中断・再開、再起動後の選択親、state root、履歴、未決資料の一致 |
| T12-MINER-002 | [公開4台の記録](../evidence/palw/devnet-seven-1216/gate91-1216.json)で署名41件と取り込み32ブロックの親を検算。対象はActiveでも採掘認可なし。推論開始時は未確定。追加したLinux回帰2件中1件が試験入力で失敗。ff754436fの検査は資源競合で中断。[176b03e0dのREAL担保再確認と有償Originalの一時停止・再開](../evidence/palw/devnet-seven-1216/real92-1216.json)はLinux検査待ち。[再選択時のArchive義務とPANEL待機の修正35fef09fc](../evidence/palw/testnet12-fence-30835-rc1/monitor-0115-1217.json)は独立レビュー済み、Rust未検証 | 未認可時の新規推論・提出各0、途中失効後の送信停止、署名済み同一取引の再照合、既存役務継続、親変更時の再評価と復帰後の自然当選を実動で確認 |
| T12-PRUNE-005 | 4組の拒否を検出。旧公開版の予約の帰属は未確定。[RC1での冷読込・部分整理からの復旧など24件](../evidence/palw/testnet12-fence-30835-rc1/cold-replay-1216.json)と[前2試行での6,372予約の追跡](../evidence/palw/testnet12-fence-30835-rc1/join-leases-1216.json)を確認 | コールド起動で整理地点前進。公開相当資料の単独・2接続・片方切断と再接続で両同期完了、保持量・符号化・予約回収を確認。上限維持 |

## T12-IBD-001・T12-STOP-021 の復旧試験

[12月17日のRC1](../evidence/palw/testnet12-fence-30835-rc1/timeout-0233-1217.json)は6時間で同期失敗。送受信の親が終了0を確認し、DBロックと記録された予約を解放。[同じDBでの本文再開](../evidence/palw/testnet12-fence-30835-rc1/resume-trace-0345-1217.json)で23,540件を再要求。復旧完了、混在接続と上限超の実履歴は未実証。

公開版 `2b67d21d6` の対照は初回と再起動2回が一致。停止0.664、0.638、0.562秒はいずれも通常停止。3回目の終了表示はログにあるが監視側の観測時刻は欠損。IBD中断に同じ時間上限を適用しない。

隔離候補 `a1c82e84a` の保存台帳で初回と2回の再起動が一致。親が正常終了とPID消滅を3回確認。現行17件が一致。公開Original 2件の詳細とライフサイクルは初回から取得できず、元の総合試験は終了コード3。追加実走でBlue 2995〜4251の選択ヘッダー1,257件が開く全親状態に通常Claim行なし。Courtで受領行2件とFinal 1件の生成・保存を確認。再起動で消えた根拠はない。全workerの終了時刻は未確認。

各試験で候補commit、バイナリSHA-256、profile、DB世代、選択点を記録する。停止要求、終了表示、最後のworker終了、PID消滅、親が取得した終了コードは別々に保存する。失敗時の最終処理と資源推移を次の起動で上書きしない。

- [ ] 保存台帳の隔離コピーで通常停止と同一DBの再起動を2回。両root、Kernel全行、Claim、bond、供給量、留保、決済、import状態を同じ選択点で照合する。監査対照のDAA 24338、safeFrontierDaa 18348、Kernel 125行、旧Claim 6件は別genesisに流用しない。
- [ ] 空DBのPrunedでヘッダー取込中に通常停止。再開後のstaging確定、送信元への追随と選択履歴・状態を照合する。
- [ ] 公開後の大容量試験で空DBのArchivalでも独立に同じ試験を行う。ヘッダー進行や仮想DAA 0のままでは未達。

## 履歴整理と転送の同時実行

- [ ] 同じ隔離台帳で履歴整理だけ、送信だけ、同時実行を比較。各予算の予約IDと解放、分割、実体化、外部制限、再試行後の残高を記録。履歴整理の前進とIBDの追随を独立に確認する。観測20件の最頻値でも7,491,124,906 Bの要求には2,267,384,161 B不足。拒否の時間差10,319 µsから予約の同一性は推定しない。

## 周期・安全・会計

- [ ] クラスの状態、準備席、G14の必要席、採掘認可を別々に照合。休眠時の更新は役務、資料保持、復帰条件、支払元と上限を確認。更新の要否を準備席数だけで決めない。更新204件のうち単体transientが250,000を超えた9件と、同じ収載元で計453,596となる2件を別々に使い、通常受理と優先枠、Court・TB1との同時予約と解放を確認。

- [ ] 同一の無人実走で複数の新規有償Claimを追跡。指定EXEC、Original、Panel開始待ちと開始、producerを除いた正規選出席の完全再実行・承認、公開反証とCourt、同一Claimの4台G14 Final、自然受賞、報酬拘束・決済、次Jobと次世代を照合。元Claimの契約と原期限で判定する。
- [ ] 同一Miner・同一bootの実推論開始時刻と間隔を単調時計で記録する。600秒は参考値であり、合否の上限や必要件数の換算には使わない。固定会期では617.038304秒、2回中Final 1、自然受賞0。加速時計・提出間隔・履歴再読取りで代替しない。
- [ ] 保持見送りを挟む提出686→687は1,051.067130秒。試行ごとに推論の開始・終了、保持可否と理由、提出抑止と自動再開、選択枝での受理を照合する。提出番号とクラスのカウンタを同一視しない。準備更新は別に集計する。
- [ ] TB1、Court、GC2、TRACE、IBD、EXEC、Panel、G14の通常経路と再編・復旧で署名、耐量子条件、選出、合意規則、予約と支払拘束を維持。検証省略・強制当選・独立BFT finalityは使わない。
- [ ] T12-OPS-010・T12-RET-008　旧83件の累積席115と観測時点の記録席78（終了済みを含む）を区別し、24a9f2daの確定待ち599 DAA・確定後の受領待ち1 DAAと54c20c02の確定後2 DAAを区別。監査待ち15件の第2受領と追加36件の予約境界、原期限、Court予約、資料hash、再編・整理後の復旧、会計再開。DAA 30714で6件はseat5だけ、8件はseat5とseat7、1件はseat5とnode0に資料を確認。予約期限31613〜33522は資料回収の許可を意味しない。未受理Qwenの3ファイル不在を回収ログ16組のどれにも帰属できない。低空き時の共有予約、2 Jobの保存量も測る。
- [ ] T12-REPLAY-019・T12-OBS-012　配布実装と原本の再実行、親変更と拒否理由、Job・署名・提出・選択枝受理を同じ系列で確認。
- [ ] T12-EVM-004・T12-STOP-021　再編の新旧枝で索引がある場合とない場合、番号・hash・正本指定を確認。IBD負荷中の正常停止、親の終了待ち、DB解放、再開を確認。

## 配布・監視と互換

- [ ] T12-WALLET-022・T12-RPC-023・T12-SDK-024　担保と手数料予約の除外・解除、見積と未署名生成をnative・Node・ブラウザで照合。過大Massの明示拒否、失敗後の再試行、許容額の生成を区別。[3種の既存WASMによる模擬通信と署名数入力不具合](../evidence/palw/testnet12-fence-30835-rc1/kernel-wallet-0454-1217.json)。c62b7e271の再ビルド・回帰は未完了。
- [ ] T12-WALLET-016・T12-WALLET-025　coinbaseと通常出力の成熟、DAA後退・再昇格、残高・通知・選択候補を再配布SDKと実画面で確認。[既存3種で各34通知、準備済みGeneratorの拒否各21件](../evidence/palw/testnet12-fence-30835-rc1/kernel-wallet-0454-1217.json)を確認。
- [ ] T12-RPC-009・T12-RPC-011・T12-RPC-014・T12-RPC-015・T12-RPC-026　旧ClaimとPanel診断、未提供APIの明示、公開応答の再取得、Blue差0・同値・超過と旧枝再開のV1/V2契約を照合。
- [ ] T12-STUDIO-007・T12-CLI-013・T12-UI-018　Ubuntu 24.04の空HOMEで新debの初起動・再起動・モデル一覧・接続。配布CLIの単位、UIの認可、POSITIONの現親・旧親別の表示、再取得と送信前の再確認。
- [ ] T12-OBS-003・T12-OBS-006・T12-OBS-017　実DB負荷下の応答遅延・p99・欠測、容量走査の失敗と真の0、監視・旧クライアントを照合。[隔離同期中の505応答](../evidence/palw/testnet12-fence-30835-rc1/ibd-rpc-1216.json)は欠測なし。履歴整理中の遅延、走査失敗時の実動は未判定。

## 固定・承認・公開後

1. 独立レビュー済みの共通差分と環境固有差分を分離。同一候補の全回帰、失敗の再現と再発防止、性能比較、DB移行・通信互換、既存会期への影響、復旧リハーサルを記録。
2. 合格時のみソース、Cargo.lock、target・features、埋込commit、配布成果物SHA-256、未解決事項と採否、旧版と対応するDB・journal、復旧手順を固定。後続修正は別候補。
3. 公開有効化、QF1のREVIEW_HOLD解除、VPS配備はそれぞれ承認条件に従う。現行の公開ノードと保護会期は変更していない。
4. 公開後は新配布物で26件の対象回帰、4台の同一選択先と有償Claim、性能と24時間・7日間の連続運転を確認。従来の443ブロック・12項目一致は旧公開版の監査報告。差異は次のDevnet回帰に戻す。
