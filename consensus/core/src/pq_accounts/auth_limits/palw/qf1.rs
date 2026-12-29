//! Native QF1 and award carriers. An archived EXEC reference is a lookup,
//! not a license to replace the signing contract of its winning Original.
use super::{KEY, SIG, Scheme, Usage, invalid, io, seats};
use crate::{
    palw_bmr1_consent::Responsibility,
    palw_model_market_v1::moe2::award_reference::Moe2AwardReference,
    palw_state_v2::moe3_award,
    palw_tb1::{
        fast_court_consent as fast, material_supplier, panel_material as material, panel_mismatch, panel_payee,
        qf1_original_carrier as original, qf1_terminal_carrier as court, qf1_work_carrier as work, split_filing,
    },
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::Transaction,
};
use borsh::BorshDeserialize;

fn duty(raw: &[u8]) -> io::Result<Option<usize>> {
    match raw.first_chunk::<8>() {
        Some(b"FOW1PR01") if raw.len() == 8 + 68 + SIG => Ok(Some(1)),
        Some(b"G14SUP01") if raw.len() == material_supplier::PAYLOAD_BYTES => Ok(Some(1)),
        Some(b"G14SUP02") if raw.len() == material_supplier::FUNDED_PAYLOAD_BYTES => Ok(Some(1)),
        Some(b"G14LOT01") if raw.len() == Responsibility::PAYLOAD_BYTES => Ok(Some(2)),
        Some(b"FOW1PR01" | b"G14SUP01" | b"G14SUP02" | b"G14LOT01") => Err(invalid()),
        _ => Ok(None),
    }
}

pub(crate) fn original_usage(tx: &Transaction) -> io::Result<Usage> {
    if tx.subnetwork_id != SUBNETWORK_ID_PALW_LIFECYCLE {
        return Err(invalid());
    }
    let signed = original::Qf1OriginalCarrier::decode(&tx.payload).map_err(|_| invalid())?;
    // O1/O2 sign a distinct message under the same owner key. The prompt
    // opening in O2 is not an additional signer.
    seats(if signed.gc2.is_some() { 2 } else { 1 })
}

pub(crate) fn direct(tx: &Transaction) -> io::Result<Option<Usage>> {
    let raw = tx.payload.as_slice();
    if crate::palw_gc2::court_v3::registration::has_releases() && crate::palw_gc2::court_v3::accepted::matches(tx) {
        let n = crate::palw_gc2::court_v3::accepted::authorization_count(raw)?;
        // The approved payer key is authenticated again with SIGHASH_ALL.
        return Scheme::MlDsa87.cost().times(1 + n as u64).map(Some);
    }
    if Moe2AwardReference::is_carrier(tx) {
        Moe2AwardReference::from_transactions(std::iter::once(tx)).map_err(|_| invalid())?;
        return Ok(Some(Usage::default()));
    }
    if let Some((role, legacy, mut tail)) = fast::parts(raw).map_err(|_| invalid())? {
        let inner = duty(legacy)?.ok_or_else(invalid)?;
        let terms = fast::DutyTermsV1::deserialize(&mut tail).map_err(|_| invalid())?;
        if terms.role != role || tail.len() != role.signatures() * SIG {
            return Err(invalid());
        }
        return seats(inner + role.signatures()).map(Some);
    }
    if let Some(n) = duty(raw)? {
        return seats(n).map(Some);
    }
    let Some((tag, body)) = raw.split_first_chunk::<8>() else { return Ok(None) };
    let n = match tag {
        original::TAG => return original_usage(tx).map(Some),
        work::TAG => {
            work::work_disclosure(std::slice::from_ref(tx)).map_err(|_| invalid())?;
            0
        }
        work::FINAL_TAG | moe3_award::TAG if body.is_empty() => 0,
        court::TAG => {
            court::Qf1TerminalCarrier::decode(raw).map_err(|_| invalid())?;
            0
        }
        court::PARAMETER_TAG if (4..=crate::palw_qf1::hex64_history::PARAM_FRAGMENT_BYTES).contains(&body.len()) => 0,
        split_filing::TAG if split_filing::minimum_fee(raw).is_some() => 0,
        b"QF1VREQ1" if body.len() == 64 => 0,
        panel_payee::TAG if body.len() == KEY + 68 + 64 + 2 * SIG => 2,
        panel_mismatch::TAG if body.len() == 1 + 64 + KEY + SIG => 1,
        material::REQUEST_TAG if body.len() == 8 + KEY + SIG => 1,
        material::REPLY_TAG => {
            let mut packet = body.get(64..).ok_or_else(invalid)?;
            let n = u16::from_be_bytes(super::take(&mut packet, 2)?.try_into().map_err(|_| invalid())?) as usize;
            if n > material::MAX_TRACE_RECORD_BYTES {
                return Err(invalid());
            }
            super::take(&mut packet, n)?;
            if packet.len() % 64 != 0 || packet.len() / 64 > 63 {
                return Err(invalid());
            }
            0
        }
        _ => return Ok(None),
    };
    Scheme::MlDsa87.cost().times(n).map(Some)
}

