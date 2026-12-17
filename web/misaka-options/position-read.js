// Read-only, implicit-tip account form. Explicit-parent SDK reads stay pinned.
(function (root) {
  'use strict';

  async function read(rpc, params, current) {
    async function tip() {
      const { sink } = await rpc('getSink', {});
      if (typeof sink !== 'string' || !/^[0-9a-f]{128}$/i.test(sink)) throw new Error('Invalid selected parent');
      return sink;
    }
    let parent = await tip();
    for (let attempt = 0; current(); attempt++) {
      try {
        const view = await rpc('getMoe3Position', { ...params, parent, bondTxid: '', bondIndex: 0 });
        if (view.parent !== parent || view.model !== params.model.toLowerCase() || view.quantityProfile !== 'MOE3' || view.decimals !== 8) {
          throw new Error('POSITION response differs from the requested parent, model or quantity profile');
        }
        return { parent, view };
      } catch (error) {
        const d = error.diagnostic;
        if (attempt || !current() || d?.code !== 'NativeUnavailable' || d.retry !== 'AfterStateChange' || d.parent !== parent) throw error;
        const next = await tip();
        if (next === parent) throw error;
        parent = next;
      }
    }
    return null;
  }

  function describe(error) {
    const d = error.diagnostic;
    if (!d) return error.message;
    const detail = JSON.stringify(d, null, 2);
    if (d.code === 'NotFinalized') {
      return 'Balance unknown. Check whether the MOE3 market exists and is active at this parent.\n' + detail;
    }
    if (d.code === 'NativeUnavailable') {
      return 'Balance unknown. The selected ledger is unavailable. Refresh the account after the node updates.\n' + detail;
    }
    return detail;
  }

  function track(form, output) {
    let generation = 0;
    form.addEventListener('input', () => {
      generation++;
      output.textContent = '';
    });
    return () => {
      const run = ++generation;
      return () => output.isConnected && generation === run;
    };
  }

  const api = { read, describe, track };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  else root.MisakaPositionRead = api;
})(globalThis);
