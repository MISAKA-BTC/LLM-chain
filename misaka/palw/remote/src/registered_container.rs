//! Optional off-chain transport of a complete PALWTIR1. The operator chooses the provider and size
//! limit. Neither this local binding nor a transport checksum supplies consensus evidence.
use crate::delivery::{DeliveryRun, Measurement};
use crate::transport::ProviderSpecV1;
use kaspa_hashes::Hash64;
use misaka_palw_tir_artifact::{file_digest_v1, open_artifact_file};
use misaka_palw_tir_exec::node::TirArtifactV1;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    version: u8,
    network_domain: Hash64,
    class: Hash64,
    inventory: Hash64,
    bytes: u64,
    file_digest: Hash64,
}

fn relative(network: Hash64, class: Hash64, root: Hash64) -> String {
    format!("containers/{network}/{class}/{root}")
}

fn verify(path: &Path, network: Hash64, class: Hash64, inventory: Hash64, limit: u64) -> Result<Binding> {
    let bytes = fs::metadata(path)?.len();
    if bytes == 0 || bytes > limit {
        return Err("container exceeds the finite byte policy or is empty".into());
    }
    let model = TirArtifactV1::open(path)?;
    if model.class()?.class_id(&inventory) != class || model.inventory_root()?.0 != inventory {
        return Err("container differs from the selected class or inventory".into());
    }
    Ok(Binding {
        version: 1,
        network_domain: network,
        class,
        inventory,
        bytes,
        file_digest: Hash64::from_bytes(file_digest_v1(path)?),
    })
}

fn copy_file(path: &Path, out: &mut impl Write, limit: u64) -> Result<u64> {
    let mut source = open_artifact_file(path)?;
    let len = source.metadata()?.len();
    if len == 0 || len > limit {
        return Err("provider file exceeds the byte policy or is empty".into());
    }
    let got = io::copy(&mut (&mut source).take(len), out)?;
    if got != len || source.read(&mut [0])? != 0 {
        return Err("provider file changed during transfer".into());
    }
    Ok(got)
}

fn require_space(directory: &Path, length: u64) -> Result<()> {
    let parent_path = directory.canonicalize()?;
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let volume = disks
        .list()
        .iter()
        .filter(|d| parent_path.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().components().count())
        .ok_or("cannot measure container destination free space")?;
    if volume.available_space().saturating_sub(length) < 12_u64 << 30 {
        return Err("insufficient destination space for this container".into());
    }
    Ok(())
}

pub fn publish_selected(
    source: &Path,
    provider: &Path,
    network: Hash64,
    class: Hash64,
    root: Hash64,
    limit: u64,
    meter: Option<&DeliveryRun>,
) -> Result<PathBuf> {
    let Some(meter) = meter else { return publish(source, provider, network, class, root, limit) };
    meter.check_asset(network, class, root)?;
    // One atomic directory publication includes both the bounded model and
    // its binding. An existing destination must also pass the same read-back.
    let amount = limit.checked_add(4096).ok_or("container publication bound overflow")?;
    meter.container_for([network, class, root], &ProviderSpecV1::Dir(provider.to_owned()).id(), true, (0, amount), |sample| {
        publish_inner(source, provider, network, class, root, limit, sample)
    })
}

pub fn publish(source: &Path, provider: &Path, network: Hash64, class: Hash64, root: Hash64, limit: u64) -> Result<PathBuf> {
    publish_inner(source, provider, network, class, root, limit, &mut Measurement::default())
}

fn publish_inner(
    source: &Path,
    provider: &Path,
    network: Hash64,
    class: Hash64,
    root: Hash64,
    limit: u64,
    sample: &mut Measurement,
) -> Result<PathBuf> {
    let target = provider.join(relative(network, class, root));
    let parent = target.parent().ok_or("invalid provider directory")?;
    fs::create_dir_all(parent)?;
    if target.exists() {
        let mut old = Vec::new();
        copy_file(&target.join("binding.json"), &mut sample.writer(&mut old, false), 4096)?;
        let binding: Binding = serde_json::from_slice(&old)?;
        if binding != verify(source, network, class, root, limit)?
            || binding != verify(&target.join("model.palwtir"), network, class, root, limit)?
        {
            return Err("existing provider holds a different container binding".into());
        }
        return Ok(target);
    }
    let length = open_artifact_file(source)?.metadata()?.len();
    if length == 0 || length > limit {
        return Err("container exceeds the byte policy or is empty".into());
    }
    require_space(parent, length)?;
    let stage = tempfile::tempdir_in(parent)?;
    let body = stage.path().join("model.palwtir");
    let mut file = File::create(&body)?;
    copy_file(source, &mut sample.writer(&mut file, true), length)?;
    file.sync_all()?;
    let binding = verify(&body, network, class, root, limit)?;
    let mut meta = File::create(stage.path().join("binding.json"))?;
    serde_json::to_writer(sample.writer(&mut meta, true), &binding)?;
    meta.sync_all()?;
    File::open(stage.path())?.sync_all()?;
    // A complete directory is installed in one rename. Existing nonempty provider directories
    // cannot be overwritten by rename, including during a race between two publishers.
    if let Err(error) = fs::rename(stage.path(), &target) {
        if !target.is_dir() {
            return Err(error.into());
        }
        let mut old = Vec::new();
        copy_file(&target.join("binding.json"), &mut sample.writer(&mut old, false), 4096)?;
        if serde_json::from_slice::<Binding>(&old)? != binding
            || verify(&target.join("model.palwtir"), network, class, root, limit)? != binding
        {
            return Err("existing provider holds a different container binding".into());
        }
    }
    File::open(parent)?.sync_all()?;
    Ok(target)
}

