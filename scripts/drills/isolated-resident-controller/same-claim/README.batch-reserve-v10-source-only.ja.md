# 置換期限の署名前検査 v10

既存Gen5の元5750/ROLE DAA、通常CLI、4台受理、最大16 childrenと確認2 childrenを維持し、残り置換の最小所要量を各stepのquote・署名前に確認する。条件不足では当該stepの新規署名・送信を行わず記録する。通常3 childrenは必要条件の下限であり完了保証ではない。

作者24ケースと独立24ケースがPASS。逆変換は元v9 bytes一致。再現用入力とreviewを `review-sources/batch-reserve-v10/` に保存した。source testsのtransport/authorityは明示fixtureでありnative実証ではない。運用helperはMacのEへcreate-newで配送しSHAを照合した。実batch/選択受理/MOE3/POSITIONの成否は別の実receiptで判断する。
