//! Resume the enrolled dealer's signed public/Ready outbox from the native
//! selected phase. Never provision new private material after exchange.
use super::*;
use kaspa_consensus_core::palw_tb1::vss_public::gc2::Gc2VssStage;

impl Worker {
    pub(super) fn poll_public(
        &mut self,
        native: &dyn ConsensusApi,
        view: View,
        root: &Path,
        settings: &Settings,
        blue: u64,
    ) -> io::Result<()> {
        if !matches!(settings, Settings::Follow(_)) {
            return Ok(());
        }
        let work = self.grants.len().checked_mul(4).ok_or_else(|| io::Error::other("GC2 public work count overflows"))?;
        for _ in 0..work {
            let next = self.public_cursor % work;
            self.public_cursor = self.public_cursor.wrapping_add(1);
            let grant = &self.grants[next / 4];
            let dealer = next % 4;
            let slot = grant.round.slot;
            if blue < grant.exchange_until_blue || self.public_done.contains(&(slot, dealer)) {
                continue;
            }
            let Some(history) = native.palw_gc2_public_vss_v1(view.0, slot)? else {
                self.public_done.insert((slot, dealer));
                return Ok(());
            };
            if history.parent() != view.0 || history.round_ref() != grant.round.round_ref()?.as_bytes() {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "GC2 public history differs from the selected original"));
            }
            if history.stage() == Gc2VssStage::Qualified {
                self.public_done.insert((slot, dealer));
                return Ok(());
            }
            handover_votes::current(native, view.0, view.1)?;
            let key = ml_dsa_87::generate_key_pair(read_key(&root.join("common-87-keys/common-signing-87.seed"))?);
            let Some(seat) = grant.holder_keys.iter().position(|key_bytes| key_bytes.as_slice() == key.verification_key.as_slice())
            else {
                self.public_done.insert((slot, dealer));
                return Ok(());
            };
            let storage = read_key(&root.join("common-87-keys/storage.key"))?;
            let holder_keys = grant.holder_verification_keys();
            let plan = DealerPlan {
                protocol_profile: self.profile.ok_or_else(|| io::Error::other("GC2 full profile disappeared"))?.id(),
                round: &grant.round,
                exchange_until_blue: grant.exchange_until_blue,
                roster_keys: &holder_keys,
                channel_keys: &grant.channel_keys,
            };
            let custody = DealerCustody::resume(root, &plan, seat, &storage)?;
            match history.stage() {
                Gc2VssStage::Complaint | Gc2VssStage::Reveal | Gc2VssStage::Consistent => {
                    custody.with_public_packets(native, view.0, view.1, &history, dealer, &key, &storage, |packet| {
                        let phase = *packet.get(144).ok_or_else(|| io::Error::other("short GC2 VSS phase"))?;
                        let destination = if phase < 2 {
                            u32::from_be_bytes(
                                packet
                                    .get(145..149)
                                    .and_then(|s| s.try_into().ok())
                                    .ok_or_else(|| io::Error::other("short GC2 VSS destination"))?,
                            )
                        } else {
                            0
                        };
                        super::super::retain_once(
                            root,
                            &format!("gc2-{slot}-gc2-vss-{dealer}-{seat}-{phase}-{destination}.packet"),
                            packet,
                        )
                    })?;
                }
                Gc2VssStage::Ready => {
                    if let Some(packet) = custody.ready_packet(native, view.0, view.1, &history, dealer, &key, &storage)? {
                        super::super::retain_once(root, &format!("gc2-{slot}-gc2-ready-{dealer}-{seat}.packet"), &packet)?;
                    }
                }
                Gc2VssStage::Qualified => {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, "qualification is not a signing phase"));
                }
            }
            handover_votes::current(native, view.0, view.1)?;
            self.public_done.insert((slot, dealer));
            return Ok(());
        }
        Ok(())
    }
}
