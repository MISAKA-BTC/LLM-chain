//! RFC 0001 §11.8.1. An independent checkpoint constrains local adoption.
//! None of these UTC observations participates in ledger execution.
use crate::{Hash64, network::NetworkId};
use borsh::{BorshDeserialize, BorshSerialize};
use kaspa_hashes::Hash;
use sha3::{Digest, Sha3_512};
use std::io;

type Permit = std::sync::RwLockReadGuard<'static, ()>;
enum Issuer {
    Node(Release, fn() -> io::Result<Permit>),
    Companion(companion::Reader),
}
static ISSUER: std::sync::OnceLock<Issuer> = std::sync::OnceLock::new();

/// The node and its local reader are alternative custody owners. Installing
/// a second one must not switch a writer to a different scope or lock order.
pub fn install_issuer_guard(genesis: Hash64, check: fn() -> io::Result<Permit>) -> io::Result<()> {
    let release = unique_release(RELEASES, genesis)?.ok_or_else(|| invalid("missing approved issuer release"))?;
    ISSUER.set(Issuer::Node(release, check)).map_err(|_| io::Error::other("a signing guard is already installed"))
}

#[must_use]
pub struct SigningPermit {
    _node: Option<Permit>,
    _companion: Option<std::fs::File>,
}

impl SigningPermit {
    /// Recheck at handoff while retaining the original lock. A synchronous
    /// node guard cannot be converted or carried across await.
    pub fn into_companion_file(self) -> io::Result<std::fs::File> {
        self.transfer(ISSUER.get(), RELEASES)
    }

    fn transfer(self, issuer: Option<&Issuer>, releases: &[Release]) -> io::Result<std::fs::File> {
        let held = self._companion.ok_or_else(|| invalid("a node issuer cannot act as a companion"))?;
        let Some(Issuer::Companion(reader)) = issuer else {
            return Err(invalid("missing installed companion for handoff"));
        };
        reader.transfer(held, releases)
    }
}

fn acquire(issuer: Option<&Issuer>, scope: Option<Hash64>, releases: &[Release]) -> io::Result<Option<SigningPermit>> {
    let Some(issuer) = issuer else {
        if scope.is_some_and(|g| releases.iter().any(|r| r.genesis == g)) {
            return Err(invalid("the approved issuer for this genesis is not installed"));
        }
        return Ok(None);
    };
    let genesis = match issuer {
        Issuer::Node(release, _) => release.genesis,
        Issuer::Companion(reader) => reader.genesis(),
    };
    if scope.is_some_and(|g| g != genesis) {
        return Err(invalid("issuer belongs to another genesis"));
    }
    // An installed issuer must still match exactly one complete active
    // release, including for legacy callers without a genesis argument.
    let permit = match issuer {
        Issuer::Node(installed, check) => {
            if unique_release(releases, genesis)? != Some(*installed) {
                return Err(invalid("installed node differs from the active issuer release"));
            }
            SigningPermit { _node: Some(check()?), _companion: None }
        }
        Issuer::Companion(reader) => SigningPermit { _node: None, _companion: Some(reader.check_against(releases)?) },
    };
    Ok(Some(permit))
}

/// A synchronous leaf call only. Retain even a signature racing a stop in
/// its original journal. Publication separately rechecks the current hold.
pub fn sign_leaf(
    key: &libcrux_ml_dsa::ml_dsa_87::MLDSA87SigningKey,
    message: &[u8],
    domain: &[u8],
    randomness: [u8; 32],
) -> io::Result<libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature> {
    let _permit = signing_permit()?;
    libcrux_ml_dsa::ml_dsa_87::sign(key, message, domain, randomness).map_err(|_| io::Error::other("ML-DSA-87 signing failed"))
}

pub const DAY_MS: u64 = 86_400_000;
pub const MAX_AGE_MS: u64 = 7 * DAY_MS;

pub mod companion;
const RELEASES: &[Release] = &[];

