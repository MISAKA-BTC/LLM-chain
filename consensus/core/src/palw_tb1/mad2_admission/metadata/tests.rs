use super::*;
use flate2::{Compression, Crc, write::ZlibEncoder};
use std::io::Write;

fn chunk(image: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    let mut crc = Crc::new();
    crc.update(kind);
    crc.update(data);
    image.extend_from_slice(&(data.len() as u32).to_be_bytes());
    image.extend_from_slice(kind);
    image.extend_from_slice(data);
    image.extend_from_slice(&crc.sum().to_be_bytes());
}

fn raster(width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
    let mut image = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    chunk(&mut image, b"IHDR", &header);
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(pixels).unwrap();
    let compressed = encoder.finish().unwrap();
    chunk(&mut image, b"IDAT", &compressed[..2]);
    chunk(&mut image, b"IDAT", &compressed[2..]);
    chunk(&mut image, b"IEND", &[]);
    image
}

fn draft() -> Draft {
    let h = Hash64::from_u64_word;
    let keys: Vec<_> = (1..=4u8).map(|seed| ml_dsa_87::generate_key_pair([seed; 32]).verification_key).collect();
    let roster = Hash64::from_bytes(mad2_authority::roster_marker(h(2).as_bytes(), 1, 1, keys.iter().map(|k| k.as_slice())));
    let scope = Scope {
        genesis: h(1),
        network: h(2),
        model: h(3),
        artifact_root: h(4),
        registration_ref: None,
        decision_block: None,
        authority: h(5),
        roster,
        policy: h(6),
        policy_version: 1,
        generation: 1,
        service_until_exclusive: REVISION_DAA * 2,
        anchor: h(7),
        anchor_daa: 50,
        keys_hex: keys.iter().map(|key| faster_hex::hex_string(key.as_slice())).collect(),
    };
    Draft {
        scope,
        revision: 1,
        valid_from_daa: 60,
        valid_until_daa_exclusive: REVISION_DAA,
        name: "試験モデル".into(),
        symbol: "T1".into(),
        description: "Test".into(),
        image_png_hex: faster_hex::hex_string(&raster(1, 1, &[0, 1, 2, 3, 255])),
    }
}

#[test]
fn display_quorum_authenticates_every_field_and_requires_selected_scope() {
    let draft = draft();
    let ballot = draft.ballot().unwrap();
    let votes = (0..3u32)
        .map(|slot| {
            let pair = ml_dsa_87::generate_key_pair([slot as u8 + 1; 32]);
            let signature = ml_dsa_87::sign(&pair.signing_key, &ballot, SIGN_DOMAIN, [9; 32]).unwrap();
            Vote { slot, signature_hex: faster_hex::hex_string(signature.as_slice()) }
        })
        .collect();
    let bundle = Bundle { draft, votes };
    let selected = &bundle.draft.scope;
    let verified = bundle.verify(selected, 60).unwrap();
    assert_eq!(bundle.draft.display_image().unwrap(), (bundle.draft.image_png().unwrap(), bundle.draft.image_digest().unwrap()));
    assert_eq!(Bundle::decode(&serde_json::to_vec(&bundle).unwrap()).unwrap().verify(selected, REVISION_DAA - 1).unwrap(), verified);
    assert!(bundle.verify(selected, 59).is_err());
    assert!(bundle.verify(selected, REVISION_DAA).is_err());
    assert!(bundle.votes[0].verify(&bundle.draft).is_ok());
    assert!(Bundle::decode(&vec![b' '; MAX_BUNDLE_BYTES + 1]).is_err());
    let mut json = serde_json::to_value(&bundle).unwrap();
    json["draft"]["imageUrl"] = "external".into();
    assert!(Bundle::decode(&serde_json::to_vec(&json).unwrap()).is_err());

    let mut altered = bundle.clone();
    altered.votes.swap(0, 1);
    assert!(altered.verify(selected, 60).is_err());
    altered.votes[1] = altered.votes[0].clone();
    assert!(altered.verify(selected, 60).is_err());
    altered.votes = bundle.votes[..2].to_vec();
    assert!(altered.verify(selected, 60).is_err());
    let mut reorg = selected.clone();
    reorg.anchor = Hash64::from_u64_word(15);
    assert!(bundle.verify(&reorg, 60).is_err());
    let mut moved = bundle.clone();
    moved.draft.scope = reorg.clone();
    assert!(moved.verify(&reorg, 60).is_err());
    reorg.generation += 1;
    assert!(bundle.verify(&reorg, 60).is_err());
    let mut image = bundle.clone();
    image.draft.image_png_hex = faster_hex::hex_string(&raster(1, 1, &[0, 4, 5, 6, 255]));
    assert!(image.verify(selected, 60).is_err());
    assert!(image.votes[0].verify(&image.draft).is_err());
    let mut renamed = bundle.clone();
    renamed.draft.name.push('2');
    assert!(renamed.verify(selected, 60).is_err());
    let mut wrong_domain = bundle.clone();
    let pair = ml_dsa_87::generate_key_pair([1; 32]);
    let signature = ml_dsa_87::sign(&pair.signing_key, &ballot, super::super::SIGN_DOMAIN, [9; 32]).unwrap();
    wrong_domain.votes[0].signature_hex = faster_hex::hex_string(signature.as_slice());
    assert!(wrong_domain.verify(selected, 60).is_err());
}

