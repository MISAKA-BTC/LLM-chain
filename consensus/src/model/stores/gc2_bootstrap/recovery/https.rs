//! The adopted local manifest is the only source of page names, lengths
//! and digests. The network can supply bytes but never another manifest,
//! URL, credential, redirect, or decoding policy.
use super::{availability::Wait, invalid, unavailable};
use std::io;

pub(super) fn validate(roots: &[String]) -> io::Result<()> {
    #[cfg(target_arch = "wasm32")]
    if !roots.is_empty() {
        return Err(invalid("HTTPS import requires a native node"));
    }
    #[cfg(not(target_arch = "wasm32"))]
    for (i, root) in roots.iter().enumerate() {
        if root.len() > 2048
            || !root.starts_with("https://")
            || !root.ends_with('/')
            || roots[..i].contains(root)
            || !root.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~:/[]".contains(&b))
        {
            return Err(invalid("invalid or duplicate GC2 HTTPS mirror directory"));
        }
        let url = reqwest::Url::parse(root).map_err(|_| invalid("invalid GC2 mirror URL"))?;
        if url.host().is_none() || url.as_str() != root || url.port() == Some(0) {
            return Err(invalid("GC2 mirror must be a canonical HTTPS directory"));
        }
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use super::*;
    use reqwest::{Client, header};
    use std::{
        sync::mpsc::{SyncSender, sync_channel},
        thread,
        time::Duration,
    };

    struct Request {
        url: String,
        size: usize,
        compressed: bool,
        answer: SyncSender<io::Result<Vec<u8>>>,
    }

    fn extent(length: Option<u64>, size: usize, compressed: bool) -> io::Result<usize> {
        length
            .and_then(|n| usize::try_from(n).ok())
            .filter(|n| *n != 0 && (*n == size || (compressed && *n < size)))
            .ok_or_else(|| invalid("GC2 HTTPS extent differs from adopted page"))
    }

    #[cfg(test)]
    #[test]
    fn explicit_page_length_precedes_body_allocation() {
        let big = 128usize << 20;
        assert_eq!(extent(Some(big as u64), big, false).unwrap(), big);
        for n in [None, Some(0), Some(5), Some(big as u64 + 1), Some(u64::MAX)] {
            assert!(extent(n, big, false).is_err());
        }
        assert_eq!(extent(Some(35), 4 << 20, true).unwrap(), 35);
        assert!(extent(Some((4 << 20) + 1), 4 << 20, true).is_err());
    }

    async fn download(client: &Client, request: &Request) -> io::Result<Vec<u8>> {
        let fail = || Wait::Source.error("GC2 HTTPS mirror transfer failed");
        let mut response = client.get(&request.url).header(header::ACCEPT_ENCODING, "identity").send().await.map_err(|_| fail())?;
        if response.status() != reqwest::StatusCode::OK {
            return Err(fail());
        }
        if response.headers().contains_key(header::CONTENT_ENCODING)
            || response.headers().contains_key(header::TRANSFER_ENCODING)
            || response.headers().contains_key(header::CONTENT_RANGE)
        {
            return Err(invalid("unsupported GC2 HTTPS response framing"));
        }
        let n = extent(response.content_length(), request.size, request.compressed)?;
        let mut raw = Vec::new();
        raw.try_reserve_exact(n).map_err(|e| Wait::Memory.error(e))?;
        while let Some(chunk) = response.chunk().await.map_err(|_| fail())? {
            if chunk.len() > n - raw.len() {
                return Err(invalid("GC2 HTTPS page exceeds declared extent"));
            }
            raw.extend_from_slice(&chunk);
        }
        if raw.len() != n {
            return Err(fail());
        }
        Ok(raw)
    }

    /// A single blocking startup caller can already be inside a Tokio runtime.
    /// Keep the HTTP runtime, connection pool and wall timeout on one dedicated
    /// thread. No prefetch or retry queue is allowed to hold a second page.
    #[derive(Default)]
    pub(super) struct Worker {
        input: Option<SyncSender<Request>>,
        thread: Option<thread::JoinHandle<()>>,
    }
    impl Worker {
        pub(super) fn read(&mut self, url: String, size: usize, compressed: bool) -> io::Result<Vec<u8>> {
            if self.input.is_none() {
                let (tx, rx) = sync_channel::<Request>(0);
                self.thread = Some(thread::Builder::new().name("gc2-page-reader".into()).spawn(move || {
                    let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
                    let Ok(client) = Client::builder()
                        .https_only(true)
                        .no_proxy()
                        .redirect(reqwest::redirect::Policy::none())
                        .http1_only()
                        .no_gzip()
                        .no_brotli()
                        .no_deflate()
                        .no_zstd()
                        .pool_max_idle_per_host(1)
                        .connect_timeout(Duration::from_secs(10))
                        .timeout(Duration::from_secs(90))
                        .build()
                    else {
                        return;
                    };
                    while let Ok(request) = rx.recv() {
                        let result = rt.block_on(download(&client, &request));
                        if request.answer.send(result).is_err() {
                            break;
                        }
                    }
                    drop(client);
                    rt.shutdown_background();
                })?);
                self.input = Some(tx);
            }
            let (answer, rx) = sync_channel(0);
            let closed = || unavailable("GC2 HTTPS reader unavailable");
            self.input.as_ref().ok_or_else(closed)?.send(Request { url, size, compressed, answer }).map_err(|_| closed())?;
            rx.recv().map_err(|_| closed())?
        }
    }
    impl Drop for Worker {
        fn drop(&mut self) {
            drop(self.input.take());
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }
}

pub(super) struct Source<'a> {
    roots: &'a [String],
    first: usize,
    #[cfg(not(target_arch = "wasm32"))]
    worker: native::Worker,
}
impl<'a> Source<'a> {
    pub(super) fn new(roots: &'a [String]) -> io::Result<Self> {
        validate(roots)?;
        Ok(Self {
            roots,
            first: 0,
            #[cfg(not(target_arch = "wasm32"))]
            worker: Default::default(),
        })
    }
    pub(super) fn get(
        &mut self,
        digest: &str,
        size: usize,
        compressed: bool,
        check: &mut impl FnMut(bool) -> io::Result<()>,
        verify: impl Fn(Vec<u8>) -> io::Result<Vec<u8>>,
    ) -> io::Result<Vec<u8>> {
        #[cfg(target_arch = "wasm32")]
        return Err(invalid("HTTPS import requires a native node"));
        #[cfg(not(target_arch = "wasm32"))]
        {
            let worker = &mut self.worker;
            receive(self.roots, &mut self.first, digest, check, |url| worker.read(url, size, compressed), verify)
        }
    }
}

fn receive(
    roots: &[String],
    first: &mut usize,
    digest: &str,
    check: &mut impl FnMut(bool) -> io::Result<()>,
    mut read: impl FnMut(String) -> io::Result<Vec<u8>>,
    verify: impl Fn(Vec<u8>) -> io::Result<Vec<u8>>,
) -> io::Result<Vec<u8>> {
    if digest.len() != 64 || !digest.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) {
        return Err(invalid("noncanonical GC2 remote page name"));
    }
    let mut offline = false;
    for step in 0..roots.len() {
        check(true)?;
        let i = (*first + step) % roots.len();
        let result = read(format!("{}{digest}", roots[i]));
        check(false)?;
        match result.and_then(&verify) {
            Ok(raw) => {
                *first = i;
                return Ok(raw);
            }
            Err(e) if Wait::classify(&e) == Some(Wait::Source) => offline = true,
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {}
            // Do not turn a lost owner, a local worker error, an interrupted
            // read or an admission refusal into a network retry.
            Err(e) => return Err(e),
        }
    }
    if offline {
        Err(Wait::Source.error(format!("GC2 page {digest} unavailable on configured mirrors")))
    } else {
        Err(invalid(format!("GC2 page {digest} rejected on every HTTPS mirror")))
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    #[test]
    fn transport_is_local_policy_and_cannot_redirect_or_replace_a_pin() {
        let a = "https://a.example/pages/".to_string();
        validate(std::slice::from_ref(&a)).unwrap();
        for root in [
            "http://a.example/",
            "https://a.example",
            "https://a.example/../",
            "https://x@a.example/",
            "https://a.example/?x=/",
            "https://a.example/#/",
            "https://a.example/%2e/",
        ] {
            assert!(validate(&[root.into()]).is_err());
        }
        assert!(validate(&[a.clone(), a]).is_err());
    }
    #[test]
    fn transport_retry_is_distinct_from_complete_digest_failure() {
        let roots = ["https://a.example/".to_string(), "https://b.example/".to_string()];
        let digest = "ab".repeat(32);
        let mut first = 0;
        let verify = |_: Vec<u8>| Err(invalid("wrong digest"));
        let mut attempt = |online: bool| receive(&roots, &mut first, &digest, &mut |_| Ok(()), |url| {
            if online || url.starts_with(&roots[0]) { Ok(vec![7]) } else { Err(Wait::Source.error("offline")) }
        }, verify).unwrap_err();
        assert_eq!(Wait::classify(&attempt(false)), Some(Wait::Source));
        for _ in 0..2 {
            let bad = attempt(true);
            assert_eq!(bad.kind(), io::ErrorKind::InvalidData);
            assert_eq!(Wait::classify(&bad), None);
        }
    }
    #[test]
    fn https_local_holds_and_interrupts_do_not_rotate_mirrors() {
        let roots = ["https://a.example/".to_string(), "https://b.example/".to_string()];
        for (error, wait) in [
            (Wait::Memory.error("lease"), Some(Wait::Memory)),
            (Wait::Storage.error("disk"), Some(Wait::Storage)),
            (io::ErrorKind::Interrupted.into(), None),
            (unavailable("worker"), None),
        ] {
            let expected = error.kind();
            let mut first = 0;
            let mut issue = Some(error);
            let failed = receive(&roots, &mut first, &"ab".repeat(32), &mut |_| Ok(()),
                |_| Err(issue.take().expect("local failure cannot be healed by another mirror")), Ok).unwrap_err();
            assert_eq!(failed.kind(), expected);
            assert_eq!(Wait::classify(&failed), wait);
        }
    }
    #[test]
    fn damaged_mirror_fails_over_and_expiry_cancels_late_delivery() {
        let roots = ["https://a.example/".to_string(), "https://b.example/".to_string()];
        let digest = "ab".repeat(32);
        let mut first = 0;
        assert!(receive(&roots, &mut first, "../redirect", &mut |_| Ok(()), |_| panic!("unexpected GET"), Ok).is_err());
        let mut tries = 0;
        let read = |url: String| {
            tries += 1;
            Ok(vec![u8::from(url == format!("{}{digest}", roots[1]))])
        };
        let verify = |bytes: Vec<u8>| if bytes == [1] { Ok(bytes) } else { Err(invalid("wrong digest")) };
        assert_eq!(receive(&roots, &mut first, &digest, &mut |_| Ok(()), read, verify).unwrap(), vec![1]);
        assert_eq!((first, tries), (1, 2));
        let mut checks = 0;
        let mut fresh = |starting| {
            checks += 1;
            assert_eq!(starting, checks == 1);
            if checks == 1 { Ok(()) } else { Err(unavailable("expired")) }
        };
        assert!(receive(&roots, &mut first, &digest, &mut fresh, |_| Ok(vec![1]), verify).is_err());
        assert_eq!(checks, 2);
    }
}
