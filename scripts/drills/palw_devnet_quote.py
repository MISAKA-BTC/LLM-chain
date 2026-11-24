"""Read the native price for a measured P200 workload before starting Studio."""
import json
from pathlib import Path
import time

from protected_claim_observation import require
from protected_registration_workflow import chain_identity, write_new


# Native PalwFpWorkerResultV3 from the archived Studio job fp-job-5853ff54e729b614.
# This read-only price probe uses its measured workload. The gateway quotes the new job separately.
REFERENCE_MODEL = '7a2616b4b132946d21b1d396c0a82f69a144fb7f692394314efb35e3f8bff1f231b857f174e1165ad92c65ce742e1bcc57dfb11e1e5eab02b67b8cf87436c625'
REFERENCE_PROMPT_IDS = [1, 4093, 198, 26226, 260, 985, 42, 1296, 28, 1876, 28, 2, 198, 1, 520, 9531, 198]


def price_probe(client, model, executor):
    require(model == REFERENCE_MODEL, 'reference price workload belongs to another class')
    return client.call('getPalwFreePromptPrice', dict(classId=model, promptTokenIds=REFERENCE_PROMPT_IDS,
                       promptTokens=len(REFERENCE_PROMPT_IDS), decodeTokensExecuted=1, workLeaves=85938,
                       accountingPayload=[], answerTokenIds=[], bond=executor))


def quote_status(quote):
    if not quote['available']:
        return 'unavailable'
    if quote['priced']:
        return 'priced'
    # T12 exposes this native enum as debug text. Only this exact budget reason can mature with DAA.
    refusal = quote['refusal']
    if ('BondBudgetExhausted {' in refusal
            and 'why: "the model\'s block opportunity P_m is used up this allocation epoch (ADR-0177, RFC-0015 §8.5.5)"' in refusal):
        return 'waiting-for-model-block-opportunity'
    return 'refused'


def await_quote(config, output, chain, clients, executor, step):
    model = json.loads(Path(config['studio']['settings']).read_bytes())['node']['free_prompt']['tir_class_id']
    deadline = time.monotonic() + config['studio']['timeoutSeconds']
    first_wait = output / 'before-inference-price-wait.json'
    while time.monotonic() < deadline:
        tips = [chain_identity(c, chain)[0]['sink'] for c in clients]
        quotes = [price_probe(c, model, executor) for c in clients]
        if len(set(tips)) != 1 or any(c.call('getBlockDagInfo')['sink'] != tips[0] for c in clients):
            step()
            continue
        require(quotes[1:] == quotes[:-1], 'native reference price differs on the same selected tip')
        quote = quotes[0]
        if quote['available']:
            require(quote['chainPoint'] == tips[0] and quote['networkDomain'] == chain['networkDomain'],
                    'reference price belongs to another point or domain')
        status = quote_status(quote)
        row = dict(status=status, sink=tips[0], model=model, executor=executor, peers=quotes)
        if status != 'waiting-for-model-block-opportunity':
            write_new(output / 'before-inference-price.json', row)
            require(status == 'priced', f"native workload price {status}: {quote.get('refusal')}")
            return
        if not first_wait.exists():
            write_new(first_wait, row)
        step()
    raise TimeoutError('native model block opportunity for the reference Studio workload')
