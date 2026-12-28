use super::*;
use std::os::unix::fs::symlink;
fn h(n: u64) -> Hash64 {
    Hash64::from_u64_word(n)
}
fn point(n: u64) -> Point {
    Point::new(h(n + 30), 0)
}
fn row(n: u64, source: u8) -> Vec<u8> {
    borsh::to_vec(&(h(n), h(n + 9), vec![point(n)], source, 2u64, 22u64, 200u64, h(21), 1u64, 15u64)).unwrap()
}
fn packet(id: Hash64, i: u64, tag: &[u8; 8], rows: &[Vec<u8>]) -> Vec<u8> {
    let body = [&[0u8; 4][..], tag, &[rows.len() as u8], &rows.concat()].concat();
    let sum = digest(&[id.as_byte_slice().as_slice(), &i.to_le_bytes(), &body].concat());
    [id.as_byte_slice().as_slice(), sum.as_byte_slice(), &body].concat()
}
#[test]
fn strict_physical_slot_names_and_preseal_tail() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    let id = h(71);
    let path = |tag: &str, n: &str| root.join(format!("{tag}{id}-{n}"));
    let load =
        || Slots::new(root, Some((id, 4)), OP_ROWS, OP_SEAL)?.walk(root, 16384, |i, b, _| Ok(ordinary::decode(id, i, b)?.0.len()));
    let group = packet(id, 0, b"TB1FEE01", &[row(1, 0), row(2, 0)]);
    fs::write(path(OP_ROWS, "0"), &group)?;
    fs::write(path(OP_SEAL, "0"), digest(&group).as_bytes())?;
    fs::write(path(OP_ROWS, "2"), row(3, 0))?;
    load()?;
    for n in ["1", "02", "3.tmp", "+3", "4"] {
        fs::write(path(OP_ROWS, n), row(4, 0))?;
        assert!(load().is_err());
        fs::remove_file(path(OP_ROWS, n))?;
    }
    symlink(path(OP_ROWS, "2"), path(OP_ROWS, "3"))?;
    assert!(load().is_err());
    fs::remove_file(path(OP_ROWS, "3"))?;
    fs::write(path(OP_SEAL, "3"), digest(&row(4, 0)).as_bytes())?;
    assert!(load().is_err());
    fs::remove_file(path(OP_SEAL, "3"))?;
    fs::write(path(OP_SEAL, "0"), h(1).as_bytes())?;
    assert!(load().is_err());
    Ok(())
}
#[test]
fn numeric_order_uses_actual_actions_including_deferred_key() {
    let id = h(71);
    for (tag, rows, charged, held) in [
        (b"TB1FEE01", vec![row(1, 0), row(2, 0)], 2, false),
        (b"TB1FEE02", vec![row(1, 0), row(2, 5)], 2, false),
        (b"TB1FEE03", (1..=6).map(|n| row(n, 0)).collect(), 6, false),
        (b"TB1FEE04", vec![row(1, 0), row(2, 0)], 1, true),
    ] {
        let wire = packet(id, 5, tag, &rows);
        let (records, quote) = ordinary::decode(id, 5, &wire).unwrap();
        assert_eq!((records.len(), quote.is_some()), (charged, held));
        assert!(ordinary::decode(id, 6, &wire).is_err());
        assert!(ordinary::decode(h(72), 5, &wire).is_err());
        assert!(ordinary::decode(id, 5, &wire[..wire.len() - 1]).is_err());
        let mut extra = wire.clone();
        extra.push(0);
        assert!(ordinary::decode(id, 5, &extra).is_err());
        let mut changed = wire;
        changed[142] ^= 1;
        assert!(ordinary::decode(id, 5, &changed).is_err());
    }
    assert!(ordinary::decode(id, 5, &packet(id, 5, b"TB1FEE01", &[row(1, 0), row(2, 5)])).is_err());
    assert!(ordinary::decode(id, 5, &packet(id, 5, b"TB1FEE05", &[row(1, 0), row(2, 0)])).is_err());
}

pub(super) fn fixture(root: &Path) -> io::Result<(Hash64, Hash64)> {
    make_fixture(root, None)
}

