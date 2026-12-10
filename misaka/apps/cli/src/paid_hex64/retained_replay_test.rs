use super::*;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::time::Instant;

#[test]
#[ignore = "requires PALW_SMOL_ARTIFACT and scratch space for a real retained SmolLM2 replay"]
fn shortest_registered_job_retains_authenticated_tiles() -> Result<(), Box<dyn std::error::Error>> {
    use kaspa_consensus_core::palw_artifact::{PalwArtifactMerkleFrontierV1, artifact_leaf_parts_v1};
    use kaspa_consensus_core::palw_qf1::hex64_tiles::{TILE_DOMAIN, position_root};

    let evidence = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../docs/evidence/palw");
    let candidate: serde_json::Value =
        serde_json::from_reader(File::open(evidence.join("testnet12-smollm2-1.7b-hex64-candidate.json"))?)?;
    let reference: serde_json::Value = serde_json::from_reader(File::open(evidence.join("testnet12-smollm2-framed-replay.json"))?)?;
    let bytes = |key: &str| -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let hex = candidate[key].as_str().ok_or("missing candidate hex")?;
        let mut value = vec![0; hex.len() / 2];
        faster_hex::hex_decode(hex.as_bytes(), &mut value)?;
        Ok(value)
    };
    let started = Instant::now();
    let artifact = TirArtifactV1::open(Path::new(&std::env::var("PALW_SMOL_ARTIFACT")?))?;
    let descriptor: Hash64 = candidate["descriptor"].as_str().unwrap().parse()?;
    let inventory: Hash64 = candidate["inventoryRoot"].as_str().unwrap().parse()?;
    let frame = bytes("frameHex")?;
    let decoder = DecoderSpec::open_registered(
        &descriptor.as_bytes(),
        &bytes("baseHex")?,
        &frame,
        candidate["classId"].as_str().unwrap().parse()?,
        inventory,
        &artifact.class()?,
    )?;
    assert_eq!(artifact.inventory_root()?, (inventory, decoder.spec.inventory_leaves));
    let checked = started.elapsed();
    let mut attempt = [0; 32];
    faster_hex::hex_decode(reference["attempt"].as_str().unwrap().as_bytes(), &mut attempt)?;
    let job: Vec<u32> = serde_json::from_value(reference["jobInputIds"].clone())?;
    let input = decoder.input_tokens(&frame, &attempt, &job)?;
    let dir = tempfile::tempdir()?;
    let mut journal = tempfile::NamedTempFile::new_in(dir.path())?;
    let mut tiles = tempfile::NamedTempFile::new_in(dir.path())?;
    let mut rows = BufWriter::new(journal.as_file_mut());
    let (body, answer) = infer(
        &artifact,
        descriptor,
        attempt,
        &input,
        decoder.spec.max_new_tokens,
        decoder.spec.eos,
        Some(&mut rows),
        Some((tiles.as_file_mut(), 20_800)),
        None,
    )?;
    rows.flush()?;
    drop(rows);
    let archive = retain_record(tiles, dir.path(), "tiles")?;
    let journal = retain_record(journal, dir.path(), "positions.jsonl")?;
    let retained = started.elapsed();
    assert_eq!(serde_json::json!(answer), reference["generated"]);
    assert_eq!(serde_json::json!(body.counts), reference["work"]["counts"]);
    assert_eq!(serde_json::json!(body.roots), reference["work"]["roots"]);
    assert_eq!(hex(&body.ticket), reference["work"]["ticket"]);
    let positions: Vec<serde_json::Value> =
        BufReader::new(File::open(journal)?).lines().map(|line| Ok(serde_json::from_str(&line?)?)).collect::<std::io::Result<_>>()?;
    assert_eq!(positions.len() as u64, reference["positions"]);
    let mut archive = BufReader::new(File::open(archive)?);
    let archive_bytes = archive.get_ref().metadata()?.len();
    for position in [0, positions.len() - 1] {
        let row = &positions[position];
        let count = row["tiles"].as_u64().unwrap();
        archive.seek(SeekFrom::Start(row["tileOffset"].as_u64().unwrap()))?;
        let mut frontier = PalwArtifactMerkleFrontierV1::default();
        for _ in 0..count {
            let mut len = [0; 2];
            archive.read_exact(&mut len)?;
            let mut bytes = vec![0; usize::from(u16::from_be_bytes(len))];
            archive.read_exact(&mut bytes)?;
            frontier.push(artifact_leaf_parts_v1(TILE_DOMAIN, None, 0, &bytes));
        }
        let root = position_root(&descriptor.as_bytes(), position as u32, count, frontier.root().unwrap());
        assert_eq!(serde_json::json!(root), row["root"]);
    }
    assert_eq!(archive.stream_position()?, archive_bytes);
    eprintln!("inventory={checked:?} inventory_and_retained_replay={retained:?} archive_bytes={archive_bytes}");
    Ok(())
}
