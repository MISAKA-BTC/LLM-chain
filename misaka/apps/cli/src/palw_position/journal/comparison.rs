use super::*;
use kaspa_consensus_core::{network::EndpointKind, palw_market_observation_v1::{Anchor, OrderCheckpoint}};

#[derive(Clone, Copy)]
pub(super) enum Update {
    Order(OrderCheckpoint),
    Movement(Anchor),
}

impl Update {
    pub(super) fn anchor(self) -> Anchor {
        match self {
            Self::Order(point) => point.anchor(),
            Self::Movement(anchor) => anchor,
        }
    }
}

// 131 compact public output references plus the two order fingerprints.
const RECORD_LIMIT: usize = 128 * 1024;

// A missing observation in v1/v2 is distinct from an observed absence.
#[derive(Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Observation {
    selected: Option<Acceptance>,
    // Keep v3/movement-v1 serializations byte-identical until a verified
    // withdrawal. Retain coordinates only, never the previous balance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    withdrawn: Option<Acceptance>,
}

// Keep no amounts, URLs, visible rows or transactions. This file is a
// comparison hint only. It is never opened by the signer or the dispatcher.
#[derive(Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Record {
    revision: Hash64,
    anchor: Option<Anchor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    checkpoint: Option<OrderCheckpoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    observation: Option<Observation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    credits: Option<CreditHistory>,
    check: Hash64,
}

impl Record {
    fn checksum(&self, scope: Hash64) -> Result<Hash64, CliError> {
        if self.credits.is_some() && (self.observation.is_none() || self.checkpoint.is_none()) {
            return Err(error("unbound POSITION payment comparison"));
        }
        if let Some(observation) = self.observation {
            let anchor = self.anchor.ok_or_else(|| error("missing POSITION snapshot"))?;
            if self.checkpoint.is_some_and(|p| p.anchor() != anchor) || observation.selected.into_iter().chain(observation.withdrawn).any(|a| {
                a.source_index == 0 || a.source == Hash64::default() || a.accepting == Hash64::default()
            }) {
                return Err(error("inconsistent POSITION acceptance record"));
            }
            if let (Some(point), Some(rows)) = (self.checkpoint, &self.credits) {
                rows.validate().map_err(error)?;
                return digest(&("position-comparison-v4",scope,self.revision,point,observation,rows));
            }
            return match self.checkpoint {
                Some(point) => digest(&("position-comparison-v3", scope, self.revision, point, observation)),
                None => digest(&("position-movement-v1", scope, self.revision, anchor, observation)),
            };
        }
        match &self.checkpoint {
            Some(point) if Some(point.anchor()) == self.anchor => {
                digest(&("position-comparison-v2", scope, self.revision, point))
            }
            Some(_) => Err(error("inconsistent POSITION comparison anchor")),
            // Old files have no snapshot digest. Only the original checksum
            // is valid, including for a reset tombstone.
            None => {
                let binding = if self.anchor.is_some() { scope } else { Hash64::default() };
                digest(&(binding, self.revision, self.anchor))
            }
        }
    }

    fn validate(&self, scope: Hash64) -> CliResult {
        if self.check != self.checksum(scope)?
            || self.anchor.is_some_and(|(b, r)| b == Hash64::default() || r == Hash64::default())
        {
            return Err(error("invalid POSITION comparison record; preserve the original receipt"));
        }
        Ok(())
    }
}

pub(super) struct Comparison {
    path: PathBuf,
    scope: Hash64,
    prior: Option<Record>,
}

fn path(dir: &Path, params: &Params, operation: Hash64, endpoint: &str) -> Result<PathBuf, CliError> {
    let key = digest(&("position-settlement-v1", params.net.to_string(), params.genesis.hash,
        params.consensus_params_id(), params.consensus_schedule_id(), operation, endpoint))?;
    Ok(dir.join(format!("settlement-{key}.json")))
}

fn lock(path: &Path) -> Result<File, CliError> {
    let dir = path.parent().ok_or_else(|| error("missing POSITION comparison directory"))?;
    let metadata = dir.symlink_metadata().map_err(error)?;
    use std::os::unix::fs::PermissionsExt;
    if !metadata.is_dir() || metadata.permissions().mode() & 0o077 != 0 {
        return Err(error("unprotected POSITION comparison directory"));
    }
    let guard = File::open(dir).map_err(error)?;
    guard.try_lock().map_err(|_| error("POSITION comparison is busy"))?;
    Ok(guard)
}