fn make_fixture(root: &Path, ready_plan: Option<Hash64>) -> io::Result<(Hash64, Hash64)> {
    let key = ml_dsa_87::generate_key_pair([46; 32]);
    let payer = kaspa_hashes::blake2b_512_address_payload(key.verification_key.as_slice());
    let params = kaspa_consensus_core::config::params::palw_t12_shipped_params();
    let genesis = params.genesis.hash;
    let plan = legacy::CommonFeePlanV1 {
        genesis,
        maximum_fee_sompi: 5,
        entries: vec![legacy::CommonFeeEntryV1 {
            assignment: h(9),
            packet: "resident-mining-group-v2.packet".into(),
            outpoint: "ordinary-policy".into(),
        }],
    };
    let fee_plan = if let Some(id) = ready_plan {
        id
    } else {
        fs::write(root.join("common-fees.json"), serde_json::to_vec(&plan)?)?;
        plan.id()?
    };
    let op = Operation {
        version: 1,
        network: h(19),
        genesis,
        consensus_params: params.consensus_params_id(),
        consensus_schedule: params.consensus_schedule_id(),
        gc2_profile: None,
        fast_final_profile: Some(h(3)),
        payer,
        change_recipient: payer,
        fee_plan,
        not_before_daa: 10,
        expires_daa: 30,
        drain_until_daa: 40,
        maximum_actions: 4,
        maximum_fee_per_action_sompi: 5,
        maximum_total_fees_sompi: 20,
        maximum_reserved_input_sompi: 1000,
        maximum_signed_bytes: 2000,
        maximum_retry_bytes: 10000,
        authorized_sources: vec![point(1), point(2), point(3)],
        service_income: None,
        confirmed_change: None,
    };
    let payment = Payment {
        version: 2,
        network: h(19),
        genesis,
        consensus_params: op.consensus_params,
        consensus_schedule: op.consensus_schedule,
        profile: h(3),
        payer,
        fee_plan,
        leases: vec![h(15)],
        not_before_daa: 10,
        expires_daa: 30,
        drain_until_daa: 40,
        maximum_actions: 2,
        maximum_fee_per_action_sompi: 5,
        maximum_total_fees_sompi: 10,
        maximum_reserved_input_sompi: 200,
        maximum_service_sompi: 70,
        maximum_signed_bytes: 2000,
        maximum_retry_bytes: 10000,
    };
    let save = |name: &str, terms: serde_json::Value, body: Vec<u8>, domain: &[u8], prefix: &str| -> io::Result<Hash64> {
        let sig = ml_dsa_87::sign(&key.signing_key, &body, domain, [0; 32]).unwrap();
        let hex = |raw: &[u8]| raw.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let raw = serde_json::json!({"terms":terms,"verification_key_hex":hex(key.verification_key.as_slice()),"signature_hex":hex(sig.as_slice())});
        let id = authority_id(domain, &body);
        fs::write(root.join(name), serde_json::to_vec(&raw)?)?;
        fs::write(root.join(format!("{prefix}{id}")), [body.as_slice(), sig.as_slice()].concat())?;
        Ok(id)
    };
    let operation = save(OPERATION, serde_json::to_value(&op)?, borsh::to_vec(&op)?, legacy::OPERATION_DOMAIN, "autonomous-policy-")?;
    if ready_plan.is_some() {
        return Ok((operation, Hash64::default()));
    }
    Ok((
        operation,
        save(
            PAYMENT,
            serde_json::to_value(&payment)?,
            borsh::to_vec(&payment)?,
            legacy::MINIMAL_PAYMENT_DOMAIN,
            "minimal-payment-policy-",
        )?,
    ))
}
#[test]
fn join_recovers_both_signed_policy_families_without_rewriting_evidence() -> io::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let (op, pay) = fixture(&root)?;
    let load = || scan(std::slice::from_ref(&root));
    assert!(load()?.iter().all(|r| r.groups.is_empty()));
    for name in [format!("resident-prepared-v1-{op}"), format!("resident-source-held-v1-{op}-0")] {
        let pending = root.join(name);
        fs::write(&pending, b"unresolved")?;
        assert!(load().is_err());
        assert_eq!(fs::read(&pending)?, b"unresolved");
        fs::remove_file(pending)?;
    }
    let incomplete = root.join(format!("tb1-source-v1-{op}-0"));
    fs::write(&incomplete, h(5).as_bytes())?;
    assert!(load().is_err());
    assert_eq!(fs::read(&incomplete)?, h(5).as_bytes().to_vec());
    fs::remove_file(incomplete)?;
    fs::write(root.join(format!("{OP_ROWS}{op}-0")), packet(op, 0, b"TB1FEE01", &[row(1, 0), row(2, 0)]))?;
    fs::write(root.join(format!("{OP_ROWS}{op}-2")), row(3, 0))?;
    let action = digest(&borsh::to_vec(&(legacy::MINIMAL_PAYMENT_DOMAIN, pay, h(10), h(11)))?);
    let review = |point| borsh::to_vec(&(action, h(14), h(10), h(15), h(11), point, 50u64, 30u64, 2u64, 200u64, 15u64)).unwrap();
    let path = root.join(format!("{PAY_ROWS}{pay}-0"));
    fs::write(&path, review(point(2)))?;
    assert!(load().is_err());
    fs::write(&path, review(point(4)))?;
    let first = load()?;
    assert_eq!(first.len(), 2);
    assert_eq!((first[0].groups.len(), first[1].groups.len()), (2, 1));
    assert_eq!(first[0].groups[0].owner, load()?[0].groups[0].owner);
    let pin = root.join(format!("{PAY_SEAL}{pay}-0"));
    assert!(!pin.exists());
    fs::write(&pin, h(4).as_bytes())?;
    assert!(load().is_err());
    fs::write(&pin, digest(&review(point(4))).as_bytes())?;
    load()?;
    let intent = root.join(format!("funded-action-{action}.intent"));
    fs::write(&intent, h(14).as_bytes())?;
    assert!(load().is_err());
    fs::remove_file(intent)?;
    let path = root.join(format!("autonomous-policy-{op}"));
    let raw = fs::read(&path)?;
    fs::write(&path, &raw[..raw.len() - 1])?;
    assert!(load().is_err());
    fs::write(&path, &raw)?;
    let original_policy = fs::read(root.join(PAYMENT))?;
    let mut altered: legacy::SignedMinimalPaymentPolicyV2 = serde_json::from_slice(&original_policy)?;
    altered.terms.maximum_actions += 1;
    fs::write(root.join(PAYMENT), serde_json::to_vec(&altered)?)?;
    assert!(load().is_err());
    fs::write(root.join(PAYMENT), original_policy)?;
    let mut common: legacy::CommonFeePlanV1 = serde_json::from_slice(&fs::read(root.join("common-fees.json"))?)?;
    common.maximum_fee_sompi += 1;
    fs::write(root.join("common-fees.json"), serde_json::to_vec(&common)?)?;
    assert!(load().is_err());
    Ok(())
}

