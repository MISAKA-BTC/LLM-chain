//! Account management remains dual-authorized. An ordinary, independently
//! approved native UTXO funds the carrier; it cannot authorize the command.
use super::super::SignedStage;
use super::*;
use kaspa_consensus_core::{
    mldsa87_primitives::p2pkh_mldsa87_payload,
    palw_mode_v2::PALW_MIRRORED_STANDARD_TX_MASS,
    palw_state_carriage_rpc_v1::PalwStateCarriageVerifiedV1,
    pq_accounts::{
        LaunchRules,
        wallet::{Authority, NATIVE_VIEW, Snapshot, VIEW},
    },
    tx::Transaction,
};
use misaka_pq_auth::account::COMMAND_MAGIC;
use std::path::Path;

#[derive(Debug, clap::Args)]
pub struct Packet {
    #[arg(long)]
    pub(super) owner: Hash64,
    #[arg(long, value_enum)]
    operation: Operation,
    /// Hex output of wallet auth assemble, with an optional trailing newline.
    #[arg(long)]
    payload: PathBuf,
    #[arg(long)]
    funding: PathBuf,
    #[arg(long)]
    out: PathBuf,
    /// Re-verify and reuse the saved transaction without signing again.
    #[arg(long)]
    resume: bool,
    #[arg(long)]
    submit: bool,
}

impl Packet {
    pub(super) async fn execute(&self, review: &Review<'_>) -> CliResult {
        if !review.first_launch() || self.owner != review.owner {
            return Err(error("account carrier requires a matching owner and approved first-launch contract"));
        }
        let body = self.operation.payload(self.owner, &self.payload)?;
        review.check_command(&body).await?;
        review.fund(body, &self.funding, &self.out, self.resume, self.submit).await
    }
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum Operation {
    Register,
    Rotate,
}

impl Operation {
    pub(super) fn payload(self, owner: Hash64, path: &Path) -> Result<Vec<u8>, CliError> {
        let size = 74
            + (KEY_PAIR_BYTES + SIGNATURE_PAIR_BYTES)
                * match self {
                    Self::Register => 1,
                    Self::Rotate => 2,
                };
        let source = paid_hex64::read(path, 2 * size + 2).map_err(error)?;
        let text = std::str::from_utf8(&source).map_err(error)?;
        let hex = text.strip_suffix("\r\n").or_else(|| text.strip_suffix('\n')).unwrap_or(text);
        if hex.len() != 2 * size {
            return Err(error("expected wallet auth assemble hex for this operation"));
        }
        let payload = decode(hex)?;
        if payload.len() != size
            || !payload.starts_with(COMMAND_MAGIC)
            || payload[8]
                != match self {
                    Self::Register => 0,
                    Self::Rotate => 1,
                }
            || &payload[9..73] != owner.as_byte_slice()
            || payload[73] > 1
        {
            return Err(error("wrong account command, owner or policy"));
        }
        Ok(payload)
    }
}

pub(super) async fn selected(
    node: &wallet::NodeView,
    pinned: Hash64,
    daa: u64,
    network: Hash64,
    owner: Hash64,
    launch: &LaunchRules,
) -> Result<Snapshot, CliError> {
    let view = if launch.falcon.is_some() { VIEW } else { NATIVE_VIEW };
    let reply = node
        .client
        .get_palw_fence_schedule(kaspa_rpc_core::GetPalwFenceScheduleRequest { view: view.into(), key: format!("{pinned}:{owner}") })
        .await
        .map_err(error)?;
    if !reply.available || !reply.found || reply.now_daa != daa {
        return Err(error("missing or stale selected account data"));
    }
    let snapshot = Snapshot::from_rpc(&reply.view_json).map_err(error)?;
    snapshot.check(pinned, daa, network, owner, launch).map_err(error)?;
    Ok(snapshot)
}

pub(super) struct Review<'a> {
    pub node: &'a wallet::NodeView,
    pub view: &'a PalwStateCarriageVerifiedV1,
    pub pinned: Hash64,
    pub daa: u64,
    pub launch: LaunchRules,
    pub owner: Hash64,
}