fn publish(guard: &File, path: &Path, scope: Hash64, update: Option<Update>,
    observation: Option<Observation>, credits: Option<CreditHistory>,
) -> CliResult {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().ok_or_else(|| error("missing comparison parent"))?).map_err(error)?;
    let revision = digest(&file.path().as_os_str().as_encoded_bytes())?;
    let mut value = Record {
        revision, anchor: update.map(Update::anchor),
        checkpoint: match update { Some(Update::Order(point)) => Some(point), _ => None },
        observation, credits, check: Hash64::default(),
    };
    value.check = value.checksum(scope)?;
    serde_json::to_writer(file.as_file_mut(), &value).map_err(error)?;
    file.as_file().sync_all().map_err(error)?;
    file.persist(path).map_err(error)?;
    guard.sync_all().map_err(error)
}

impl Comparison {
    pub(super) fn open(dir: &Path, node: &NodeView, stamp: &Stamp) -> Result<Self, CliError> {
        let endpoint = node.client.url().ok_or_else(|| error("missing POSITION endpoint"))?;
        let path = path(dir, &node.params, stamp.operation, &endpoint)?;
        let scope = digest(&(stamp, path.file_name().ok_or_else(|| error("missing cursor name"))?.as_encoded_bytes()))?;
        let _guard = lock(&path)?;
        let prior = read::<Record>(&path, RECORD_LIMIT)?;
        if let Some(row) = &prior {
            row.validate(scope)?;
        }
        Ok(Self { path, scope, prior })
    }

    pub(super) fn previous(&self, original: Option<Anchor>) -> Option<Anchor> {
        // An explicit reset permits a fresh initial observation if the
        // original review point has since left retained history.
        self.prior.as_ref().map_or(original, |row| row.anchor)
    }

    pub(super) fn checkpoint(&self) -> Option<OrderCheckpoint> {
        self.prior.as_ref().and_then(|r| r.checkpoint)
    }

    pub(super) fn previous_acceptance(&self) -> Option<Option<Acceptance>> {
        self.prior.as_ref().and_then(|r| r.observation).map(|o| o.selected)
    }

    pub(super) fn last_withdrawn(&self, selected: Option<Acceptance>, verified: bool) -> Option<Acceptance> {
        let old = self.prior.as_ref()?.observation?;
        old.selected.filter(|a| verified && Some(*a) != selected).or(old.withdrawn)
    }

    pub(super) fn compare_credits(&self, result: &mut Value, can_advance:bool) -> Result<Option<CreditHistory>,CliError>{
        let previous=self.prior.as_ref().and_then(|r|r.credits.as_ref());
        let epoch=result["observed"]["importEpoch"].as_str().map(|s|s.parse::<u64>().map_err(error)).transpose()?;
        let (report, current)=kaspa_rpc_core::market_order::compare_order_credits(result,previous,epoch,can_advance).map_err(error)?;
        result["paymentComparison"]=report;
        // The independent order cursor may advance even when a queue page
        // is missing. Preserve the last full comparison across that gap.
        Ok(current.or_else(||previous.cloned()))
    }

    #[cfg(test)]
    pub(super) fn commit(
        self, next: Option<Update>, selected: Option<Acceptance>, deliver: impl FnOnce() -> CliResult,
    ) -> CliResult {
        self.commit_with_credits(next,selected,None,deliver)
    }

    pub(super) fn commit_with_credits(
        self, next:Option<Update>,selected:Option<Acceptance>,credits:Option<CreditHistory>,deliver:impl FnOnce()->CliResult
    )->CliResult {
        let guard = lock(&self.path)?;
        if read::<Record>(&self.path, RECORD_LIMIT)? != self.prior {
            return Err(error("another POSITION read or reset changed the previous observation"));
        }
        // Never print a stale comparison after another reader committed
        // or forgot it. A broken pipe must not consume a reorg notification.
        deliver()?;
        if next.is_some() {
            let withdrawn = self.last_withdrawn(selected, true);
            publish(&guard, &self.path, self.scope, next, Some(Observation { selected, withdrawn }),credits)?;
        }
        Ok(())
    }
}

