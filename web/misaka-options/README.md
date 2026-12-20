# MISAKA Options

This directory contains the static model-store client, the model-readiness view and the browser-local publisher workspace. For Testnet-12 model admission and POSITION accounting, see the [model operations guide](../../docs/operations/models/README.md) and [market specification](../../docs/rfc/0016-position-market-and-rewards.md).

## Local development

Serve the client from the repository root:

```sh
python3 -m http.server 9471 --bind 127.0.0.1 --directory web/misaka-options
```

Open [the mock store](http://127.0.0.1:9471/?mock=1) or [the browser self-test](http://127.0.0.1:9471/?mock=1&selftest=1). The mock supplies the wallet and RPC responses locally. The client reads its endpoint and network settings from [config.js](config.js).

A repository created in the publisher workspace is stored in IndexedDB in that browser. Export a backup before clearing browser data. Wallet scope identifies the local workspace. Public model admission is tracked separately in the model-readiness view.

Run the component tests from the repository root:

```sh
node web/misaka-options/model-readiness.test.cjs
node --test web/misaka-options/profiles/repository-workspace.test.mjs
```

The deployed Hub uses a separate shell. Its [publisher integration patch](deploy/20261006-repositories-identicon-hub.patch) records the target baseline for the shared modules.
