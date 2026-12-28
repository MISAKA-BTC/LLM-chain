# Codex④　RFC-0020　T13の網別設定と通常運転の開始条件

## Goal

T13の独立Genesisを前提に、採択済みのPALW機能がDevnet・Testnet・Mainnetで同じ通常経路に到達するよう、起動時と発効境界の契約選択、事前検査、再起動・同期後の再判定を実装する。隔離限定の機能や未承認の設定が有償運転可能と判定されることを防ぎ、同一契約で網によって異なる判定になる箇所を修正する。実装、回帰コード、静的確認、引継ぎ文書、専用ブランチへのローカルコミットまで完了する。

## 着手手順

- 統合元は `/Users/wata/.codex/worktrees/llmarket-t13-integrated/LLMarket` の `codex/t13-integrated`。統合基点 `61f1e406cfe6247d28a9f9e44fd5b542e74e341a` は④の `62be74fcbe`、②の `a3e6413d8f`、③の `32c9bff7c5` を含む。最新のコミット済み統合HEADでこれらの祖先関係を確認し、実際の基点40桁を記録する。
- 専用worktree `/Users/wata/.codex/worktrees/llmarket-t13-launch-readiness/LLMarket`、専用ブランチ `codex/t13-launch-readiness` を使用する。既存なら差分と担当を確認して保全する。旧作業ブランチから再分岐しない。統合先や他担当の作業ツリーを操作しない。
- [原則](../PRINCIPLES.md)、[RFC-0020](../rfc/0020-devnet-release-and-migration.md)の3網共通化7項目と自律運転7項目、[ADR-0020](../adr/0020-devnet-activation-and-document-governance.md)、[網間の同値条件](../devnet/network-parity.md)、[既存起動処理](t13-mainnet-startup-handoff.md)、[契約別認証](t13-credit-finality-handoff.md)、[T13資産保全](t13-asset-recovery-handoff.md)を照合する。全20組のうち起動と発効に関係する採択済み条件を一覧化し、既存実装を再利用する。

## 実装順

1. **通常入口を一本化する。** [daemonの設定解決](../../kaspad/src/daemon/startup.rs)の resolve、runtime_config、inspect、enrollment_params と [通常起動](../../kaspad/src/daemon.rs)、役務事前検査、[発効履歴](../../consensus/core/src/config/params/mainnet_activation.rs)を追跡する。各入口が同じ解決済みParams、Genesis、params ID、schedule ID、契約版を参照するようにする。初期登録、通常起動、再起動の間で設定の再読込や暗黙の既定値による差があれば解消する。
2. **運転の可否を段階別に返す。** 配布設定・Genesis担保・モデルとartifact/TIR・役務と資源・有償Job・G14/Court・GC2/Minimal・報酬・毎秒EXECと市場・Falconの登録と支出について、適用契約、発効境界、足りない入力、判定根拠と再開条件を共通の型で返す。運転前に判定可能なもの、選択状態待ち、発効待ち、隔離限定、非該当、未採択、異常を区別する。既存の事前検査から読み取れるよう接続し、診断だけの独立スクリプトで終えない。秘密情報を表示しない。
3. **通常経路の差を修正する。** 網名、試験機能、専用時計、固定Blueに依存して採択済みの通常契約を誤選択する箇所を特定し、契約と適用時点の共通判定に接続する。要求した有償役務の不整合は書込DB・鍵・課金・worker開始前に拒否する。従来の正当なhash-only起動や、独立して運転可能な役務を巻き込まない。未発効機能のために全ノードを停止しない。
4. **同一網の履歴を復元する。** [管理履歴](../../consensus/src/consensus/factory/mainnet_history.rs)と現在の選択枝を照合する。発効前・境界・飛越・後退、切替前に受理済みの契約、同一高の別枝、取込中、Pruned・Archival復元後を扱う。履歴の欠落・破損・別Genesis混入を区別し、古い許可を使い回さない。設定の指定だけで将来の当選・合意・資金確保を保証しない。
5. **回帰と引継ぎを作成する。** 同一条件での3網の成功・保留・拒否、Genesis混入、部分設定、未承認値、旧契約再生、初期登録との一致、発効飛越、再編、同期中断・再開を通常関数の回帰コードで網羅する。PLANS.mdと `docs/maintenance/t13-launch-readiness-handoff.md` に要件→通常入口→消費先→保存と復元→回帰名→未実測条件を記録する。[全46項目](../devnet/verification-46.md)を次会期の対象に保つ。未接続があれば関数、必要な入力、理由、担当と再開条件を具体化する。

## 担当境界と完了条件

- ④は網設定、起動、発効判定、管理履歴の整合を担当。①がTB1・EXEC・市場・EVMプール・全体統合、②がFalconと独立復旧、③がクライアント・RPCを担当する。各機能の本体と署名条件を再設計しない。共有ファイルは関数単位で分担を記録し、他担当部分への接続が必要なら正確な呼出先と入出力を①へ渡す。
- T12からの資産・履歴・DB・IBD移行は対象外。既存網の読取互換は保つ。公開Genesis、実額、鍵、監査証跡、発効値を創作しない。隔離用復旧搬送、非報酬QF1、未採択の規則を公開契約に転用しない。REVIEW_HOLDを維持する。
- AGENTS.mdに従い独立作業は子エージェントと分担し、GPT APIは公開可能な合成例・抜粋だけで利用実績と採否を残す。差分・Rust構文・呼出先・最新統合版との仮マージを静的確認する。型検査、ビルド、試験実行、実DB・鍵・署名・資金操作、公開発効、配備、実マージ、pushは行わない。
- 最終報告は基点・実装末尾・引継ぎ末尾、変更ファイル、追加回帰、競合、残件を記す。承認待ちと実装不足を区別する。実装の完了、実動の合否、Mainnet公開の可否は個別に報告する。
