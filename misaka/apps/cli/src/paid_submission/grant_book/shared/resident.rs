//! Read-only inventory while enrollment holds the home writer lock. Never
//! import the payer seed, reconstruct an intent or resolve a branch here.
mod authority;
mod evidence;
mod ordinary;
mod ready;
#[cfg(test)]
mod tests;

use kaspa_consensus_core::{Hash64, tx::TransactionOutpoint as Point};
use libcrux_ml_dsa::ml_dsa_87::{self, MLDSA87VerificationKey as Key};
use misaka_input_reservations::shared::{RequiredHold, ResidentInventory, resident_hold};
use misaka_palw_remote::tb1_exposure::resident_authority::{
    self as auth, authority_id,
    legacy::{self, AutonomousOperationPolicyV1 as Operation, MinimalPaymentTermsV2 as Payment},
};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, OpenOptions},
    io::{self, Read},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

const POLICY_BYTES: usize = 1 << 20;
const OPERATION: &str = "autonomous-operation-policy-v1.json";
const PAYMENT: &str = "autonomous-minimal-review-payments-v2.json";
const OP_ROWS: &str = "autonomous-reservation-";
const OP_SEAL: &str = "autonomous-commit-v1-";
const PAY_ROWS: &str = "minimal-payment-reservation-";
const PAY_SEAL: &str = "minimal-payment-commit-v1-";

fn bad() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "resident reservation or original payment evidence missing, inconsistent or outside signed limits",
    )
}
fn digest(raw: &[u8]) -> Hash64 {
    Hash64::from_bytes(*blake2b_simd::blake2b(raw).as_array())
}

fn read(root: &Path, name: &str, max: usize) -> io::Result<Option<Vec<u8>>> {
    let path = root.join(name);
    let file = match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    if !meta.is_file() || meta.len() > max as u64 {
        return Err(bad());
    }
    let mut raw = Vec::new();
    file.take(max as u64 + 1).read_to_end(&mut raw)?;
    let after = path.symlink_metadata()?;
    if raw.len() as u64 != meta.len() || (after.dev(), after.ino(), after.len()) != (meta.dev(), meta.ino(), meta.len()) {
        return Err(bad());
    }
    Ok(Some(raw))
}
fn required(root: &Path, name: &str, max: usize) -> io::Result<Vec<u8>> {
    read(root, name, max)?.ok_or_else(bad)
}

fn check_pin(root: &Path, name: &str, expected: &[u8], used: bool) -> io::Result<()> {
    match read(root, name, expected.len())? {
        Some(raw) if raw == expected => Ok(()),
        None if !used => Ok(()),
        _ => Err(bad()),
    }
}

// Files are sparse by physical index. Each multi-action row advances by
// its actual payment count, not its number of inputs or its contingent KEY.
struct Slots {
    prefix: String,
    seal: String,
    files: BTreeMap<usize, (bool, bool)>,
}
impl Slots {
    fn new(root: &Path, policy: Option<(Hash64, u32)>, row: &str, seal: &str) -> io::Result<Self> {
        let mut files = BTreeMap::new();
        let (id, max) = policy.unwrap_or_default();
        let prefix = format!("{row}{id}-");
        let stamp = format!("{seal}{id}-");
        for entry in fs::read_dir(root)? {
            let name = entry?.file_name();
            let raw = name.as_encoded_bytes();
            let receipt = !seal.is_empty() && raw.starts_with(seal.as_bytes());
            if !receipt && !raw.starts_with(row.as_bytes()) {
                continue;
            }
            let expected = if receipt { &stamp } else { &prefix };
            let suffix = raw.strip_prefix(expected.as_bytes()).ok_or_else(bad)?;
            let i = std::str::from_utf8(suffix).ok().and_then(|s| s.parse::<usize>().ok()).ok_or_else(bad)?;
            if i >= max as usize || i.to_string().as_bytes() != suffix {
                return Err(bad());
            }
            let flags = files.entry(i).or_insert((false, false));
            if receipt {
                flags.1 = true;
            } else {
                flags.0 = true;
            }
        }
        Ok(Self { prefix, seal: stamp, files })
    }
    fn walk(self, root: &Path, max: usize, mut consume: impl FnMut(usize, &[u8], Hash64) -> io::Result<usize>) -> io::Result<()> {
        let mut next = 0;
        for (i, (present, sealed)) in self.files {
            if !present || i != next {
                return Err(bad());
            }
            let raw = required(root, &format!("{}{i}", self.prefix), max)?;
            let record = digest(&raw);
            // A complete pre-seal append remains chargeable. An orphan seal cannot create a payment.
            if sealed {
                check_pin(root, &format!("{}{i}", self.seal), record.as_byte_slice(), true)?;
            }
            let width = consume(i, &raw, record)
                .map_err(|e| io::Error::new(e.kind(), format!("resident journal {}{i} failed validation: {e}", self.prefix)))?;
            if width == 0 {
                return Err(bad());
            }
            next = next.checked_add(width).ok_or_else(bad)?;
        }
        Ok(())
    }
}