pub(crate) const RANGE_BYTES: u64 = 4 << 20;

fn http_get(
    url: &str,
    out: &mut impl Write,
    limit: u64,
    range: Option<(u64, u64)>,
    deadline: Instant,
    mut sample: Option<&mut Measurement>,
) -> Result<u64> {
    let remaining = deadline.checked_duration_since(Instant::now()).ok_or("container download deadline expired")?;
    if remaining.as_millis() == 0 {
        return Err("container download deadline expired".into());
    }
    let mut cmd = Command::new("curl");
    cmd.args([
        "--disable",
        "--proto",
        "=http,https",
        "--globoff",
        "--fail",
        "--silent",
        "--max-time",
        &format!("{:.3}", remaining.as_secs_f64()),
        "--max-filesize",
        &limit.to_string(),
    ]);
    if let Some((first, last)) = range {
        cmd.arg("--range").arg(format!("{first}-{last}"));
    }
    if let Some(m) = sample.as_deref_mut() {
        m.begin_curl();
        cmd.args(["--write-out", Measurement::CURL_STATS]).stderr(Stdio::piped());
    } else {
        cmd.stderr(Stdio::null());
    }
    let mut child = cmd.arg("--").arg(url).stdin(Stdio::null()).stdout(Stdio::piped()).spawn()?;
    let mut input = child.stdout.take().ok_or("missing container transport stream")?;
    let result = (|| -> Result<u64> {
        let mut bounded = (&mut input).take(limit);
        let got = match sample.as_deref_mut() {
            Some(m) => io::copy(&mut bounded, &mut m.writer(out, false))?,
            None => io::copy(&mut bounded, out)?,
        };
        if got == 0 || input.read(&mut [0])? != 0 {
            return Err("empty or oversized container transport response".into());
        }
        Ok(got)
    })();
    drop(input);
    if result.is_err() {
        let _ = child.kill();
    }
    let output = child.wait_with_output()?;
    let status = output.status;
    if let Some(m) = sample {
        m.end_curl(&output.stderr);
    }
    let got = result?;
    if !status.success() {
        return Err(format!("container transport {status}").into());
    }
    Ok(got)
}

fn metered(
    meter: Option<(&DeliveryRun, [Hash64; 3])>,
    provider: &ProviderSpecV1,
    range: (u64, u64),
    read: impl FnOnce(Option<&mut Measurement>) -> Result<u64>,
) -> Result<u64> {
    if let Some((meter, asset)) = meter { meter.container_for(asset, &provider.id(), false, range, |m| read(Some(m))) } else { read(None) }
}

fn get(
    provider: &ProviderSpecV1,
    path: &str,
    out: &mut impl Write,
    limit: u64,
    deadline: Instant,
    meter: Option<(&DeliveryRun, [Hash64; 3])>,
) -> Result<u64> {
    match provider {
        ProviderSpecV1::Dir(dir) => metered(meter, provider, (0, limit), |sample| match sample {
            Some(m) => copy_file(&dir.join(path), &mut m.writer(out, false), limit),
            None => copy_file(&dir.join(path), out, limit),
        }),
        ProviderSpecV1::Http(base) => {
            let url = format!("{base}/{path}");
            if limit <= RANGE_BYTES {
                return metered(meter, provider, (0, limit), |sample| http_get(&url, out, limit, None, deadline, sample));
            }
            // The reference provider has a bounded request lifetime. Small ranges also work over
            // slower links; a static origin ignoring Range can return the complete first response.
            let mut first = 0;
            while first < limit {
                let size = RANGE_BYTES.min(limit - first);
                let last = first + size - 1;
                // A bounded range may not silently become a whole-file
                // attempt outside the original per-request allowance.
                let maximum = if first == 0 && meter.is_none() { limit } else { size };
                let n =
                    metered(meter, provider, (first, maximum), |sample| http_get(&url, out, maximum, Some((first, last)), deadline, sample))?;
                if first == 0 && n == limit {
                    return Ok(n);
                }
                if n != size {
                    return Err("container range returned a different byte count".into());
                }
                first += n;
            }
            Ok(first)
        }
    }
}

