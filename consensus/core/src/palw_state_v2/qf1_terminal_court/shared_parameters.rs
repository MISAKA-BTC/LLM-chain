//! Authenticated MODEL openings share a single body by inventory root and leaf.
//! Each Claim holds its own reference through its original retention obligations.
use super::*;
use crate::palw_kernel_route_v1::PalwKernelRouteStateV1;
use crate::palw_qf1::hex64_history::PARAM_FRAGMENT_BYTES;
use std::collections::BTreeMap;
use std::io::{Error, ErrorKind, Result as IoResult};

pub(super) const BODY: &[u8; 8] = b"G14SPAR1";
pub(super) const META: &[u8; 8] = b"G14SPCT1";
pub(super) const LINK: &[u8; 8] = b"G14SPLK1";

fn key_for(tag: &[u8; 8], id: Hash64, index: u32) -> Vec<u8> {
    [tag.as_slice(), id.as_byte_slice(), &index.to_be_bytes()].concat()
}

fn corrupt() -> Error {
    Error::new(ErrorKind::InvalidData, "inconsistent shared Court parameter fragment")
}

fn parse_key(key: &[u8]) -> IoResult<(Hash64, u32)> {
    let key: &[u8; 76] = key.try_into().map_err(|_| corrupt())?;
    Ok((
        Hash64::from_bytes(key[8..72].try_into().expect("fixed root")),
        u32::from_be_bytes(key[72..].try_into().expect("fixed index")),
    ))
}

fn body_shape(bytes: &[u8], index: u32) -> bool {
    (5..=PARAM_FRAGMENT_BYTES).contains(&bytes.len()) && bytes[..4] == index.to_le_bytes()
}

fn digest(bytes: &[u8]) -> Hash64 {
    Hash64::from_bytes(*blake2b_simd::blake2b(bytes).as_array())
}

fn rows<'a>(route: &'a PalwKernelRouteStateV1, prefix: Vec<u8>) -> impl Iterator<Item = (&'a Vec<u8>, &'a Vec<u8>)> {
    route
        .aux
        .range((TABLE, prefix.clone())..)
        .take_while(move |((table, key), _)| *table == TABLE && key.starts_with(&prefix))
        .map(|((_, key), raw)| (key, raw))
}

fn entry<'a>(route: &'a PalwKernelRouteStateV1, root: Hash64, index: u32) -> IoResult<Option<(&'a [u8], u64, Hash64)>> {
    match (route.aux.get(&(TABLE, key_for(BODY, root, index))), route.aux.get(&(TABLE, key_for(META, root, index)))) {
        (None, None) => Ok(None),
        (Some(bytes), Some(raw)) => {
            let (count, hash) = borsh::from_slice::<(u64, Hash64)>(raw)?;
            if count == 0 || !body_shape(bytes, index) {
                return Err(corrupt());
            }
            Ok(Some((bytes, count, hash)))
        }
        _ => Err(corrupt()),
    }
}

impl PalwChainStateV2 {
    /// A candidate for a paid reference. The owning Claim must establish its own
    /// inventory binding and hold before an indirect filing can consume these bytes.
    pub(crate) fn qf1_shared_parameter_piece(&self, claim: Hash64, index: u32) -> Option<&[u8]> {
        let root = self.qf1_local_artifact_root(claim)?;
        let (bytes, _, _) = entry(self.kernel_route.as_ref()?, root, index).ok()??;
        Some(bytes)
    }

    pub(crate) fn qf1_parameter_count_fits(&self, claim: Hash64, additional: usize) -> bool {
        let Some(policy) = self.qf1_local_evidence_policy(claim) else { return true };
        let Some(limit) = policy.concurrent_cases.checked_mul(policy.parameter_pieces_per_case) else { return false };
        let Some(route) = &self.kernel_route else { return false };
        rows(route, public_key(LINK, claim)).count().checked_add(additional).is_some_and(|n| (n as u64) <= u64::from(limit))
    }

    pub(crate) fn qf1_parameter_bytes(&self, claim: Hash64, bytes: usize) -> Option<u64> {
        let len = u64::try_from(bytes).ok()?;
        if self.qf1_local_evidence_policy(claim).is_some() {
            len.checked_add(crate::palw_tb1::qf1_terminal_carrier::SHARED_PARAMETER_OVERHEAD_BYTES)
        } else {
            Some(len)
        }
    }
}