#[test]
fn revision_windows_are_disjoint_and_signer_slot_survives_reanchoring() {
    let mut d = draft();
    let key = d.vote_key().unwrap();
    let ballot = d.ballot().unwrap();
    d.scope.anchor = Hash64::from_u64_word(11);
    d.scope.anchor_daa += 1;
    d.scope.authority = Hash64::from_u64_word(12);
    d.valid_from_daa += 5;
    assert_eq!(key, d.vote_key().unwrap());
    assert_ne!(ballot, d.ballot().unwrap());
    d.valid_until_daa_exclusive += 1;
    assert!(d.ballot().is_err());
    d.revision = 2;
    assert!(d.ballot().is_err());
    d.valid_from_daa = REVISION_DAA;
    assert_ne!(key, d.vote_key().unwrap());
    d.ballot().unwrap();
    d.scope.service_until_exclusive = REVISION_DAA;
    assert!(d.ballot().is_err());
    d.scope.service_until_exclusive = REVISION_DAA + 1;
    d.scope.keys_hex.swap(0, 1);
    assert!(d.ballot().is_err());
}

#[test]
fn display_text_and_png_are_bounded_and_self_contained() {
    let mut d = draft();
    for bad in ["", "x\n", "x\u{202e}y", " x", "https://example.org", &"あ".repeat(33)] {
        d.name = bad.into();
        assert!(d.ballot().is_err());
    }
    d.name = "ok".into();
    d.symbol = "mixed".into();
    assert!(d.ballot().is_err());
    d.symbol = "OK".into();
    d.description = "d".repeat(513);
    assert!(d.ballot().is_err());
    d.image_png_hex = "00".repeat(MAX_PNG_BYTES + 1);
    assert!(d.image_png().is_err());
    png::validate(&raster(512, 512, &vec![0; (512 * 4 + 1) * 512])).unwrap();
    for bad in
        [raster(513, 1, &[0; 5]), raster(1, 1, &[5; 5]), raster(1, 1, &[0; 4]), raster(1, 1, &[0; 6]), raster(1, 1, &[0; 1024 * 128])]
    {
        assert!(png::validate(&bad).is_err());
    }
    let mut image = raster(1, 1, &[0; 5]);
    image.push(0);
    assert!(png::validate(&image).is_err());
    image.pop();
    image[29] ^= 1;
    assert!(png::validate(&image).is_err());
    let mut animated = raster(1, 1, &[0; 5]);
    animated.truncate(animated.len() - 12);
    chunk(&mut animated, b"acTL", &[0; 8]);
    chunk(&mut animated, b"IEND", &[]);
    assert!(png::validate(&animated).is_err());
}
