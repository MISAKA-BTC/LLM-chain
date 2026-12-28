const kaspa = require('../../../../nodejs/kaspa');
const {parseArgs} = require("../utils");
kaspa.initConsolePanicHook();

(async () => {
    const {} = parseArgs();

    console.log("creating header");

    const blueWork = BigInt("0x" + "a000000000000001" +
        "b000000000000002" +
        "c000000000000003");
    console.log("blueWork:", blueWork);
    // Synthetic 64-byte native identities. Each pair is one byte.
    const header = new kaspa.Header({
        version: 0,
        parentsByLevel: [["00".repeat(64)]],
        hashMerkleRoot: "55".repeat(64),
        acceptedIdMerkleRoot: "00".repeat(64),
        utxoCommitment: "00".repeat(64),
        timestamp: 0n,
        bits: 0,
        nonce: 0n,
        daaScore: 0n,
        blueWork,
        blueScore: 0n,
        pruningPoint: "00".repeat(64),
    });

    const header_hash = header.finalize();
    console.log("header:", header);
    console.log("header_hash:", header_hash);
    console.log("header.blueWork:", header.blueWork);
    console.log("header.blueWork.toString(16):", header.blueWork.toString(16));

    console.log("creating PoW");
    const pow = new kaspa.PoW(header);
    const nonce = BigInt("0xffffffffffffffff");
    console.log("nonce:", nonce);
    const [a, v] = pow.checkWork(nonce);
    console.log("pow:", pow);
    console.log("[a,v]:", a, v);
    console.log("v.toString(16):", v.toString(16));
})();

