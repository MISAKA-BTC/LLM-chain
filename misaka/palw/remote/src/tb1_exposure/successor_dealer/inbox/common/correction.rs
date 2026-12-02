//! Common VSS correction packets derived exclusively from the selected phase cut
//! and the immutable, authenticated delivery records for this assignment.
use super::*;
use kaspa_consensus_core::palw_tb1::vss_public::{
    COMMON_PUBLIC_CONTEXT, VssBroadcast, common_broadcast_message, common_complaint_cut, common_consistency, common_exchange_cut,
};

pub fn prepare_packets(
    native: &dyn ConsensusApi,
    tip: Hash64,
    blue: u64,
    root: &Path,
    epoch: &CommonVssEpoch,
    purpose: RecoveryPurpose,
    dealer: usize,
    seat: usize,
    key: &MLDSA87KeyPair,
    storage: &[u8; 32],
) -> io::Result<()> {
    let header = native.get_header(tip).map_err(io::Error::other)?;
    if header.hash != tip || header.blue_score != blue {
        return Err(invalid("common VSS phase differs from selected header"));
    }
    if dealer >= 4 || epoch.keys.get(seat).is_none_or(|k| k.as_slice() != key.verification_key.as_slice()) {
        return Err(invalid("common VSS packet signer differs from assigned seat"));
    }
    let scores = epoch.plan.rounds[purpose.ordinal() as usize].vss_and_freeze_blue;
    let Some(phase) = scores[..4].windows(2).position(|w| (w[0]..w[1]).contains(&blue)) else { return Ok(()) };
    let dir = directory(root, epoch);
    let round = epoch.round_ref(purpose);
    let span = scores[phase + 1].checked_sub(scores[0]).ok_or_else(|| invalid("invalid common VSS schedule"))?;
    let mut messages = Vec::new();
    match phase {
        0 => {
            let cut = common_exchange_cut(native, tip, epoch, purpose, dealer, span)?;
            let (local, incoming) = inputs(&dir, round, dealer, seat, storage)?;
            messages = complaints(round, cut, dealer, seat, (local, incoming));
        }
        1 if seat == dealer => {
            let complaints = common_complaint_cut(native, tip, epoch, purpose, dealer, span)?;
            let coeffs = entry(&dir, round, b"coeff", dealer, dealer, dealer).read(storage)?;
            messages = dealer_reveals(round, dealer, complaints.cut(), coeffs, complaints.rows())?;
        }
        1 => return Ok(()),
        2 => {
            let ((row, column), incoming) = inputs(&dir, round, dealer, seat, storage)?;
            messages.extend(common_consistency(native, tip, epoch, purpose, dealer, seat, &row, &column, &incoming, span)?);
        }
        _ => unreachable!(),
    }
    if messages.is_empty() {
        return Ok(());
    }
    if native.get_sink() != tip {
        return Err(invalid("common VSS selected parent changed before signing"));
    }
    let name = format!("vss-{round}-{dealer}-{seat}-{phase}");
    let digests: Vec<[u8; 64]> = messages.iter().map(|m| *blake2b_simd::blake2b(m).as_array()).collect();
    // This reservation omits the branch cut deliberately. It prevents a replay
    // on another branch from exposing another holder or signing another body.
    retain_once(&dir, &format!("reserved-{name}"), &borsh::to_vec(&digests)?)?;
    for (index, message) in messages.into_iter().enumerate() {
        let signature = libcrux_ml_dsa::ml_dsa_87::sign(&key.signing_key, &message, COMMON_PUBLIC_CONTEXT, [0; 32])
            .map_err(|_| invalid("common VSS signing failed"))?;
        let packet = [message.as_slice(), signature.as_slice()].concat();
        retain_once(&dir, &format!("{name}-{index}.packet"), &packet)?;
    }
    Ok(())
}

