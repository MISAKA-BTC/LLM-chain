//! Node-local payment reservations can change without a new block. Never
//! cache a classless lock answer across selection, signing and dispatch.
use super::{CliError, CliResult, NodeView, TransactionOutpoint};
use kaspa_consensus_core::{Hash64, tx::Transaction};
use kaspa_rpc_core::{
    api::rpc::RpcApi,
    payment_locks::{PaymentLocks, read_payment_locks},
};

type Point = TransactionOutpoint;
pub(super) type View = (Hash64, u64);

pub(crate) struct Locks(pub(super) PaymentLocks);

impl Locks {
    fn view(&self) -> View {
        (self.0.sink, self.0.daa_score)
    }

    fn at(self, pin: Option<View>) -> Result<Self, CliError> {
        if pin.is_some_and(|view| view != self.view()) {
            return Err(CliError::generic("PALW payment view changed during funding"));
        }
        Ok(self)
    }

    fn unchanged(&self, after: &Self, point: Point) -> bool {
        self.0.same_view(&after.0)
            && self.0.locked.contains(&point) == after.0.locked.contains(&point)
            && self.0.exclusive.contains(&point) == after.0.exclusive.contains(&point)
    }

    // Only a confirmed reservation already classified by the caller as
    // panel float can take the historical lifecycle fallback.
    pub(crate) fn permits(&self, point: Point, panel_float: bool) -> bool {
        !self.0.locked.contains(&point) || (panel_float && !self.0.exclusive.contains(&point))
    }

    fn check(&self, inputs: impl IntoIterator<Item = Point>) -> CliResult {
        for point in inputs {
            if !self.permits(point, false) {
                return Err(CliError::generic(format!("payment input {point} is now locked or reserved; transaction withheld")));
            }
        }
        Ok(())
    }
}

pub(super) async fn view(nv: &NodeView) -> Result<View, CliError> {
    let dag = nv.client.get_block_dag_info().await.map_err(|e| CliError::connection(format!("getBlockDagInfo: {e}")))?;
    if dag.network != nv.params.net || dag.sink == Hash64::default() {
        return Err(CliError::generic("wallet network or selected parent changed"));
    }
    Ok((dag.sink, dag.virtual_daa_score))
}

// Balance display and bootstrap lifecycle reads can run without claiming
// readiness to submit a new ordinary payment.
pub(crate) async fn read(nv: &NodeView, pin: Option<View>) -> Result<Locks, CliError> {
    let (sink, daa) = match pin {
        Some(pin) => pin,
        None => view(nv).await?,
    };
    let facts = nv
        .client
        .get_palw_producer_facts(String::new(), String::new(), 0, false)
        .await
        .map_err(|e| CliError::connection(format!("cannot check PALW payment locks: {e}")))?;
    let locks = PaymentLocks::from_facts(nv.params.net, sink, daa, facts).map_err(|e| CliError::generic(e.to_string()))?;
    Locks(locks).at(Some(view(nv).await?))
}

pub(super) async fn check_scan(nv: &NodeView, before: &Locks, rows: &mut [super::Funding]) -> CliResult {
    let after = read(nv, Some(before.view())).await?;
    if rows.iter().any(|row| !before.unchanged(&after, row.outpoint)) {
        return Err(CliError::generic("payment reservations changed during wallet pagination; repeat selection"));
    }
    #[cfg(unix)]
    {
        let held = crate::palw_position::reserved_inputs(nv.params.genesis.hash, rows.iter().map(|r| r.outpoint))?;
        for row in rows {
            row.reserved |= held.contains(&row.outpoint);
        }
    }
    Ok(())
}

pub(crate) fn check_local(nv: &NodeView, points: &[Point]) -> CliResult {
    #[cfg(unix)]
    if !crate::palw_position::reserved_inputs(nv.params.genesis.hash, points.iter().copied())?.is_empty() {
        return Err(CliError::generic("payment input reserved by a local POSITION operation; inspect its receipt"));
    }
    #[cfg(not(unix))]
    let _ = (nv, points);
    Ok(())
}

pub(crate) async fn check(nv: &NodeView, pin: Option<View>, inputs: impl IntoIterator<Item = Point>) -> CliResult {
    let points = inputs.into_iter().collect::<Vec<_>>();
    check_node(nv, pin, points.iter().copied()).await?;
    #[cfg(unix)]
    for point in &points {
        if crate::paid_submission::grant_inventory::held(nv.params.genesis.hash,*point)? {
            return Err(CliError::generic("payment input reserved by another signed operation"));
        }
    }
    check_local(nv, &points)
}

// The POSITION dispatcher checks its own durable owner bindings separately.
pub(crate) async fn check_node(nv: &NodeView, pin: Option<View>, inputs: impl IntoIterator<Item = Point>) -> CliResult {
    let locks = read_payment_locks(&nv.client).await.map_err(|e| CliError::connection(format!("cannot check payment inputs: {e}")))?;
    if locks.network_id != nv.params.net {
        return Err(CliError::generic("payment network changed"));
    }
    Locks(locks).at(pin)?.check(inputs)
}

