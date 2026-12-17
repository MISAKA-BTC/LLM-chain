//! Isolated V1, same-block recovery votes only. No public opcode or admission.
//! The caller checks the selected parent, obtains all frame bytes from one
//! block, reserves total resources, and authenticates the payer's binding.
//! Missing local data must defer inspection before calling these functions.
//! A missing frame in the actual block is invalid.
use super::{Authority, EmergencyPlan, FrozenDecision, Rejection, VerifiedFreeze, VoteBatch, VoteManifest, check_indices};
use fips205::slh_dsa_shake_256s as slh;
use kaspa_hashes::{Hash64, blake2b_512_keyed};

pub const LABEL: &[u8] = b"PQVOTE/V1";
pub const HEADER_BYTES: usize = LABEL.len() + 1 + 64 + 64 + 2;
pub const SEAT_BYTES: usize = 1 + slh::SIG_LEN;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Purpose {
    Freeze,
    Activate,
}

impl Purpose {
    fn for_decision(ctx: &FrozenDecision<'_>) -> Result<Self, Error> {
        match ctx.authority {
            Authority::FreezeMlDsa87 { .. } => Ok(Self::Freeze),
            Authority::ActivateRecovery { .. } => Ok(Self::Activate),
            _ => Err(Error::WrongPurpose),
        }
    }

    pub const fn label(self) -> u8 {
        match self {
            Self::Freeze => b'F',
            Self::Activate => b'A',
        }
    }

    pub const fn from_label(label: u8) -> Option<Self> {
        match label {
            b'F' => Some(Self::Freeze),
            b'A' => Some(Self::Activate),
            _ => None,
        }
    }
}

/// Bind all fields in the fee transaction. Only decision identifies the
/// operation for replay protection across different payers or signer sets.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Binding {
    pub purpose: Purpose,
    pub decision: Hash64,
    pub manifest: Hash64,
    pub ordered_digest: Hash64,
    pub frame_count: u8,
    pub vote_count: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    WrongPurpose,
    Capacity,
    InvalidFrame,
    WrongBinding,
    Verification(Rejection),
}

impl From<Rejection> for Error {
    fn from(error: Rejection) -> Self {
        Self::Verification(error)
    }
}

// The cap is supplied by the local resource policy. Use maximal complete
// rows in every nonterminal frame. A roster has at most 64 entries.
fn rows_per_frame(limit: usize) -> Result<usize, Error> {
    let count = limit.saturating_sub(HEADER_BYTES) / SEAT_BYTES;
    if count == 0 {
        return Err(Error::Capacity);
    }
    Ok(count.min(64))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameLayout {
    purpose: Purpose,
    width: usize,
    votes: usize,
}

impl FrameLayout {
    /// Determine the exact wire lengths without collecting vote signatures.
    /// Callers must source the decision and frame limit from the selected
    /// view. This checks the proposed seat set, not their authorization.
    pub fn plan(ctx: &FrozenDecision<'_>, daa: u64, seats: &[u8], max_frame_bytes: usize) -> Result<Self, Error> {
        let purpose = Purpose::for_decision(ctx)?;
        ctx.check_window(daa)?;
        ctx.transcript()?;
        if seats.len() > ctx.roster.len() {
            return Err(Rejection::InvalidVotes.into());
        }
        let rows: Vec<_> = seats.iter().map(|&seat| (seat, ())).collect();
        check_indices(ctx.roster.len(), &rows)?;
        Ok(Self { purpose, width: rows_per_frame(max_frame_bytes)?, votes: seats.len() })
    }

    pub fn purpose(self) -> Purpose {
        self.purpose
    }

    fn frame_count(self) -> usize {
        self.votes.div_ceil(self.width)
    }

    pub fn frame_lengths(self) -> impl Iterator<Item = usize> {
        (0..self.frame_count()).map(move |index| HEADER_BYTES + (self.votes - index * self.width).min(self.width) * SEAT_BYTES)
    }
}

fn header(purpose: Purpose, decision: Hash64, manifest: Hash64, index: u8, total: u8) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEADER_BYTES);
    bytes.extend_from_slice(LABEL);
    bytes.push(purpose.label());
    bytes.extend_from_slice(decision.as_byte_slice());
    bytes.extend_from_slice(manifest.as_byte_slice());
    bytes.extend_from_slice(&[index, total]);
    bytes
}