fn complaints(round: Hash64, cut: Hash64, dealer: usize, seat: usize, (local, incoming): HolderInputs) -> Vec<Vec<u8>> {
    incoming
        .into_iter()
        .enumerate()
        .filter_map(|(peer, fields)| {
            let [r, c] = fields?;
            let [u, v] = cross_values(local, peer);
            ([u, v] != [c, r]).then(|| {
                common_broadcast_message(
                    &round.as_bytes(),
                    dealer as u32,
                    seat as u32,
                    cut,
                    VssBroadcast::Complaint { peer: peer as u32, row_at_peer: u, column_at_peer: v },
                )
            })
        })
        .collect()
}

fn dealer_reveals(
    round: Hash64,
    dealer: usize,
    cut: Hash64,
    coeffs: [Tb1Field; 4],
    complaints: impl Iterator<Item = ((usize, usize), (Tb1Field, Tb1Field))>,
) -> io::Result<Vec<Vec<u8>>> {
    let mut messages = Vec::new();
    let mut disclosed = None;
    for ((holder, peer), (u, v)) in complaints {
        let (row, column) = bootstrap_dealer_pair(coeffs, Tb1BootstrapPlan::coordinates()[holder]);
        if cross_values((row, column), peer) == [u, v] || disclosed == Some(holder) {
            continue;
        }
        // Two distinct full evaluations recover this degree-one secret.
        if disclosed.is_some() {
            return Err(invalid("common VSS correction exceeds dealer disclosure budget"));
        }
        disclosed = Some(holder);
        messages.push(common_broadcast_message(
            &round.as_bytes(),
            dealer as u32,
            dealer as u32,
            cut,
            VssBroadcast::Reveal { holder: holder as u32, row: &row, column: &column },
        ));
    }
    Ok(messages)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complaint_uses_local_values_only_for_a_mismatching_peer() {
        let coeffs = Tb1BootstrapPlan::coordinates();
        let local = bootstrap_dealer_pair(coeffs, coeffs[1]);
        let round = Hash64::from_bytes([1; 64]);
        let cut = Hash64::from_bytes([2; 64]);
        let mut peers = std::array::from_fn(|peer| {
            let [u, v] = cross_values(local, peer);
            (peer != 1).then_some([v, u])
        });
        assert!(complaints(round, cut, 0, 1, (local, peers)).is_empty());
        peers[2] = Some([Tb1Field::from_bytes(&[0; 66]).unwrap(); 2]);
        let [u, v] = cross_values(local, 2);
        let expected = common_broadcast_message(
            &round.as_bytes(),
            0,
            1,
            cut,
            VssBroadcast::Complaint { peer: 2, row_at_peer: u, column_at_peer: v },
        );
        assert_eq!(complaints(round, cut, 0, 1, (local, peers)), vec![expected]);
    }

    #[test]
    fn correction_discloses_only_one_authenticated_false_claimants_pair() {
        let coeffs = [Tb1BootstrapPlan::coordinates()[0]; 4];
        let round = Hash64::from_bytes([1; 64]);
        let cut = Hash64::from_bytes([2; 64]);
        let pair = bootstrap_dealer_pair(coeffs, Tb1BootstrapPlan::coordinates()[1]);
        let [u, v] = cross_values(pair, 2);
        let bad = (Tb1Field::from_bytes(&[0; 66]).unwrap(), Tb1Field::from_bytes(&[0; 66]).unwrap());
        let run = |rows: Vec<_>| dealer_reveals(round, 0, cut, coeffs, rows.into_iter());
        assert!(run(vec![((1, 2), (u, v))]).unwrap().is_empty());
        let expected =
            common_broadcast_message(&round.as_bytes(), 0, 0, cut, VssBroadcast::Reveal { holder: 1, row: &pair.0, column: &pair.1 });
        assert_eq!(run(vec![((1, 2), bad), ((1, 3), bad)]).unwrap(), vec![expected]);
        assert!(run(vec![((1, 2), bad), ((2, 1), bad)]).is_err());
    }
}