#[derive(borsh::BorshDeserialize)]
struct Review {
    action: Hash64,
    binding: Hash64,
    offer: Hash64,
    lease: Hash64,
    allocation: Hash64,
    input: Point,
    input_sompi: u64,
    service_sompi: u64,
    fee_sompi: u64,
    signed_bytes: u64,
    admitted_daa: u64,
}

fn charge(total: &mut u64, value: u64, limit: u64) -> io::Result<()> {
    *total = total.checked_add(value).filter(|n| *n <= limit).ok_or_else(bad)?;
    Ok(())
}

fn reviews(
    root: &Path,
    terms: &Payment,
    key: &Key,
    id: Hash64,
    slots: Slots,
    evidence: &mut evidence::Evidence,
) -> io::Result<Vec<RequiredHold>> {
    let extended = authority::successors(root, key, id, terms, !slots.files.is_empty())?;
    let mut groups = Vec::new();
    let (mut fees, mut service, mut input, mut bytes) = (0, 0, 0, 0);
    slots.walk(root, 2048, |index, raw, record| {
        let r: Review = borsh::from_slice(raw)?;
        let action = digest(&borsh::to_vec(&(legacy::MINIMAL_PAYMENT_DOMAIN, id, r.offer, r.allocation))?);
        if [r.action, r.binding, r.offer, r.lease, r.allocation].contains(&Hash64::default())
            || r.action != action
            || (!terms.leases.contains(&r.lease) && !extended)
            || !(terms.not_before_daa..terms.expires_daa).contains(&r.admitted_daa)
            || r.fee_sompi == 0
            || r.fee_sompi > terms.maximum_fee_per_action_sompi
            || r.service_sompi == 0
            || r.signed_bytes == 0
            || r.service_sompi.checked_add(r.fee_sompi).is_none_or(|n| n >= r.input_sompi)
        {
            return Err(bad());
        }
        charge(&mut fees, r.fee_sompi, terms.maximum_total_fees_sompi)?;
        charge(&mut service, r.service_sompi, terms.maximum_service_sompi)?;
        charge(&mut input, r.input_sompi, terms.maximum_reserved_input_sompi)?;
        charge(&mut bytes, r.signed_bytes, terms.maximum_signed_bytes)?;
        evidence.review(root, key, &r)?;
        groups.push(resident_hold(terms.genesis, id, index, record, &[(r.input, r.action, r.binding)])?);
        Ok(1)
    })?;
    Ok(groups)
}