fn ordered_digest(frames: &[Vec<u8>]) -> Hash64 {
    let mut bytes = Vec::with_capacity(1 + frames.len() * 64);
    bytes.push(frames.len() as u8);
    for frame in frames {
        bytes.extend_from_slice(blake2b_512_keyed(b"MISAKA/isolated/recovery/frame/v1", frame).as_byte_slice());
    }
    blake2b_512_keyed(b"MISAKA/isolated/recovery/ordered-frames/v1", &bytes)
}

impl Binding {
    /// Exact extent of the concatenated frame bytes. Both counts and the
    /// chosen width come from the accepted fee and its original reservation,
    /// never from an archive row or the local machine's current configuration.
    pub fn archive_len(self, max_frame_bytes: usize) -> Result<usize, Error> {
        let n = usize::from(self.vote_count);
        let count = usize::from(self.frame_count);
        if !(3..=64).contains(&n) || count != n.div_ceil(rows_per_frame(max_frame_bytes)?) {
            return Err(Error::InvalidFrame);
        }
        Ok(count * HEADER_BYTES + n * SEAT_BYTES)
    }

    /// Restore only the raw material. No stored signer, vote total or local
    /// checksum can replace verify_freeze / verify_successor at replay.
    pub fn restore_frames(self, raw: &[u8], max_frame_bytes: usize) -> Result<Vec<Vec<u8>>, Error> {
        if raw.len() != self.archive_len(max_frame_bytes)? {
            return Err(Error::InvalidFrame);
        }
        let width = HEADER_BYTES + rows_per_frame(max_frame_bytes)? * SEAT_BYTES;
        let mut frames = Vec::with_capacity(usize::from(self.frame_count));
        for (i, part) in raw.chunks(width).enumerate() {
            let expected = header(self.purpose, self.decision, self.manifest, i as u8, self.frame_count);
            if !part.starts_with(&expected) {
                return Err(Error::InvalidFrame);
            }
            frames.push(part.to_vec());
        }
        if ordered_digest(&frames) != self.ordered_digest {
            return Err(Error::WrongBinding);
        }
        Ok(frames)
    }
}

/// Package an already chosen canonical quorum. This only checks shape and
/// commits the exact bytes. The receiver independently verifies every seat.
pub fn package(ctx: &FrozenDecision<'_>, votes: &[(u8, &[u8])], max_frame_bytes: usize) -> Result<(Binding, Vec<Vec<u8>>), Error> {
    let purpose = Purpose::for_decision(ctx)?;
    let width = rows_per_frame(max_frame_bytes)?;
    let manifest = VoteManifest::from_votes(ctx, votes)?;
    let layout = FrameLayout { purpose, width, votes: votes.len() };
    let count = layout.frame_count() as u8;
    let mut frames = Vec::with_capacity(usize::from(count));
    for (index, chunk) in votes.chunks(width).enumerate() {
        let mut frame = header(purpose, manifest.decision, manifest.id(), index as u8, count);
        frame.reserve_exact(chunk.len() * SEAT_BYTES);
        for &(seat, signature) in chunk {
            frame.push(seat);
            frame.extend_from_slice(signature);
        }
        frames.push(frame);
    }
    let binding = Binding {
        purpose,
        decision: manifest.decision,
        manifest: manifest.id(),
        ordered_digest: ordered_digest(&frames),
        frame_count: count,
        vote_count: votes.len() as u8,
    };
    Ok((binding, frames))
}

