const kaspa = require('../../../../nodejs/kaspa');
const {parseArgs} = require("../utils");
kaspa.initConsolePanicHook();

(async () => {
    const {} = parseArgs();

    // Synthetic 64-byte native identities. Each pair is one byte.
    const header = new kaspa.Header({
        hashMerkleRoot: "bb".repeat(64),
        acceptedIdMerkleRoot: "ab".repeat(64),
        utxoCommitment: "2c".repeat(64),
        pruningPoint: "8e".repeat(64),
        timestamp: 1n,
        version: 1,
        parentsByLevel: [
            ["b4".repeat(64)],
            ["db".repeat(64)]
        ],
        bits: 23,
        nonce: 567n,
        daaScore: 0n,
        blueScore: 0n,
        blueWork: "baadf00d", // or 12345n
    });

    console.log("initial header:", header);
    const hash = header.finalize();
    console.log("header (after finalize):", header);
    console.log("resulting hash:", hash);

    // note that asJSON() returns a JSON string where each BigInt is represented by an integer value,
    // whereas toJSON() returns a JavaScript object containing BigInt objects.
    const headerAsJSON = header.asJSON();
    console.log("header JSON (via asJSON()):", typeof headerAsJSON, headerAsJSON);
    const headerToJSON = header.toJSON();
    console.log("header JSON (via Serde):", typeof headerToJSON, headerToJSON);

    const header_copy = new kaspa.Header(header);
    header_copy.version = 2;
    header_copy.finalize();
    console.log("header copy:", header_copy);

    // NOTE: that the assignment below has no effect. This is due to `parentsByLevel` being
    // accessed via a `getter/setter`.
    header.parentsByLevel[0][0] = "00".repeat(64);
    console.log("header.parentsByLevel[0][0]:", header.parentsByLevel[0][0]);

    // To change this property, you need to update the entire
    // `parentsByLevel` property in the header via re-assignment.
    const parentsByLevel = header.parentsByLevel;
    parentsByLevel[0][0] = "00".repeat(64);
    header.parentsByLevel = parentsByLevel;
    console.log("header.parentsByLevel:", header.parentsByLevel);
})();