pub(super) fn owned<'a>(route: &'a PalwKernelRouteStateV1, claim: Hash64, root: Hash64, index: u32) -> Option<&'a [u8]> {
    let linked = route.aux_row::<Hash64>(TABLE, &key_for(LINK, claim, index))?;
    if linked != root {
        return None;
    }
    Some(entry(route, root, index).ok()??.0)
}

pub(super) fn store(
    b: &mut TransitionBuilder<'_>,
    claim: Hash64,
    root: Hash64,
    index: u32,
    bytes: &[u8],
    reference_only: bool,
) -> Result<(), PalwStateV2Error> {
    let invalid = || PalwStateV2Error::DeltaMismatch("invalid shared MODEL fragment or owner");
    let route = b.state.kernel_route.as_ref().ok_or_else(invalid)?;
    let link = key_for(LINK, claim, index);
    if b.state.qf1_local_artifact_root(claim) != Some(root)
        || !body_shape(bytes, index)
        || route.aux.contains_key(&(TABLE, link.clone()))
        || !b.state.qf1_parameter_count_fits(claim, 1)
    {
        return Err(invalid());
    }
    let hash = digest(bytes);
    let count = match entry(route, root, index).map_err(|_| invalid())? {
        Some((prior, count, prior_hash)) => {
            if prior != bytes || prior_hash != hash {
                return Err(invalid());
            }
            count.checked_add(1).ok_or_else(invalid)?
        }
        None if reference_only => return Err(invalid()),
        None => {
            b.write_kernel_row(TABLE, key_for(BODY, root, index), Some(bytes.to_vec()))?;
            1
        }
    };
    b.write_kernel_row_encoded_v1(TABLE, &key_for(META, root, index), Some(&(count, hash)))?;
    b.write_kernel_row_encoded_v1(TABLE, &link, Some(&root))
}

pub(super) fn release(b: &mut TransitionBuilder<'_>, claim: Hash64) -> Result<(), PalwStateV2Error> {
    let invalid = || PalwStateV2Error::DeltaMismatch("invalid shared MODEL retention reference");
    let prefix = public_key(LINK, claim);
    while let Some(route) = &b.state.kernel_route {
        let Some((key, raw)) = rows(route, prefix.clone()).next() else { break };
        let link = key.clone();
        let (_, index) = parse_key(&link).map_err(|_| invalid())?;
        let root = borsh::from_slice::<Hash64>(raw).map_err(|_| invalid())?;
        if b.state.qf1_local_artifact_root(claim) != Some(root) {
            return Err(invalid());
        }
        let (_, count, hash) = entry(route, root, index).map_err(|_| invalid())?.ok_or_else(invalid)?;
        let meta = key_for(META, root, index);
        if count == 1 {
            b.write_kernel_row(TABLE, key_for(BODY, root, index), None)?;
            b.write_kernel_row(TABLE, meta, None)?;
        } else {
            b.write_kernel_row_encoded_v1(TABLE, &meta, Some(&(count - 1, hash)))?;
        }
        b.write_kernel_row(TABLE, link, None)?;
    }
    Ok(())
}