pub(super) fn scan(roots: &[PathBuf]) -> io::Result<Vec<ResidentInventory>> {
    let mut result = Vec::new();
    for root in roots {
        let before = root.symlink_metadata()?;
        if !before.is_dir() || !root.is_absolute() {
            return Err(bad());
        }
        let operation = read(root, OPERATION, POLICY_BYTES)?;
        let payment = read(root, PAYMENT, POLICY_BYTES)?;
        let op: Option<legacy::SignedAutonomousOperationPolicyV1> = operation.as_deref().map(serde_json::from_slice).transpose()?;
        let pay: Option<legacy::SignedMinimalPaymentPolicyV2> = payment.as_deref().map(serde_json::from_slice).transpose()?;
        let verified = op
            .as_ref()
            .map(|signed| -> io::Result<_> {
                let terms = &signed.terms;
                let body = borsh::to_vec(terms)?;
                let (key, canonical) = authority::verify(
                    &signed.verification_key_hex,
                    &signed.signature_hex,
                    legacy::OPERATION_DOMAIN,
                    &body,
                    terms.payer,
                )?;
                Ok((terms, key, canonical, authority_id(legacy::OPERATION_DOMAIN, &body)))
            })
            .transpose()?;
        let (genesis, fee_plan, ready) = authority::fee_plan(root, op.as_ref().map(|s| &s.terms), pay.as_ref().map(|s| &s.terms))?;
        let is_ready_plan = ready.is_some();
        let mut evidence = evidence::Evidence::new(ready);
        let mut pins = HashSet::new();
        if let Some((terms, key, canonical, policy)) = verified {
            let slots = Slots::new(root, Some((policy, terms.maximum_actions)), OP_ROWS, OP_SEAL)?;
            let name = format!("autonomous-policy-{policy}");
            check_pin(root, &name, &canonical, !slots.files.is_empty())?;
            pins.insert(name);
            pins.insert(format!("resident-shared-inputs-v1-{policy}"));
            let groups = ordinary::groups(root, terms, &key, policy, slots, &mut evidence)?;
            result.push(ResidentInventory { root: root.clone(), genesis, policy, groups });
        } else {
            Slots::new(root, None, OP_ROWS, OP_SEAL)?;
            Slots::new(root, None, "tb1-source-v1-", "")?;
            Slots::new(root, None, "resident-source-held-v1-", "")?;
        }
        if let Some(signed) = &pay {
            let terms = &signed.terms;
            let body = borsh::to_vec(terms)?;
            let (key, canonical) = authority::verify(
                &signed.verification_key_hex,
                &signed.signature_hex,
                legacy::MINIMAL_PAYMENT_DOMAIN,
                &body,
                terms.payer,
            )?;
            let policy = authority_id(legacy::MINIMAL_PAYMENT_DOMAIN, &body);
            let slots = Slots::new(root, Some((policy, terms.maximum_actions)), PAY_ROWS, PAY_SEAL)?;
            let name = format!("minimal-payment-policy-{policy}");
            check_pin(root, &name, &canonical, !slots.files.is_empty())?;
            pins.insert(name);
            pins.insert(format!("resident-shared-inputs-v1-{policy}"));
            let groups = reviews(root, terms, &key, policy, slots, &mut evidence)?;
            result.push(ResidentInventory { root: root.clone(), genesis, policy, groups });
        } else {
            Slots::new(root, None, PAY_ROWS, PAY_SEAL)?;
        }
        evidence.finish(root)?;
        for entry in fs::read_dir(root)? {
            let name = entry?.file_name();
            let bytes = name.as_encoded_bytes();
            // Only the original payer may resolve a staged group. Importing
            // its shorter visible prefix could certify an incomplete ledger.
            if bytes.starts_with(b"resident-prepared-v1-") {
                return Err(bad());
            }
            if ["resident-shared-inputs-v1-", "autonomous-policy-", "minimal-payment-policy-"]
                .iter()
                .any(|prefix| bytes.starts_with(prefix.as_bytes()))
                && !name.to_str().is_some_and(|s| pins.contains(s))
            {
                return Err(bad());
            }
        }
        let after = root.symlink_metadata()?;
        if (before.dev(), before.ino()) != (after.dev(), after.ino())
            || read(root, OPERATION, POLICY_BYTES)? != operation
            || read(root, PAYMENT, POLICY_BYTES)? != payment
            || authority::fee_plan(root, op.as_ref().map(|s| &s.terms), pay.as_ref().map(|s| &s.terms))
                .map(|(g, id, ready)| (g, id, ready.is_some()))?
                != (genesis, fee_plan, is_ready_plan)
        {
            return Err(bad());
        }
    }
    Ok(result)
}