#[test]
fn ordinary_and_review_inputs_are_protected_before_the_second_slot_is_ready() -> io::Result<()> {
    use misaka_input_reservations::{
        input_key, occupied,
        shared::{Membership, ResidentStatus, enroll_with_residents, initialize, resident_status},
    };
    let dir = tempfile::tempdir()?;
    let [a, b, book, holder] = ["a", "b", "book", "payer"].map(|s| dir.path().join(s));
    let id = initialize(&book, 2)?.book;
    fs::create_dir(&holder)?;
    let (op, pay) = fixture(&holder)?;
    fs::write(holder.join(format!("{OP_ROWS}{op}-0")), packet(op, 0, b"TB1FEE01", &[row(1, 0), row(2, 0)]))?;
    let action = digest(&borsh::to_vec(&(legacy::MINIMAL_PAYMENT_DOMAIN, pay, h(10), h(11)))?);
    let review = borsh::to_vec(&(action, h(14), h(10), h(15), h(11), point(4), 50u64, 30u64, 2u64, 200u64, 15u64))?;
    fs::write(holder.join(format!("{PAY_ROWS}{pay}-0")), review)?;
    let join = |home: &Path, slot: u8, paths: &[PathBuf]| {
        enroll_with_residents(home, &book, id, slot, &[], &[], |_| Ok(vec![]), |_, _| Ok(vec![]), paths, scan)
    };
    let roots = std::slice::from_ref(&holder);
    assert!(!join(&a, 0, roots)?);
    assert_eq!(resident_status(&a)?, ResidentStatus::Joining);
    assert!(Membership::open(&a).is_err());
    assert!(!join(&a, 0, roots)?);
    assert!(join(&a, 0, &[]).is_err());
    assert!(join(&b, 1, &[])?);
    let genesis = kaspa_consensus_core::config::params::palw_t12_shipped_params().genesis.hash;
    for n in [1, 2, 4] {
        assert!(occupied(&b, &input_key(genesis, point(n))?.as_bytes())?);
    }
    let added = holder.join(format!("{OP_ROWS}{op}-2"));
    fs::write(&added, row(3, 0))?;
    assert!(join(&a, 0, roots).is_err());
    assert!(!occupied(&b, &input_key(genesis, point(3))?.as_bytes())?);
    let live = scan(&[holder.canonicalize()?])?;
    Membership::open(&a)?.unwrap().hold(&live[0].groups[1], false)?;
    assert!(join(&a, 0, roots)?);
    assert!(occupied(&b, &input_key(genesis, point(3))?.as_bytes())?);
    Ok(())
}