pub(in crate::palw_position) fn forget(ctx: &Ctx, operation: Hash64) -> CliResult {
    let network = ctx.network.parse().map_err(error)?;
    let params = crate::wallet::chain_params(ctx, network)?.0;
    let registry = misaka_endpoints::EndpointRegistry::load(&ctx.network);
    let endpoint = misaka_endpoints::resolve(&network, EndpointKind::NodeWrpcBorsh, ctx.rpc.as_deref(), registry.as_ref());
    let dir = base(params.genesis.hash, false)?.join(operation.to_string());
    let path = path(&dir, &params, operation, &misaka_endpoints::wrpc_url(&endpoint))?;
    let guard = lock(&path)?;
    // A fresh empty revision prevents a late, initially empty reader from
    // recreating an observation after a concurrent reset.
    publish(&guard, &path, Hash64::default(), None, None, None)?;
    println!("{}", json!({"operation":operation,"settlementForgotten":true,"localOnly":true}));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn movement_comparison_retains_acceptance_without_an_order_snapshot() {
        let h = Hash64::from_u64_word;
        let dir = tempfile::tempdir().unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.path().join("cursor.json");
        let scope = h(1);
        let cursor = Comparison { path: path.clone(), scope, prior: None };
        let selected = Some(Acceptance { accepting: h(5), source: h(6), source_index: 1 });
        cursor.commit(Some(Update::Movement((h(2), h(3)))), selected, || Ok(())).unwrap();
        let record = read::<Record>(&path, 4096).unwrap().unwrap();
        record.validate(scope).unwrap();
        let saved = Comparison { path, scope, prior: Some(record) };
        assert_eq!(saved.previous(None), Some((h(2), h(3))));
        assert_eq!(saved.previous_acceptance(), Some(selected));
        assert!(saved.checkpoint().is_none());
    }

    #[test]
    fn read_only_receipt_compares_without_creating_or_advancing_a_checkpoint() {
        use std::os::unix::fs::PermissionsExt;
        let h = Hash64::from_u64_word;
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.path().join("cursor.json");
        let scope = h(1);
        let open = || Comparison { path:path.clone(),scope,prior:read::<Record>(&path,4096).unwrap() };
        let selected = Some(Acceptance { accepting:h(5), source:h(6), source_index:1 });
        open().commit(None,selected,||Ok(())).unwrap();
        assert!(!path.exists());
        open().commit(Some(Update::Movement((h(2),h(3)))),selected,||Ok(())).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let stale = open();
        for _ in 0..2 {
            let cursor = open();
            assert_eq!(cursor.previous_acceptance(),Some(selected));
            cursor.commit(None,None,||Ok(())).unwrap();
            assert_eq!(std::fs::read(&path).unwrap(),bytes);
        }
        open().commit(Some(Update::Movement((h(7),h(8)))),None,||Ok(())).unwrap();
        assert!(stale.commit(None,None,||panic!("stale receipt was printed")).is_err());
        assert_eq!(open().previous_acceptance(),Some(None));
        open().commit(Some(Update::Movement((h(9),h(10)))),None,||Ok(())).unwrap();
        assert_eq!(open().last_withdrawn(None,true),selected);
        assert_eq!(open().last_withdrawn(selected,true),selected);
        let mut record = open().prior.unwrap();
        record.validate(scope).unwrap();
        record.observation.as_mut().unwrap().withdrawn = None;
        assert!(record.validate(scope).is_err());
    }

    #[test]
    fn legacy_record_upgrades_without_retaining_the_amounts_and_reset_invalidates_old_reads() {
        let h = Hash64::from_u64_word;
        let dir = tempfile::tempdir().unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.path().join("cursor.json");
        let scope = h(1);
        let anchor = Some((h(2), h(3)));
        let revision = h(4);
        let old = json!({"revision":revision,"anchor":anchor,"check":digest(&(scope, revision, anchor)).unwrap()});
        std::fs::write(&path, old.to_string()).unwrap();
        let read_cursor = || {
            let prior = read::<Record>(&path, 4096).unwrap().unwrap();
            prior.validate(scope).unwrap();
            Comparison { path: path.clone(), scope, prior: Some(prior) }
        };
        let legacy = read_cursor();
        assert_eq!(legacy.previous(None), anchor);
        assert!(legacy.checkpoint().is_none());
        let point: OrderCheckpoint = serde_json::from_value(json!({
            "anchor":[h(5),h(6)],"scope":h(7),"primary":h(8),"replaced":null
        })).unwrap();
        assert_eq!(legacy.previous_acceptance(), None);
        let accepted = Acceptance { accepting: h(9), source: h(10), source_index: 2 };
        legacy.commit(Some(Update::Order(point)), Some(accepted), || Ok(())).unwrap();
        assert_eq!(read_cursor().previous_acceptance(), Some(Some(accepted)));
        assert!(read_cursor().commit(Some(Update::Order(point)), None, || Err(error("broken pipe"))).is_err());
        read_cursor().commit(None, None, || Ok(())).unwrap();
        assert_eq!(read_cursor().previous_acceptance(), Some(Some(accepted)));
        let mut downgraded = read_cursor().prior.unwrap();
        downgraded.observation = None;
        assert!(downgraded.validate(scope).is_err());
        read_cursor().commit(Some(Update::Order(point)), None, || Ok(())).unwrap();
        assert_eq!(read_cursor().previous_acceptance(), Some(None));
        let current = read_cursor();
        assert_eq!(current.checkpoint(), Some(point));
        let mut changed = read_cursor().prior.unwrap();
        changed.checkpoint = None;
        assert!(changed.validate(scope).is_err());
        {
            let guard = lock(&path).unwrap();
            publish(&guard, &path, Hash64::default(), None, None, None).unwrap();
        }
        assert!(current.commit(Some(Update::Order(point)), None, || panic!("stale publication")).is_err());
        assert_eq!(read_cursor().previous(anchor), None);
    }

    #[test]
    fn incomplete_queue_read_preserves_the_saved_credit_until_a_full_recheck() {
        use std::os::unix::fs::PermissionsExt;
        let h=Hash64::from_u64_word;
        let dir=tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(),std::fs::Permissions::from_mode(0o700)).unwrap();
        let path=dir.path().join("cursor.json");
        let scope=h(1);
        let open=||Comparison{path:path.clone(), scope, prior:read::<Record>(&path,RECORD_LIMIT).unwrap()};
        let point:OrderCheckpoint=serde_json::from_value(json!({"anchor":[h(2),h(3)],"scope":h(4),"primary":h(5),"replaced":null})).unwrap();
        let next=Some(Update::Order(point));
        let first:CreditHistory=serde_json::from_value(json!([{"transactionId":h(6),"index":0,
            "paymentBlock":h(7),"accepting":h(8),"source":h(9)}])).unwrap();
        open().commit_with_credits(next,None,Some(first.clone()),||Ok(())).unwrap();
        let read=open();
        let mut reply=json!({"observed":{"importEpoch":"2"},"settlement":{"order":h(10),"tip":h(2),"generation":"3","latest":{"row":{}}},
            "orderRefund":{"orderId":h(10),"progress":null,"reason":"historyUnavailable"}});
        let retained=read.compare_credits(&mut reply,true).unwrap();
        assert_eq!(reply["paymentComparison"]["complete"],false);
        assert_eq!(reply["paymentComparison"]["previousUnconfirmed"][0]["transactionId"],json!(h(6)));
        read.commit_with_credits(next,None,retained,||Ok(())).unwrap();
        let mut saved=open().prior.unwrap();
        saved.validate(scope).unwrap();
        assert_eq!(saved.credits,Some(first));
        saved.credits=None;
        assert!(saved.validate(scope).is_err());
        let bytes=std::fs::read(&path).unwrap();
        reply["orderRefund"]=Value::Null;
        let read=open();
        let complete=read.compare_credits(&mut reply,true).unwrap();
        assert_eq!(reply["paymentComparison"]["complete"],true);
        assert!(read.commit_with_credits(next,None,complete,||Err(error("reader disconnected"))).is_err());
        assert_eq!(std::fs::read(&path).unwrap(),bytes);
    }
}
