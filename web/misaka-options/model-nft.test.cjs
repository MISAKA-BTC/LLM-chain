const test = require('node:test');
const assert = require('node:assert/strict');
const { createHash } = require('node:crypto');
const { readFileSync } = require('node:fs');
const path = require('node:path');
const { show } = require('./model-nft.js');

const modelId = 'a'.repeat(128), selectedTip = 'b'.repeat(128);
const png = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=';
const digest = bytes => createHash('sha3-512').update(bytes).digest('hex');
const metadata = {
  version: 1, modelId, name: 'Tiny model', symbol: 'TINY', description: '<img src=x onerror=evil()>',
  revision: '1', imageMime: 'image/png', imageBase64: png, imageSha3_512: digest(Buffer.from(png, 'base64')),
  verified: true, selectedTip, validFromDaa: '10', expiresAtDaa: '100',
};
const answer = (row = {}, reply = {}) => ({ available: true, found: true, nowDaa: 10,
  viewJson: JSON.stringify({ ...metadata, ...row }), ...reply });
const live = () => true;

function slot() {
  const nodes = tag => ({
    tag, style: {}, children: [], append(...fields) { this.children.push(...fields); },
    setAttribute(name, value) { this[name] = value; },
    getContext() { return { drawImage: bitmap => { this.bitmap = bitmap; } }; },
  });
  return { isConnected: true, ownerDocument: { createElement: nodes }, card: null,
    replaceChildren(card) { this.card = card; } };
}

test.beforeEach(() => {
  globalThis.sha3_512 = digest;
  globalThis.createImageBitmap = async blob => {
    assert.equal(blob.type, 'image/png');
    assert.equal(Buffer.from(await blob.arrayBuffer()).toString('base64'), png);
    return { width: 1, height: 1, close() { this.closed = true; } };
  };
});
test.afterEach(() => {
  delete globalThis.createImageBitmap;
  delete globalThis.sha3_512;
});

