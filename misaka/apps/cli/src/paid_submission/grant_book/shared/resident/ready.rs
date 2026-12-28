//! Read only the public Ready fee manifest and its referenced input lists.
//! FundingJournal::new commits to the exact manifest bytes (including all
//! duty settings) plus the sorted set of initial outpoints. Operational
//! checks of duties, discovery and selected-chain inputs stay with ReadyFees.
use super::*;
use serde::Deserialize;
use std::io::{BufRead, BufReader};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    material_only_genesis: Option<Hash64>,
    maximum_fee_sompi: u64,
    outpoints: [[Option<String>; 4]; 2],
    preparation: Option<Single>,
    publication: Option<Publication>,
    panel_close: Option<Single>,
    panel_material: Option<Pairs>,
    #[serde(default)]
    panel_answers: Vec<Pairs>,
}

#[derive(Deserialize)]
struct Single {
    outpoint: String,
}

#[derive(Deserialize)]
struct Publication {
    batch_outpoints: [Option<String>; 2],
    #[serde(default)]
    certificate_outpoints: [Option<String>; 2],
}

#[derive(Deserialize)]
struct Pairs {
    #[serde(default)]
    supplier_contract: bool,
    #[serde(default)]
    retry_from_change: bool,
    outpoints: [String; 2],
    #[serde(default)]
    next_fee_pairs: Vec<[String; 2]>,
    fee_pair_file: Option<External>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct External {
    path: PathBuf,
    count: u32,
}

// Mirror ReadyFees::load_fee_pairs, including exact line count and extent.
// Never resolve a reference as a key file or import any private key.
fn pairs(root: &Path, list: Pairs, insert: &mut impl FnMut(String) -> io::Result<()>) -> io::Result<()> {
    for s in list.outpoints {
        insert(s)?;
    }
    let Some(file) = list.fee_pair_file else {
        return list.next_fee_pairs.into_iter().flatten().try_for_each(insert);
    };
    if !list.next_fee_pairs.is_empty() || file.count == 0 || file.path.as_os_str().is_empty() {
        return Err(bad());
    }
    let path = root.join(file.path);
    let input = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&path)?;
    const MAX_LINE: u64 = 2 * (128 + 1 + 10) + 16;
    let meta = input.metadata()?;
    if !meta.is_file() || meta.len() > MAX_LINE * u64::from(file.count) {
        return Err(bad());
    }
    let mut reader = BufReader::new(input);
    let mut line = Vec::new();
    for _ in 0..file.count {
        line.clear();
        (&mut reader).take(MAX_LINE + 1).read_until(b'\n', &mut line)?;
        if line.is_empty() || line.len() as u64 > MAX_LINE {
            return Err(bad());
        }
        for s in serde_json::from_slice::<[String; 2]>(&line)? {
            insert(s)?;
        }
    }
    let after = path.symlink_metadata()?;
    if !reader.fill_buf()?.is_empty() || (meta.dev(), meta.ino(), meta.len()) != (after.dev(), after.ino(), after.len()) {
        return Err(bad());
    }
    Ok(())
}

pub(super) struct Plan {
    genesis: Hash64,
    cap: u64,
    sources: Vec<Point>,
    retry: bool,
    supplier: bool,
}
impl Plan {
    pub(super) fn check(&self, row: &ordinary::Row, point: Point) -> io::Result<()> {
        // Derived change and supplier inputs may only be in the later
        // native quote, not the manifest. The original monetary policy
        // and change ancestry are independently checked by Funds.
        let permitted = match row.class {
            ordinary::Source::Spendable => {
                self.retry
                    || self.sources.binary_search_by_key(&(point.transaction_id, point.index), |p| (p.transaction_id, p.index)).is_ok()
            }
            ordinary::Source::Supplier => self.supplier,
            _ => false,
        };
        if !permitted || row.fee > self.cap || row.action != action(self.genesis, point)? {
            return Err(bad());
        }
        Ok(())
    }
}

pub(super) fn open(root: &Path, genesis: Hash64, expected: Hash64) -> io::Result<Option<Plan>> {
    let Some(raw) = read(root, "ready-fees.json", 4096)? else { return Ok(None) };
    let spec: Manifest = serde_json::from_slice(&raw)?;
    if spec.material_only_genesis.is_some_and(|id| id != genesis) || spec.maximum_fee_sompi == 0 {
        return Err(bad());
    }
    let mut points = HashSet::new();
    let mut insert = |s: String| {
        let (hash, index) = s.split_once(':').ok_or_else(bad)?;
        let p = Point::new(hash.parse().map_err(|_| bad())?, index.parse().map_err(|_| bad())?);
        if kaspa_consensus_core::config::drill::palw_t12_public_genesis_txid_v1(&p.transaction_id) || !points.insert(p) {
            return Err(bad());
        }
        Ok(())
    };
    for s in spec.outpoints.into_iter().flatten().flatten() {
        insert(s)?;
    }
    for item in [spec.preparation, spec.panel_close].into_iter().flatten() {
        insert(item.outpoint)?;
    }
    if let Some(publication) = spec.publication {
        for s in publication.batch_outpoints.into_iter().chain(publication.certificate_outpoints).flatten() {
            insert(s)?;
        }
    }
    let supplier = spec.panel_answers.iter().any(|p| p.supplier_contract);
    let mut retry = false;
    for list in spec.panel_material.into_iter().chain(spec.panel_answers) {
        retry |= list.retry_from_change;
        pairs(root, list, &mut insert)?;
    }
    let mut sources: Vec<_> = points.into_iter().collect();
    sources.sort_by_key(|p| (p.transaction_id, p.index));
    let body = borsh::to_vec(&(b"ready-fees-v1".as_slice(), raw.as_slice(), &sources))?;
    if sources.is_empty() || authority_id(b"MISAKA/autonomous-fee-plan/v1", &body) != expected {
        return Err(bad());
    }
    Ok(Some(Plan { genesis, cap: spec.maximum_fee_sompi, sources, retry, supplier }))
}

fn action(genesis: Hash64, point: Point) -> io::Result<Hash64> {
    Ok(digest(&borsh::to_vec(&(b"MISAKA/autonomous/ready-action/v1".as_slice(), genesis, point))?))
}
