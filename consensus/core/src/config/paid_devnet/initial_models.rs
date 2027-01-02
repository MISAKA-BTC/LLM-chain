//! W15. The pinned manifest, never a runtime flag or a model vote, authorizes
//! these registrations. The first row opens the existing fixed SmolLM2 class.
use super::*;
use crate::palw_tb1::mad2_admission::registration::{hex64_registration_ref, split_hex64_program};
use sha3::Sha3_512;
use crate::palw_tir_container_v1::{PalwTirContainerBindingV1, check_tir_container_binding_v1};

pub(super) const LIMIT: usize = 1 << 20;
pub(super) const FLEET_SIZE: usize = 5;
// New manifests commit to the first binding in their wire discriminator.
// Counts 1 and 5 keep the original W15 genesis and selected history.
const BOUND_FLEET: u8 = 0x85;
const FIRST_CONTAINER: &[u8] = include_bytes!("../../../../../docs/evidence/palw/testnet12-smollm2-initial-binding.borsh");

#[derive(serde::Deserialize)]
struct Source {
    model: Hash64,
    artifact: Hash64,
    context: u32,
    convert: bool,
    digest: Option<Hash64>,
    tokenizer: Option<Hash64>,
}

#[derive(Clone)]
pub(in crate::config) struct Initial {
    pub(in crate::config) opening: GenesisTirModel,
    pub(in crate::config) binding: Option<Box<PalwTirContainerBindingV1>>,
    pub(super) model: Hash64,
    descriptor: Hash64,
    container: Hash64,
    registration: Hash64,
    disclosure: Vec<u8>,
    leaves: u64,
    source: Hash64,
    digest: Hash64,
    tir_sha256: Option<[u8; 32]>,
    pub(super) funds: Vec<(u32,u64)>,
}

impl Initial {
    fn id(&self, genesis: Hash64) -> Hash64 {
        Hash64::from_bytes(Sha3_512::new().chain_update(b"MISAKA/paid-devnet-1/genesis-model/v1")
            .chain_update(genesis.as_bytes()).chain_update(self.registration.as_bytes())
            .chain_update(self.descriptor.as_bytes()).finalize().into())
    }

    pub(super) fn summary(&self, genesis: Hash64) -> serde_json::Value {
        let mut row = serde_json::json!({"model":self.model,"artifact":self.opening.0,"descriptor":self.descriptor,
            "sourceModel":self.source, "sourceDigest":self.digest,"maxContext":self.opening.1.layout.max_context,
            "funding":self.funds.iter().map(|(index,amount)| serde_json::json!({"index":index,"amountSompi":amount})).collect::<Vec<_>>(),
            "registrationRef":self.registration,"container":self.container,"acceptedModel":self.id(genesis)});
        if let Some(file) = self.tir_sha256 {
            row["tirSha256"] = serde_json::Value::String(faster_hex::hex_string(&file));
        }
        row
    }
}

fn invalid() -> io::Error { io::Error::other("invalid W15 genesis model inventory") }

fn field<'a>(raw: &mut &'a [u8], limit: usize) -> io::Result<&'a [u8]> {
    let n = u32::deserialize_reader(raw)? as usize;
    if n == 0 || n > limit { return Err(invalid()); }
    let (head, tail) = raw.split_at_checked(n).ok_or_else(invalid)?;
    *raw = tail;
    Ok(head)
}

fn bound_container(
    bytes: &[u8], model: Hash64, container: Hash64, root: Hash64,
    class: &crate::palw_tir_class_v1::PalwTirClassV1, leaves: u64,
) -> io::Result<Box<PalwTirContainerBindingV1>> {
    use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1};
    let mut reader = NativeWireReaderV1::new(bytes, bytes.len() as u64);
    let shape = PalwTirContainerBindingV1::scan_native_wire_v1(&mut reader)?;
    if reader.remaining() != 0 || shape.heap > LIMIT as u64 { return Err(invalid()); }
    let binding = Box::new(borsh::from_slice::<PalwTirContainerBindingV1>(bytes)?);
    let (record, _) = crate::palw_tir_admission_v1::palw_tir_class_record_v1(class, &root).map_err(|_| invalid())?;
    let row = check_tir_container_binding_v1(&binding, &model, &root, &record, 0).map_err(io::Error::other)?;
    if row.container_root != container || row.inner_leaf_count != leaves { return Err(invalid()); }
    Ok(binding)
}

