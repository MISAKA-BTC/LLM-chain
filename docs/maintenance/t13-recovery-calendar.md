# T13 初回復旧の日程と配布版

[規則](../rfc/0006-tb1-randomness-and-release.md)と[判断](../adr/0006-threshold-randomness-and-custody.md)。対象は新規Genesisの初回共通復旧。既存Testnet12のDAA 37,616には変更なし。公開用の `public_edges::APPROVED` は空であり、未承認の網で移動量を指定しても発効できない。

## 事前準備と確定

1. 固定した同一コミットでノードとCLIを作り、配布前後に各ファイルのSHA256と40桁の版を照合する。4席のJSON wRPCを別々のループバックポートに安全に転送する。相手の識別子とポートを事前に対応付ける。P2P識別子やバージョンの自己申告だけでは配布物の真正性や運営主体の独立性を証明できない。
2. 事前に実際の費用を見積もり、独立した未使用入力を5件準備する。JSONの `carrier` は復旧搬送用。配列 `seats` は承認本文の4所有者と同じ順で、各要素は `operator`（64バイトの16進表現）、`p2pId`、`port`、`fee` を持つ。`carrier` と `fee` の各値は `address`、`transactionId`、`index`、`minimumSompi`（見積額、正の整数）を持つ。鍵や認証情報を含めない。見積額はローカル検査の下限。実支払では原資、手数料、署名権限を再確認する。
3. 規則自体の有効化後に、旧席の未署名審査原本（本文、後継4鍵の拘束、旧計画）から `misaka mining prepare-tb1-recovery --template original.bin --readiness roster.json --daa-shift D --blue-shift B --output-packet proposed.bin` を対象網で実行する。DとBは独立の非負整数。4席の同期、入力、候補、残り枠が一致した場合に限り新規ファイルを作る。将来の受付開始を使う予測には現在の候補Blueを使う。時計が進めば再検査する。予定時刻の収録を保証しない。
4. 同じ原本の識別子を審査する。各旧席の `mining authorize-tb1-recovery` に `--readiness roster.json` を指定する。現地の選択親が4席と一致しなければ署名しない。差異は署名前に解消し、署名後の原本や一回消費の記録を消さない。復旧の発効点を選択親で確認した上で実候補を再検査し、選択受理と予約の可視化を待って所有者の同意と登録へ進む。収録機会が不足したら停止する。既存の責任は元契約に従う。

## 受入検査

運用監視下で外部キャッシュを `CARGO_TARGET_DIR` に指定する。`python3 scripts/ops/t13_release_pair.py --commit SHA --probe PROBE --case baseline --output REPORT` のPROBEは同一ソースのutilsビルドスクリプト実行ファイル、REPORTはcheckout外の新規ファイル。通常のソース検査と資源監視を併用する。モードの環境変数は直接指定しない。

- 無変更とコミットのみの比較は同じホスト・設定・依存・ツリーで `unchanged` と `revision` に `--baseline REPORT` を付ける。合意コアや共通ライブラリの再生成は不合格。
- 日程だけの場合はCargoを起動せず、両バイナリのSHA256が不変であること、異なる未署名原案と承認済み原本を区別できることを確認する。空DB・既存DB・再起動・再編・IBDで同じ確定記録、消費状態と未決責任を照合する。
- 規則変更は `rules` で対象の再生成を確認する。Cargo成果物、経過時間、最大メモリ、環境を保存する。小規模試験 `python3 utils/tests/release_pair.py` の時間は配布版の評価に流用しない。
- 隔離運転は[全46項目](../devnet/verification-46.md)を同一会期で記録する。特にA01、A06〜A08、D11では期限直前・飛越・重複・再編・原本不足・再起動後の拒否と再開条件も記録する。

準備結果の `calendar` には選択親、実候補、判定用の各時計をDAA、Blueの順で返す。`awaitingSelectedActivation` が真の間は旧席による原案の審査までに留める。`inclusionWindow.spareDaa` と `spareBlue` はそれぞれの最後の候補までの余裕であり、0はその軸の最終候補を示す。将来のブロック数や所要秒数として扱わない。
