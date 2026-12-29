//! Exact local payment approval for one already checked selected payload.
//! A missing RPC acknowledgement is not permission to relay again.
use super::super::signing_journal::{self, Journal, Step};
use super::*;
use kaspa_consensus_core::{config::Config, pq_accounts::trust_anchor::signing_permit_for, tx::Transaction};
use kaspa_pq_validator_core::palw_carrier::{CourtCoin, PreparedCourtPayment};
use kaspa_wrpc_client::client::ReadSession;
use libcrux_ml_dsa::ml_dsa_87;
use zeroize::Zeroizing;

#[derive(Debug, clap::Args)]
pub(super) struct Options {
    /// Exact approved payload, selected parent, coins and fee. Omit to stay read-only.
    #[arg(long,requires_all=["journal","fee_key_file"])]
    pub(super) payment: Option<PathBuf>,
    /// Private directory for this carrier. Keep it for restart and reconciliation.
    #[arg(long, requires = "payment")]
    journal: Option<PathBuf>,
    #[arg(long, requires = "payment")]
    fee_key_file: Option<String>,
    /// Dedicated payer for the first part only.
    #[arg(long, requires = "payment")]
    deposit_key_file: Option<String>,
    /// Dispatch the saved transaction once. An RPC receipt is not selected acceptance.
    #[arg(long, requires = "payment")]
    submit: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Grant {
    genesis: Hash64,
    pinned_block: Hash64,
    state_root: Hash64,
    payload_id: Hash64,
    ordinary: Coin,
    deposit: Option<Coin>,
    fee: u64,
}

// Local file identity only. All detached consents use their native domain.
pub(super) fn payload_id(raw: &[u8]) -> Hash64 {
    Hash64::from_bytes(*blake2b_simd::blake2b(raw).as_array())
}

fn load(path: &str) -> Result<ml_dsa_87::MLDSA87KeyPair, CliError> {
    crate::keys::require_key_file_mode(path)?;
    let seed = Zeroizing::new(crate::keys::KeySource { key_file: Some(path.to_owned()), key_stdin: false }.resolve()?);
    Ok(ml_dsa_87::generate_key_pair(*seed))
}
fn coin<'a>(c: &'a Coin, key: &'a ml_dsa_87::MLDSA87KeyPair) -> CourtCoin<'a> {
    CourtCoin { point: c.point, entry: &c.entry, key: &key.verification_key }
}

type FilingCoins = (Option<Coin>, Coin, u64);
impl Grant {
    fn check(&self, genesis: Hash64, tip: Hash64, root: Hash64, packet: &[u8], filing: Option<FilingCoins>) -> CliResult {
        if self.genesis != genesis
            || self.pinned_block != tip
            || self.state_root != root
            || self.payload_id != payload_id(packet)
            || self.fee == 0
            || self.fee > self.ordinary.entry.amount
            || match filing {
                Some((deposit, ordinary, fee)) => self.deposit != deposit || self.ordinary != ordinary || self.fee != fee,
                None => self.deposit.is_some(),
            }
        {
            return Err(error("Court funding differs from selected payload, payment inputs or exact fee"));
        }
        Ok(())
    }
    async fn current(&self, node: &wallet::NodeView, session: &ReadSession) -> CliResult {
        let mut points = Vec::new();
        for c in self.deposit.iter().chain(std::iter::once(&self.ordinary)) {
            let address =
                kaspa_txscript::extract_script_pub_key_address(&c.entry.script_public_key, node.params.prefix()).map_err(error)?;
            if !wallet::page_all(node, &address).await?.iter().any(|u| u.outpoint == c.point && u.entry == c.entry && u.selectable()) {
                return Err(error("Court payment requires the selected spendable output"));
            }
            let pending = node.client.get_mempool_entries_by_addresses(vec![address], true, false).await.map_err(error)?;
            let point = kaspa_rpc_core::RpcTransactionOutpoint::from(c.point);
            if pending
                .iter()
                .flat_map(|g| g.sending.iter().chain(&g.receiving))
                .any(|e| e.transaction.inputs.iter().any(|i| i.previous_outpoint == point))
            {
                return Err(error("Court payment input already has a pending spend"));
            }
            points.push(c.point);
        }
        wallet::ordinary_locks::check(node, None, points).await?;
        let (view, _) = mad2_intake_carriage(node, self.pinned_block).await?;
        view.state.gc2_court_ordinary_input_v3(self.ordinary.point).map_err(error)?;
        if view.committed_root != self.state_root || !node.client.same_read_session(session) {
            return Err(error("Court payment observation changed; retain the original authorization"));
        }
        Ok(())
    }
}

fn restore(s: &str, size: usize, prepared: &PreparedCourtPayment) -> Result<Transaction, CliError> {
    if s.len() != 2 * size {
        return Err(error("saved Court transaction length changed"));
    }
    let mut bytes = vec![0; size];
    faster_hex::hex_decode(s.as_bytes(), &mut bytes).map_err(error)?;
    let signed: Transaction = borsh::from_slice(&bytes).map_err(error)?;
    prepared.verify_signed(&signed).map_err(error)?;
    Ok(signed)
}

impl Options {
    pub(super) async fn execute(
        self,
        node: &wallet::NodeView,
        session: &ReadSession,
        tip: Hash64,
        root: Hash64,
        packet: Vec<u8>,
        filing: Option<FilingCoins>,
        report: &mut Value,
    ) -> CliResult {
        let raw = read(self.payment.as_deref().ok_or_else(|| error("missing Court payment grant"))?, 32 << 10).map_err(error)?;
        let grant: Grant = serde_json::from_slice(&raw).map_err(error)?;
        let genesis = node.params.genesis.hash;
        grant.check(genesis, tip, root, &packet, filing)?;
        if grant.deposit.is_some() != self.deposit_key_file.is_some() {
            return Err(error("name a deposit signer only for the first part"));
        }
        let fee_key = load(self.fee_key_file.as_deref().ok_or_else(|| error("missing fee key"))?)?;
        let deposit_key = self.deposit_key_file.as_deref().map(load).transpose()?;
        let dedicated = grant.deposit.as_ref().zip(deposit_key.as_ref()).map(|(c, k)| coin(c, k));
        let prepared = PreparedCourtPayment::prepare(
            &Config::new(node.params.clone()),
            packet,
            dedicated,
            coin(&grant.ordinary, &fee_key),
            grant.fee,
            grant.fee,
        )
        .map_err(error)?;
        let tx = prepared.unsigned_transaction();
        let width = 3 + MLDSA87_SIGNATURE_LEN + 1 + 3 + kaspa_consensus_core::mldsa87_primitives::MLDSA87_PUBKEY_LEN;
        let size = borsh::object_length(tx)
            .map_err(error)?
            .checked_add(tx.inputs.len() * width)
            .ok_or_else(|| error("Court carrier size overflow"))?;
        let limit = size.checked_mul(2).and_then(|n| n.checked_add(4096)).ok_or_else(|| error("Court journal size overflow"))?;
        let scope = signing_journal::digest(&("GC2CRT03", genesis, grant.ordinary.point, grant.deposit.as_ref().map(|c| c.point)))?;
        let directory = self.journal.as_deref().ok_or_else(|| error("missing payment journal"))?;
        let journal = Journal::open(directory, scope)?;
        let request = json!({"grant":payload_id(&raw),"parent":tip,"root":root,"packet":grant.payload_id});
        let saved = if let Some(saved) = journal.inspect::<String>("transaction", &request, limit)? {
            saved
        } else {
            for path in ["dispatch.intent.json", "dispatch.completed.json"] {
                match directory.join(path).symlink_metadata() {
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    _ => return Err(error("Court dispatch record without original payment; do not sign again")),
                }
            }
            grant.current(node, session).await?;
            drop(signing_permit_for(genesis).map_err(error)?);
            match journal.begin::<String>("transaction", &request, limit)? {
                Step::Saved(saved) => saved,
                Step::Fresh(intent) => {
                    let signed = prepared.sign(deposit_key.as_ref(), &fee_key).map_err(error)?;
                    let bytes = borsh::to_vec(&signed).map_err(error)?;
                    let original = faster_hex::hex_string(&bytes);
                    intent.complete(&original)?;
                    if bytes.len() != size {
                        return Err(error("retain signed Court transaction; unexpected width"));
                    }
                    if journal.inspect::<String>("transaction", &request, limit)?.as_ref() != Some(&original) {
                        return Err(error("saved Court transaction differs from the signed original"));
                    }
                    original
                }
            }
        };
        let signed = restore(&saved, size, &prepared)?;
        let id = signed.id();
        let quote = prepared.quote();
        report["transactionId"] = json!(id);
        report["feeSompi"] = json!(quote.fee_sompi.to_string());
        report["changeSompi"] = json!(quote.change_sompi.to_string());
        if let Some(fields) = report.as_object_mut() {
            fields.remove("unfundedPayloadHex");
        }
        report["funded"] = json!(true);
        report["delivery"] = json!("saved");
        let delivery = json!({"transactionId":id,"grant":payload_id(&raw)});
        if let Some(ack) = journal.inspect::<Hash64>("dispatch", &delivery, 4096)? {
            if ack != id {
                return Err(error("Court dispatch receipt differs from the saved transaction"));
            }
            report["delivery"] = json!("previouslyAcknowledged");
        } else if self.submit {
            grant.current(node, session).await?;
            let rpc = kaspa_rpc_core::RpcTransaction::from(&signed);
            let dispatch = {
                let _permit = signing_permit_for(genesis).map_err(error)?;
                journal.begin::<Hash64>("dispatch", &delivery, 4096)?
            };
            match dispatch {
                Step::Saved(ack) if ack == id => report["delivery"] = json!("previouslyAcknowledged"),
                Step::Saved(_) => return Err(error("saved Court delivery differs")),
                Step::Fresh(intent) => {
                    drop(signing_permit_for(genesis).map_err(error)?);
                    let ack = node
                        .client
                        .submit_transaction(rpc, false)
                        .await
                        .map_err(|_| error(format!("Court delivery of {id} unknown; retain the journal")))?;
                    if ack != id {
                        return Err(error(format!("Court dispatch id mismatch; reconcile {id} before retry")));
                    }
                    intent.complete(&ack)?;
                    report["submitted"] = json!(true);
                    report["delivery"] = json!("rpcAcknowledged");
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_exact_payment_grant_cannot_follow_a_different_part_parent_or_coin() {
        let h = Hash64::from_u64_word;
        let coin = |i| Coin { point: TransactionOutpoint::new(h(1), i), entry: UtxoEntry { amount: 40, ..Default::default() } };
        let grant = Grant {
            genesis: h(1),
            pinned_block: h(2),
            state_root: h(3),
            payload_id: payload_id(&[4]),
            ordinary: coin(1),
            deposit: Some(coin(0)),
            fee: 8,
        };
        let first = || Some((Some(coin(0)), coin(1), 8));
        assert!(grant.check(h(1), h(2), h(3), &[4], first()).is_ok());
        assert!(grant.check(h(1), h(3), h(3), &[4], first()).is_err());
        assert!(grant.check(h(1), h(2), h(3), &[5], first()).is_err());
        assert!(grant.check(h(1), h(2), h(3), &[4], Some((None, coin(1), 8))).is_err());
        assert!(grant.check(h(1), h(2), h(3), &[4], Some((Some(coin(0)), coin(2), 8))).is_err());
        assert!(grant.check(h(1), h(2), h(3), &[4], Some((Some(coin(0)), coin(1), 9))).is_err());
    }
}
