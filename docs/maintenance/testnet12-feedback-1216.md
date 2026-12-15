# Testnet-12 と Devnet の検証記録　2026-12-16 JST

**Fence 保留。公開版での解消確認は0件。** 公開版は testnet12-palw-24618、1.1.0、2b67d21d62e08d232139eed1afa4c9e1469e9e29。VPS 4台・443ブロック・12項目一致は監査側の報告。新成果物での再検証、24時間・7日間の連続運転は未完了。

## 受領と確認

- 監査原本は seat5 の /root/t12-public-audit/TESTNET12_DEVNET_FIXES.md。06:13 JST 版 SHA-256 a9f4a1d1a8e3e342da025716843674a11bf2db3ea4ca5410c0d7acaeedd7d32b。06:16の引継ぎ更新も確認。累計24件。旧coverage 62件の収載元39件が選択枝外。収載元だけで行を落とさず、同一Claimの重複も認めない。旧Final 6件はNotCertified、不払いをSlashとみなさない。既存の履歴走査・逆順照合は実reorgに含めない。
- 監査取込 fe83b6b5ca3fa90655bbad4d196932f1716191e1、独立レビュー後の変更 10971996dd1ebc2dd1079a5074977574c57c3b94。各回 scripts/ops/testnet12_audit_intake.py の --host と --store で3文書を読取り、転送前後のダイジェストを照合。ディレクトリはcheckout外の専用領域。pendingReviewの古い順に本文・changes.diffと担当表を照合し、記録後に --store と --acknowledge INDEX_SHA256 で確認。取得、確認、修正合格を別々に記録。消失IDは未解決のまま保つ。ハッシュ不一致、欠落、ロック競合は記録を進めず再取得する。
- Devnet側の共通起点は 4c762ba94a0dbd21fe840a433d6cdd995e6f4023。codex/t12-feedback-1216 で共通実装を管理。プロファイル差は起動条件と試験データに限定。掲載した過去の試験結果は現候補の合格に算入しない。
- 証跡の基点 E は Mac の palw-testnet-work/devnet-audit-573fed011-1214/feedback-1216、B は同階層の pq-t12/feedback-sdk-1216。DB・署名・鍵・アドレス一覧・監査生データはコミットしない。

## 優先度と通常経路

[全体の依存関係](../devnet/testnet12-cycle-dependencies.md) と [受付・復元契約](../devnet/testnet12-lifecycle-contracts.md) を使用。判断基準は [PRINCIPLES](../PRINCIPLES.md)、現行RFC・ADR 0001〜0020、元Claimの受付条件。仕様変更なし。

|優先|入力・入口と処理|失敗時・復元後の確認|今回の判定|
|---|---|---|---|
|重大 020|選択親のMAD2初回登録、委員・投票・モデル採択から採掘認可へ|未登録の期限切れを検知。正規の発効条件・登録と停止までを同じ系列で確認|回復承認・発効未確認。期限を変更しない|
|重大 001・高 021|Pruned／Archivalの初回同期、ページ予約、停止・同DB再開|同じ選択親、DAA、根、履歴本体、未決資料、終了コードを検査|下記の旧版隔離コピーのみ。候補の空DB・中断復旧は未了|
|高 002・005|採掘認可をJob前と提出前に検査。保存枠予約と整理を継続|未認可で新規推論0、既存役務維持。冷起動から整理点の前進・Court原期限と報酬を照合|実運転未確認|
|高 022・024／中 023|同じノードの担保予約と成熟入力、見積・未署名生成、署名前と送信前の再照合|取得失敗・再接続・再編時は再照合。送信と確定は区別|下表。配布物未更新|
|周期|EXEC→推論→Original→Panel→G14 Final→自然受賞・拘束・次Job|同一Minerの単調時計と元契約。複数Claim、4台の同一Final、原期限と次Jobを照合|600秒未達。強制選出・独立finality・検証省略なし|

## この回の修正と検証

