//! An operator may dedicate one existing fee input to each Ready row. This
//! bounds each row to one spend on the selected chain, including after restart.
use super::*;
use kaspa_consensus_core::{
    config::Config,
    palw_state_v2::PalwBondKeyV2,
    subnets::SUBNETWORK_ID_PALW_LIFECYCLE,
    tx::{Transaction, TransactionOutpoint, UtxoEntry},
};
use libcrux_ml_dsa::ml_dsa_87;
use std::collections::HashSet;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Funding {
    maximum_fee_sompi: u64,
    outpoints: [[Option<String>; 4]; 2],
    preparation: Option<PreparationFunding>,
    publication: Option<BatchFunding>,
    panel_close: Option<PanelCloseFunding>,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PanelCloseFunding {
    outpoint: String,
    assignments: std::path::PathBuf,
}
pub(super) struct PanelClose {
    pub(super) point: TransactionOutpoint,
    pub(super) policy: kaspa_consensus_core::palw_tb1::panel_policy::Tb1PanelPolicy,
    assignments: std::path::PathBuf,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct BatchFunding {
    outboxes: [std::path::PathBuf; 4],
    batch_outpoints: [Option<String>; 2],
    #[serde(default)]
    certificate_outpoints: [Option<String>; 2],
}
struct Publication {
    dirs: [std::path::PathBuf; 4],
    batch: [Option<TransactionOutpoint>; 2],
    certificate: [Option<TransactionOutpoint>; 2],
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct PreparationFunding {
    outpoint: String,
    dealer_masks: [u8; 2],
}
pub(super) struct ReadyFees {
    pub(super) preparation: Option<(TransactionOutpoint, [u8; 2])>,
    publication: Option<Publication>,
    pub(super) panel_close: Option<PanelClose>,
    cap: u64,
    points: [[Option<TransactionOutpoint>; 4]; 2],
    payer: ml_dsa_87::MLDSA87KeyPair,
}
fn invalid(reason: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason.to_string())
}

impl ReadyFees {
    pub(super) fn open(root: &Path) -> io::Result<Option<Self>> {
        let file =
            match OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(root.join("ready-fees.json")) {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e),
            };
        if !file.metadata()?.is_file() {
            return Err(invalid("expected regular Ready fee specification"));
        }
        let mut bytes = Vec::new();
        file.take(4097).read_to_end(&mut bytes)?;
        if bytes.len() > 4096 {
            return Err(invalid("oversized Ready fee specification"));
        }
        let spec: Funding = serde_json::from_slice(&bytes)?;
        let mut seen = HashSet::new();
        let mut points = [[None; 4]; 2];
        let mut parse = |text: &str| {
            let p = crate::palw_producer::parse_outpoint(text).map_err(invalid)?;
            if !seen.insert(p) || kaspa_consensus_core::config::drill::palw_t12_public_genesis_txid_v1(&p.transaction_id) {
                return Err(invalid("duplicate or public genesis TB1 funding"));
            }
            Ok(p)
        };
        for (row, inputs) in points.iter_mut().zip(spec.outpoints) {
            for (point, text) in row.iter_mut().zip(inputs) {
                *point = text.as_deref().map(&mut parse).transpose()?;
            }
        }
        let preparation = spec
            .preparation
            .map(|p| {
                if p.dealer_masks.iter().any(|mask| mask & !15 != 0 || mask.count_ones() < 3) {
                    return Err(invalid("invalid TB1 preparation dealer masks"));
                }
                Ok((parse(&p.outpoint)?, p.dealer_masks))
            })
            .transpose()?;
        let publication = spec
            .publication
            .map(|p| {
                let [exec, panel] = p.batch_outpoints;
                let points = [exec.as_deref().map(&mut parse).transpose()?, panel.as_deref().map(&mut parse).transpose()?];
                if points == [None, None] || p.outboxes.iter().any(|dir| dir.as_os_str().is_empty()) {
                    return Err(invalid("missing TB1 batch funding or outbox directory"));
                }
                let [exec, panel] = p.certificate_outpoints;
                let certificate = [exec.as_deref().map(&mut parse).transpose()?, panel.as_deref().map(&mut parse).transpose()?];
                if (0..2).any(|i| certificate[i].is_some() && points[i].is_none()) {
                    return Err(invalid("TB1 certificate requires its round's batch funding"));
                }
                Ok(Publication { dirs: p.outboxes.map(|dir| root.join(dir)), batch: points, certificate })
            })
            .transpose()?;
        let panel_close = spec
            .panel_close
            .map(|p| {
                if p.assignments.as_os_str().is_empty() {
                    return Err(invalid("missing PANEL provider directory"));
                }
                Ok(PanelClose {
                    point: parse(&p.outpoint)?,
                    policy: read_configuration(&root.join("panel.borsh"))?,
                    assignments: root.join(p.assignments),
                })
            })
            .transpose()?;
        if seen.is_empty() || spec.maximum_fee_sompi == 0 {
            return Err(invalid("missing Ready fee input or cap"));
        }
        Ok(Some(Self {
            cap: spec.maximum_fee_sompi,
            preparation,
            panel_close,
            publication,
            points,
            payer: ml_dsa_87::generate_key_pair(read_key(&root.join("ready-fee.seed"))?),
        }))
    }

    pub(super) fn point(&self, round: usize, dealer: usize) -> Option<TransactionOutpoint> {
        self.points[round][dealer]
    }

    fn fund(&self, config: &Config, point: TransactionOutpoint, entry: &UtxoEntry, packet: Vec<u8>) -> io::Result<Transaction> {
        let payer = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
            &kaspa_hashes::blake2b_512_address_payload(self.payer.verification_key.as_ref()).as_bytes(),
        );
        if entry.script_public_key != payer {
            return Err(invalid("TB1 Ready funding does not belong to configured payer"));
        }
        let tx = crate::palw_panel::palw_carrier_fees::finish_signed_carrier_v1(
            config,
            &self.payer,
            packet,
            SUBNETWORK_ID_PALW_LIFECYCLE.clone(),
            0,
            &[],
            point,
            entry,
            None,
        )
        .map_err(invalid)?;
        let fee = entry.amount.checked_sub(tx.outputs[0].value).ok_or_else(|| invalid("invalid Ready change"))?;
        if fee > self.cap {
            return Err(invalid("TB1 Ready relay fee exceeds authorized cap"));
        }
        Ok(tx)
    }

    pub(super) fn transaction(
        &self,
        native: &dyn ConsensusApi,
        config: &Config,
        plan: &Tb1BootstrapPlan,
        round: usize,
        dealer: usize,
        duty: &mut BootstrapReleaseDuty,
        storage: &[u8; 32],
        outbox: &ReleaseOutbox,
    ) -> io::Result<Option<Transaction>> {
        let Some(point) = self.points[round][dealer] else { return Ok(None) };
        let Some(entry) = native.get_virtual_utxo_entry(point) else { return Ok(None) };
        let Some(packet) = duty.current_ready(native, plan, dealer as u32, storage, outbox)? else { return Ok(None) };
        self.fund_unbonded(native, config, point, &entry, packet).map(Some)
    }

    pub(super) fn batch_point(&self, round: usize) -> Option<TransactionOutpoint> {
        self.publication.as_ref()?.batch[round]
    }

    pub(super) fn batch_transaction(
        &self,
        native: &dyn ConsensusApi,
        config: &Config,
        round: usize,
        duty: &mut BootstrapReleaseDuty,
    ) -> io::Result<Option<Transaction>> {
        let Some(publication) = &self.publication else { return Ok(None) };
        let Some(point) = publication.batch[round] else { return Ok(None) };
        let Some(entry) = native.get_virtual_utxo_entry(point) else { return Ok(None) };
        let Some(batch) = duty.publication_batch(native, &publication.dirs)? else { return Ok(None) };
        self.fund_unbonded(native, config, point, &entry, batch.payload).map(Some)
    }

    pub(super) fn certificate_point(&self, round: usize) -> Option<TransactionOutpoint> {
        self.publication.as_ref()?.certificate[round]
    }

    pub(super) fn certificate_transaction(
        &self,
        native: &dyn ConsensusApi,
        config: &Config,
        round: usize,
        tip: kaspa_consensus_core::Hash64,
        duty: &mut BootstrapReleaseDuty,
    ) -> io::Result<Option<Transaction>> {
        let (Some(batch), Some(point)) = (self.batch_point(round), self.certificate_point(round)) else { return Ok(None) };
        if native.get_virtual_utxo_entry(batch).is_some() {
            return Ok(None);
        }
        let Some(entry) = native.get_virtual_utxo_entry(point) else { return Ok(None) };
        let Some(reference) = duty.certificate_reference(native, batch)? else { return Ok(None) };
        let tx = self.fund_unbonded(native, config, point, &entry, reference)?;
        Ok(misaka_palw_remote::tb1_exposure::worker::certificate::certificate_ready(native, tip, &tx)?.then_some(tx))
    }

    pub(super) fn panel_close_transaction(
        &self,
        native: &dyn ConsensusApi,
        config: &Config,
        plan: &Tb1BootstrapPlan,
        tip: kaspa_consensus_core::Hash64,
        exec: &mut BootstrapReleaseDuty,
    ) -> io::Result<Option<Transaction>> {
        let Some(panel) = &self.panel_close else { return Ok(None) };
        let head = native.get_header(tip).map_err(io::Error::other)?;
        if !panel_close_due(native, plan, head.blue_score) {
            return Ok(None);
        }
        let Some(entry) = native.get_virtual_utxo_entry(panel.point) else { return Ok(None) };
        let assignments = ReleaseOutbox::open(&panel.assignments)?;
        let Some(payload) = exec.panel_close_payload(native, plan, &panel.policy, &assignments)? else { return Ok(None) };
        let tx = self.fund_unbonded(native, config, panel.point, &entry, payload)?;
        Ok(misaka_palw_remote::tb1_exposure::worker::certificate::panel_close_ready(native, tip, &tx)?.then_some(tx))
    }

    pub(super) fn preparation_transaction(
        &self,
        native: &dyn ConsensusApi,
        config: &Config,
        plan: &Tb1BootstrapPlan,
        tip: kaspa_consensus_core::Hash64,
    ) -> io::Result<Option<(Transaction, kaspa_consensus_core::Hash64)>> {
        let Some((point, masks)) = self.preparation else { return Ok(None) };
        let Some(entry) = native.get_virtual_utxo_entry(point) else { return Ok(None) };
        let head = native.get_header(tip).map_err(io::Error::other)?;
        let daa = native.get_virtual_daa_score();
        if head.blue_score != plan.ready_blue
            || daa >= plan.rounds[0][1]
            || config.params.private_moe2_registration_from().is_none_or(|from| daa < from)
        {
            return Ok(None);
        }
        let chain = kaspa_consensus_core::palw_attempt_v2::palw_network_domain_v2_for(
            config.params.net.to_string().as_bytes(),
            Some(config.params.genesis.hash),
        );
        let marker =
            kaspa_consensus_core::palw_tb1::bootstrap::qualified_preparation_marker(native, plan, chain.as_bytes(), tip, masks)?;
        let tx = self.fund_unbonded(native, config, point, &entry, plan.carrier(masks))?;
        Ok(Some((tx, kaspa_consensus_core::Hash64::from_bytes(marker))))
    }

    fn fund_unbonded(
        &self,
        native: &dyn ConsensusApi,
        config: &Config,
        point: TransactionOutpoint,
        entry: &UtxoEntry,
        packet: Vec<u8>,
    ) -> io::Result<Transaction> {
        if native.palw_bond_payout_payload_v2(PalwBondKeyV2(point)).is_some()
            || (entry.is_coinbase
                && !kaspa_consensus_core::dns_finality::coinbase_spend_settled(
                    entry.block_daa_score,
                    native.get_virtual_daa_score(),
                    config.params.coinbase_spend_maturity(),
                    None,
                ))
        {
            return Err(invalid("TB1 Ready funding is bonded or immature"));
        }
        self.fund(config, point, entry, packet)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::{
        Hash64,
        network::{NetworkId, NetworkType},
    };
    use std::{fs, os::unix::fs::PermissionsExt};
    #[test]
    fn ready_fee_uses_only_the_named_input_and_payer_change_within_cap() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        assert!(ReadyFees::open(p).unwrap().is_none());
        let mut rows: [[Option<String>; 4]; 2] = Default::default();
        let point = TransactionOutpoint::new(Hash64::from_u64_word(5), 1);
        rows[1][2] = Some(format!("{}:{}", point.transaction_id, point.index));
        let write = |rows: &[[Option<String>; 4]; 2]| {
            fs::write(
                p.join("ready-fees.json"),
                serde_json::to_vec(&serde_json::json!({
                    "maximum_fee_sompi":1_000_000,"outpoints":rows
                }))
                .unwrap(),
            )
            .unwrap()
        };
        write(&rows);
        let seed = p.join("ready-fee.seed");
        fs::write(&seed, [6; 32]).unwrap();
        fs::set_permissions(seed, fs::Permissions::from_mode(0o600)).unwrap();
        let mut fees = ReadyFees::open(p).unwrap().unwrap();
        assert_eq!(fees.point(0, 2), None);
        assert_eq!(fees.point(1, 2), Some(point));
        let payer = kaspa_consensus_core::mldsa87_primitives::p2pkh_mldsa87_spk(
            &kaspa_hashes::blake2b_512_address_payload(fees.payer.verification_key.as_ref()).as_bytes(),
        );
        let coin = UtxoEntry::new(25_000_000, payer.clone(), 0, false);
        let config = Config::new(Params::from(NetworkId::with_suffix(NetworkType::Testnet, 12)));
        let payload = vec![5; 3521];
        let tx = fees.fund(&config, point, &coin, payload.clone()).unwrap();
        assert_eq!(tx.inputs.len(), 1);
        assert_eq!(tx.inputs[0].previous_outpoint, point);
        assert_eq!(tx.outputs.len(), 1);
        assert_eq!(tx.outputs[0].script_public_key, payer);
        assert_eq!(tx.subnetwork_id, SUBNETWORK_ID_PALW_LIFECYCLE);
        assert_eq!(tx.payload, payload);
        assert_eq!(fees.fund(&config, point, &coin, payload.clone()).unwrap().id(), tx.id());
        assert!(fees.fund(&config, point, &UtxoEntry::new(25_000_000, Default::default(), 0, false), payload.clone()).is_err());
        fees.cap = coin.amount - tx.outputs[0].value - 1;
        assert!(fees.fund(&config, point, &coin, payload).is_err());
        let other = TransactionOutpoint::new(point.transaction_id, point.index + 1);
        for (input, masks, valid) in [(point, [7, 7], false), (other, [7, 3], false), (other, [31, 7], false), (other, [15, 7], true)]
        {
            let spec = serde_json::json!({"maximum_fee_sompi":1_000_000,"outpoints":rows,
                "preparation":{"outpoint":format!("{}:{}", input.transaction_id, input.index),"dealer_masks":masks}});
            fs::write(p.join("ready-fees.json"), serde_json::to_vec(&spec).unwrap()).unwrap();
            assert_eq!(ReadyFees::open(p).is_ok(), valid);
        }
        let unique = format!("{}:{}", point.transaction_id, point.index + 2);
        let prep = format!("{}:{}", other.transaction_id, other.index);
        for (batch, valid) in [
            ([None, None], false),
            ([rows[1][2].clone(), None], false),
            ([None, Some(prep.clone())], false),
            ([Some(unique.clone()), Some(unique.clone())], false),
            ([None, Some(unique)], true),
        ] {
            let spec = serde_json::json!({"maximum_fee_sompi":1_000_000,"outpoints":rows,
                "preparation":{"outpoint":prep,"dealer_masks":[7,7]},
                "publication":{"outboxes":["a","b","c","d"],"batch_outpoints":batch}});
            fs::write(p.join("ready-fees.json"), serde_json::to_vec(&spec).unwrap()).unwrap();
            assert_eq!(ReadyFees::open(p).is_ok(), valid);
        }
        let batch = format!("{}:{}", point.transaction_id, point.index + 2);
        let certificate = format!("{}:{}", point.transaction_id, point.index + 3);
        for (certificates, valid) in [
            ([Some(batch.clone()), None], false),
            ([Some(prep.clone()), None], false),
            ([rows[1][2].clone(), None], false),
            ([None, Some(certificate.clone())], false),
            ([Some(certificate), None], true),
        ] {
            let spec = serde_json::json!({"maximum_fee_sompi":1_000_000,"outpoints":rows,
                "preparation":{"outpoint":prep,"dealer_masks":[7,7]},
                "publication":{"outboxes":["a","b","c","d"],"batch_outpoints":[batch,null],"certificate_outpoints":certificates}});
            fs::write(p.join("ready-fees.json"), serde_json::to_vec(&spec).unwrap()).unwrap();
            assert_eq!(ReadyFees::open(p).is_ok(), valid);
        }
        rows[0][1] = rows[1][2].clone();
        write(&rows);
        assert!(ReadyFees::open(p).is_err());
    }
}
