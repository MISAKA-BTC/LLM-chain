//! Shared CLI issuer binding. Neither a remote readiness flag nor the
//! presence of a previous signed result authorizes the next local signature.
use kaspa_consensus_core::{
    config::params::Params,
    pq_accounts::trust_anchor::{self, companion},
};
use std::{fs::File, io, path::PathBuf, sync::OnceLock};

#[derive(clap::Args, Debug, Clone)]
pub struct WriterOptions {
    /// Existing local issuer binding directory for ordinary CLI writers.
    #[arg(long, global = true, env = "MISAKA_WRITER_STATE")]
    writer_state: Option<PathBuf>,
    /// Locally pinned issuer inventory, independent of the RPC endpoint.
    #[arg(long, global = true, env = "MISAKA_WRITER_INVENTORY")]
    writer_inventory: Option<PathBuf>,
    /// Independent SHA256 pin of the local issuer inventory.
    #[arg(long, global = true, env = "MISAKA_WRITER_INVENTORY_SHA256")]
    writer_inventory_sha256: Option<String>,
}

static OPTIONS: OnceLock<WriterOptions> = OnceLock::new();
static ATTACHED: OnceLock<Result<(), String>> = OnceLock::new();

pub fn configure(options: WriterOptions) -> Result<(), io::Error> {
    OPTIONS.set(options).map_err(|_| io::Error::other("writer configuration already installed"))
}

pub fn initialize(params: &Params) -> io::Result<()> {
    let options = OPTIONS.get().ok_or_else(|| held("missing local writer options"))?;
    let (Some(state), Some(inventory), Some(pin)) =
        (options.writer_state.as_deref(), options.writer_inventory.as_deref(), options.writer_inventory_sha256.as_deref())
    else {
        return Err(held("provide --writer-state, --writer-inventory and --writer-inventory-sha256"));
    };
    companion::initialize(params, state, inventory, pin).map_err(held)?;
    Ok(())
}

fn held(reason: impl std::fmt::Display) -> io::Error {
    io::Error::other(format!("local issuer hold ({reason}). Retain the original journal and reconcile any prior submission"))
}

fn check_binding(required: Option<bool>, explicit: bool) -> io::Result<()> {
    if explicit && required.is_none() {
        return Err(held("explicit issuer pin has no approved release for this network"));
    }
    if required == Some(false) {
        return Err(held("different consensus parameters"));
    }
    Ok(())
}

fn check_scope<T>(
    required: Option<bool>,
    explicit: bool,
    acquire: impl FnOnce() -> Result<Option<T>, io::Error>,
) -> Result<Option<T>, io::Error> {
    check_binding(required, explicit)?;
    let lease = acquire()?;
    if lease.is_some() != required.is_some() {
        return Err(held("missing or mismatched issuer binding"));
    }
    Ok(lease)
}

/// Commands with a separate mandatory issuer must never silently ignore
/// the ordinary writer options, even on an unarmed network.
pub fn explicit_binding() -> bool {
    OPTIONS
        .get()
        .is_some_and(|opts| opts.writer_state.is_some() || opts.writer_inventory.is_some() || opts.writer_inventory_sha256.is_some())
}

/// Validate explicit options and connect the immutable local reader, without
/// holding a second lock around an SDK that guards each signing leaf itself.
/// This function grants no signing or publication authority.
pub fn bind_signer(params: &Params) -> io::Result<()> {
    binding(params).map(|_| ())
}

fn binding(params: &Params) -> io::Result<Option<bool>> {
    let genesis = params.genesis.hash;
    let release = trust_anchor::checked_release(params.net, genesis).map_err(held)?;
    let explicit = explicit_binding();
    if explicit
        && OPTIONS.get().is_none_or(|opts| {
            opts.writer_state.is_none() || opts.writer_inventory.is_none() || opts.writer_inventory_sha256.is_none()
        })
    {
        return Err(held("incomplete writer binding"));
    }
    let required = release.map(|row| row.params == params.consensus_params_id());
    check_binding(required, explicit)?;
    if release.is_some()
        && let Some(opts) = OPTIONS.get()
        && let Some(state) = opts.writer_state.as_deref()
    {
        ATTACHED
            .get_or_init(|| {
                companion::attach_existing(
                    params,
                    state,
                    opts.writer_inventory.as_deref(),
                    opts.writer_inventory_sha256.as_deref(),
                )
                .map_err(|e| e.to_string())
            })
            .as_ref()
            .map_err(held)?;
    }
    Ok(required)
}

/// Retain through one synchronous signing section or one bounded send.
pub fn lease(params: &Params) -> io::Result<Option<File>> {
    let required = binding(params)?;
    check_scope(required, explicit_binding(), || {
        trust_anchor::signing_permit_for(params.genesis.hash)
            .map_err(held)?
            .map(trust_anchor::SigningPermit::into_companion_file)
            .transpose()
            .map_err(held)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_writer_requires_the_original_issuer_only_for_a_pinned_network() {
        assert!(check_scope(None, false, || Ok(None::<()>)).unwrap().is_none());
        assert!(check_scope::<()>(None, true, || panic!("explicit pin cannot downgrade")).is_err());
        assert!(check_scope(Some(true), false, || Ok(None::<()>)).is_err());
        assert!(check_scope(None, false, || Ok(Some(()))).is_err());
        assert!(check_scope(Some(true), true, || Ok(None::<()>)).is_err());
        assert!(check_scope::<()>(Some(false), true, || panic!("wrong params must not open a lease")).is_err());
        assert!(check_scope(Some(true), true, || Ok(Some(()))).unwrap().is_some());
    }

    #[test]
    fn a_signed_group_does_not_reuse_its_first_permission_after_a_stop() {
        let mut opened = 0;
        let mut next = || {
            opened += 1;
            if opened < 3 { Ok(Some(())) } else { Err(held("stop")) }
        };
        check_scope(Some(true), true, &mut next).unwrap().unwrap(); // signed
        check_scope(Some(true), true, &mut next).unwrap().unwrap(); // first dispatch
        assert!(check_scope(Some(true), true, &mut next).is_err()); // next member
        assert!(check_scope(Some(true), true, &mut next).is_err()); // retained retry
        assert_eq!(opened, 4);
    }
}