pub(super) fn parse(mut raw: &[u8], first: &[u8]) -> io::Result<Vec<Initial>> {
    if raw.len() > LIMIT || faster_hex::hex_string(&Sha256::digest(first)) != MODEL_OPENING_SHA256 {
        return Err(invalid());
    }
    let tag = u8::deserialize_reader(&mut raw)?;
    let count = if tag == BOUND_FLEET { FLEET_SIZE as u8 } else { tag };
    if !matches!(usize::from(count), 1 | FLEET_SIZE) { return Err(invalid()); }
    let sources: [Source; FLEET_SIZE] = serde_json::from_str(include_str!("w15-sources.json")).map_err(io::Error::other)?;
    let mut origins = HashSet::new();
    let mut models = HashSet::new();
    let mut roots = HashSet::new();
    let mut containers = HashSet::new();
    let mut rows: Vec<Initial> = Vec::new();
    let mut next = 53u32;
    let mut total = 0u64;
    for i in 0..count {
        let model = Hash64::deserialize_reader(&mut raw)?;
        let descriptor = Hash64::deserialize_reader(&mut raw)?;
        let container = Hash64::deserialize_reader(&mut raw)?;
        let wire = field(&mut raw, crate::palw_qf1::readout_court::MAX_PROGRAM_DISCLOSURE_BYTES)?;
        let bytes = if i == 0 { first } else { field(&mut raw, LIMIT)? };
        let (layout, base, frame) = split_hex64_program(wire).ok_or_else(invalid)?;
        use crate::palw_native_resource_v1::{NativeWireReaderV1, NativeWireScanV1};
        let mut reader = NativeWireReaderV1::new(layout, layout.len() as u64);
        let shape = crate::palw_tir_class_v1::PalwTirLayoutV1::scan_native_wire_v1(&mut reader)?;
        if reader.remaining() != 0 || shape.heap > LIMIT as u64 { return Err(invalid()); }
        // Check lengths against the bounded slice before deserializing a variable class.
        let mut cursor = bytes.get(66..).ok_or_else(invalid)?;
        field(&mut cursor, LIMIT)?;
        if cursor.len() != layout.len()+64 || !cursor.starts_with(layout) { return Err(invalid()); }
        let (root, class): GenesisTirModel = borsh::from_slice(bytes)?;
        if [model, descriptor, container, root].contains(&Hash64::default()) || class.class_id(&root) != model
            || !models.insert(model) || !roots.insert(root) || !containers.insert(container)
            || i > 1 && rows.last().is_some_and(|m| m.model >= model)
        { return Err(invalid()); }
        let decoded = crate::palw_qf1::decoder_spec::DecoderSpec::open_registered(
            &descriptor.as_bytes(), base, frame, model, root, &class,
        ).map_err(io::Error::other)?;
        let (source,digest) = if i == 0 { (model,root) } else {
            (Hash64::deserialize_reader(&mut raw)?,Hash64::deserialize_reader(&mut raw)?)
        };
        let prior = sources.iter().find(|s| s.model == source).ok_or_else(invalid)?;
        if !origins.insert(source) || prior.context != class.layout.max_context || digest == Hash64::default()
            || (prior.convert && (prior.digest != Some(digest) || prior.tokenizer != Some(class.tokenizer_id)))
            || (!prior.convert && (source != model || prior.artifact != root || digest != root))
            || (prior.convert && sources.iter().any(|s| s.model == model))
        { return Err(invalid()); }
        let leaves = u64::from(decoded.spec.inventory_leaves);
        let binding = if i == 0 && tag == BOUND_FLEET {
            if faster_hex::hex_string(&Sha256::digest(FIRST_CONTAINER)) != "7c340b64da102b5bf72c6068d093049b1aa519fe41bea83a0f8e086e3770961d" {
                return Err(invalid());
            }
            Some(bound_container(FIRST_CONTAINER, model, container, root, &class, leaves)?)
        } else if i == 0 { None } else {
            Some(bound_container(field(&mut raw, LIMIT)?, model, container, root, &class, leaves)?)
        };
        let tir_sha256 = if prior.convert {
            let file = <[u8; 32]>::deserialize_reader(&mut raw)?;
            if file == [0; 32] { return Err(invalid()); }
            Some(file)
        } else { None };
        let mut funds = Vec::new();
        if i != 0 {
            let n = u16::deserialize_reader(&mut raw)?;
            // Optional treasury distribution, not a registration deposit or Job grant.
            if n > 1024 { return Err(invalid()); }
            for _ in 0..n {
                let amount = u64::deserialize_reader(&mut raw)?;
                total = total.checked_add(amount).ok_or_else(invalid)?;
                if amount == 0 || total > 41_222_000_000 { return Err(invalid()); }
                funds.push((next, amount));
                next += 1;
            }
        }
        rows.push(Initial { model, descriptor, container, binding, tir_sha256, funds, source, digest, opening: (root, class),
            registration: hex64_registration_ref(model, root, container, wire),
            disclosure: wire.to_vec(), leaves });
    }
    if !raw.is_empty() { return Err(invalid()); }
    Ok(rows)
}

