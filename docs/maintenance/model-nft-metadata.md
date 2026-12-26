# LLM model NFT の画像を承認して表示する

[RFC-0007 §2.1](../rfc/0007-bft-model-admission.md#model-nft-display) に対応する表示機能。正規モデル ID の画像を、Native POSITION ウォレットとエクスプローラーのモデル一覧・詳細に表示する。新しい NFT の発行、モデル採用、トークンの移転は行わない。画像のないモデルも従来どおり操作できる。

## 入力と権限

- 現在の委員名簿と対象モデルの認可、MOE3 市場を選択台帳で確認する。旧 line ID や ticker は指定できない。
- 画像は静止 PNG 1枚、128 KiB 以下、1〜512画素四方。8 bit グレーまたは RGB、アルファ可、非インターレース。IHDR、連続する IDAT、IEND のみを含める。パレット、付加チャンク、外部参照、SVG は対象外。
- Unix 版 `misaka` と同じネットワークの対応ノードを使う。例の `$m` は小文字128桁のモデル ID、`$tip` は実行ごとの現在の選択 sink。既存の接続設定を指定する。各段階で選択先端を更新し、原案の anchor と署名対象は固定する。
- `$begin` は表示開始 DAA、`$end` は終了 DAA（含まない）。開始は anchor 以後、終了は当該委員の任期と当該 revision 区間の終端の早い方まで。区間をまたぐ場合は次の revision を別に審査する。

## 提案と審査

```sh
r=$((begin / 86400 + 1))
misaka mining model-metadata prepare --model "$m" --pinned-block "$tip" \
  --name "SmolLM2" --symbol SMOL --description "SmolLM2 1.7B" \
  --image-png icon.png --revision "$r" --valid-from-daa "$begin" \
  --valid-until-daa-exclusive "$end" --out draft.json
misaka mining model-metadata inspect --model "$m" --pinned-block "$tip" \
  --input draft.json --extract-png review.png
```

各委員が画像原本、モデルと artifact、表示文字列、委員世代、有効期間、画像ダイジェストを確認する。表示名だけで判断しない。人が承認した検査結果の `message` を `$message` に指定する。

## 各委員の署名と集約

各席の管理者が自分の席番号 `$slot` と既存の委員鍵保管ディレクトリ `$custody` で実行する。委員鍵や署名履歴は配布先へ渡さない。同じ鍵・対象・世代・revision では署名記録を保存し、再実行時は同一の完了票だけを再利用する。未確定の署名記録を消して再署名しない。

```sh
misaka mining model-metadata sign --model "$m" --pinned-block "$tip" \
  --draft draft.json --approved-message "$message" --slot "$slot" \
  --directory "$custody" --out "vote-$slot.json"
```

以下は4席のうち異なる3席から承認を得た場合の例。全コマンドで出力先は未使用のパスを指定する。

```sh
misaka mining model-metadata assemble --model "$m" --pinned-block "$tip" \
  --draft draft.json --vote vote-0.json --vote vote-1.json --vote vote-2.json \
  --out "$m.json"
misaka mining model-metadata inspect --model "$m" --pinned-block "$tip" --input "$m.json"
```

## 配布と確認

1. 配布物は完成した `<modelId>.json` のみ。各対応 RPC ノードで管理下の絶対パスを `MISAKA_MODEL_NFT_DIR` に設定する。ディレクトリはノードから読み取り専用とし、秘密資料を置かない。環境変数はノード起動時に渡す。
2. 各ノードで `quorumVerified` と期間を検査する。開始前のデータは別名で待機させ、`active` が真になった後、同一ファイルシステム内の rename で配置する。起動済みノードは読み出し時に再確認する。ノード間での自動複製はない。
3. `getPalwFenceSchedule` の `view=model-nft-metadata`、`key=<modelId>` を問い合わせる。`available` と `found` が真で、`viewJson` が対象 ID、選択先端、画像ダイジェスト、有効期間と一致することを確認する。委員用の `view=model-nft-scope` には `key=<modelId>:<anchor>` を使う。
4. `web/misaka-options` の `#/position` と `contrib/misakascan-t12` の `#/registry`、モデル詳細で確認する。各静的サイトに `model-nft.js` を同梱する。管理者が信頼できる RPC を使う。画面自体は委員票を再検証しない。
5. 配布物なし、失効、委員交代、選択枝の不一致、データ破損では新しい照会に画像を表示しない。画像を取り下げる場合は管理する各配布先から外す。既に配布済みの有効な票を他のノードで一律に取り消す仕組みはない。
