//! Diagnostic observations. The debit in spent is authoritative even if the
//! process dies before recording a single byte. One fixed-size record per
//! original transfer, protected by its existing in-flight lock.
use super::*;
use borsh::{BorshDeserialize, BorshSerialize};
use serde_json::{Value, json};

const LAYERS: [&str; 3] = ["directory_object", "http1_stream", "curl_request_and_response"];
#[derive(Default)]
pub(crate) struct Measurement {
    layer: usize,
    pub(crate) sent: u64,
    pub(crate) received: u64,
    pub(super) incomplete: bool,
    curl_request: u64,
    curl_upload: u64,
    pub(crate) rejected: bool,
}
impl Measurement {
    pub(crate) fn http(&mut self) {
        self.layer = 1;
    }
    pub(crate) fn begin_curl(&mut self) {
        self.layer = 2;
        self.incomplete = true;
    }
    // curl's counters describe its application layer. Do not silently
    // substitute the planned upload or the local pipe for a missing report.
    pub(crate) const CURL_STATS: &'static str =
        "%{stderr}\nPALW1 %{size_request} %{size_upload} %{size_header} %{size_download}\n";
    pub(crate) fn end_curl(&mut self, stderr: &[u8]) {
        let Some(line) = std::str::from_utf8(stderr).ok().and_then(|s| s.lines().last()).and_then(|s| s.strip_prefix("PALW1 "))
        else {
            return;
        };
        let mut fields = line.split_ascii_whitespace();
        let mut next = || fields.next()?.parse::<u64>().ok();
        let (Some(request), Some(upload), Some(header), Some(download)) = (next(), next(), next(), next()) else { return };
        if fields.next().is_some() {
            return;
        }
        // Do not assume curl's request and upload counters are disjoint.
        // Preserve both raw sums and count only the larger value per
        // attempt when the overlap is unknown. No TLS or IP overhead.
        self.curl_request = request;
        self.curl_upload = upload;
        self.sent = request.max(upload);
        if let Some(received) = header.checked_add(download) {
            if download < self.received {
                return;
            }
            self.received = received;
            self.incomplete = request == 0 || upload > 0 || header == 0;
        }
    }
    pub(crate) fn keep_body_prefix(&mut self, len: u64) {
        if self.received < len {
            self.received = len;
            self.incomplete = true;
        }
    }
    pub(crate) fn writer<'a, W: Write>(&'a mut self, out: &'a mut W, upload: bool) -> impl Write + 'a {
        struct Meter<'a, W>(&'a mut W, &'a mut u64);
        impl<W: Write> Write for Meter<'_, W> {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                let n = self.0.write(bytes)?;
                *self.1 = self.1.checked_add(n as u64).ok_or_else(invalid)?;
                Ok(n)
            }
            fn flush(&mut self) -> io::Result<()> {
                self.0.flush()
            }
        }
        Meter(out, if upload { &mut self.sent } else { &mut self.received })
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "delivery observation differs from debit or plan")
}