#[test]
fn join_command_accepts_each_resident_directory_once_per_flag() {
    use super::super::Command;
    use clap::Parser;
    #[derive(Parser)]
    struct Cli {
        #[command(subcommand)]
        command: Command,
    }
    let parsed = Cli::try_parse_from([
        "operator",
        "join",
        "--directory",
        "/book",
        "--book",
        &h(1).to_string(),
        "--slot",
        "0",
        "--resident-directory",
        "/one",
        "--resident-directory",
        "/two",
    ])
    .unwrap();
    let Command::Join { resident_directories, .. } = parsed.command else { panic!("expected payment join") };
    assert_eq!(resident_directories, [PathBuf::from("/one"), PathBuf::from("/two")]);
    assert!(matches!(Cli::try_parse_from(["operator", "status"]).unwrap().command, Command::Status));
}

#[test]
fn ready_join_commits_to_original_manifest_bytes_and_all_court_pairs() -> io::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let text = |n| format!("{}:0", point(n).transaction_id);
    let raw = serde_json::to_vec(&serde_json::json!({
        "maximum_fee_sompi": 5,
        "outpoints": [[text(1),null,null,null],[null,null,null,null]],
        "preparation": {"outpoint":text(7),"dealer_masks":[7,7]},
        "publication":{"batch_outpoints":[text(8),null],"certificate_outpoints":[text(9),null],"outboxes":["a","b","c","d"]},
        "panel_close":{"outpoint":text(10),"assignments":"assignments"},
        "panel_material":{"outpoints":[text(3),text(2)],"public_request":true,"fee_pair_file":{"path":"pairs","count":1}},
        "panel_answers":[{"outpoints":[text(6),text(11)],"discover_original":true,"discover_openings":true,
                          "next_fee_pairs":[[text(13),text(12)]]}]
    }))?;
    let mut points = (1..=13).map(point).collect::<Vec<_>>();
    points.sort_by_key(|p| (p.transaction_id, p.index));
    let body = borsh::to_vec(&(b"ready-fees-v1".as_slice(), raw.as_slice(), &points))?;
    let id = digest(&[b"MISAKA/autonomous-fee-plan/v1".as_slice(), &body].concat());
    let (op, _) = make_fixture(&root, Some(id))?;
    let manifest = root.join("ready-fees.json");
    fs::write(&manifest, &raw)?;
    let load = || scan(std::slice::from_ref(&root));
    assert!(load().is_err());
    let list = root.join("pairs");
    let pair = serde_json::to_vec(&[text(5), text(4)])?;
    fs::write(&list, &pair)?;
    let genesis = load()?[0].genesis;
    assert!(!root.join("ready-fee.seed").exists());
    assert!(!root.join("common-fees.json").exists());
    let slot = root.join(format!("{OP_ROWS}{op}-0"));
    fs::write(&slot, row(1, 0))?;
    assert!(load().is_err());
    let action = digest(&borsh::to_vec(&(b"MISAKA/autonomous/ready-action/v1".as_slice(), genesis, point(1)))?);
    let record = borsh::to_vec(&(action, h(10), vec![point(1)], 0u8, 2u64, 22u64, 200u64, h(21), 1u64, 15u64))?;
    fs::write(&slot, &record)?;
    assert_eq!(load()?[0].groups.len(), 1);
    let orphan = root.join(format!("ready-fee-{}-0.intent", point(1).transaction_id));
    fs::write(&orphan, h(10).as_bytes())?;
    assert!(load().is_err());
    fs::remove_file(orphan)?;
    fs::write(&manifest, [raw.as_slice(), b" "].concat())?;
    assert!(load().is_err());
    fs::write(&manifest, raw)?;
    for bad in
        [serde_json::to_vec(&[text(4), text(14)])?, serde_json::to_vec(&[text(4), text(4)])?, [pair.as_slice(), b"\n\n"].concat()]
    {
        fs::write(&list, bad)?;
        assert!(load().is_err());
    }
    fs::write(&list, pair)?;
    assert_eq!(load()?[0].groups.len(), 1);
    Ok(())
}
