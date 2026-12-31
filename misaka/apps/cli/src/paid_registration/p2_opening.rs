//! Owner-only pre-EXEC authorization for an isolated P2 slot.
use super::*;
use kaspa_consensus_core::{
    palw_gc2::{panel, profile::Gc2Profile, registration::SIGNATURE_DOMAIN},
    palw_tb1::exec_registration::ExecRegistration,
};
use kaspa_rpc_core::api::rpc::RpcApi;
use libcrux_ml_dsa::ml_dsa_87::MLDSA87Signature;
use serde::{Deserialize, Serialize};
use std::path::Path;

type ErrBox = Box<dyn std::error::Error>;
pub const MAX_OPENING_BYTES: usize = 2 * (panel::MAX_CONTEXT_BYTES + panel::MAX_DESCRIPTOR_BYTES + 4627) + 8192;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Source {
    pub genesis: Hash64,
    pub profile: Hash64,
    pub preparation: Hash64,
    pub slot: u64,
    pub header: Hash64,
    pub parent: Hash64,
    pub root: Hash64,
    pub blue: u64,
    pub daa: u64,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Review {
    pub source: Source,
    pub context: String,
    pub descriptor: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SignedOpening {
    pub review: Review,
    pub owner_signature: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OpenGrant {
    pub opening_header: Hash64,
    pub profile: Hash64,
    request: RegistrationRequest<Option<Hash64>>,
}

impl OpenGrant {
    pub fn slot(&self) -> u64 {
        self.request.slot
    }

    pub fn review(
        self,
        params: &Params,
        state: &PalwChainStateV2,
        rounds: &QualifiedExecPanel,
        source: Source,
        snapshot: (PalwChainStateV2, u64),
    ) -> Result<(Review, PathBuf), ErrBox> {
        if self.opening_header != source.header
            || self.profile != source.profile
            || self.request.parent.is_some()
            || self.request.p2_opening.is_some()
            || self.request.funder_seed.is_some()
            || !rounds.exec().registration_open_at(source.blue, source.daa)
        {
            return Err("P2 opening requires an explicit matching pre-close source and independent close grant".into());
        }
        let data = self.request.hex64.as_ref().ok_or("P2 opening requires the selected HEX64 program")?;
        if data.preparation_rpc_block.is_some() || data.preparation_parent_carriage.is_some() || !data.panel_directions.is_empty() {
            return Err("P2 opening obtains PREPARED from the node and cannot authorize close directions".into());
        }
        let owner = self.request.owner_seed.clone();
        let review = prepare_at_clock(
            params,
            state,
            source.preparation,
            rounds,
            source.header,
            source.blue,
            source.daa,
            self.request,
            Some(snapshot),
            Phase::Review(source),
        )?;
        Ok((serde_json::from_value(review)?, owner))
    }
}

#[derive(Clone, Copy)]
pub(super) enum Phase<'a> {
    Review(Source),
    AtClose(Option<&'a SignedOpening>),
    /// Inspect the actual candidate using the retained public owner opening.
    /// This phase cannot read a signing key or return a funded transaction.
    Inspect(&'a SignedOpening),
    /// Read-only admission on contracts with no pre-EXEC owner opening.
    InspectOrdinary(&'a ml_dsa_87::MLDSA87VerificationKey),
}
impl Phase<'_> {
    pub(super) fn registration_anchor(self, preparation: Hash64) -> Hash64 {
        match self {
            Self::Review(source) => source.header,
            Self::AtClose(Some(opening)) | Self::Inspect(opening) => opening.review.source.header,
            Self::AtClose(None) | Self::InspectOrdinary(_) => preparation,
        }
    }

    pub(super) fn open_daa(self, p2: Option<Gc2Profile>, preparation: Hash64, slot: u64, now: u64) -> Result<u64, ErrBox> {
        let source = match self {
            Self::AtClose(None) | Self::InspectOrdinary(_) if p2.is_none() => return Ok(now),
            Self::AtClose(None) | Self::InspectOrdinary(_) => {
                return Err("P2 close requires the retained original from pre-EXEC enrollment".into());
            }
            Self::AtClose(Some(opening)) | Self::Inspect(opening) => opening.review.source,
            Self::Review(source) => source,
        };
        if p2.map(|p| p.id()) != Some(source.profile) || preparation != source.preparation || slot != source.slot || source.daa > now {
            return Err("P2 opening differs from the authorized preparation, profile, slot or clock".into());
        }
        Ok(source.daa)
    }
}

fn unhex(value: &str, max: usize) -> Result<Vec<u8>, ErrBox> {
    if value.is_empty() || value.len() > 2 * max || !value.len().is_multiple_of(2) {
        return Err("invalid P2 opening field extent".into());
    }
    let mut out = vec![0; value.len() / 2];
    faster_hex::hex_decode(value.as_bytes(), &mut out)?;
    Ok(out)
}

impl Review {
    pub(super) fn new(source: Source, context: &[u8], wire: &[u8]) -> Result<Self, ErrBox> {
        let row = ExecRegistration::inspect_context(context).map_err(|_| "invalid prospective P2 terms")?;
        if row.registration_anchor != source.header
            || row.open_daa != source.daa
            || row.preparation != source.preparation
            || row.gc2_terms.map(|terms| terms.protocol_profile) != Some(source.profile)
            || context.len() > panel::MAX_CONTEXT_BYTES
            || wire.len() > panel::MAX_DESCRIPTOR_BYTES
        {
            return Err("invalid P2 context or source".into());
        }
        Ok(Self { source, context: faster_hex::hex_string(context), descriptor: faster_hex::hex_string(wire) })
    }

    pub fn seal(self, path: &Path) -> Result<SignedOpening, ErrBox> {
        let raw = unhex(&self.context, panel::MAX_CONTEXT_BYTES)?;
        let row = ExecRegistration::inspect_context(&raw).map_err(|_| "invalid prospective P2 terms")?;
        let owner = ml_dsa_87::generate_key_pair(seed(path)?);
        if row.owner.as_slice() != owner.verification_key.as_slice() {
            return Err("P2 owner key differs".into());
        }
        let sig = ml_dsa_87::sign(&owner.signing_key, &row.key, SIGNATURE_DOMAIN, randomness()?).map_err(|_| "P2 owner signature")?;
        let opening = SignedOpening { review: self, owner_signature: faster_hex::hex_string(sig.as_slice()) };
        opening.parts()?;
        Ok(opening)
    }
}

impl SignedOpening {
    pub fn parts(&self) -> Result<(Vec<u8>, Vec<u8>, [u8; 4627]), ErrBox> {
        let context = unhex(&self.review.context, panel::MAX_CONTEXT_BYTES)?;
        let wire = unhex(&self.review.descriptor, panel::MAX_DESCRIPTOR_BYTES)?;
        let sig: [u8; 4627] = unhex(&self.owner_signature, 4627)?.try_into().map_err(|_| "invalid P2 owner signature size")?;
        let (row, _) = ExecRegistration::verify(&context, &MLDSA87Signature::new(sig)).map_err(|_| "invalid original P2 signature")?;
        let source = self.review.source;
        if row.gc2_terms.map(|terms| terms.protocol_profile) != Some(source.profile)
            || row.registration_anchor != source.header
            || row.open_daa != source.daa
            || row.preparation != source.preparation
        {
            return Err("signed P2 scope differs from retained receipt".into());
        }
        Ok((context, wire, sig))
    }

    pub(super) fn verified_signature(&self, expected: &[u8], program: &[u8]) -> Result<MLDSA87Signature, ErrBox> {
        let (context, wire, sig) = self.parts()?;
        if expected != context.as_slice() || program.get(8 + 64..) != Some(wire.as_slice()) {
            return Err("current terms or registered disclosure differ from the owner's immutable P2 opening".into());
        }
        Ok(MLDSA87Signature::new(sig))
    }

    pub async fn check_source(&self, client: &kaspa_wrpc_client::KaspaRpcClient, params: &Params) -> Result<(), ErrBox> {
        let s = self.review.source;
        let block = misaka_palw_sdk::state_carriage_rpc::read_with_transport_retry(|| client.get_block(s.header, false)).await?;
        let header = kaspa_consensus_core::header::Header::try_from(&block.header)?;
        if s.genesis != params.genesis.hash
            || params.isolated_gc2_profile_at(s.daa).filter(|p| p.manifest().version == 2).map(|p| p.id()) != Some(s.profile)
            || block.header.hash != s.header
            || kaspa_consensus_core::hashing::header::hash(&header) != s.header
            || (block.header.palw_state_root, block.header.blue_score, block.header.daa_score) != (s.root, s.blue, s.daa)
            || !header.direct_parents().contains(&s.parent)
            || !block.verbose_data.is_some_and(|v| v.is_chain_block && v.hash == s.header && v.selected_parent_hash == s.parent)
        {
            return Err("original P2 source is no longer the authenticated selected header".into());
        }
        Ok(())
    }
}

pub async fn selected(
    client: &kaspa_wrpc_client::KaspaRpcClient,
    params: &Params,
    rounds: &QualifiedExecPanel,
    path: Option<&Path>,
) -> Result<Option<SignedOpening>, ErrBox> {
    let Some(path) = path else { return Ok(None) };
    let opening: SignedOpening = serde_json::from_slice(&read(path, MAX_OPENING_BYTES)?)?;
    opening.check_source(client, params).await?;
    let s = opening.review.source;
    if !rounds.exec().registration_open_at(s.blue, s.daa) {
        return Err("P2 source is outside the authorized pre-close window".into());
    }
    Ok(Some(opening))
}
#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::palw_gc2::registration;
    use kaspa_consensus_core::palw_tb1::exec_registration;

    // Exercise the same parser and signature domain as the operator path. Full
    // Court, capital and schedule admission are separately checked by prepare_at_clock.
    fn owner_opening() -> (SignedOpening, Vec<u8>, Vec<u8>) {
        let h = Hash64::from_u64_word;
        let source = Source {
            genesis: h(1),
            profile: h(2),
            preparation: h(3),
            slot: 7,
            header: h(4),
            parent: h(5),
            root: h(6),
            blue: 99,
            daa: 50,
        };
        let signer = ml_dsa_87::generate_key_pair([1; 32]);
        let descriptor = h(11);
        let mut base = exec_registration::HEX64_TICKET_QUALIFIED_DOMAIN.to_vec();
        for id in [
            h(21),
            descriptor,
            h(22),
            source.preparation,
            h(18),
            source.header,
            h(24),
            h(25),
            h(10),
            h(10),
            h(26),
            h(27),
            h(28),
            h(29),
            h(30),
        ] {
            base.extend_from_slice(id.as_byte_slice());
        }
        base.extend_from_slice(signer.verification_key.as_slice());
        base.extend_from_slice(&[31; 32]);
        let mut target = [0_u8; 33];
        target[0] = 1;
        base.extend(target);
        for n in [2u32, 259, 260, 2] {
            base.extend(n.to_be_bytes());
        }
        for n in [64u64, source.daa, source.daa + 100] {
            base.extend(n.to_be_bytes());
        }
        use kaspa_consensus_core::palw_model_market_v1::moe2::{Moe2PriceLimits, Moe2QuantityLimits};
        let quote = Moe2PreDrawQuote {
            funding_bond: kaspa_consensus_core::palw_state_v2::PalwBondKeyV2(TransactionOutpoint::new(h(33), 0)),
            model: h(10),
            artifact_root: h(10),
            policy: h(28),
            quote_anchor: h(34),
            valid_from: source.daa,
            deadline: 2200,
            plan: Moe2WorkerPlan::Moe3Atoms,
            limits: Moe2QuantityLimits {
                max_reward: 100,
                max_purchase_sompi: 100,
                min_out: 1,
                max_purchase_units: 100,
                max_lp_sompi: 100,
                max_lp_units: 100,
            },
            price_limits: Moe2PriceLimits { max_output_slippage_bps: 100, max_purchase_impact_bps: 100 },
        };
        base.extend(exec_registration::MOE2_QUOTE_DOMAIN);
        base.extend(borsh::to_vec(&quote).unwrap());
        let original_contract = registration::RegistrationTerms::original_contract(source.profile, &base);
        let terms = registration::RegistrationTerms {
            version: 1,
            protocol_profile: source.profile,
            original_contract,
            model_descriptor: descriptor,
            rule: h(12),
            decoder: h(13),
            runtime_semantics: h(14),
            input_generator: h(15),
            prompt: h(16),
            resource_envelope: h(19),
            expiry_policy: h(20),
        };
        let context = registration::wrap(&base, terms).unwrap();
        let reviewed = Review::new(source, &context, &[17, 23]).unwrap();
        let owner_signature =
            ml_dsa_87::sign(&signer.signing_key, &registration_key(&context), registration::SIGNATURE_DOMAIN, [2; 32]).unwrap();
        let original = SignedOpening { review: reviewed, owner_signature: faster_hex::hex_string(owner_signature.as_slice()) };
        let program = [vec![0; 72], vec![17, 23]].concat();
        (original, context, program)
    }

    #[test]
    fn ordinary_quote_uses_the_public_owner_and_original_clock() {
        let vk = ml_dsa_87::generate_key_pair([7; 32]).verification_key;
        let phase = Phase::InspectOrdinary(&vk);
        let prep = Hash64::from_u64_word(7);
        assert_eq!(phase.registration_anchor(prep), prep);
        assert_eq!(phase.open_daa(None, prep, 2, 900).unwrap(), 900);
        let (opening, _, _) = owner_opening();
        assert!(Phase::Inspect(&opening).open_daa(None, prep, 2, 900).is_err());
    }

    #[test]
    fn closing_reuses_exact_owner_bytes_and_refuses_another_opening() {
        let (opening, context, mut program) = owner_opening();
        let expected = opening.owner_signature.clone();
        let reused = opening.verified_signature(&context, &program).unwrap();
        assert_eq!(faster_hex::hex_string(reused.as_slice()), expected);
        let mut changed = context.clone();
        changed[0] ^= 1;
        assert!(opening.verified_signature(&changed, &program).is_err());
        program[72] ^= 1;
        assert!(opening.verified_signature(&context, &program).is_err());
        let mut fork = opening.clone();
        fork.review.source.header = Hash64::from_u64_word(101);
        assert!(fork.parts().is_err());
        let mut clock = opening;
        clock.review.source.daa += 1;
        assert!(clock.parts().is_err());
    }
}
