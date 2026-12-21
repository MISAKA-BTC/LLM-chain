import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import { runInNewContext, Script } from 'node:vm';

const page = name => readFileSync(new URL(name + '.html', import.meta.url), 'utf8');
const setup = page('setup');
const dashboard = page('dashboard');

test('setup pages retain diagnostics and miner controls without legacy enrollment', () => {
  for (const html of [setup, dashboard, page('learn')]) {
    new Script(html.split('<script>')[1].split('</script>')[0]);
    assert.doesNotMatch(html, /autoValidatorJoin|bondAmount|\/api\/validator\/(bond|service\/start)|start (the )?validator|validator開始|Bondを作成/i);
  }
  for (const path of ['validator/status', 'validator/chain-status', 'validator/balance', 'validator/logs', 'miner/service/stop']) {
    assert.ok(setup.includes('/api/' + path), path);
  }
  assert.match(setup, /onclick="startMiner\(\)"/);
});

test('node sync completes setup regardless of legacy validator state', () => {
  const gate = { bootstrapReady: true, nodeService: true, nodeReachable: true, nodeSynced: true };
  const setupAction = setup.match(/function nextActionSpec\(\) \{[^]*?\n    \}/)[0];
  const dashboardAction = dashboard.match(/function nextActions\([^]*?\n    \}/)[0];
  for (const validator of [{}, { keyExists: true }, { keyExists: true, bondOutpoint: 'abc:0' }]) {
    gate.validatorKey = !!validator.keyExists;
    gate.validatorBond = !!validator.bondOutpoint;
    const next = runInNewContext(setupAction + '\nnextActionSpec()', { gate, autoRunning: false, t: key => key });
    assert.equal(next.buttonId, 'btn-dashboard');
    const context = {
      status: { node: { synced: true }, p2p: { listening: true } },
      validator, nodeSyncPresentation: () => ({ code: 'synced' }), tr: key => key, action: () => {},
    };
    runInNewContext(dashboardAction + '\nnextActions(status, {validator}, {}, {})', context);
    assert.equal(context.lastStateCode, 'Synced');
  }
});
