# Requesting a model

File a [model request](../../../.github/ISSUE_TEMPLATE/model-request.yml) with the upstream model, license, revision, architecture, quantization, intended context, conversion owner and available resources. This records the request for developers and operators. Admission is recorded on chain.

## From request to admission

1. Identify the immutable descriptor, artifact and tokenizer, numeric profile, program, Readout, network and policy. Check the file digest and protocol root according to their respective encodings. For a previously registered artifact, use its existing class and root.
2. Check BaseCompatible, including supported kernels and bounded execution. Conversion and offline inspection provide technical inputs. Measurement attachments are optional. [Execution](../../rfc/0002-tensor-ir-kernels-and-runtime.md) · [Admission](../../rfc/0007-bft-model-admission.md)
3. For a new model, confirm a valid MAD2 BFT YES for the exact proposal, frozen roster and policy. Confirm effective registration on the selected branch. Under the current design this creates one MOE3 market in the same transition. Migration of an existing market preserves holders and outstanding liabilities. [Admission](../../rfc/0007-bft-model-admission.md) · [POSITION markets](../../rfc/0016-position-market-and-rewards.md)
4. Check the selected branch for active model status, the actual epoch allocation, available duty seats, funds and any stops. All models have coefficient 1.0. An existing market or an approved model may still have zero allocation. [Participation](../../getting-started/mining.md) · [Stop, resume and retirement](../../rfc/0017-model-stop-and-retirement.md)
5. Track a claim separately through G14, public Court, Final and the Ticket and settlement records. Reward allocation under MOE3 uses POSITION purchase budgets, liquidity and service payments as specified in [RFC-0016](../../rfc/0016-position-market-and-rewards.md).

For historical calculations use the original contract’s rounding, balances and units. Earlier MOE2 deployment instructions applied to additional-model markets and described a 30% purchase allocation. For current MOE3, the nominal split of a reward source is 50% for the Miner-side POSITION purchase budget, 20% for the liquidity-side POSITION purchase budget, 20% for the currency side of permanent liquidity, 5% for Panel and 5% for BFT. Use RFC-0016’s integer formulas for the actual amounts. [Model operations](README.md) · [Design and activation status](../../STATUS.md)

To reproduce an earlier conversion, consult the matching revision. The September conversion examples, hardware notes, family certification and MOE2 flow are preserved in Git. From a checkout containing the baseline, run:

```sh
git show 7461628a6:docs/operations/models/model-requests.md
```
