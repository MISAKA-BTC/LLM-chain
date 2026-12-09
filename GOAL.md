/goal

PALW_AUTONOMOUS_MINING_RFC_POLICY.md の改訂方針を現行RFC・ADRに反映し、Mainnet・Testnetの通常経路で、登録からPALW受賞まで各担当が自律的に進行・再試行・復元・終端できるソース実装を完成させる。単一エージェント、単一worktree。最新の実装と未コミット差分を再利用する。今回の主目的は仕様改訂と実装であり、個別Devnetの成功を手動操作で作ることではない。

## 0. 基準と作業境界

AGENTS.md、docs/AGENTS.md、PRINCIPLES.md、現行RFC/ADR 20本、GOALS.md、PLANS.md、分析書を読む。分析対象commit 88501446af6a73820979581c89bbf532aecb8577 は比較基準であり、現在のHEADへ強制resetしない。最新差分の実装済み部分を再実装しない。今回の承認は下記の文書改訂と実装に限る。署名閾値、料金、資金権限、容量・期限の数値など追加判断が必要な事項は根拠付きで記録し、独立部分を継続する。

最新添付の第2有償登録はEXEC close blue 3642、freeze 3649、release batch 3651、certificate 3652、認証観測3653、PANEL close 3654。最小Original候補3654は厳密な締切未満を満たさない。これは過去の記録であり現在の実ノード状態と断定しない。旧登録の期限・seedを変更して救済せず、正規の終端と新roundへ接続する。

## 1. RFC・ADRを先に改訂（P0）

分析書§4–13に従い、既存の本文・対応ADR・索引・仕様実装対応表を更新する。新RFC体系を作らない。

- RFC-0006 §6.1/7/9、0014 §3–5・期限別共有容量：日程の成立性、時計、依存、搬送予約、拒否、未成功終端。
- RFC-0019 §2–5/11：既存の各担当の発見・引渡し・再送・費用・型付き診断。
- RFC-0004、0008、0009、0015 §11、0016：有償slot、G14、Final、元Ticket、原資、受賞と経済成熟の接続。
- RFC-0018 §5/7/8、0020：契約別保存復元、非巻戻しjournal、無人連続運転・障害試験。RFC-0011/0012のDAG認証・責任・回収は維持する。

合意変更とローカルworker改善を区別し、必要な契約版・policy/fence・移行を定める。未採択の別提案まで採択済みとしない。仕様節と実装入口の対応をPLANS.mdに記録する。

## 2. 日程成立性を通常受付へ実装（P0）

qualification、stage_capacity、release_batch_carrier、qf1_original_carrier、paid_submission、paid_hex64を追い、共通の正規計画検査を再利用・拡張する。

PREPARED/計画で全体、個別登録・EXEC closeで残余窓と既予約を検査する。安定性/freeze、share公開、batch、certificate用途受理、認証付き観測、実推論、Original包含、PANEL closeの依存関係を含む。並行可能な段階は並行として扱う。最小正常経路が成立しない計画は部分予約なしで拒否する。

header DAA/blue、認証state_at、candidate DAA/blue、selected-parent辺数、ローカル時刻を別に扱う。親状態commitmentによる可視化遅延を日程へ含める。candidate_blue < 元PANEL closeを維持する。実推論速度を各ノード固有の合意値にしない。期限内包含の保証は合意上の根拠と進行仮定を明示し、保証できない場合は供給不足・未成功処理に接続する。署名済みPANEL closeの変更や既知seedの再利用は禁止。

## 3. 通常workerの工程間接続（P0）

HolderService、serve_mining_requests、scheduled_mining_close、release_packets、common_control_ready、既存P2P/RPC、CLI Mine/Replay/Final/Award、資料PublicScanを利用する。単にコマンドを並べた試験scriptを通常実装としない。

各担当に以下の引渡しを接続する。
1. Miner/client：認可・資材・配分・資金・成立する日程から登録を生成し公開前固定。
2. 元TB1 holder：受理済みcloseを発見し、元gate/assignment/round/freezeでshare公開。世代交代後も未完了義務を追う。手動release-requestだけを開始条件にしない。
3. publisher/relayer：有効shareからbatch/certificateを作り、用途受理まで追跡する。
4. Miner：認証済みcertificate・元slot・残余窓を検出し実推論、四Root、自然当選、Original提出。
5. 元PANEL holder/publisher：正規の独立PANEL公開・certificate。選出Panel 1席：元dutyを発見し完全再実行、承認又は直接反証。
6. 正規Final提出者：元承認・責任・未決Court条件を満たすとcarrierを作成・提出・追跡。
7. 受賞builder/producer：Finalと元Ticket・元Miner/Panel lot・Court・原資・予算・期限を検査し受賞を生成。
8. 資料供給者・監視者・Node：事後義務、局所反証、裁定、実回収、責任終端を独立進行。

同じ署名権限・定足数・合意入口を使う。受理済み義務を現在世代の予定表だけから探さない。通常daemonで自動発見・実行・再送・復元できるよう接続する。署名を持たないNodeに他者の承認を代作させない。