|ID|修正commit・profile|原因と差分|試験と未解決事項|
|---|---|---|---|
|T12-IBD-001 / T12-STOP-021|5de63c8217c468a2bc2fdb9ea4c0afd7f626cf4b、隔離Archivalドリル|再起動時の先端一致だけでは本体欠落を見逃す。genesis・親・先端で順序付きTxID、完全hash、Merkle root、EVM payloadを照合|E/peer-01.log 5件 exit 0。実ノードは下記。公開版の異常終了原因を確定していない|
|周期判定|ceb7d4920a7f513e47b570ef752ee9d0095eda47、隔離8台の停止記録|判定時の異なるEXEC・Final識別子および元ログの照合不足。停止済みログから再検査|E/session-before.log exit 1で誤合格4種、変更後 E/session-after.log exit 0で47件。実運転合格とは別|
|T12-SDK-024|35357e833f7d8e6e29f1e5fe53ac9d7eb2ad77be、23f240d4493f7c93e3250fe617a9852f13fb1633、4a7531f043a68bf643dd03a7981953cf939ada17、試験 ad7ef88da352ff1626c86cad6fa27871f3f6cc99|r3で非64bitのgenesis構築がpanic。Mass・PQの共通設定だけ取得。別件として候補E0382はArcの所有権移動を修正し照合を維持|E/offline.json・web-kaspa.json・web-kaspa-core.json はcontrol 4成功、対象12失敗。ブラウザ実動は未確認|
|T12-WALLET-022|f10de14d3c6ba8ac918a76511b29ea71f272b0dd、a493a6788cb56ec8988f289c7b13f9a92d25223f、cc63f9be0353aeedb9552373de051bed6f4b0356|担保・予約と使用可能残高の混同。ページングも選択と同じフィルタを適用。送信済み入力と予約の二重控除、未確定釣銭の算入を防止|86出力のうち通常73・担保13。接続中の通知と実画面は未確認|
|T12-RPC-023|3424ed56099034a52a54bb47fdbbd013e4f22f72、classless wallet RPC|追記型集合が既消費の予約を全件返す。提出成功した単一入力の釣銭だけを接続し、同じsink・DAA・仮想親で現存を確認した末端の祖先のみ応答から除く。競合・不明・失敗・64超で保守的に保持|E/reserved-audit.json と fees-v2.txt。合意担保・署名予約は変更しない。内部保持の成長、再起動後の直近16件を超える履歴、同DB再編、RSSは未解決|

### 固定版と性能

573fed01174f9b3a802defc94e383bcf26645829 の実行ファイル SHA-256 5d13fb5c3509c862c9e581306f16203f39374cd6cd4cdf6a5437394b8352a06b を使用。停止済みArchival受信DBの隔離コピー1台で2回起動・停止。E/archive-01.log exit 0、E/archive-ohwmhf8t/result.json。DAA 2120 / Blue 4251、履歴標本3点、ROLE 6件が一致。起動から検査・停止まで57.74181秒、57.60747秒。同一版の反復で性能改善とは判定しない。

E/cycle-01.json は加速時計の隔離会期。EXEC Blue 2962・3642に到達。初回Original 2995はFinal markerなし、次回3683はFinal DAA 1863。受賞0/2。実推論開始間隔617.038304秒、超過17.038304秒。EXECログ間614.429秒、ログから開始まで18.758955秒と21.491914秒、時計差0.123655秒。後者のPanel適格テンプレートまで2.517秒は再実行開始時刻を示さない。親状態再導出2行以上の508区間で564.452秒を占めるが因果は未確定。速度変更は未採用。

E/drills-01.log は関連141件、E/ops-01.log は監査取込・Fence診断等49件、いずれもexit 0。上記部分回帰との重複あり。候補ビルドはMacの同一ロックで直列化。Linux監査ノードは読取のみ。旧private54の使用終了バイナリ2点はgzip化し復元SHAを確認。B/batch-01.log は監視下限到達でexit 1。B/recover.log で中断オブジェクトと変更済み旧coreの再生成可能な中間物を個別に確認・整理。実空き25,184,026,624→27,626,536,960 B。運転下限24,719,239,750 Bを維持。

## 他のIDと前回からの引継ぎ

[前回の担当表・試験名・対象環境・結果](testnet12-independent-audit.md) を参照。各行は前回の関連commitの一つで、今回の成果物や回帰ではない。全行とも今回の配布物SHA、公開後のexit codeは未取得、既存契約と発効条件は維持。001と021は上の追加試験も参照。