pub fn fetch(providers: &[ProviderSpecV1], into: &Path, network: Hash64, class: Hash64, root: Hash64, limit: u64) -> Result<PathBuf> {
    fetch_selected(providers, into, network, class, root, limit, None)
}
pub fn fetch_selected(
    providers: &[ProviderSpecV1],
    into: &Path,
    network: Hash64,
    class: Hash64,
    root: Hash64,
    limit: u64,
    meter: Option<&DeliveryRun>,
) -> Result<PathBuf> {
    if let Some(meter) = meter {
        meter.check_asset(network, class, root)?;
        meter.observe_usage(crate::delivery::DeliveryTarget::Artifact(network, class, root, None))?;
    }
    let selected_meter = meter.map(|m| (m, [network, class, root]));
    let deadline = Instant::now() + Duration::from_secs(600);
    let relative = relative(network, class, root);
    fs::create_dir_all(into)?;
    let target = into.join(format!("{root}.palwtir"));
    let mut failures = Vec::new();
    for provider in providers {
        let attempt = (|| -> Result<Hash64> {
            let mut json = Vec::new();
            get(provider, &format!("{relative}/binding.json"), &mut json, 4096, deadline, selected_meter)?;
            let binding: Binding = serde_json::from_slice(&json)?;
            if (binding.version, binding.network_domain, binding.class, binding.inventory) != (1, network, class, root)
                || binding.bytes == 0
                || binding.bytes > limit
            {
                return Err("provider binding differs from selected network, class, inventory or byte limit".into());
            }
            if target.exists() {
                if verify(&target, network, class, root, limit)? != binding {
                    return Err("existing destination holds different bytes".into());
                }
                return Ok(binding.file_digest);
            }
            require_space(into, binding.bytes)?;
            let mut stage = NamedTempFile::new_in(into)?;
            let got = get(provider, &format!("{relative}/model.palwtir"), &mut stage, binding.bytes, deadline, selected_meter)?;
            if got != binding.bytes || verify(stage.path(), network, class, root, limit)? != binding {
                return Err("provider container differs from its verified binding".into());
            }
            stage.as_file().sync_all()?;
            if let Err(e) = stage.persist_noclobber(&target) {
                if e.error.kind() != io::ErrorKind::AlreadyExists || verify(&target, network, class, root, limit)? != binding {
                    return Err(e.error.into());
                }
            }
            File::open(into)?.sync_all()?;
            Ok(binding.file_digest)
        })();
        match attempt {
            Ok(file) => {
                if let Some(run) = meter {
                    if let Err(e) = run.record_verified_container(network, class, root, file) {
                        // The verified destination already exists. Never
                        // contact another provider to retry a local write.
                        eprintln!("local delivery observation unavailable after container verification: {e}");
                    }
                }
                return Ok(target);
            }
            Err(e) => failures.push(format!("{}: {e}", provider.id())),
        }
    }
    Err(format!("no verified container from configured providers: {}", failures.join(", ")).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_http_ranges_stream_the_last_short_piece_and_reject_out_of_bounds() {
        let directory = tempfile::tempdir().unwrap();
        let h = |b| Hash64::from_bytes([b; 64]);
        let prefix = relative(h(1), h(2), h(3));
        let folder = directory.path().join(&prefix);
        fs::create_dir_all(&folder).unwrap();
        let mut body = vec![13; RANGE_BYTES as usize];
        body.extend_from_slice(b"last");
        fs::write(folder.join("model.palwtir"), &body).unwrap();
        let server = crate::transport::server::start("127.0.0.1:0", directory.path().to_owned(), Default::default()).unwrap();
        let path = format!("{prefix}/model.palwtir");
        let url = format!("{}/{path}", server.url());
        let end = Instant::now() + Duration::from_secs(20);
        let mut bytes = Vec::new();
        let final_byte = body.len() as u64 - 1;
        assert_eq!(http_get(&url, &mut bytes, 4, Some((RANGE_BYTES, final_byte)), end, None).unwrap(), 4);
        assert_eq!(bytes, b"last");
        assert!(http_get(&url, &mut Vec::new(), 4, Some((RANGE_BYTES, final_byte + 1)), end, None).is_err());
        bytes.clear();
        get(&ProviderSpecV1::Http(server.url()), &path, &mut bytes, body.len() as u64, end, None).unwrap();
        assert_eq!(bytes, body);
        server.stop();
    }
}