#[derive(Default, BorshDeserialize, BorshSerialize)]
struct Counts {
    samples: u32,
    failed: u32,
    incomplete: u32,
    over_budget: u32,
    forward: u128,
    reverse: u128,
    repeated_forward: u128,
    repeated_reverse: u128,
    curl_request: u128,
    curl_upload: u128,
    elapsed_us: u128,
    max_us: u128,
    // Upper edges 1,2,4,..,2^30 ms, then overflow. Counts, not estimates of B_cap.
    latency_ms: [u32; 32],
}
#[derive(BorshDeserialize, BorshSerialize)]
pub(super) struct Totals {
    version: u8,
    owner: [u8; 32],
    last_attempt: u32,
    first_ms: u64,
    last_ms: u64,
    layers: [Counts; 3],
}
impl Totals {
    // The shared debit file records starts, not completions. Reopening a
    // transfer between its last start and last finish must not enlarge
    // the remaining time in the original window.
    pub(super) fn check_shared_clock(&self, release: u64, at: u64) -> io::Result<()> {
        if self.last_attempt != 0 && (self.first_ms < release || self.last_ms > at) {
            return Err(invalid());
        }
        Ok(())
    }
    pub(super) fn above_plan(&self) -> bool {
        self.layers.iter().any(|layer| layer.over_budget > 0)
    }
    pub(super) fn load(slot: &mut File, hash: [u8; 32], index: usize, binding: [u8; 32], uses: u32) -> io::Result<Self> {
        let owner = digest(&borsh::to_vec(&(hash, index as u64, binding))?);
        let blank = Self { version: 1, owner, last_attempt: 0, first_ms: 0, last_ms: 0, layers: Default::default() };
        let len = slot.metadata()?.len();
        if len == 0 {
            // Old slots and attempts interrupted before recording remain unknown.
            return Ok(blank);
        }
        let mut data = borsh::to_vec(&blank)?;
        if len != (data.len() + 32) as u64 {
            return Err(invalid());
        }
        slot.rewind()?;
        slot.read_exact(&mut data)?;
        let mut sum = [0; 32];
        slot.read_exact(&mut sum)?;
        if digest(&data) != sum {
            return Err(invalid());
        }
        let t: Self = borsh::from_slice(&data)?;
        if t.version != 1
            || t.owner != owner
            || t.last_attempt > uses
            || t.samples()? > t.last_attempt
            || t.last_attempt == 0
            || t.first_ms > t.last_ms
            || t.layers.iter().any(|l| {
                l.failed > l.samples
                    || l.incomplete > l.samples
                    || l.over_budget > l.samples
                    || l.latency_ms.iter().map(|n| u64::from(*n)).sum::<u64>() != u64::from(l.samples)
            })
        {
            return Err(invalid());
        }
        Ok(t)
    }
    /// Diagnostic counters shared by the aggregate report and an exact
    /// material read. The latter omits private endpoint and link names.
    pub(super) fn observation(&self, uses: u32) -> io::Result<(u32, Vec<Value>)> {
        let missing = uses.checked_sub(self.samples()?).ok_or_else(invalid)?;
        let observed = LAYERS
            .into_iter()
            .zip(&self.layers)
            .filter(|(_, c)| c.samples > 0)
            .map(|(layer, c)| {
                json!({"layer":layer,"samples":c.samples,"failed":c.failed,"incomplete":c.incomplete,
                    "above_plan":c.over_budget,"forward_bytes":c.forward.to_string(),"reverse_bytes":c.reverse.to_string(),
                    "repeat_forward_bytes":c.repeated_forward.to_string(),"repeat_reverse_bytes":c.repeated_reverse.to_string(),
                    "curl_request_bytes":c.curl_request.to_string(),"curl_upload_bytes":c.curl_upload.to_string(),
                    "sum_us":c.elapsed_us.to_string(),"max_us":c.max_us.to_string(),"latency_ms_pow2":c.latency_ms})
            })
            .collect();
        Ok((missing, observed))
    }

    fn samples(&self) -> io::Result<u32> {
        self.layers.iter().try_fold(0u32, |a, b| a.checked_add(b.samples).ok_or_else(invalid))
    }
}
impl Grant {
    pub(super) fn finish(mut self, m: Measurement, ok: bool, at: u64) -> io::Result<()> {
        let check = self.check(at);
        let elapsed = self.launched.elapsed().as_micros();
        let t = &mut self.totals;
        if t.last_attempt == 0 {
            t.first_ms = self.start;
        }
        t.last_attempt = self.ordinal;
        t.last_ms = t.last_ms.max(at).max(self.start);
        let l = &mut t.layers[m.layer];
        let (forward, reverse) = if self.upload { (m.sent, m.received) } else { (m.received, m.sent) };
        // At most u32::MAX samples of at most u64::MAX bytes in either direction.
        l.samples += 1;
        let above = u128::from(forward) + u128::from(reverse) > self.wire || self.site_reverse.is_some_and(|n| reverse > n);
        l.failed += u32::from(!ok || m.rejected || check.is_err() || (above && self.site_reverse.is_some()));
        l.incomplete += u32::from(m.incomplete || !ok || at < self.start);
        l.over_budget += u32::from(above);
        l.forward = l.forward.checked_add(u128::from(forward)).ok_or_else(invalid)?;
        l.reverse = l.reverse.checked_add(u128::from(reverse)).ok_or_else(invalid)?;
        l.curl_request = l.curl_request.checked_add(u128::from(m.curl_request)).ok_or_else(invalid)?;
        l.curl_upload = l.curl_upload.checked_add(u128::from(m.curl_upload)).ok_or_else(invalid)?;
        if self.ordinal > 1 {
            l.repeated_forward = l.repeated_forward.checked_add(u128::from(forward)).ok_or_else(invalid)?;
            l.repeated_reverse = l.repeated_reverse.checked_add(u128::from(reverse)).ok_or_else(invalid)?;
        }
        l.max_us = l.max_us.max(elapsed);
        l.elapsed_us = l.elapsed_us.checked_add(elapsed).ok_or_else(invalid)?;
        let bucket = elapsed.div_ceil(1000).saturating_sub(1);
        l.latency_ms[(128 - bucket.leading_zeros()).min(31) as usize] += 1;
        save(&mut self.lease, &borsh::to_vec(t)?)?;
        if above && self.site_reverse.is_some() {
            return Err(io::Error::other("site transfer exceeded its wire allowance"));
        }
        check
    }
}
impl DeliveryRun {
    /// Open a non-resident meter without initializing a plan or buying an attempt.
    pub fn read_usage(path: &Path) -> io::Result<Value> {
        Self::open(path, false, false, false)?.1.ok_or_else(invalid)?.usage()
    }
    fn label_observations(&self, job: &str, mut rows: Vec<Value>) -> Vec<Value> {
        if self.0.site.as_ref().and_then(|s| s.material_kind(job)) == Some("archive") {
            for row in &mut rows {
                row["layer"] = json!("archive_stream");
            }
        }
        rows
    }