impl GenesisManifest {
    pub(in crate::config) fn initial_by_reference(&self, accepted: Hash64) -> Option<crate::config::params::IsolatedModel<'_>> {
        self.initial_terms(self.initial.iter().find(|r| r.id(self.genesis_hash) == accepted)?.model)
    }

    pub(in crate::config) fn initial_terms(&self, model: Hash64) -> Option<crate::config::params::IsolatedModel<'_>> {
        let row = self.initial.iter().find(|m| m.model == model)?;
        Some(crate::config::params::IsolatedModel {
            model, tokenizer: row.opening.1.tokenizer_id, accepted: row.id(self.genesis_hash), descriptor: row.descriptor, registration: row.registration,
            artifact: row.opening.0, container: row.container, leaves: row.leaves,
            disclosure: &row.disclosure, from: self.full_daa,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_paid_container_opens_at_genesis_without_a_registration_transaction() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../docs/evidence/palw/testnet12-smollm2-1.7b-hex64-candidate.json"
        )).unwrap();
        let raw = fixture["programDisclosureHex"].as_str().unwrap().as_bytes();
        let mut program = vec![0; raw.len() / 2];
        faster_hex::hex_decode(raw, &mut program).unwrap();
        let (layout, base, frame) = split_hex64_program(&program).unwrap();
        let binding: PalwTirContainerBindingV1 = borsh::from_slice(FIRST_CONTAINER).unwrap();
        let root: Hash64 = serde_json::from_value(fixture["inventoryRoot"].clone()).unwrap();
        let descriptor: Hash64 = serde_json::from_value(fixture["descriptor"].clone()).unwrap();
        let class = crate::palw_tir_class_v1::PalwTirClassV1 {
            version: 1, program: binding.opening.program.clone(), layout: borsh::from_slice(layout).unwrap(),
            tokenizer_id: binding.opening.tokenizer_id,
        };
        let opening = borsh::to_vec(&(root, &class)).unwrap();
        assert_eq!(faster_hex::hex_string(&Sha256::digest(&opening)), MODEL_OPENING_SHA256);
        let model = class.class_id(&root);
        let decoded = crate::palw_qf1::decoder_spec::DecoderSpec::open_registered(
            &descriptor.as_bytes(), base, frame, model, root, &class,
        ).unwrap();
        let leaves = u64::from(decoded.spec.inventory_leaves);
        assert_eq!(*bound_container(FIRST_CONTAINER, model, binding.container_root, root, &class, leaves).unwrap(), binding);
        assert!(bound_container(FIRST_CONTAINER, model, binding.container_root, root, &class, leaves+1).is_err());
        // A single opening cannot claim all five authorizations.
        let mut wire = vec![1];
        for id in [model, descriptor, binding.container_root] { wire.extend(id.as_bytes()); }
        wire.extend(borsh::to_vec(&program).unwrap());
        assert!(parse(&wire, &opening).unwrap()[0].binding.is_none());
        wire[0] = BOUND_FLEET;
        assert!(parse(&wire, &opening).is_err());
    }

    #[test]
    fn initial_binding_reopens_the_exact_container_and_leaf_count() {
        let x = crate::palw_tir_court_v1::test_support::tiny_execution(None);
        let root = x.binding.artifact_root;
        let class = &x.binding.class;
        let (record, _) = crate::palw_tir_admission_v1::palw_tir_class_record_v1(class, &root).unwrap();
        let binding = crate::palw_tir_container_v1::test_binding_v1(&record, root, br#"{"model":"tiny"}"#);
        let wire = borsh::to_vec(&binding).unwrap();
        let read = |raw: &[u8], container, leaves| {
            bound_container(raw, binding.class_id, container, root, class, leaves)
        };
        let container = binding.container_root;
        assert_eq!(*read(&wire, container, 3).unwrap(), binding);
        assert!(read(&wire, container, 4).is_err());
        assert!(read(&wire, Hash64::default(), 3).is_err());
        assert!(read(&wire[..wire.len()-1], container, 3).is_err());
        let mut changed = wire;
        changed.push(0);
        assert!(read(&changed, container, 3).is_err());
    }
}