fn unique_release(rows: &[Release], genesis: Hash64) -> io::Result<Option<Release>> {
    let mut entries = rows.iter().copied().filter(|r| r.genesis == genesis);
    let first = entries.next();
    if entries.next().is_some()
        || first.is_some_and(|r| r.digest == Hash64::default() || r.genesis == Hash64::default() || r.params == Hash::default())
    {
        return Err(invalid("ambiguous or missing active issuer pin"));
    }
    Ok(first)
}

/// None is reserved for an unarmed genesis. A conflicting release or
/// network alias may not silently revert a writer to its legacy behavior.
pub fn checked_release(network: NetworkId, genesis: Hash64) -> io::Result<Option<Release>> {
    let pin = unique_release(RELEASES, genesis)?;
    if pin.is_some_and(|p| p.network != network) {
        return Err(invalid("issuer genesis belongs to another network"));
    }
    Ok(pin)
}

/// Detached wallet methods have only a network ID. They cannot prove
/// which genesis a cached UTXO belongs to, so an armed network requires
/// an online review even if a matching local issuer is already installed.
pub fn require_unarmed_network(network: NetworkId) -> io::Result<()> {
    reject_network_only(RELEASES, network)
}

fn reject_network_only(rows: &[Release], network: NetworkId) -> io::Result<()> {
    if rows.iter().any(|entry| entry.network == network) {
        return Err(invalid("live genesis and issuer review required before signing"));
    }
    Ok(())
}

/// SDK payloads carry the native network domain, not a free-standing
/// genesis. Resolve only an exact, unique release in the local edition.
/// A name-only legacy domain cannot identify an armed incarnation.
pub fn signing_permit_for_domain(domain: Hash64) -> io::Result<Option<SigningPermit>> {
    domain_permit(ISSUER.get(), RELEASES, domain)
}

fn domain_permit(issuer: Option<&Issuer>, rows: &[Release], domain: Hash64) -> io::Result<Option<SigningPermit>> {
    scoped_domain_permit(issuer, rows, domain, None)
}

/// A relay must bind both the retained transaction and its destination.
/// The remote network id can veto a send but cannot confer authority.
pub fn dispatch_permit(domain: Hash64, destination: NetworkId) -> io::Result<Option<SigningPermit>> {
    scoped_domain_permit(ISSUER.get(), RELEASES, domain, Some(destination))
}

fn scoped_domain_permit(
    issuer: Option<&Issuer>,
    rows: &[Release],
    domain: Hash64,
    destination: Option<NetworkId>,
) -> io::Result<Option<SigningPermit>> {
    use crate::palw_attempt_v2::palw_network_domain_v2_for;
    let mut genesis = None;
    for row in rows {
        let name = row.network.to_string();
        if domain == palw_network_domain_v2_for(name.as_bytes(), None) {
            return Err(invalid("issuer domain lacks its genesis"));
        }
        if domain == palw_network_domain_v2_for(name.as_bytes(), Some(row.genesis)) {
            if genesis.is_some() || unique_release(rows, row.genesis)? != Some(*row) {
                return Err(invalid("ambiguous or invalid local issuer domain"));
            }
            if destination.is_some_and(|net| net != row.network) {
                return Err(invalid("different issuer destination"));
            }
            genesis = Some(row.genesis);
        }
    }
    if let Some(net) = destination
        && genesis.is_none()
    {
        reject_network_only(rows, net)?;
    }
    if issuer.is_some() && genesis.is_none() {
        return Err(invalid("domain differs from the installed issuer"));
    }
    acquire(issuer, genesis, rows)
}

/// Discovery only. Authorization paths must propagate checked_release errors.
pub fn approved_release(network: NetworkId, genesis: Hash64) -> Option<Release> {
    checked_release(network, genesis).ok().flatten()
}

/// For existing infallible synchronous signing methods only. The caller
/// must end the scope before journalling, submission or another permit.
pub fn signing_permit() -> io::Result<Option<SigningPermit>> {
    acquire(ISSUER.get(), None, RELEASES)
}

