//! Read-only custody facts for RPC/Studio. L rows never use the historical
//! "award was selected in the next block" shortcut for service payment.
use super::maturity_receipt::{DebitReceipt, custody_opening};
use super::worker_forfeiture;
use super::*;
use crate::tx::TransactionOutpoint;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeferredCustodyPoint {
    pub block: Hash64,
    pub daa: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeferredCustodyPhase {
    Locked,
    Matured,
    MarketFilled,
    MarketExpiredV2,
    MarketRetainedV1,
    WorkerForfeited,
}
impl DeferredCustodyPhase {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Locked => "locked",
            Self::Matured => "matured",
            Self::MarketFilled => "market-filled",
            Self::MarketExpiredV2 => "market-expired-v2",
            Self::MarketRetainedV1 => "market-retained-v1",
            Self::WorkerForfeited => "worker-forfeited",
        }
    }
}

/// Each value is still in the original custody, not a new spending entitlement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeferredCustodyAmounts {
    pub worker_purchase: u64,
    pub lp_purchase: u64,
    pub lp_cash: u64,
    pub panel: u64,
    pub bft: u64,
    pub other: u64,
}
impl DeferredCustodyAmounts {
    pub fn total(self) -> Option<u64> {
        [self.worker_purchase, self.lp_purchase, self.lp_cash, self.panel, self.bft, self.other]
            .into_iter()
            .try_fold(0u64, |sum, value| sum.checked_add(value))
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeferredCustodyDebitView {
    pub point: DeferredCustodyPoint,
    pub input: TransactionOutpoint,
    pub input_amount: u64,
    pub input_utxo_daa: u64,
    pub debit: u64,
    pub remainder: Option<(TransactionOutpoint, u64)>,
}
impl From<&DebitReceipt> for DeferredCustodyDebitView {
    fn from(value: &DebitReceipt) -> Self {
        Self {
            point: DeferredCustodyPoint { block: value.at, daa: value.daa },
            input: value.input,
            input_amount: value.input_amount,
            input_utxo_daa: value.input_utxo_daa,
            debit: value.debit,
            remainder: value.remainder,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkerForfeitureView {
    pub version: u8,
    pub claim: Hash64,
    pub point: DeferredCustodyPoint,
    pub protocol_profile: Hash64,
    pub rules_id: Hash64,
    pub authorization: Hash64,
    pub refutation: Hash64,
    pub award: Hash64,
    pub source: Hash64,
    pub funding_outpoint: TransactionOutpoint,
    pub funding_value: u64,
    pub source_daa: u64,
    pub funding_utxo_daa: u64,
    pub worker_burned: u64,
    pub retained: DeferredCustodyAmounts,
    pub remainder: Option<(TransactionOutpoint, u64)>,
    pub market_order_terminated: bool,
    pub panel_payment_issued: bool,
    pub bft_payment_issued: bool,
    pub bft_plan_present: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeferredCustodyView {
    pub version: u8,
    pub claim: Hash64,
    pub phase: DeferredCustodyPhase,
    pub award: Hash64,
    pub source: Hash64,
    pub original_funding: TransactionOutpoint,
    pub original_funding_value: u64,
    pub source_daa: u64,
    /// Unknown until a real maturity/forfeiture receipt records the UTXO entry.
    pub funding_utxo_daa: Option<u64>,
    pub original_coinbase: u64,
    pub original_v2_expiry: bool,
    pub original_quote_deadline: u64,
    pub bft_plan_present: bool,
    pub maturity: Option<DeferredCustodyPoint>,
    pub service: Option<DeferredCustodyDebitView>,
    pub market_reserve: Option<DeferredCustodyDebitView>,
    pub expiry_burn: Option<DeferredCustodyDebitView>,
    pub worker_forfeiture: Option<WorkerForfeitureView>,
    pub market_terminal: Option<DeferredCustodyPoint>,
    pub retained: DeferredCustodyAmounts,
    pub remainder: Option<(TransactionOutpoint, u64)>,
}

impl PalwChainStateV2 {
    /// None means this Claim has no v5 L row. For L, every monetary fact is
    /// obtained from authenticated purpose records, never from elapsed blocks.
    pub fn moe3_deferred_custody_view(&self, claim: Hash64) -> Result<Option<DeferredCustodyView>, PalwStateV2Error> {
        let bad = PalwStateV2Error::DeltaMismatch;
        let Some(route) = &self.kernel_route else { return Ok(None) };
        let Some(raw) = route.aux.get(&(TABLE, row(b'L', claim.as_byte_slice()))) else { return Ok(None) };
        let locked = LockedAward::decode_bounded(raw, raw.len()).map_err(bad)?;
        let award = self.moe3_award_receipt(claim).ok_or(bad("missing deferred custody view award"))?;
        let funding = self.moe3_issued_funding(claim).ok_or(bad("missing deferred custody view source"))?;
        let opening = custody_opening(route, claim, &locked, &award, &funding).map_err(bad)?;
        let lost = worker_forfeiture::opening(route, claim, &locked, &award, &funding).map_err(bad)?;
        let mut retained = DeferredCustodyAmounts {
            worker_purchase: award.purchase.checked_sub(award.lp_cash).ok_or(bad("invalid deferred worker budget"))?,
            lp_purchase: award.lp_cash,
            lp_cash: award.lp_cash,
            panel: award.panel,
            bft: award.bft,
            other: locked.output_remainder,
        };
        let mut view = DeferredCustodyView {
            version: 1,
            claim,
            phase: DeferredCustodyPhase::Locked,
            award: award.block,
            source: award.source,
            original_funding: funding.outpoint,
            original_funding_value: funding.output_value,
            source_daa: funding.source_daa,
            funding_utxo_daa: None,
            original_coinbase: award.coinbase,
            original_v2_expiry: funding.expiry_close_slot.is_some(),
            original_quote_deadline: award.deadline,
            bft_plan_present: locked.bft_service_planned,
            maturity: None,
            service: None,
            market_reserve: None,
            expiry_burn: None,
            worker_forfeiture: None,
            market_terminal: None,
            retained,
            remainder: opening.current,
        };
        if let Some(lost) = lost {
            retained.worker_purchase = 0;
            let point = DeferredCustodyPoint { block: lost.loss.at, daa: lost.loss.daa };
            view.phase = DeferredCustodyPhase::WorkerForfeited;
            view.funding_utxo_daa = Some(lost.loss.input_utxo_daa);
            view.market_terminal = Some(point);
            view.worker_forfeiture = Some(WorkerForfeitureView {
                version: lost.loss.version,
                claim,
                point,
                protocol_profile: lost.loss.protocol_profile,
                rules_id: lost.loss.rules_id,
                authorization: lost.loss.authorization,
                refutation: lost.loss.refutation,
                award: award.block,
                source: award.source,
                funding_outpoint: funding.outpoint,
                funding_value: funding.output_value,
                source_daa: funding.source_daa,
                funding_utxo_daa: lost.loss.input_utxo_daa,
                worker_burned: lost.loss.worker_d,
                retained,
                remainder: lost.current,
                market_order_terminated: true,
                panel_payment_issued: false,
                bft_payment_issued: false,
                bft_plan_present: locked.bft_service_planned,
            });
        } else if let Some(maturity) = &opening.maturity {
            view.phase = DeferredCustodyPhase::Matured;
            view.maturity = Some(DeferredCustodyPoint { block: maturity.matured_at, daa: maturity.matured_daa });
            view.funding_utxo_daa = Some(maturity.funding_utxo_daa);
            view.service = DebitReceipt::read(route, claim, 0).map_err(bad)?.as_ref().map(Into::into);
            view.market_reserve = DebitReceipt::read(route, claim, 1).map_err(bad)?.as_ref().map(Into::into);
            view.expiry_burn = DebitReceipt::read(route, claim, 2).map_err(bad)?.as_ref().map(Into::into);
            retained.panel = 0;
            if locked.bft_service_planned {
                retained.bft = 0;
            }
            if let Some(terminal) = opening.terminal {
                view.market_terminal = Some(DeferredCustodyPoint { block: terminal.at, daa: terminal.daa });
                view.phase = match terminal.kind {
                    1 => DeferredCustodyPhase::MarketFilled,
                    2 => DeferredCustodyPhase::MarketExpiredV2,
                    3 => DeferredCustodyPhase::MarketRetainedV1,
                    _ => return Err(bad("unknown deferred custody market terminal")),
                };
                if terminal.kind != 3 {
                    retained.worker_purchase = 0;
                    retained.lp_purchase = 0;
                    retained.lp_cash = 0;
                }
            }
        }
        view.retained = retained;
        if retained.total() != Some(view.remainder.map_or(0, |(_, amount)| amount)) {
            return Err(bad("deferred custody view does not conserve its retained legs"));
        }
        Ok(Some(view))
    }

    pub fn moe3_worker_forfeiture_view(&self, claim: Hash64) -> Result<Option<WorkerForfeitureView>, PalwStateV2Error> {
        Ok(self.moe3_deferred_custody_view(claim)?.and_then(|view| view.worker_forfeiture))
    }

    /// Includes the new immutable worker-loss terminal without changing the
    /// old AwardReceipt's serialized market_terminal field.
    pub fn moe3_market_terminal_block(&self, claim: Hash64) -> Result<Option<Hash64>, PalwStateV2Error> {
        if let Some(view) = self.moe3_deferred_custody_view(claim)? {
            return Ok(view.market_terminal.map(|point| point.block));
        }
        Ok(self.moe3_award_receipt(claim).and_then(|award| award.market_terminal))
    }
}

/// Read only the original accepted recipients and the real service debit.
/// A pending or forfeited award never creates an income event.
impl PalwChainStateV2 {
    pub fn moe3_deferred_service_event(
        &self,
        claim: Hash64,
        recipient: Hash64,
    ) -> std::io::Result<Option<crate::palw_autonomous_income::ServiceIncomeEventV1>> {
        let bad = |why| std::io::Error::new(std::io::ErrorKind::InvalidData, why);
        let Some(view) = self.moe3_deferred_custody_view(claim).map_err(std::io::Error::other)? else { return Ok(None) };
        let Some(service) = view.service else { return Ok(None) };
        let Some(source) = self.gc2_original_source(claim)? else { return Ok(None) };
        let route = self.kernel_route.as_ref().ok_or_else(|| bad("missing original income custody"))?;
        let raw = route.aux.get(&(TABLE, row(b'L', claim.as_byte_slice()))).ok_or_else(|| bad("missing income source row"))?;
        let locked = LockedAward::decode_bounded(raw, MAX_DEFERRED_AWARD_CUSTODY_BYTES).map_err(bad)?;
        let amount = locked
            .service
            .iter()
            .filter(|(payee, _)| *payee == recipient)
            .try_fold(0u64, |sum, (_, amount)| sum.checked_add(*amount))
            .ok_or_else(|| bad("income amount overflow"))?;
        if amount == 0 {
            return Ok(None);
        }
        let award = self.moe3_award_receipt(claim).ok_or_else(|| bad("missing income award receipt"))?;
        if award.work != source.subject.work_key || service.debit == 0 || amount > service.debit {
            return Err(bad("service income differs from authenticated source debit"));
        }
        Ok(Some(crate::palw_autonomous_income::ServiceIncomeEventV1 {
            claim,
            work: award.work,
            protocol_profile: source.work.protocol_profile,
            award: award.block,
            original_funding: view.original_funding,
            allocated_at: service.point.block,
            allocated_daa: service.point.daa,
            recipient,
            sompi: amount,
        }))
    }

    /// Page by immutable custody keys. At most limit + 1 keys are examined,
    /// including still-locked awards that have no service income yet.
    pub fn moe3_deferred_service_page(
        &self,
        recipient: Hash64,
        after: Option<Hash64>,
        limit: usize,
    ) -> std::io::Result<(Vec<crate::palw_autonomous_income::ServiceIncomeEventV1>, Option<Hash64>)> {
        if limit == 0 || limit > crate::palw_autonomous_income::PAGE_ROWS {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "invalid income page bound"));
        }
        let Some(route) = &self.kernel_route else { return Ok((Vec::new(), None)) };
        let prefix = row(b'L', &[]);
        let start = after.map_or_else(|| prefix.clone(), |id| row(b'L', id.as_byte_slice()));
        let mut events = Vec::new();
        let mut last = None;
        let rows = route
            .aux
            .range((TABLE, start.clone())..)
            .take_while(|((table, key), _)| *table == TABLE && key.starts_with(&prefix))
            .filter(|((_, key), _)| after.is_none() || *key != start)
            .take(limit + 1);
        for (index, ((_, key), _)) in rows.enumerate() {
            if index == limit {
                return Ok((events, last));
            }
            let id = Hash64::from_bytes(
                key[prefix.len()..]
                    .try_into()
                    .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid income custody key"))?,
            );
            last = Some(id);
            if let Some(event) = self.moe3_deferred_service_event(id, recipient)? {
                events.push(event);
            }
        }
        Ok((events, None))
    }
}

#[cfg(test)]
mod tests {
    use super::super::maturity_receipt::restore_tests::fixture;
    use super::super::maturity_receipt::{MATURE, claim_key, debit_key};
    use super::*;

    #[test]
    fn deferred_custody_view_never_infers_service_payment_from_elapsed_blocks() {
        let (mut route, claim, _, award, funding, maturity) = fixture(true);
        let mut state = PalwChainStateV2::genesis();
        state.kernel_route = Some(route.clone());
        state.set_last_point_for_tests(Some(PalwBlockContextV2 {
            block: Hash64::from_u64_word(90),
            daa_score: 150,
            blue_score: 50,
            subsidy: 0,
        }));
        let locked = state.moe3_deferred_custody_view(claim).unwrap().unwrap();
        assert_eq!(locked.phase, DeferredCustodyPhase::Locked);
        assert!(locked.service.is_none() && locked.funding_utxo_daa.is_none());
        assert_eq!(locked.remainder, Some((funding.outpoint, 107)));
        assert_eq!(locked.retained.total(), Some(107));
        assert_eq!(state.moe3_market_terminal_block(claim).unwrap(), None);
        let params =
            crate::palw_state_v2::PalwStateParamsV2::new(100, 10, 10, 20, 500, 1000, Hash64::from_u64_word(1), 4, 1000, 100, 1000, 0)
                .unwrap()
                .with_fp_quanta(8, 64)
                .unwrap();
        let clock = crate::palw_user_views_v1::PalwUserViewClockV1 { next_daa: 151, ..Default::default() };
        let rpc = |state: &PalwChainStateV2| {
            crate::palw_user_status_v1::palw_status_view_checked_with_cut_v1(
                state,
                &params,
                crate::palw_user_status_v1::PalwStatusViewV1::Moe3Award(claim),
                &clock,
                None,
            )
            .unwrap()
            .unwrap()
        };
        let unpaid_rpc = rpc(&state);
        assert!(unpaid_rpc["serviceFunding"].is_null());
        assert!(unpaid_rpc["marketReserveFunding"].is_null());
        assert_eq!(unpaid_rpc["deferredCustody"]["phase"], "locked");
        assert_eq!(unpaid_rpc["currentCustodyOutput"]["sompi"], "107");
        assert_eq!(unpaid_rpc["receipt"]["bftPaid"], false);
        let service = DebitReceipt::new(
            0,
            claim,
            &maturity,
            maturity.matured_at,
            maturity.matured_daa,
            funding.outpoint,
            funding.output_value,
            award.panel,
        )
        .unwrap();
        route.aux.insert((TABLE, claim_key(MATURE, claim)), borsh::to_vec(&maturity).unwrap());
        route.aux.insert((TABLE, debit_key(claim, 0)), borsh::to_vec(&service).unwrap());
        state.kernel_route = Some(route);
        let paid = state.moe3_deferred_custody_view(claim).unwrap().unwrap();
        assert_eq!(paid.phase, DeferredCustodyPhase::Matured);
        assert_eq!(paid.service.unwrap().debit, 5);
        assert_eq!(paid.service.unwrap().point.block, maturity.matured_at);
        assert_eq!(paid.retained.panel, 0);
        assert_eq!(paid.retained.bft, 5);
        assert_eq!(paid.retained.total(), Some(102));
        assert_eq!(paid.funding_utxo_daa, Some(12));
        let status = state
            .moe3_deferred_award_status_with_history(claim, |_, _| panic!("matured status must not request history"))
            .unwrap()
            .unwrap();
        assert_eq!(status["custody"], "matured");
        assert!(status["courtReady"].is_null());
        assert_eq!(status["serviceDebitSompi"], 5);
        let paid_rpc = rpc(&state);
        assert_eq!(paid_rpc["serviceFunding"]["amountSompi"], "5");
        assert_eq!(paid_rpc["serviceFunding"]["applied"], true);
        assert_eq!(paid_rpc["serviceFunding"]["appliedBlock"], serde_json::json!(maturity.matured_at));
        assert_eq!(paid_rpc["currentCustodyOutput"]["sompi"], "102");
        assert_eq!(paid_rpc["deferredCustody"]["phase"], "matured");
        assert_eq!(paid_rpc["receipt"]["bftHeldSompi"], "5");
    }
}