fn assemble<'a>(
    ctx: FrozenDecision<'a>,
    daa: u64,
    purpose: Purpose,
    binding: Binding,
    frames: &[Vec<u8>],
    max_frame_bytes: usize,
) -> Result<VoteBatch<'a>, Error> {
    if binding.purpose != purpose || Purpose::for_decision(&ctx)? != purpose {
        return Err(Error::WrongPurpose);
    }
    ctx.check_window(daa)?;
    let decision = ctx.transcript()?.0;
    if binding.decision != decision {
        return Err(Error::WrongBinding);
    }
    let width = rows_per_frame(max_frame_bytes)?;
    let n = usize::from(binding.vote_count);
    if n == 0 || n > ctx.roster.len() || frames.len() != n.div_ceil(width) || frames.len() != usize::from(binding.frame_count) {
        return Err(Error::InvalidFrame);
    }
    let mut votes = Vec::with_capacity(n);
    for (index, frame) in frames.iter().enumerate() {
        let expected = header(purpose, decision, binding.manifest, index as u8, binding.frame_count);
        let rows = frame.strip_prefix(expected.as_slice()).ok_or(Error::InvalidFrame)?;
        if rows.len() != (n - votes.len()).min(width) * SEAT_BYTES {
            return Err(Error::InvalidFrame);
        }
        for row in rows.chunks_exact(SEAT_BYTES) {
            votes.push((row[0], &row[1..]));
        }
    }
    // Never sort or deduplicate block data. VoteManifest checks strict seat
    // order across frame boundaries as well as quorum and signature sizes.
    let manifest = VoteManifest::from_votes(&ctx, &votes)?;
    if binding.manifest != manifest.id() || binding.ordered_digest != ordered_digest(frames) {
        return Err(Error::WrongBinding);
    }
    let mut batch = VoteBatch::open(ctx, daa, manifest.id(), manifest.rows(), n * slh::SIG_LEN)?;
    for (seat, signature) in votes {
        batch.receive(daa, manifest.id(), seat, signature)?;
    }
    Ok(batch)
}

pub fn verify_freeze<'a>(
    ctx: FrozenDecision<'a>,
    daa: u64,
    plan: EmergencyPlan,
    enrolled_plan: Hash64,
    binding: Binding,
    frames: &[Vec<u8>],
    max_frame_bytes: usize,
) -> Result<VerifiedFreeze<'a>, Error> {
    let batch = assemble(ctx, daa, Purpose::Freeze, binding, frames, max_frame_bytes)?;
    Ok(batch.verify_freeze(ctx, daa, plan, enrolled_plan)?)
}