pub(super) fn validate_snapshot(route: &PalwKernelRouteStateV1) -> IoResult<()> {
    let mut owners = BTreeMap::<(Hash64, u32), u64>::new();
    let mut previous = None;
    let mut claim_count = 0u64;
    let mut claim_bytes = 0u64;
    for (key, raw) in rows(route, LINK.to_vec()) {
        let (claim, index) = parse_key(key)?;
        if previous != Some(claim) {
            claim_count = 0;
            claim_bytes = 0;
            previous = Some(claim);
        }
        let (policy, root) = local_evidence_contract(route, claim).ok_or_else(corrupt)?;
        if borsh::from_slice::<Hash64>(raw)? != root || route.aux.contains_key(&(TABLE, parameter_key(claim, index))) {
            return Err(corrupt());
        }
        let (body, _, _) = entry(route, root, index)?.ok_or_else(corrupt)?;
        claim_count = claim_count.checked_add(1).ok_or_else(corrupt)?;
        claim_bytes = claim_bytes
            .checked_add(body.len() as u64)
            .and_then(|n| n.checked_add(crate::palw_tb1::qf1_terminal_carrier::SHARED_PARAMETER_OVERHEAD_BYTES))
            .ok_or_else(corrupt)?;
        let limit = policy.concurrent_cases.checked_mul(policy.parameter_pieces_per_case).ok_or_else(corrupt)?;
        if claim_count > u64::from(limit)
            || route.aux_row::<u64>(TABLE, &public_key(OPENING_BYTES, claim)).is_none_or(|used| used < claim_bytes)
        {
            return Err(corrupt());
        }
        let count = owners.entry((root, index)).or_default();
        *count = count.checked_add(1).ok_or_else(corrupt)?;
    }
    for (key, body) in rows(route, BODY.to_vec()) {
        let (root, index) = parse_key(key)?;
        let (_, count, hash) = entry(route, root, index)?.ok_or_else(corrupt)?;
        if owners.remove(&(root, index)) != Some(count) || digest(body) != hash {
            return Err(corrupt());
        }
    }
    if !owners.is_empty() {
        return Err(corrupt());
    }
    for (key, _) in rows(route, META.to_vec()) {
        let (root, index) = parse_key(key)?;
        if !route.aux.contains_key(&(TABLE, key_for(BODY, root, index))) {
            return Err(corrupt());
        }
    }
    for (key, _) in rows(route, PARAMETER_PART.to_vec()) {
        let (claim, _) = parse_key(key)?;
        if route.aux.contains_key(&(TABLE, public_key(LOCAL_EVIDENCE_CONTRACT, claim))) {
            return Err(corrupt());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palw_tb1::winner_capacity::LocalEvidencePolicy;

    #[test]
    fn shared_parameter_lives_until_both_claims_release_their_references() {
        let id = |n| Hash64::from_bytes([n; 64]);
        let (a, b, root) = (id(1), id(2), id(3));
        let bytes = [0, 0, 0, 0, 3];
        let policy = LocalEvidencePolicy {
            from_daa: 0,
            concurrent_cases: 1,
            openings_per_case: 1,
            parameter_pieces_per_case: 1,
            parallel_openings: 1,
        };
        let mut route = PalwKernelRouteStateV1::new(
            crate::palw_kernel_route_v1::palw_kernel_route_policy_v1(id(7), id(8)),
            None,
            Default::default(),
        );
        for claim in [a, b] {
            route.aux.insert((TABLE, public_key(LOCAL_EVIDENCE_CONTRACT, claim)), borsh::to_vec(&(policy, root)).unwrap());
            let used = bytes.len() as u64 + crate::palw_tb1::qf1_terminal_carrier::SHARED_PARAMETER_OVERHEAD_BYTES;
            route.aux.insert((TABLE, public_key(OPENING_BYTES, claim)), borsh::to_vec(&used).unwrap());
        }
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(route);
        let params = PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, id(1), 4, 1000, 100, 1000, 0).unwrap();
        let extras = PalwTransitionExtrasV1::default();
        let mut builder = TransitionBuilder::new(&state, &params, false, false, false, false, &extras);
        assert!(store(&mut builder, a, root, 0, &bytes, true).is_err());
        store(&mut builder, a, root, 0, &bytes, false).unwrap();
        assert_eq!(builder.state.qf1_parameter_piece(b, 0), None);
        assert_eq!(builder.state.qf1_shared_parameter_piece(b, 0), Some(&bytes[..]));
        assert!(store(&mut builder, b, root, 0, &[0, 0, 0, 0, 4], false).is_err());
        store(&mut builder, b, root, 0, &bytes, true).unwrap();
        assert!(store(&mut builder, b, root, 0, &bytes, true).is_err());
        assert!(store(&mut builder, a, root, 1, &[1, 0, 0, 0, 3], false).is_err());
        let route = builder.state.kernel_route.as_ref().unwrap();
        validate_snapshot(route).unwrap();
        assert_eq!(rows(route, BODY.to_vec()).count(), 1);
        for (key, value) in [
            (key_for(META, root, 0), borsh::to_vec(&(1u64, digest(&bytes))).unwrap()),
            (key_for(BODY, root, 0), vec![0, 0, 0, 0, 5]),
            (key_for(LINK, b, 0), borsh::to_vec(&id(99)).unwrap()),
            (public_key(OPENING_BYTES, a), borsh::to_vec(&1u64).unwrap()),
        ] {
            let mut damaged = route.clone();
            damaged.aux.insert((TABLE, key), value);
            assert!(validate_snapshot(&damaged).is_err());
        }
        release(&mut builder, a).unwrap();
        assert!(builder.state.qf1_parameter_piece(a, 0).is_none());
        assert_eq!(builder.state.qf1_parameter_piece(b, 0), Some(&bytes[..]));
        validate_snapshot(builder.state.kernel_route.as_ref().unwrap()).unwrap();
        release(&mut builder, b).unwrap();
        let route = builder.state.kernel_route.as_ref().unwrap();
        validate_snapshot(route).unwrap();
        for tag in [BODY, META, LINK] {
            assert_eq!(rows(route, tag.to_vec()).count(), 0);
        }
    }
}
