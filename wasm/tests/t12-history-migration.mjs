// Only used by t12-history-store.py inside a disposable Chrome profile.
// Use separate databases for restored rows. Never delete the migrated store.
function request(req) {
    return new Promise((resolve, reject) => {
        req.onsuccess = () => resolve(req.result);
        req.onerror = () => reject(req.error);
    });
}

function check(value, label) {
    if (!value) throw new Error(label);
}

async function createOld(name, version, rows) {
    const req = indexedDB.open(name, version);
    req.onupgradeneeded = () => {
        const store = req.result.createObjectStore("transactions");
        for (const key of ["id", "timestamp", "data"]) store.createIndex(key, key, {unique: true});
        for (const row of rows) store.add(row, row.id);
    };
    return request(req);
}

async function readRows(db, version) {
    const store = db.transaction("transactions").objectStore("transactions");
    check(db.version === version && store.index("timestamp").unique === (version < 3)
        && store.index("id").unique && store.index("data").unique, "schema");
    return request(store.getAll());
}

function matchRecord(row, id, data, version) {
    check(row.id === id && row.data.length === data.length && row.data.every((b, i) => b === data[i]), "bytes");
    check(version === 1 ? row.timestamp === 123 : row.timestamp.getTime() === 123456, "time");
}

let state = "load";
try {
    const {default: init, probe_history, legacy_seed, legacy_name, legacy_id} = await import("./kaspa.js");
    await init();
    const version = VERSION;
    const name = legacy_name(), id = legacy_id(), data = legacy_seed();
    let backup, changeSeen = false, released = false;
    if (version) {
        state = "backup";
        const prior = await createOld(name, version, [{id, data, timestamp: version === 1 ? 123 : new Date(123456)}]);
        backup = await readRows(prior, version);
        check(backup.length === 1, "count");
        matchRecord(backup[0], id, data, version);
        // Keep a second connection alive until the browser requests a version change.
        prior.onversionchange = event => {
            changeSeen = event.oldVersion === version && event.newVersion === 3;
            setTimeout(() => { prior.close(); released = true; }, 150);
        };
    }
    state = "storage";
    const result = await probe_history(false, !!version);
    if (result !== "pass") {
        state = result.split(":")[0];
        throw new Error(state);
    }
    if (version) {
        state = "upgrade";
        check(changeSeen && released, "unexpected upgrade order");
    }
    state = "read";
    const current = await request(indexedDB.open(name, 3));
    const rows = await readRows(current, 3);
    check(rows.length === 2 && new Set(rows.map(r => r.id)).size === 2 &&
        rows.every(r => r.timestamp.getTime() === 123456), "same time");
    matchRecord(rows.find(r => r.id === id), id, data, 3);
    if (version) {
        state = "rollback";
        let rejection;
        try {
            const incompatible = await request(indexedDB.open(name, 2));
            incompatible.close();
        } catch (error) { rejection = error.name; }
        check(rejection === "VersionError", "legacy open");
        const restored = await createOld(name + "-restore", version, backup);
        restored.close();
        const reopened = await request(indexedDB.open(name + "-restore", version));
        const before = await readRows(reopened, version);
        check(before.length === 1, "restored count");
        matchRecord(before[0], id, data, version);
        reopened.close();
        const after = await readRows(current, 3);
        check(after.length === rows.length, "current count");
        for (const row of rows) matchRecord(after.find(r => r.id === row.id), row.id, row.data, 3);
    }
    current.close();
    state = "pass";
} catch (error) {
    console.error(state, error);
}
document.getElementById("result").textContent = state === "pass" ? state : "fail:" + state;
await fetch("./finish");
