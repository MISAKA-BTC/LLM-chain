# Codex④ 再開Goal　モデル認可から初回有償EXEC、通常配賦への移行

LLMarket T13のMainnetを想定し、Genesisモデルと新規BFT採択モデルの認可、初回配賦、初回有償EXECの一回消費、通常配賦への移行、停止・再開と復元を採択済みの通常経路で完成させる。全7モデルの認可と全6有償モデルの運用を対象とし、既存実装を追跡して不足分を修正する。モデル名、総数、上限値や発効点は契約・設定から解決する。

## 作業開始と分担

- [前回の納品](t13-mainnet-startup-handoff.md) 1191ab4899 は統合済み。基準リポジトリは /Users/wata/.codex/worktrees/llmarket-t13-integrated/LLMarket の codex/t13-integrated。2a807b6ce0 を含む最新の統合コミットから、新規worktree /Users/wata/.codex/worktrees/llmarket-t13-model-first-exec/LLMarket とブランチ codex/t13-model-first-exec を作成。既存ならその状態を確認して続行する。前回のブランチ・未コミット変更・他担当のステージは保持。開始時の40桁の基点を記録する。
- [PRINCIPLES](../PRINCIPLES.md)、[現行RFC](../rfc/README.md)・[同番号のADR](../adr/README.md)の0005、0007、0012 §§3.1〜3.5・4、0013〜0018、0020を照合。特に[採択と初回採掘](../rfc/0007-bft-model-admission.md)、[初回専用予算](../rfc/0012-bonds-budgets-and-slashing.md#first-paid-exec)、[停止と廃止](../rfc/0017-model-stop-and-retirement.md)を適用する。採択済み・未発効、提案、旧契約、隔離限定値を分ける。
- ④はモデルごとの認可と予算の発生・移管・一回消費・返還、これらの復元を担当。①は初回BASE起動、TB1通信、EXEC搬送、市場、全体統合。②は[Job単位の複数資源予約](t13-job-resources-goal.md)とworker。③はCLI・RPC・Wallet・Studio・WASM。共通の fast_jobs.rs、palw_state_v2.rs、起動設定や同期基盤を変更する前に関数単位で担当を記録する。④は既存の予算APIと合意遷移に集中し、他担当に必要な接続は引継ぎに明記する。

## 追跡する通常経路と完了条件

1. [Genesisの登録](../../consensus/core/src/palw_state_v2/canonical_ccu/genesis.rs)と[モデル認可](../../consensus/core/src/palw_state_v2/common_admission.rs)を起点に、Genesis、追加、旧市場、再認可を区別。提案・YES・市場開設・採掘適格・共同Ready・署名付き受付を別々に判定する。提案中の採掘・支出、既存の準備済み回への後付け、BFTを迂回する追加を許さない。係数1.0、BaseCompatible、公開保留を維持する。
2. [初回配賦](../../consensus/core/src/palw_bond_budget_v1/first_lead.rs)、[上場前準備](../../consensus/core/src/palw_bond_budget_v1/first_exec/plans.rs)、[初回有償EXEC](../../consensus/core/src/palw_bond_budget_v1/first_exec.rs)で、新規提案の原期限、提案ブロック、実加算、当期純控除、返還、前期繰越、使用済み履歴を照合。同時提案、重複、部分充当、満枠、未割当残高、NO・失効・停止を含め、通常配賦との合計が保存されること。予算待ちで投票・市場開設や別モデルの補充を止めない。
3. 共同Readyと原資が揃ったモデルは採択を反映した最初の正規受付機会を使えること。[有償Job](../../consensus/core/src/palw_state_v2/fast_jobs.rs)の見積、署名付き受付、共有EXEC、通常枠への切替を追跡し、見積で消費せず、同一モデルの初回分を二重取得できないようにする。採掘枠、初回有償EXEC、市場の初期流動性を分離。低活動・未使用・使用済み・期末・同一DAAの複数選択点を含める。
4. 既認可モデルは追加のBFT投票・オンライン席・投票RPCに依存させない。通常開始を逃した場合は元契約で事前認証された非常計画だけを許す。MODEL_STOP発効後の新規受付停止、元契約の未決義務、再開可能な停止と恒久廃止、他モデルの独立進行を確認する。停止や再認可で初回予算を復活させない。
5. 選択枝のundo/redo、再起動、Pruned IBD、Archival再生で同じ認可元、原期限、会計期、残額、消費履歴に戻す。採択撤回、再合流、同じ先端への復帰、発効直前・一致・飛越を含め、履歴不足から新しい支出権を作らない。

## 成果物と制約

- 最初に既存コードと呼出元を読み、実装済み、接続不足、実値待ち、実動判定を分類する。通常経路の実装差分、正負と境界の回帰コード、静的照合、PLANS.md、docs/maintenance/t13-model-first-exec-handoff.md、ローカルコミットまで。引継ぎには各要件の根拠、入口、保存先、復元後の確認点、回帰名、残件、基点・終端・統合注意点を記載。
- [全46項目](../devnet/verification-46.md)を維持し、B01〜B03・B06、B13、C01〜C07、D11の同一会期での手順を渡す。採択有効点、最初の準備可能点、登録受理点、推論開始、Final、自然受賞、決済は別々に記録する。
- AGENTS.mdに従い独立作業を子エージェントで並行し、GPT APIは承認された合成例・公開可能な入力だけをプレビューと送信ハッシュで照合する。使用量、完了状態と採否を記録。型検査、ビルド、試験実行、実DB操作、実署名、資金操作、公開値の設定、発効、配備、pushは行わない。未承認のGenesis、鍵、資料、履歴を作らない。QF1のREVIEW_HOLDは維持し、T12・隔離専用値を流用しない。