    /// A selected resident run must be reopened through resume_selected.
    /// Hold the debit lock and try each lease without waiting behind a peer.
    pub fn usage(&self) -> io::Result<Value> {
        self.usage_for(|_| true)
    }

    pub(super) fn usage_for(&self, include: impl Fn(usize) -> bool) -> io::Result<Value> {
        let (_lock, data, at) = self.read_spent(now)?;
        self.usage_held(&data, at, include)
    }

    // The caller retains this run's spent lock and passes the bytes and
    // timestamp from that same read. Do not reopen the path under the lock.
    pub(super) fn usage_held(&self, data: &[u8], at: u64, include: impl Fn(usize) -> bool) -> io::Result<Value> {
        let inv = &self.0;
        #[cfg(unix)]
        let selected = self.read_selection()?;
        #[cfg(not(unix))]
        let selected = None::<(String, String)>;
        let mut rows = vec![];
        let mut axes = BTreeMap::<(&'static str, Axis), u128>::new();
        let mut unknown = 0u64;
        let mut incomplete = 0u64;
        for (i, row) in inv.transfers.iter().enumerate() {
            let off = PREFIX + i * SLOT;
            let uses = u32::from_le_bytes(data[off..off + 4].try_into().unwrap());
            let binding: [u8; 32] = data[off + 4..off + SLOT].try_into().unwrap();
            if uses > row.attempts || (uses == 0 && binding != [0; 32]) {
                return Err(invalid());
            }
            if let Some(site) = &inv.site {
                site.validate_used(i, uses, &binding)?;
            }
            if uses == 0 || !include(i) {
                continue;
            }
            #[cfg(unix)]
            if selected.as_ref().is_some_and(|(job, _)| job == &row.job) {
                self.check_observed_lane(i, binding)?;
            }
            let path = inv.directory.join(i.to_string());
            if !fs::symlink_metadata(&path)?.is_file() {
                return Err(invalid());
            }
            let mut file = File::open(path)?;
            file.try_lock_shared().map_err(io::Error::from)?;
            let t = Totals::load(&mut file, inv.hash, i, binding, uses)?;
            let (missing, observed) = t.observation(uses)?;
            unknown += u64::from(missing);
            for (layer, c) in LAYERS.into_iter().zip(&t.layers) {
                if c.samples == 0 {
                    continue;
                }
                incomplete += u64::from(c.incomplete);
                // Archive rows have their own immutable kind. Their first
                // counter records framed TCP bytes, never directory objects.
                let layer = if inv.site.as_ref().and_then(|s| s.material_kind(&row.job)) == Some("archive") {
                    "archive_stream"
                } else {
                    layer
                };
                let mut add = |axis: Axis, bytes: u128| -> io::Result<()> {
                    let total = axes.entry((layer, axis)).or_default();
                    *total = total.checked_add(bytes).ok_or_else(invalid)?;
                    Ok(())
                };
                add(Axis::Out(row.from.clone()), c.forward)?;
                add(Axis::In(row.to.clone()), c.forward)?;
                add(Axis::Out(row.to.clone()), c.reverse)?;
                add(Axis::In(row.from.clone()), c.reverse)?;
                for link in &row.links {
                    add(Axis::Link(link.clone()), c.forward.checked_add(c.reverse).ok_or_else(invalid)?)?;
                }
            }
            rows.push(json!({"index":i,"job":row.job,"lane":inv.lanes.get(i),"binding":faster_hex::hex_string(&binding),
                "from":row.from,"to":row.to,"links":row.links,"release_ms":row.release_ms,"end_ms":row.deadline_ms-row.tail_ms,
                "reserved_bytes":((u128::from(row.canonical_bytes)+u128::from(row.framing_and_openings))*u128::from(uses)).to_string(),
                "charged_attempts":uses,"remaining_attempts":row.attempts-uses,"unknown":missing,
                "last_recorded_attempt":t.last_attempt,"first_ms":(t.last_attempt>0).then_some(t.first_ms),
                "last_ms":(t.last_attempt>0).then_some(t.last_ms),"observed":self.label_observations(&row.job, observed)}));
        }
        let totals = axes
            .into_iter()
            .map(|((layer, axis), n)| json!({"layer":layer,"axis":axis,"bytes":n.to_string()}))
            .collect::<Vec<_>>();
        Ok(json!({"scope":inv.scope,"plan_blake2b_256":faster_hex::hex_string(&inv.hash),"at_unix_ms":at,
            "selected_job":selected.as_ref().map(|s|&s.0),"offer":selected.as_ref().map(|s|&s.1),
            "unknown_attempts":unknown,"incomplete_samples":incomplete,"rows":rows,"axes":totals}))
    }
}