/// For a known payment or signing scope, a missing owner cannot degrade an
/// approved release to unguarded operation. Historical networks stay unarmed.
pub fn signing_permit_for(genesis: Hash64) -> io::Result<Option<SigningPermit>> {
    acquire(ISSUER.get(), Some(genesis), RELEASES)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct Roots {
    pub state: Hash64,
    pub utxo: Hash64,
    pub evm: Hash64,
    pub authorization_index: Hash64,
    pub liabilities: Hash64,
    pub materials: Hash64,
    pub policy: Hash64,
}

/// The timestamp of the protected block comes from its verified header,
/// not an extra field supplied in the manifest. All seven roots are required,
/// including any canonical empty roots for the applicable profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct ManifestV1 {
    pub version: u16,
    pub network: NetworkId,
    pub genesis: Hash64,
    pub params: Hash,
    pub generation: u64,
    pub previous: Hash64,
    pub block: Hash64,
    pub position: u64,
    pub daa: u64,
    pub rate_clock_ms: u64,
    pub roots: Roots,
    pub verifier: u16,
    pub issued_ms: u64,
    pub expires_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Release {
    pub network: NetworkId,
    pub genesis: Hash64,
    pub params: Hash,
    pub verifier: u16,
    pub digest: Hash64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    First,
    Resume,
    Update,
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

impl ManifestV1 {
    pub fn decode(bytes: &[u8]) -> io::Result<Self> {
        let row = Self::try_from_slice(bytes)?;
        if row.version != 1
            || borsh::to_vec(&row)? != bytes
            || row.genesis == Hash64::default()
            || row.block == Hash64::default()
            || row.params == Hash::default()
        {
            return Err(invalid("unknown or incomplete bootstrap manifest"));
        }
        Ok(row)
    }

    pub fn digest(&self) -> io::Result<Hash64> {
        Ok(Hash64::from_bytes(
            Sha3_512::new().chain_update(b"MISAKA/T13/BOOTSTRAP/v1").chain_update(borsh::to_vec(self)?).finalize().into(),
        ))
    }

    /// Only the two independent commitments authorize an input to the
    /// history checker. Neither one substitutes for a checked branch.
    pub fn check_pins(&self, release: Release, operator: Hash64) -> io::Result<()> {
        if self.version != 1
            || self.network != release.network
            || self.genesis != release.genesis
            || self.params != release.params
            || self.verifier != release.verifier
            || release.digest == Hash64::default()
            || release.digest != operator
            || self.digest()? != operator
        {
            return Err(invalid("bootstrap network, verifier or independent pins disagree"));
        }
        Ok(())
    }

    /// This structural check must be followed by authenticated ancestry,
    /// execution and root checks on the actual staged database.
    pub fn transition(&self, prior: Option<&Self>) -> io::Result<Decision> {
        let Some(prior) = prior else {
            if self.previous != Hash64::default() {
                return Err(invalid("retrieve the missing prior bootstrap manifest"));
            }
            return Ok(Decision::First);
        };
        if self == prior {
            return Ok(Decision::Resume);
        }
        if prior.generation.checked_add(1) != Some(self.generation) || self.previous != prior.digest()? {
            return Err(invalid("bootstrap fork, skipped generation or regressed protected position"));
        }
        self.check_protected_point(prior)?;
        Ok(Decision::Update)
    }

    // Necessary even when only the endpoints of a verified history
    // are visible to a companion. This never proves an intervening edge.
    fn check_protected_point(&self, prior: &Self) -> io::Result<()> {
        if prior.network != self.network
            || prior.genesis != self.genesis
            || self.position < prior.position
            || self.daa < prior.daa
            || self.rate_clock_ms < prior.rate_clock_ms
            || self.issued_ms < prior.issued_ms
            || (self.position == prior.position && self.block != prior.block)
            || (self.block == prior.block
                && (self.position, self.daa, self.rate_clock_ms) != (prior.position, prior.daa, prior.rate_clock_ms))
        {
            return Err(invalid("bootstrap fork, skipped generation or regressed protected position"));
        }
        Ok(())
    }

    pub fn bootstrap_until(&self, authenticated_ms: u64, now_ms: u64, high_water_ms: u64, original_end_ms: u64) -> io::Result<u64> {
        let issued_end = self.issued_ms.checked_add(MAX_AGE_MS).ok_or_else(|| invalid("bootstrap issue time overflow"))?;
        let protected_end = authenticated_ms.checked_add(MAX_AGE_MS).ok_or_else(|| invalid("bootstrap protected time overflow"))?;
        let end = self.expires_ms.min(issued_end).min(protected_end).min(original_end_ms);
        if authenticated_ms == 0
            || self.issued_ms < authenticated_ms
            || self.issued_ms > now_ms
            || now_ms < high_water_ms
            || now_ms >= end
        {
            return Err(io::Error::new(io::ErrorKind::WouldBlock, "bootstrap clock or freshness unavailable"));
        }
        Ok(end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::NetworkType;

    #[test]
    fn a_failed_installed_guard_cannot_fall_back_to_the_unarmed_contract() {
        static WRITERS: std::sync::RwLock<()> = std::sync::RwLock::new(());
        let m = fixture();
        let releases =
            [Release { network: m.network, genesis: m.genesis, params: m.params, verifier: m.verifier, digest: m.digest().unwrap() }];
        let target = Some(m.genesis);
        assert!(acquire(None, target, &[]).unwrap().is_none());
        assert!(acquire(None, target, &releases).is_err());
        let held = Issuer::Node(releases[0], || Err(io::Error::other("held")));
        assert!(acquire(Some(&held), target, &releases).is_err());
        let node = Issuer::Node(releases[0], || Ok(WRITERS.read().unwrap()));
        assert!(acquire(Some(&node), Some(m.block), &releases).is_err());
        let first = releases[0];
        assert!(acquire(Some(&node), target, &[]).is_err());
        assert!(acquire(Some(&node), None, &[Release { verifier: first.verifier + 1, ..first }]).is_err());
        assert!(acquire(Some(&node), target, &[Release { digest: m.block, ..first }]).is_err());
        for next in [
            first,
            Release { digest: m.block, ..first },
            Release { network: NetworkId::with_suffix(NetworkType::Testnet, 12), ..first },
        ] {
            for rows in [[first, next], [next, first]] {
                assert!(unique_release(&rows, m.genesis).is_err());
                assert!(acquire(Some(&node), target, &rows).is_err());
                assert!(acquire(Some(&node), None, &rows).is_err());
                assert!(unique_release(&rows, m.block).unwrap().is_none());
            }
        }
        assert_eq!(unique_release(&[first, Release { genesis: m.block, ..first }], m.genesis).unwrap(), Some(first));
        let gate = acquire(Some(&node), target, &releases).unwrap();
        assert!(WRITERS.try_write().is_err());
        drop(gate);
        assert!(WRITERS.try_write().is_ok());
    }

    #[test]
    fn detached_signers_cannot_downgrade_an_armed_network_or_borrow_another_genesis() {
        use crate::palw_attempt_v2::palw_network_domain_v2_for;
        static LIVE: std::sync::RwLock<()> = std::sync::RwLock::new(());
        let m = fixture();
        let row =
            Release { network: m.network, genesis: m.genesis, params: m.params, verifier: m.verifier, digest: m.digest().unwrap() };
        let name = m.network.to_string();
        let domain = |genesis| palw_network_domain_v2_for(name.as_bytes(), genesis);
        let target = domain(Some(m.genesis));
        let prior = NetworkId::with_suffix(NetworkType::Testnet, 12);
        assert!(reject_network_only(&[row], prior).is_ok());
        assert!(reject_network_only(&[row], row.network).is_err());
        assert!(reject_network_only(&[], row.network).is_ok());
        assert!(domain_permit(None, &[], target).unwrap().is_none());
        assert!(domain_permit(None, &[row], target).is_err());
        assert!(domain_permit(None, &[row], domain(None)).is_err());
        let live = Issuer::Node(row, || Ok(LIVE.read().unwrap()));
        let stopped = Issuer::Node(row, || Err(io::Error::other("held")));
        assert!(scoped_domain_permit(Some(&live), &[row], target, Some(row.network)).unwrap().is_some());
        assert!(scoped_domain_permit(Some(&live), &[row], target, Some(prior)).is_err());
        assert!(scoped_domain_permit(None, &[row], domain(Some(m.block)), Some(row.network)).is_err());
        assert!(scoped_domain_permit(None, &[row], domain(Some(m.block)), Some(prior)).unwrap().is_none());
        assert!(domain_permit(Some(&live), &[row], target).unwrap().is_some());
        assert!(domain_permit(Some(&live), &[row], target).unwrap().unwrap().into_companion_file().is_err());
        assert!(LIVE.try_write().is_ok(), "a refused transfer must release the synchronous permit");
        assert!(domain_permit(Some(&stopped), &[row], target).is_err());
        assert!(domain_permit(Some(&live), &[row], domain(Some(m.block))).is_err());
        assert!(domain_permit(Some(&live), &[row, row], target).is_err());
        assert!(domain_permit(Some(&live), &[row, Release { network: prior, ..row }], target).is_err());
        for bad in [Release { digest: Hash64::default(), ..row }, Release { params: Hash::default(), ..row }] {
            assert!(domain_permit(Some(&live), &[bad], target).is_err());
        }
    }

    pub(super) fn fixture() -> ManifestV1 {
        let h = Hash64::from_u64_word;
        ManifestV1 {
            version: 1,
            network: NetworkId::with_suffix(NetworkType::Testnet, 13),
            genesis: h(1),
            params: Hash::from_u64_word(2),
            generation: 5,
            previous: Hash64::default(),
            block: h(3),
            position: 10,
            daa: 11,
            rate_clock_ms: 12,
            roots: Roots {
                state: h(4),
                utxo: h(5),
                evm: Hash64::default(),
                authorization_index: h(6),
                liabilities: h(7),
                materials: h(8),
                policy: h(9),
            },
            verifier: 1,
            issued_ms: 101,
            expires_ms: MAX_AGE_MS + 101,
        }
    }

    #[test]
    fn both_pins_cover_every_root_and_do_not_authorize_generation_jumps() {
        let row = fixture();
        let bytes = borsh::to_vec(&row).unwrap();
        assert_eq!(ManifestV1::decode(&bytes).unwrap(), row);
        assert!(ManifestV1::decode(&[bytes.as_slice(), &[0]].concat()).is_err());
        assert!(ManifestV1::decode(&bytes[..bytes.len() - 1]).is_err());
        let digest = row.digest().unwrap();
        let release = Release { network: row.network, genesis: row.genesis, params: row.params, verifier: row.verifier, digest };
        row.check_pins(release, digest).unwrap();
        assert!(row.check_pins(release, Hash64::default()).is_err());
        assert!(row.check_pins(Release { network: NetworkId::with_suffix(NetworkType::Testnet, 12), ..release }, digest).is_err());
        let mut changed = row;
        changed.roots.liabilities = Hash64::default();
        assert!(changed.check_pins(release, digest).is_err());
        assert!(changed.transition(Some(&row)).is_err());
        assert_eq!(row.transition(None).unwrap(), Decision::First);
        assert_eq!(row.transition(Some(&row)).unwrap(), Decision::Resume);
        let next = ManifestV1 { generation: 6, previous: digest, ..row };
        assert_eq!(next.transition(Some(&row)).unwrap(), Decision::Update);
        assert!(next.transition(None).is_err());
        assert!(ManifestV1 { generation: 7, ..next }.transition(Some(&row)).is_err());
    }

    #[test]
    fn bootstrap_uses_both_exclusive_clocks_and_respects_the_original_deadline() {
        let row = fixture();
        let limit = MAX_AGE_MS + 100;
        assert_eq!(row.bootstrap_until(100, limit - 1, 101, u64::MAX).unwrap(), limit);
        for (header, now, prior, end) in [
            (100, limit, 0, u64::MAX),
            (102, 103, 0, limit),
            (100, 100, 0, limit),
            (100, 150, 151, limit),
            (100, 150, 0, 150),
            (0, 120, 0, limit),
        ] {
            assert!(row.bootstrap_until(header, now, prior, end).is_err());
        }
    }
}
