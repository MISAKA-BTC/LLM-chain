# T13 初回構成の資料保全と撤去台帳

設計版 `ec5cc443bb`。Testnet12.1候補、初回Mainnet、同一規則の隔離検証に適用。旧Testnet12と既受理の署名済み契約は元の規則を使う。実行結果は統合ルートの `evidence/t12-devnet-succession` に分離する。

通常Nodeの専用モデル本体、全TRACE、全中間テンソルの常設予約は **0バイト**。これは契約上の専用予約を指す。合意DB、履歴、Court受付余力、有界の局所検査、再編・IBD、取引・市場・TB1の資料は別に必要となる。同じプロセスが採掘、G14、Gate C、資料供給を引き受けたときは各役務に必要なキャッシュと支払原本を保持する。役務を停止しても未解決の責任は消えない。

## 撤去と残存境界

|判定|調査対象・呼出元|理由と影響|確認|
|---|---|---|---|
|REMOVE|CLI `PalwCmd::TraceCache` → `Action::Fetch`、通常Node用の完全コピーの作成、欠損片のhard link補充、復元先への昇格、成功時の常設化表示|全TRACEをClaimごとに再配置する旧経路を削除。通常Nodeの起動処理から呼ぶ必要もない|旧サブコマンド拒否、成功・失敗時の一時ファイル消去、別参照の保護|
|KEEP|同CLIのServeとVerify、`provider_archive::ProviderArchiveV1`、`panel_archive::tcp_meter`|第三者が明示的に指定する原本照合。上限付きで取得し署名、四Root、選択履歴を検査する。作業ディレクトリは検証ごとに破棄。反証は従来の公開要求・直接申立経路を使う|取得先の切替、残予算、読取pin、再読|
|LEGACY|Collect → `gc2_trace_cache_release`、`ordinaryTraceCacheRelease`、`cacheOriginalBlock`|以前に作られた通常Node用コピーの解放にだけ使う。新しい保存先を作成しない。選択先と確定先の照合、再取得と再読、排他、中断回復を維持|旧退避名の再開、未知ファイル拒否、他のhard link保護|
|REMOVE|専用Hot・Cold、長期分割符号化、専用の登録・報酬・修復・再配置・予約、新規72時間公開反証|統合対象のソース、Cargo依存と設定にこれらの専用実装を確認せず。旧設計の初回必須と読める記載を整理。未導入の機能はコード削除件数に含めない|依存名・識別子走査、各20文書の検査|
|SHARED|通常Nodeの `daemon.rs` → `palw_retention`、`storage_capacity`。配信先指定と再取得、低容量停止、`gc2_bootstrap`|前回起動時の役務の保全、原本再読、支払と復旧のため残す。TIR shardは計算分割。TFO3のcold-storage-windowは過去の受領確認用|退避中断、最終参照と再編、IBD|
|LEGACY|旧Panelの72時間ファイル整理、`palw_model_benefits_v1` の旧特典|前者は生存ピンを尊重する古いファイルの掃除、後者は既存の約束。公開反証の時計を決めない|旧契約保持、公開窓の独立検査|
|KEEP|Miner・検証担当の認証済みopening、`provider_archive_staging`、`managed_archive_gc`、`native_trace_archive_v39`|未完の供給と旧全量契約、裁定再現に必要な部分を残す。新規の通常Nodeへ強制配布しない|引受者側の不足、供給失敗、未決資料、再読後の回収|

## RFC・ADR 対応表

番号は同じ番号のRFCとADRに対応する。実装名は各ファイルまたはモジュールを指す。分類は資料保持に関わる部分に限定した静的な確認であり、網上の合格判定は別に記録する。

|番号|判定|確認する実装と境界|回帰・観測|
|---|---|---|---|
|0001|KEEP|PRINCIPLES、palw_gc2、規則版と原契約の区別|設定一致、未発効|
|0002|KEEP|palw_tb1/split_filing、認証済み入出力から局所演算だけ再計算|不一致と開示不足|
|0003|KEEP|palw_fast_final600/offer、palw_tokenizer_registration_v1、元条件・入力・実長|別Job、版違い|
|0004|KEEP|palw_security_certification_v1、仕事とTicket、乱数・四Root|別の原本や署名の拒否|
|0005|KEEP|palw_qf1、qf1_original_carrier、モデル断片と認証経路|再実行、REVIEW_HOLD維持|
|0006|SHARED|fast_vss、carriage_block、選択済みShare、公開期限、担当署名|1席停止と受理子|
|0007|KEEP|palw_public_model_source_v1、palw_model_registration_v1、hf_artifact、固定revisionとartifact root|別版、取得不能、BFT決定|
|0008|KEEP|minimal_review_gateway、palw_minimal_review_v1、G14正規1席|完全再実行と署名|
|0009|KEEP|court6h、court_v3/upload、実供給からの半開6時間、期限内申立の保護|端点、部分供給、再編|
|0010|SHARED|trace_cache、panel_material、供給原本と受領記録|通常コピー撤去、直接要求、供給者照合|
|0011|KEEP|palw_minimal_review_v1、独立Gate C一席、署名済み結果とWorkの従来の確定規則|役務の混同拒否|
|0012|KEEP|court6h_material_payments、court_v3/settlement、引受済み原資・返金・担保|支払重複、再読、解放|
|0013|KEEP|palw_work_target_v1、既存のWork計数。保管量に計算信用を付与しない|再計算結果と既存計数|
|0014|SHARED|SCHEDULE、stage_capacity、court6h_shared_stock、処理・物理保管・既存予約の区別|予約競合、署名、全Mass|
|0015|KEEP|moe3_award、成熟と既存の決済原本|未成熟・再編時の資産照合|
|0016|SHARED|palw_model_market_v1、TB1市場原本とPOSITION|売買・残量・返金・再起動|
|0017|KEEP|palw_bmr1、モデル登録と停止。配布元削除時は正規BFT停止を要求。既存債務は存続|停止前後の新規受付と再編|
|0018|SHARED|palw_retention/retire、managed_archive_gc、gc2_bootstrap、最後のpinと原本解放|中断、再読、PrunedとArchival|
|0019|LEGACY|既存コピーの回収RPCとCollectに限定。通常の進捗・原因表示は維持|旧世代、別branch、誤削除拒否|
|0020|KEEP|verification-46、試験台帳、実供給開始時刻と決済の別判定|同一候補・同一会期の46項目とTB1追加6群|

## 裁定と回収

`court_v3/upload::measure_selected` は選択済みのcase、generation、分割番号、支払者、各digest、長さと演算座標を照合する。単片は借用し、複数片だけ検査中に連結する。検査用メモリは関数を抜ける時点で解放する。申立、原署名、既受理の片、根拠、未決担保、支払記録は解放しない。再検証が成立するまでは、同一Claimの別事件や再編で必要なコピーを保護する。物理原本の回収には元契約の解放条件と既存journalの再照合を要する。通常Nodeに残る履歴と役務担当の実ディスク使用量を別々に測定する。

## 未実証

実網でのHF削除とBFT停止、全役の独立再実行、公開反証・局所裁定後の物理回収量、通常Nodeだけの実使用量、両IBDと再編後の資産一致は8台で確認する。テストや静的走査を実動証跡に換算しない。

`python3 docs/maintenance/check_t13_retention.py` は20組の対応、Rust・Cargoの専用識別子、CLIの撤去箇所、固定revision・再実行両席・3つの6時間定数の変更を検出する。名称の異なる同等処理や実際の容量は別途呼出元と実測で照合する。