pub(crate) async fn signed(nv: &NodeView, tx: &Transaction) -> CliResult {
    check(nv, None, tx.inputs.iter().map(|i| i.previous_outpoint)).await
}

// Generic lifecycle carriers historically permit a reusable panel fee.
// They have no delegation to use the exclusive outpoint of an elected key.
pub(crate) async fn lifecycle(nv: &NodeView, inputs: impl IntoIterator<Item = Point>) -> CliResult {
    let locks = read(nv, None).await?;
    let points = inputs.into_iter().collect::<Vec<_>>();
    let mut consulted_registry = false;
    for &point in &points {
        if !locks.0.locked.contains(&point) {
            continue;
        }
        if locks.0.exclusive.contains(&point) || super::palw_bond_registered(nv, &point).await != Some(false) {
            return Err(CliError::generic(format!("fee input {point} is locked or dedicated to another service")));
        }
        consulted_registry = true;
    }
    if consulted_registry {
        // The registry calls are asynchronous. Include previously free inputs,
        // which could have been reserved while classifying a different one.
        let after = read(nv, Some(locks.view())).await?;
        if points.iter().copied().any(|point| !locks.unchanged(&after, point)) {
            return Err(CliError::generic("fee reservation changed during panel classification"));
        }
    }
    check_local(nv, &points)
}

pub(crate) async fn lifecycle_signed(nv: &NodeView, tx: &Transaction) -> CliResult {
    lifecycle(nv, tx.inputs.iter().map(|i| i.previous_outpoint)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use kaspa_consensus_core::network::{NetworkId, NetworkType};
    use kaspa_rpc_core::GetPalwProducerFactsResponse;
    fn parse(reply: GetPalwProducerFactsResponse, (sink, daa): View) -> kaspa_rpc_core::RpcResult<Locks> {
        PaymentLocks::from_facts(NetworkId::new(NetworkType::Devnet), sink, daa, reply).map(Locks)
    }
    fn h(i: u64) -> Hash64 {
        Hash64::from_u64_word(i)
    }
    fn reply(locked: &[u32], exclusive: &[u32]) -> GetPalwProducerFactsResponse {
        let rows = |indices: &[u32]| indices.iter().map(|i| format!("{}:{i}", h(3))).collect::<Vec<_>>();
        GetPalwProducerFactsResponse {
            available: true,
            chain_point: h(1).to_string(),
            daa_score: 41,
            locked_bond_outpoints: rows(locked),
            exclusive_fee_outpoints: rows(exclusive),
            ..Default::default()
        }
    }

    #[test]
    fn same_parent_and_daa_may_gain_a_lock_between_signing_and_submit() {
        let view = (h(1), 41);
        let inputs = [Point::new(h(3), 0), Point::new(h(3), 1)];
        assert!(parse(reply(&[], &[]), view).unwrap().check(inputs).is_ok());
        let later = parse(reply(&[1, 2], &[1]), view).unwrap();
        assert!(later.check(inputs).is_err());
        assert!(later.permits(inputs[0], false));
        assert!(!later.permits(inputs[1], true));
        assert!(!later.permits(Point::new(h(3), 2), false));
        assert!(later.permits(Point::new(h(3), 2), true));
        assert!(parse(reply(&[2], &[]), view).unwrap().check(inputs).is_ok());
    }

    #[test]
    fn fee_reuse_cannot_outlive_a_conversion_to_dedicated_or_a_second_input_lock() {
        let view = (h(1), 41);
        let before = parse(reply(&[1], &[]), view).unwrap();
        let changed = parse(reply(&[1, 2], &[1, 2]), view).unwrap();
        assert!(!before.unchanged(&changed, Point::new(h(3), 1)));
        assert!(!before.unchanged(&changed, Point::new(h(3), 2)));
        assert!(before.unchanged(&changed, Point::new(h(3), 3)));
        assert!(changed.at(Some((h(2), 41))).is_err());
    }

    #[test]
    fn reject_partial_exclusive_sets_and_unavailable_or_changed_views() {
        let view = (h(1), 41);
        assert!(parse(reply(&[], &[1]), view).is_err());
        assert!(parse(reply(&[1, 1], &[]), view).is_err());
        assert!(parse(reply(&[1], &[1, 1]), view).is_err());
        let mut r = reply(&[1], &[]);
        r.exclusive_fee_outpoints.push("malformed".into());
        assert!(parse(r, view).is_err());
        let mut r = reply(&[], &[]);
        r.available = false;
        assert!(parse(r, view).is_err());
        assert!(parse(reply(&[], &[]), (h(2), 41)).is_err());
        assert!(parse(reply(&[], &[]), (h(1), 42)).is_err());
    }
}