/// The GC2CRT03 signed registration follows the ordinary GC2 wrapper. Scan
/// fixed-size rows individually, never allocating a Vec from an unauthenticated
/// count. The registration verifier still decides which actors are required.
pub(crate) fn court_approvals(context: &[u8]) -> io::Result<usize> {
    use crate::palw_gc2::court_v3::{Booking, Limits, Resources, Scope, notice::Bounds, registration, settlement::Source};
    fn rows<T: BorshDeserialize>(raw: &mut &[u8]) -> io::Result<()> {
        let n = u32::deserialize(raw)? as usize;
        if n > raw.len() {
            return Err(invalid());
        }
        for _ in 0..n {
            T::deserialize(raw)?;
        }
        Ok(())
    }
    let Some((_, mut raw)) = registration::split(context)? else { return Ok(0) };
    Scope::deserialize(&mut raw)?;
    Limits::deserialize(&mut raw)?;
    rows::<(u64, u64, Resources)>(&mut raw)?;
    <[Resources; 2]>::deserialize(&mut raw)?;
    rows::<Booking>(&mut raw)?;
    for _ in 0..4 {
        // sources, then each of three failure variants
        rows::<Source>(&mut raw)?;
    }
    Bounds::deserialize(&mut raw)?;
    super::take(&mut raw, 3 * 64)?;
    approvals(raw)
}

fn approvals(mut raw: &[u8]) -> io::Result<usize> {
    let n = u32::deserialize(&mut raw)? as usize;
    if n == 0 || n.checked_mul(64 + 4 + SIG) != Some(raw.len()) {
        return Err(invalid());
    }
    for _ in 0..n {
        super::take(&mut raw, 64)?;
        if u32::deserialize(&mut raw)? as usize != SIG {
            return Err(invalid());
        }
        super::take(&mut raw, SIG)?;
    }
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Hash64,
        palw_gc2::{court_v3::upload::Approval, original::OriginalAnnex, runtime::OriginalBinding},
        pq_accounts::auth_limits::{Block, native_static},
    };
    fn tx(payload: Vec<u8>) -> Transaction {
        Transaction::new(0, vec![], vec![], 0, SUBNETWORK_ID_PALW_LIFECYCLE, 0, payload)
    }
    #[test]
    fn reopened_original_prices_the_signed_version_and_rebuilds_from_bytes() {
        let h = Hash64::from_u64_word;
        let annex = OriginalAnnex {
            binding: OriginalBinding {
                version: 1,
                execution_context: h(1),
                attempt: h(2),
                work_key: h(3),
                original: h(4),
                body: h(5),
            },
            signature: &[6; SIG],
            job_tokens: None,
        };
        let trigger = tx(work::FINAL_TAG.to_vec());
        for (gc2, count) in [(None, 1), (Some(annex), 2)] {
            let original =
                tx(original::Qf1OriginalCarrier { body: &[7; original::QF1_ORIGINAL_BODY_BYTES], signature: &[8; SIG], gc2 }.encode());
            let expected = Scheme::MlDsa87.cost().times(count).unwrap();
            assert_eq!(native_static(&original).unwrap(), expected);
            let mut block = Block::default();
            block.reserve_native(&trigger).unwrap();
            assert_eq!(block.used(), Usage::default());
            block.reserve_reopened_original(&trigger, &original).unwrap();
            assert_eq!(block.used(), expected);
            let damaged = tx(original.payload[..original.payload.len() - 1].to_vec());
            assert!(block.reserve_reopened_original(&trigger, &damaged).is_err());
            assert_eq!(block.used(), expected);
            let mut trial = block.clone();
            let limit = crate::pq_accounts::auth_limits::BLOCK_MAX.auth_bytes / expected.auth_bytes;
            for _ in 1..limit {
                trial.reserve_reopened_original(&trigger, &original).unwrap();
            }
            let full = trial.used();
            assert!(trial.reserve_reopened_original(&trigger, &original).is_err());
            assert_eq!(trial.used(), full);
            assert_eq!(block.used(), expected);
        }
    }
    #[test]
    fn court_registration_charges_all_actors_and_bounds_the_length_fields() {
        let row = Approval { actor: Hash64::from_u64_word(1), signature: vec![2; SIG] };
        let mut raw = borsh::to_vec(&vec![row; 2]).unwrap();
        assert_eq!(approvals(&raw).unwrap(), 2);
        raw[68..72].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(approvals(&raw).is_err());
        raw[..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(approvals(&raw).is_err());
    }
}
