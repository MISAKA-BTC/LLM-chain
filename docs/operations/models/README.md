# モデル資材・採用・市場

登録済みモデルを使う場合、選択枝のclassと登録済みartifact rootにローカル資材を照合する。新規採用はMAD2のBFT決定・BaseCompatibleが必要。変換成功や保有者の申告だけで採用状態を変更しない。[モデル採用](../../rfc/0007-bft-model-admission.md) · [モデル資料](../../rfc/0010-materials-and-funded-delivery.md)

MOE3ではgenesisを含む全モデルの係数は1.0、モデルごとに市場は一つ。移行前の残高・支払・責任は元契約に従う。登録、配分枠、採掘資格、claimの成功、報酬決済はそれぞれの状態を確認する。[市場](../../rfc/0016-position-market-and-rewards.md) · [停止・廃止](../../rfc/0017-model-stop-and-retirement.md)

旧profileの変換例・入力形式は[追加runbook](palw-add-a-model-runbook.md)、[SDK](palw-model-onboarding-sdk.md)、[モデル要求](model-requests.md)に保存している。旧版の審査・MOE2市場・画像や動画profileを新規採用手順に用いない。[提供範囲](../../governance/post-mainnet-scope.md)