|ID|前回参照|次に照合するもの|
|---|---|---|
| T12-IBD-001 | ba3649c82fe545c6c3c32c1aaa66f523a52476bc | 旧peer混在、空DB・差分後の候補検証、切断再接続、Pruned・Archival |
| T12-MINER-002 | 0eb5e145f52f2a0b4592e61242d8b87bfcfbc847 | 既存役務の搬送、認可前後の通常worker |
| T12-OBS-003 | e6921b1ffd120e8f040fb3358928d4fe341dfabd | 複数peerでの遅延・欠測の原因特定 |
| T12-EVM-004 | 416e4184bc9d257dfa9b44439712cd94d956ba9c | old DBの番号・hashとRPC照合 |
| T12-PRUNE-005 | 8bf5838a7f7fcffbc735dfd57a1f4a1b90d66fb7 | 公開規模の冷起動で予約不足。解消未確認 |
| T12-OBS-006 | c39c3a2f4ce1534d4c7b118661d2e854d8d6ba60 | 競合中のp99、RPCとの因果は未確定 |
| T12-STUDIO-007 | 062a2394d691db546b0433441bec17be24dbb7a6 | 再梱包したdebの起動と再起動 |
| T12-RET-008 | bf20a304a523380bb0710eae34cdbf0a47efaad4 | 低空き競合と連続2 Jobの実測 |
| T12-RPC-009 | 3a1f57db4b0ca600a76ec6ec656a6252e21bb91b | 公開旧Claimの表示 |
| T12-OPS-010 | 0cac27646390b7aa653501febb1737f31d62e629 | 適格者の実受領、会計・決済再開 |
| T12-RPC-011 | 変更なし | 未提供の2照会を同期完了の根拠にしない |
| T12-OBS-012 | 35af471b1dcc09a712fa235ede062b1c68e8f811 | 選択親変更時のログ |
| T12-CLI-013 | ac061e417b5a73284abd8f55f15d2aa0182fa9f2 | 配布版への反映 |
| T12-RPC-014 | 91720cf1f671ceabdd881ca54ff91b309401ac55 | 実行環境別の表示 |
| T12-RPC-015 | e8e9d383d1461822721106c3ab0ade74aa888052 | 公開28件の再取得 |
| T12-WALLET-016 | 8c008226025de3d9b857a3b21a950a0c00792892 | 再配布SDKの実画面 |
| T12-OBS-017 | 91243954170c52e0b037a40a72c3eae756796240 | 実DBの走査負荷、監視画面 |
| T12-UI-018 | c7346ef326d2028c2c8018c5248bfdd64143dc5e | 新RPCと実配信画面 |
| T12-REPLAY-019 | 29ba1470334de5be55a5c62dfc35b2094ed60e22 | 提出者原本・配布版での照合 |
| T12-MAD-020 | b2020325f22b599cd6ea82610347266939ad77e2 | 実親・旧履歴、表示、正規登録と投票 |
| T12-STOP-021 | 9dbe33b248c968ab4810c83b17919a9100617c26 | IBD負荷時の異常終了原因と実動再確認 |

## リリース判定と復旧

独立レビュー後、同一ソース・ツリー・Cargo.lock・toolchain・features・埋込commit・成果物SHAを照合。未解決の入力保護、再編・旧DB互換、通信、署名条件、実ノード差、連続運転と性能の判定を残す。未検証差分を含む版はFenceしない。合格版のログと成果物を読み取り専用で別保存し、以後は新しい候補番号を使用。

現時点で公開環境を変更していない。復旧先は現行公開2b67d21d62e08d232139eed1afa4c9e1469e9e29 と対応する更新直前の検証済みDB世代。公開前に配布ダイジェスト・同世代のDBとjournalを確定し、[DB移行手順](../devnet/testnet12-linux-db-migration.md) の隔離復帰試験を通す。異常時は展開を停止、該当ログとDBを保全し既存承認手順で復帰。互換未確認DBを旧版で直接開かない。4台で同一選択親、状態根、会計、未決義務、通信を確認する。公開・署名・資金操作・QF1解除は別途承認。公開後の結果は同じIDで再収集する。