impl Review<'_> {
    pub(super) fn first_launch(&self) -> bool {
        let params = &self.node.params;
        params.is_paid_devnet() || (params.net.is_mainnet() && reader_launch(params) == Some(self.launch))
    }

    /// The server's post-state is additional refusal evidence only. Verify
    /// authority independently against the header-authenticated parent.
    pub async fn current(&self, owner: Hash64) -> Result<Snapshot, CliError> {
        let registry = self.view.state.kernel_route().ok_or_else(|| error("missing account registry"))?;
        let network = Hash64::from_bytes(registry.header.policy.network_domain);
        if self.view.parent_daa < self.launch.activation_daa || !registry.pq_normal_active(self.daa).map_err(error)? {
            return Err(error("inactive or frozen ordinary funding"));
        }
        let snap = selected(self.node, self.pinned, self.daa, network, owner, &self.launch).await?;
        if !snap.normal_active || snap.account != Authority::read_for(registry, owner, self.launch.falcon).map_err(error)? {
            return Err(error("authority changed or frozen at the selected block; refresh after confirmation"));
        }
        Ok(snap)
    }

    pub async fn check_command(&self, payload: &[u8]) -> CliResult {
        let snap = self.current(self.owner).await?;
        let registry = self.view.state.kernel_route().ok_or_else(|| error("missing account registry"))?;
        registry
            .pq_account_command(self.daa, payload, |address| {
                Ok(address == snap.address.as_bytes()
                    && snap.enrollment_vacant(&self.launch)
                    && !self.view.state.pq_position_or_settlement(snap.address))
            })
            .map_err(error)?;
        Ok(())
    }

    async fn stable(&self) -> CliResult {
        if self.node.client.get_sink().await.map_err(error)?.sink != self.pinned {
            return Err(error("stale selected block; reconcile any saved packet"));
        }
        Ok(())
    }

    pub async fn fund(&self, payload: Vec<u8>, funding: &Path, out: &Path, resume: bool, submit: bool) -> CliResult {
        if out.try_exists().map_err(error)? != resume {
            return Err(error("packet already exists or missing explicit resume file"));
        }
        let input = spendable_fee_input(self.node, funding).await?;
        paid_hex64::check_fee_inputs(&self.view.state, std::slice::from_ref(&input)).map_err(error)?;
        let payer = p2pkh_mldsa87_payload(&input.output.script_public_key).ok_or_else(|| error("expected ML-DSA-87 fee input"))?;
        if self.current(payer).await?.account.is_some() {
            return Err(error(
                "registered fee payer requires a policy witness; choose a separately authorized unregistered fee output",
            ));
        }
        let config = Config::new(self.node.params.clone());
        let (prepared, quote) = input.prepare_holder_payment_with_quote(&config, payload.clone()).map_err(error)?;
        let masses = [quote.compute_mass, quote.transient_mass, quote.storage_mass];
        if masses.into_iter().any(|v| v > PALW_MIRRORED_STANDARD_TX_MASS || v > self.node.params.max_block_mass) {
            return Err(error("account command exceeds native relay or block mass"));
        }
        self.stable().await?;
        let tx = if resume {
            let stage: SignedStage = serde_json::from_slice(&paid_hex64::read(out, 2 << 20).map_err(error)?).map_err(error)?;
            if stage.genesis != self.node.params.genesis.hash
                || (self.launch.falcon.is_none() && (stage.pinned_block != self.pinned || stage.source_parent != self.view.parent))
                || stage.transactions.len() != 1
                || stage.common_panel_close.is_some()
                || stage.expected_producer_peer.is_some()
                || stage.g14_approval.is_some()
                || stage.public_final.is_some()
                || stage.model_admission.is_some()
                || stage.fresh_commitment.is_some()
            {
                return Err(error("not a saved account carrier for this chain"));
            }
            stage.transactions.into_iter().next().ok_or_else(|| error("missing saved transaction"))?
        } else {
            paid_hex64::fund(&config, input, payload).map_err(error)?
        };
        let native = Transaction::try_from(tx.clone()).map_err(error)?;
        prepared.verify_signed(&native).map_err(error)?;
        let id = native.id();
        if !resume {
            save(out, self.pinned, &self.node.params, &json!({"point":self.view.parent,"transactions":[tx]}))?;
        }
        if submit {
            self.stable().await?;
            let actual = self
                .node
                .client
                .submit_transaction(tx, false)
                .await
                .map_err(|e| error(format!("account carrier {id}: {e}, reconcile saved packet before any retry")))?;
            if actual != id {
                return Err(error("response differs from saved account transaction"));
            }
        }
        println!(
            "{}",
            json!({"selected":self.pinned,"parent":self.view.parent,"owner":self.owner,
            "packet":out,"submitted":submit,"resumed":resume,"transactionId":id,"feeSompi":quote.fee_sompi,
            "computeMass":quote.compute_mass,"transientMass":quote.transient_mass,"storageMass":quote.storage_mass})
        );
        Ok(())
    }
}