/// The freeze must be independently present in the selected parent. The
/// caller must never substitute a freeze just collected in the same block.
pub fn verify_successor(
    ctx: &FrozenDecision<'_>,
    daa: u64,
    freeze: &VerifiedFreeze<'_>,
    selected_freeze: Option<Hash64>,
    binding: Binding,
    frames: &[Vec<u8>],
    max_frame_bytes: usize,
) -> Result<(), Error> {
    let batch = assemble(*ctx, daa, Purpose::Activate, binding, frames, max_frame_bytes)?;
    Ok(batch.verify_successor(ctx, daa, freeze, selected_freeze)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::governance_draft::Seat;
    use fips205::traits::{KeyGen, SerDes, Signer};
    use rand_core::SeedableRng;

    const CAP: usize = HEADER_BYTES + 2 * SEAT_BYTES;

    fn exercise(n: usize, q: usize) {
        let h = Hash64::from_u64_word;
        let keys: Vec<_> = (1..=n as u8).map(|i| slh::KG::keygen_from_seed(&[i; 32], &[i + 10; 32], &[i + 20; 32])).collect();
        let public: Vec<_> = keys.iter().map(|(pk, _)| pk.clone().into_bytes()).collect();
        let seats: Vec<_> =
            public.iter().enumerate().map(|(i, key)| Seat { id: h(i as u64 + 1), operator: h(i as u64 + 20), keys: key }).collect();
        let plan = EmergencyPlan {
            restrictions: h(31),
            frozen_policy: h(32),
            successor_policy: h(33),
            successor_descriptor: h(34),
            minimum_notice: 3,
        };
        let enrollment = FrozenDecision {
            network: h(40),
            genesis: h(41),
            parent: h(42),
            prerequisite_state: h(43),
            prior_policy: h(44),
            generation: 8,
            roster_generation: 3,
            roster: &seats,
            proposal: h(45),
            opens_daa: 10,
            expires_daa: 17,
            activation_daa: 20,
            minimum_notice: 3,
            authority: Authority::Halted,
        };
        let pin = plan.commitment(&enrollment).unwrap();
        let stop = FrozenDecision { authority: Authority::FreezeMlDsa87 { plan: pin }, ..enrollment };
        let stop_id = stop.transcript().unwrap().0;
        let next = FrozenDecision {
            parent: h(46),
            prerequisite_state: h(47),
            prior_policy: plan.frozen_policy,
            generation: 9,
            proposal: h(48),
            opens_daa: 21,
            expires_daa: 27,
            activation_daa: 30,
            authority: Authority::ActivateRecovery {
                plan: pin,
                freeze_decision: stop_id,
                successor_policy: plan.successor_policy,
                successor_descriptor: plan.successor_descriptor,
            },
            ..stop
        };
        let expected_seats: Vec<_> = (0..q as u8).collect();
        let planned = FrameLayout::plan(&stop, 17, &expected_seats, CAP).unwrap();
        assert_eq!(planned.purpose(), Purpose::Freeze);
        assert_eq!(FrameLayout::plan(&stop, 18, &expected_seats, CAP), Err(Rejection::OutsideVotingWindow.into()));
        assert_eq!(FrameLayout::plan(&stop, 17, &expected_seats[..q - 1], CAP), Err(Rejection::InsufficientQuorum.into()));
        assert_eq!(FrameLayout::plan(&stop, 17, &expected_seats, HEADER_BYTES + SEAT_BYTES - 1), Err(Error::Capacity));
        assert_eq!(FrameLayout::plan(&stop, 17, &[0, 0, 1, 2, 3][..q], CAP), Err(Rejection::InvalidVotes.into()));
        let mut rng = rand_chacha::ChaCha20Rng::from_seed([52; 32]);
        let mut sign = |ctx: &FrozenDecision<'_>, count: usize| {
            let (id, domain, _) = ctx.transcript().unwrap();
            keys[..count]
                .iter()
                .map(|(_, sk)| sk.try_sign_with_rng(&mut rng, id.as_byte_slice(), domain, false).unwrap().to_vec())
                .collect::<Vec<_>>()
        };
        let signatures = sign(&stop, q + usize::from(n == 4));
        let signed: Vec<_> = signatures.iter().enumerate().map(|(i, sig)| (i as u8, sig.as_slice())).collect();
        let votes = &signed[..q];
        let (binding, frames) = package(&stop, votes, CAP).unwrap();
        assert!(planned.frame_lengths().eq(frames.iter().map(Vec::len)));
        assert_eq!(binding.decision, stop_id);
        assert_eq!(frames.len(), q.div_ceil(2));
        assert_eq!(frames[0].len(), CAP);
        assert_eq!(frames.last().unwrap().len(), HEADER_BYTES + SEAT_BYTES);
        assert_eq!(frames.iter().map(Vec::len).sum::<usize>(), q * SEAT_BYTES + frames.len() * HEADER_BYTES);
        let mut archive = frames.concat();
        assert_eq!(binding.archive_len(CAP).unwrap(), archive.len());
        let restored = binding.restore_frames(&archive, CAP).unwrap();
        assert_eq!(restored, frames);
        assert!(binding.restore_frames(&archive[..archive.len() - 1], CAP).is_err());
        assert!(binding.restore_frames(&archive, CAP - 1).is_err());
        assert!(Binding { frame_count: 0, ..binding }.archive_len(CAP).is_err());
        assert!(Binding { vote_count: 65, ..binding }.archive_len(CAP).is_err());
        *archive.last_mut().unwrap() ^= 1;
        assert_eq!(binding.restore_frames(&archive, CAP), Err(Error::WrongBinding));
        archive.push(0);
        assert_eq!(binding.restore_frames(&archive, CAP), Err(Error::InvalidFrame));
        let frames = restored;
        let started = std::time::Instant::now();
        let frozen = verify_freeze(stop, 17, plan, pin, binding, &frames, CAP).unwrap();
        let freeze_time = started.elapsed();
        if n == 4 {
            // A different legitimate quorum still identifies one operation.
            let (other, parts) = package(&stop, &signed[1..], CAP).unwrap();
            assert_eq!(other.decision, binding.decision);
            assert_ne!(other.manifest, binding.manifest);
            assert_ne!(other.ordered_digest, binding.ordered_digest);
            assert!(verify_freeze(stop, 17, plan, pin, other, &parts, CAP).is_ok());
            let mut mixed = frames.clone();
            mixed[1] = parts[1].clone();
            assert!(verify_freeze(stop, 17, plan, pin, binding, &mixed, CAP).is_err());
        }

        assert!(matches!(package(&stop, votes, HEADER_BYTES + SEAT_BYTES - 1), Err(Error::Capacity)));
        assert!(matches!(package(&stop, &votes[1..], CAP), Err(Error::Verification(Rejection::InsufficientQuorum))));
        assert!(verify_freeze(stop, 18, plan, pin, binding, &frames, CAP).is_err());
        assert!(verify_freeze(stop, 17, plan, h(99), binding, &frames, CAP).is_err());
        assert!(verify_freeze(FrozenDecision { parent: h(99), ..stop }, 17, plan, pin, binding, &frames, CAP).is_err());
        assert!(verify_freeze(stop, 17, plan, pin, binding, &frames, CAP - 1).is_err());
        assert!(verify_freeze(stop, 17, plan, pin, binding, &frames[..frames.len() - 1], CAP).is_err());
        for changed in [
            Binding { purpose: Purpose::Activate, ..binding },
            Binding { decision: h(99), ..binding },
            Binding { manifest: h(99), ..binding },
            Binding { ordered_digest: h(99), ..binding },
            Binding { frame_count: 0, ..binding },
            Binding { vote_count: u8::MAX, ..binding },
        ] {
            assert!(verify_freeze(stop, 17, plan, pin, changed, &frames, CAP).is_err());
        }
        for fault in 0..9 {
            let mut damaged = frames.clone();
            match fault {
                0 => damaged.swap(0, 1),
                1 => damaged.push(frames[0].clone()),
                2 => damaged[0].push(0),
                3 => {
                    damaged[0].pop();
                }
                4 => damaged[0][LABEL.len()] = b'A',
                5 => damaged[0][HEADER_BYTES - 1] = 1,
                6 => damaged[0][HEADER_BYTES - 2] = 1,
                7 => damaged[1][HEADER_BYTES] = 1, // duplicate seat across frames
                _ => damaged[0][HEADER_BYTES + 1] ^= 1,
            }
            let changed = Binding { ordered_digest: ordered_digest(&damaged), ..binding };
            assert!(verify_freeze(stop, 17, plan, pin, changed, &damaged, CAP).is_err(), "accepted fault {fault}");
        }
        // An internally consistent manifest cannot replace even the final
        // signature. Use the correct operation ID and recompute all digests.
        let mut bad = votes.to_vec();
        bad[q - 1].1 = votes[0].1;
        let (bad_binding, bad_frames) = package(&stop, &bad, CAP).unwrap();
        assert!(matches!(
            verify_freeze(stop, 17, plan, pin, bad_binding, &bad_frames, CAP),
            Err(Error::Verification(Rejection::InvalidSignature))
        ));

        let fresh = sign(&next, q);
        let replies: Vec<_> = fresh.iter().enumerate().map(|(i, sig)| (i as u8, sig.as_slice())).collect();
        let (activation, chunks) = package(&next, &replies, CAP).unwrap();
        assert_ne!(activation.decision, binding.decision);
        let started = std::time::Instant::now();
        verify_successor(&next, 27, &frozen, Some(stop_id), activation, &chunks, CAP).unwrap();
        eprintln!(
            "recovery {q}/{n}: {} frames, {} bytes, freeze {:?}, successor {:?}",
            chunks.len(),
            chunks.iter().map(Vec::len).sum::<usize>(),
            freeze_time,
            started.elapsed()
        );
        assert!(verify_successor(&next, 27, &frozen, None, activation, &chunks, CAP).is_err());
        assert!(verify_successor(&next, 27, &frozen, Some(h(99)), activation, &chunks, CAP).is_err());
        assert!(verify_successor(&next, 27, &frozen, Some(stop_id), binding, &frames, CAP).is_err());
        let (reused, stale) = package(&next, votes, CAP).unwrap();
        assert_eq!(
            verify_successor(&next, 27, &frozen, Some(stop_id), reused, &stale, CAP),
            Err(Error::Verification(Rejection::InvalidSignature))
        );
    }

    #[test]
    fn isolated_transport_three_of_four() {
        exercise(4, 3);
    }

    #[test]
    fn isolated_transport_five_of_seven() {
        exercise(7, 5);
    }
}