test('both static sites ship the same reader before their entry point', () => {
  const scan = path.resolve(__dirname, '../../contrib/misakascan-t12');
  const file = (dir, name) => readFileSync(path.join(dir, name), 'utf8');
  assert.equal(file(scan, 'model-nft.js'), file(__dirname, 'model-nft.js'));
  for (const dir of [scan, __dirname]) {
    assert.match(file(dir, 'index.html'), /model-nft\.js\?v=.*\n<script src="\/?app\.js/);
  }
  assert.match(file(scan, 'deploy.sh'), /cp "\$HERE\/app.js" "\$HERE\/model-nft.js"/);
});

test('one selected ID, fixed node method and a canvas with text-only metadata', async () => {
  for (const compact of [false, true]) {
    const out = slot();
    assert.equal(await show(out, async (method, params) => {
      assert.equal(method, 'getPalwFenceSchedule');
      assert.deepEqual(params, { view: 'model-nft-metadata', key: modelId });
      return answer();
    }, modelId, selectedTip, live, compact), true);
    const [canvas, body] = out.card.children;
    assert.equal(canvas.tag, 'canvas');
    assert.equal(canvas.bitmap.closed, true);
    assert.equal(canvas.src, undefined);
    assert.equal(body.children[0].textContent, 'Tiny model · TINY');
    assert.equal(body.children.some(el => el.textContent === metadata.description), !compact);
    assert.ok(body.children.every(el => el.innerHTML === undefined));
  }
});

test('unknown or unverified data does not replace the original display', async () => {
  let decoded = 0;
  globalThis.createImageBitmap = () => { decoded++; };
  for (const row of [
    { available: false }, { found: false }, { viewJson: '{' }, { nowDaa: 9 }, { nowDaa: 100 },
    { nowDaa: Number.MAX_SAFE_INTEGER + 1 },
  ].map(r => answer({}, r)).concat([
    { version: 2 }, { verified: 1 }, { verified: false }, { selectedTip: modelId }, { modelId: selectedTip },
    { validFromDaa: '01' }, { expiresAtDaa: '18446744073709551616' }, { revision: '0' },
    { symbol: '<img>' }, { name: ' https://example.invalid' }, { description: 'https://example.invalid' },
    { name: 'a\u202eb' }, { description: 'x\ny' }, { description: 'あ'.repeat(171) },
    { imageMime: 'image/svg+xml' }, { imageSha3_512: modelId }, { imageSha3_512: 'a' },
    { imageBase64: 'data:image/png;base64,' + png }, { imageBase64: png + ' ' },
    { imageBase64: Buffer.from('<svg onload="evil()"/>').toString('base64') },
    { imageBase64: 'A'.repeat(180000) },
  ].map(r => answer(r)))) {
    const out = slot();
    assert.equal(await show(out, async () => row, modelId, selectedTip, live), false);
    assert.equal(out.card, null);
  }
  assert.equal(decoded, 0);
});

test('reject oversized dimensions, unexpected chunks and malformed data before decoding', async () => {
  let decoded = 0;
  delete globalThis.sha3_512;
  globalThis.createImageBitmap = () => { decoded++; };
  for (const [offset, value] of [[16, 513], [20, 0], [37, 0x6163544c], [33, 0xffffffff], [24, 0x08060001]]) {
    const bytes = Buffer.from(png, 'base64');
    bytes.writeUInt32BE(value, offset);
    assert.equal(await show(slot(), async () => answer({ imageBase64: bytes.toString('base64') }), modelId, selectedTip, live), false);
  }
  assert.equal(decoded, 0);
});

test('late image completion, disconnected elements and missing RPC leave no stale image', async () => {
  const out = slot();
  let closed = false, current = true;
  globalThis.createImageBitmap = async () => {
    current = false;
    return { width: 1, height: 1, close() { closed = true; } };
  };
  assert.equal(await show(out, async () => answer(), modelId, selectedTip, () => current), false);
  assert.equal(closed, true);
  assert.equal(await show(out, async () => { throw Error('unsupported'); }, modelId, selectedTip, live), false);
  let calls = 0;
  await show(out, () => { calls++; }, 'bad', selectedTip, live);
  out.isConnected = false;
  await show(out, () => { calls++; }, modelId, selectedTip, live);
  assert.equal(calls, 0);
  assert.equal(out.card, null);
});

// Optional no-server browser smoke test. Load only the local UI functions,
// with a synthetic node and a CSP that forbids all image and network URLs.
test('native POSITION and explorer cards paint a real PNG offline', { skip: !process.env.MISAKA_TEST_CHROME }, () => {
  const fs = require('node:fs');
  const { execFileSync } = require('node:child_process');
  const { pathToFileURL } = require('node:url');
  const tmp = fs.mkdtempSync(path.join(require('node:os').tmpdir(), 'misaka-art-'));
  const read = name => readFileSync(path.join(__dirname, name), 'utf8');
  const wallet = read('app.js'), scan = read('../../contrib/misakascan-t12/app.js');
  const html = `<!doctype html><meta charset="UTF-8">
    <meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'">
    <main id="main"></main><div id="registry"><span data-model-art="${modelId}"></span></div>
    <script>
    ${read('model-nft.js')}
    ${read('position-read.js')}
    ${wallet.slice(wallet.indexOf('function pagePosition()'), wallet.indexOf('const PAGES = { position:'))}
    ${scan.slice(scan.indexOf('async function scanModelArtwork('), scan.indexOf('async function renderRegistry()'))}
    const routeGen = 1, $ = selector => document.querySelector(selector), viewFor = () => $('#registry');
    const model = '${modelId}', parent = '${selectedTip}';
    const palwRead = async (method, params) => {
      if (method === 'getServerInfo') return {networkId:CFG.NETWORK_NAME, isSynced:true};
      if (method === 'getSink' || method === 'getBlockDagInfo') return {sink:parent};
      if (method === 'getMoe3Position') return {model, parent, quantityProfile:'MOE3', decimals:8,
        balanceAtoms:'123', allowanceAtoms:'0', nextNonce:'2', root:'state'};
      if (method === 'getPalwFenceSchedule' && params.key === model && params.view === 'model-nft-metadata')
        return ${JSON.stringify(answer())};
      throw Error(method);
    };
    const rpc = palwRead, CFG = {NETWORK_NAME:'testnet-12'};
    pagePosition();
    const account = $('#positionAccount');
    for (const key of ['model','owner','spender']) account.elements[key].value = model;
    account.requestSubmit();
    scanModelArtwork(1, true);
    setInterval(() => {
      if (document.querySelectorAll('canvas').length !== 2 || document.querySelector('img')) return;
      if (!$('#positionResult').textContent.includes('0.00000123 POSITION')) return;
      if (!$('#positionModelNft').textContent.includes('Tiny model · TINY')) return;
      if (!$('#registry').textContent.includes('Tiny model · TINY')) return;
      account.elements.model.dispatchEvent(new Event('input', {bubbles:true}));
      if (!$('#positionModelNft').childNodes.length && !$('#positionResult').textContent)
        document.body.setAttribute('data-test', 'painted-and-cleared');
    }, 20);
    </script>`;
  try {
    const fixture = path.join(tmp, 'smoke.html');
    fs.writeFileSync(fixture, html);
    const dom = execFileSync(process.env.MISAKA_TEST_CHROME, [
      '--headless', '--disable-background-networking', '--disable-default-apps', '--disable-extensions',
      '--disable-sync', '--disable-component-update', '--no-first-run', '--no-default-browser-check',
      '--host-resolver-rules=MAP * ~NOTFOUND', '--user-data-dir=' + path.join(tmp, 'profile'),
      '--virtual-time-budget=3000', '--dump-dom', pathToFileURL(fixture).href,
    ], { encoding:'utf8', timeout:20000, stdio:['ignore','pipe','pipe'] });
    assert.ok(dom.includes('<body data-test="painted-and-cleared">'), dom.split('<script>')[0].slice(-1200));
  } finally {
    fs.rmSync(tmp, { recursive:true, force:true, maxRetries:3 });
  }
});

test('registry respects the node single-reader limit and stops on navigation', async () => {
  const source = readFileSync(path.resolve(__dirname, '../../contrib/misakascan-t12/app.js'), 'utf8');
  const scan = source.slice(source.indexOf('async function scanModelArtwork('), source.indexOf('async function renderRegistry('));
  const slots = [1, 2, 3, 4].map(id => ({ isConnected: true, dataset: { modelArt: String(id) } }));
  const env = { routeGen: 1, viewFor: () => ({ querySelectorAll: () => slots }),
    palwRead: async () => ({ sink: selectedTip }), window: { MisakaModelNft: {} } };
  let busy = false;
  const calls = [];
  env.window.MisakaModelNft.show = async (slot, rpc, id, tip, current) => {
    assert.equal(busy, false);
    assert.equal(tip, selectedTip);
    busy = true;
    calls.push(id);
    await new Promise(resolve => setImmediate(resolve));
    if (id === '3') env.routeGen++;
    assert.equal(current(), id !== '3');
    busy = false;
  };
  await require('node:vm').runInNewContext(scan + '\nscanModelArtwork(1, true)', env);
  assert.deepEqual(calls, ['1', '2', '3']);
});
