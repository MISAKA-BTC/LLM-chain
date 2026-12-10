# 通常登録の storage mass 修復境界

## ソースで確認した原因

元の owner0 funding は担保 `58,682,185,848,000 sompi` に手数料上限 `5,000,000 sompi` を加えた 1 枚である。native register-export は 1 input から担保と釣り銭の 2 outputs を作る。fee が 250,000 sompi のとき、釣り銭は 4,750,000 sompi となり、その小さい output が storage mass 842,105 を生じる。原イベント 00484 はこの理由で exit33、署名 0・送信なしで停止している。

固定 native ソース a614342e3e1f9f6b894407ab6ae8c76de5f4040a の standard transaction mass 上限は 480,000、通常の block mass 上限は 500,000 である。wallet quote の permitted は後者を比較するため、修復レビューでは computeMass / transientMass / storageMass のすべてを 480,000 以下と明示照合する必要がある。実際の native unsigned quote が各 mass と現在の consensus identity の最終的な値を提供する。

## 最小修復案の範囲

元の受理済み funding を変更・再送せず、owner0 に通常 top-up 100,000,000 sompi を 1 回だけ渡す。その実受理済み coin と元の funding の **exact 2 inputs** だけを native wallet の通常 self-send で消費し、output0 を `元の担保 +50,000,000 sompi` とする。fee 上限は各操作で従来の 5,000,000 sompi のまま。

| 段階 | native output の最低値 | storage mass のソース計算上限 |
|---|---:|---:|
| owner0 self-send の釣り銭 | 55,000,000 − fee ≥50,000,000 sompi | 80,000 |
| 修復 output0 による owner0 登録の釣り銭 | 50,000,000 − fee ≥45,000,000 sompi | 88,888 |
| 後続 owner1–3 の funding を担保 +100,000,000 とした登録の釣り銭 | 100,000,000 − fee ≥95,000,000 sompi | 42,105 |

上限は PQ output の plurality 2 と storage constant 10^12 に対する整数式による。この範囲では巨大な担保 output と input の項は切捨てで 0 となるため、元の失敗は floor(4×10^12 /4,750,000)=842,105 となる。これは storage だけの根拠であり、実 native quote の compute/transient 検査、署名前の再検証や実受理を代替しない。

追加 float は担保や fee cap の引上げではない。残余は通常釣り銭として維持する。420P の責任配分、最大8 active、元の ROLE blue5750 / release DAA2957 は変更しない。

## 必須の実行前検証

1. 元 funding 受理、top-up の実受理、元 owner/key/collateral、現 native source を SHA 付き原本で保持する。修復完了は別 typed receipt とし、旧 funding receipt や失敗 batch を成功へ書き換えない。
2. 4 台の native unsigned self-send quotes が同一で、inputs が元 funding と当該 top-up の 2 枚のみであることを確認する。native wallet は largest-first で選ぶため、別の大きい coin が存在した場合に単なる金額一致で通さない。保護済み coin、別 owner、bonded / reserved / immature の coin を含めない。
3. output0 の受取先・額・順序、output1 の釣り銭、正の fee と fee ≤5,000,000、すべての native mass ≤480,000 を検査する。通常 wallet send は exact quote を key load 前と sign 直前に再生する。
4. registration の exact funding を修復 output0 に限定し、元担保・owner・payout・operator possession・network/params・fee cap の既存 native 検証を維持する。
5. 各 intent / quote / sign の前に、実 source と残り有限操作数に対する v10 の reserve を確認する。source5698 で「残り通常10 + repair2 =12」の必要条件は 5698 +3×(12−1)+16 =5747 <5750。これは完了保証ではない。実 DAA は元 release2957 未満を別に照合し、blue から換算しない。
6. owner0 の通常 registration が実受理された後だけ、元 funding と当該 registration の exact completedPrefix2 を使い、v11 で残り9 steps に進む。top-up / self-send を元11登録 steps に偽装しない。

`wallet utxo consolidate` は key を読み署名する経路を含むため unsigned review の代用にしない。既存 `wallet quote-send` と `send --quote` の exact quote 経路を使う。

## 根拠と限界

`NATIVE_SOURCE_EXCERPTS.json` SHA-256 `0e09f5ab4b9c349a10c5066bb23e380bcb9939a275491be0ca5d32b0d8b926c9` に、8 ソースの full SHA、a614 git blob との一致、該当行の限定抜粋、原失敗イベント SHA `957cefb05541832e6cba26c1cd659d2fdedcd3d6a97c400a1b74b70c17bc916a` を保存した。公開 identifier の長大 argv は含めていない。

対象は bond_remote.rs の price/export、model_remote.rs の funding_of、wallet/send_quote.rs の select/prepare/permitted、wallet.rs の quote 再生、remote/bondreg.rs の 1-input body、mass/mod.rs の plurality/storage 式、constants.rs の storage constant、palw_mode_v2.rs の standard limit。本監査はソースのみ。署名・送信・native CLI・RPC・fleet・clock 操作は 0。新しい repair 実装の承認は、別途その固定 SHA と実 saved-quote fixture の独立検証に従う。