funding.rs/common-fees.json等の既存費用制約を再利用し、許可された用途・支払元・上限の範囲で継続する。費用不足は診断・安全停止し、他者資金や責任Bondを使用しない。手動request/fee入力の作成を通常運転の必須条件に残さない（有限の事前許可資金を使うことは可）。

## 4. Court期限別共有予約の統合（P1）

admit_shared_winner_service_at、service_occupancy、validate_service_vector_snapshot、private_moe2_settlement、deadline_calendar、candidate_carriageを照合する。周期turnの2位相が受理できるだけでは採択済み期限別共有仕様の完成としない。

周期方式が仕様を満たす範囲と不足を示し、不足する期限別予約・段階依存・最遅反証・保持stockを既存calendar部品で通常受付へ接続する。1ブロック1主要markerと共通タグ集合を維持する。TB1/Courtのcompute/transient Massとmarkerを双方向に保護し、異単位の検証量やbytesを加算しない。全当選slot、既存義務、通常取引保護を考慮し、バッチ全体で原子的に確保する。CLI、close、Original付替え、template、block受付、供給記録、解放、importを同じ契約にそろえる。

既存旧契約の専有権・期限・責任を保全する。空枠経過を供給成功と扱わない。隔離profileの約145万DAAを通常網の容量値にしない。期限や位相数の単純拡大で完成としない。9 MiB TB1枠、新Gas、全軸換算、新Court役割、ZK等を再設計しない。

## 5. Final・受賞・終端（P1）

既採択RFC-0015 §11を通常生成・搬送・復元へ接続する。正規G14 Final後、元Ticket一回消費、受賞receipt、原資拘束、予算消費を原子的に行う。元Miner/Panel責任lotを受賞時にも検査する。30アンカーや事後責任期間を受賞待機へ戻さない。DAG認証条件、経済成熟、支出/export制約は維持する。

通常profileの原資発見・取得・不足時の再試行を明確にし、paid_devnet_source/private_sourceの専用BASE経路を通常網の必須条件にしない。元Ticket再抽選、循環原資依存を作らない。通常網で未定義の原資契約があれば該当部分と必要な採択を明示する。

期限切れslot/Ticketは元契約で正規に終端し未使用予約を一回解放する。未受賞を受賞消費やburnにしない。採掘不能でもTB1公開義務・資料・Court・責任回収を放棄しない。解除済みlotを復元しない。

## 6. 自動復旧と型付き診断（P1）

通知と有界な状態再照合で未完了義務を再発見する。receipt/予約/会計は選択枝に従いundo/redo/import、署名lock/share曝露は非巻戻しjournal、cursor/queueは再構築、outboxは元署名bytes・入力・対象を保存する。reorg時は依存処理を停止し元署名scopeを確認する。二重署名・二重消費・二重予約・二重解放を防ぐ。

 tb1_certified_exec等のNone集約を原因別の診断へ接続する。公開下限未到達、certificate未生成/未包含/未可視、tip/freeze不一致、share不足、資金不足、marker競合、締切超過、供給不足を区別する。元契約、state_at、candidate時計、期限、次動作を返す。RPC/mempool/本文包含/用途受理/選択枝/経済成熟を別状態として扱う。

## 7. 検証準備と完了判定

分析書§11の受入条件を対象回帰へ対応付ける。少なくとも時計境界・親状態の可視化・締切同値拒否・成立不能計画の原子的拒否・blue飛越・同一DAA、世代交代、再起動、署名再送、reorg、期限終端、費用不足、Court/TB1競合、複数Claim、G14/Final/受賞・会計を対象とする。試験コードとfixtureを実際の通常入口へ結ぶ。単独部品試験だけで完成としない。

本Goalの第一段階はRFC/ADR改訂と通常経路へのソース接続、試験コード、静的差分確認まで。既存AGENTS.mdの明示ビルド許可規則に従い、許可前はcargo check/test/build、rustc、実ノード起動を行わない。実装が揃ったら変更範囲・対象binary/features・回帰計画・残る判断を提示してビルド許可を求める。許可後は一括して対象回帰と必要なビルド、隔離4ノード検証へ進む。公開網操作は今回の範囲外。

最終実証は、初期鍵・モデル・認可・費用設定後、通常workerで登録から受賞を自律実行し、先行Claimの責任期間中に後続Claimも受賞すること。controllerは時計、障害注入、観測に限定。手動certificate生成、producer切替、stage選択、再起動を成功トリガーにしない。restart/reorg/通信遅延から復旧し、4ノードの選択枝・state root・予約・責任・Ticket一回消費・会計が一致することを確認する。通常時間profileと高速Devnetを区別する。起動manifestはbinary/feature/digest/genesis/params/clockを照合し、通常網に試験時計を持ち込まない。

GOALS.md・PLANS.mdへRFC/ADR節、実装入口、変更ファイル、対象回帰、未接続箇所、契約境界、通常網/Devnet区分を記録する。文書改訂済み、ソース実装済み、コンパイル済み、試験済み、4ノード実証済みを別々に報告する。未実行を成功扱いしない。実装段階の終了はMainnet準備完了の宣言ではない。
