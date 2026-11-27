//! Exclusive staging storage. Only entire dedicated VM pages may be lent to Metal.
use std::ops::{Deref, DerefMut};

#[derive(Default)]
pub(crate) struct ProjectionTile {
    bytes: Vec<u8>,
    #[cfg(all(feature = "metal", target_os = "macos"))]
    pages: Option<Pages>,
}

#[cfg(all(feature = "metal", target_os = "macos"))]
struct Pages {
    mapping: std::ptr::NonNull<[u8]>,
    page_size: usize,
}

// SAFETY: Pages owns its mapping and exposes mutation only through &mut self.
#[cfg(all(feature = "metal", target_os = "macos"))]
unsafe impl Send for Pages {}

// SAFETY: shared borrows only expose immutable bytes. A mutable refill needs an
// exclusive borrow, and every command using the contents completes before visit returns.
#[cfg(all(feature = "metal", target_os = "macos"))]
unsafe impl Sync for Pages {}

#[cfg(all(feature = "metal", target_os = "macos"))]
impl Drop for Pages {
    fn drop(&mut self) {
        crate::fused::metal::forget_mapping(self.mapping.as_ptr().cast());
        // SAFETY: this is the complete original mapping. Device borrowers are synchronous.
        unsafe { libc::munmap(self.mapping.as_ptr().cast(), self.mapping.len()) };
    }
}

impl ProjectionTile {
    pub(super) fn new(len: usize) -> Result<Self, String> {
        let mut tile = Self::default();
        #[cfg(all(feature = "metal", target_os = "macos"))]
        if len > 0 && crate::fused::metal::metal_shared_weight_staging() {
            // SAFETY: query the OS page size; only map whole pages within the existing quote.
            let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
            if page > 0 && len.is_multiple_of(page as usize) {
                // SAFETY: fresh, private anonymous zero-filled storage with no file backing.
                let p = unsafe {
                    libc::mmap(
                        std::ptr::null_mut(),
                        len,
                        libc::PROT_READ | libc::PROT_WRITE,
                        libc::MAP_PRIVATE | libc::MAP_ANON,
                        -1,
                        0,
                    )
                };
                if p != libc::MAP_FAILED {
                    let ptr = std::ptr::NonNull::new(p.cast::<u8>()).expect("non-null anonymous mapping");
                    tile.pages = Some(Pages { mapping: std::ptr::NonNull::slice_from_raw_parts(ptr, len), page_size: page as usize });
                    return Ok(tile);
                }
            }
        }
        tile.bytes.try_reserve_exact(len).map_err(|_| "cannot allocate projection tile")?;
        tile.bytes.resize(len, 0);
        Ok(tile)
    }

    /// Keep successive weight chunks aligned to both VM pages and complete rows.
    pub(crate) fn chunk_bytes(&self, width: usize, rows: usize) -> usize {
        #[cfg(all(feature = "metal", target_os = "macos"))]
        if let Some(pages) = &self.pages {
            let page = pages.page_size;
            let quantum = page >> page.trailing_zeros().min(width.trailing_zeros());
            if rows >= quantum {
                return (rows - rows % quantum) * width;
            }
        }
        rows * width
    }

    pub(crate) fn visit<T>(&self, range: std::ops::Range<usize>, visitor: impl FnOnce(&[u8]) -> T) -> T {
        let chunk = &self[range];
        #[cfg(all(feature = "metal", target_os = "macos"))]
        if let Some(p) = &self.pages {
            // SAFETY: the entire tile stays immutable through completion, including padding after chunk.
            return unsafe { crate::fused::metal::with_mapped_weights(self, p.page_size, || visitor(chunk)) };
        }
        visitor(chunk)
    }
}

impl Deref for ProjectionTile {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        #[cfg(all(feature = "metal", target_os = "macos"))]
        if let Some(p) = &self.pages {
            // SAFETY: the mapping is live for the borrow.
            return unsafe { p.mapping.as_ref() };
        }
        &self.bytes
    }
}

impl DerefMut for ProjectionTile {
    fn deref_mut(&mut self) -> &mut [u8] {
        #[cfg(all(feature = "metal", target_os = "macos"))]
        if let Some(p) = &mut self.pages {
            // SAFETY: the exclusive borrow prevents any concurrent visitor.
            return unsafe { p.mapping.as_mut() };
        }
        &mut self.bytes
    }
}

#[cfg(all(test, feature = "metal", target_os = "macos"))]
#[test]
fn shared_projection_pages_follow_the_borrow_and_heap_cap() {
    use crate::fused::metal::{gemv, metal_available, metal_buffer_stats, set_metal_backend, set_metal_buffer_budget};
    const CHILD: &str = "MISAKA_TEST_METAL_SHARED_WEIGHT_PAGES";
    if std::env::var_os(CHILD).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "node::projection_store::tile::shared_projection_pages_follow_the_borrow_and_heap_cap"])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    if !metal_available() {
        return;
    }
    set_metal_backend(true).unwrap();
    crate::fused::metal::set_metal_shared_weight_staging(true);
    let budget = 128 << 10;
    set_metal_buffer_budget(budget).unwrap();
    let mut tile = ProjectionTile::new(512 << 10).unwrap();
    const K: usize = 4096;
    const ROWS: usize = 65;
    let x = vec![3; K];
    let initial = metal_buffer_stats();
    tile.visit(0..K * ROWS, |buf| {
        // SAFETY: i8 and u8 have identical layout.
        let weights = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<i8>(), buf.len()) };
        let err = gemv(weights, &x, &mut vec![0; ROWS], &|| {
            if metal_buffer_stats().gemv_aliased_weight_bytes > initial.gemv_aliased_weight_bytes {
                return Err(misaka_palw_tir::TirError::new(misaka_palw_tir::TirErrorKind::Operand, "cancel after shared command"));
            }
            Ok(())
        })
        .unwrap_err();
        assert_eq!(err.msg, "cancel after shared command");
    });
    assert_eq!(metal_buffer_stats().retained_gemv_heap_bytes, 0);
    for (offset, value) in [(0, 2u8), (1, 5), (0, 11)] {
        tile.fill(value);
        let before = metal_buffer_stats();
        tile.visit(0..offset + K * ROWS, |buf| {
            let buf = &buf[offset..];
            // SAFETY: i8 and u8 have identical layout, with all bit patterns valid.
            let weights = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<i8>(), buf.len()) };
            let mut out = vec![0; ROWS];
            assert!(gemv(weights, &x, &mut out, &|| Ok(())).unwrap());
            assert!(out.iter().all(|&y| y == 3 * i64::from(value) * K as i64));
        });
        let after = metal_buffer_stats();
        assert_eq!(after.gemv_aliased_weight_bytes > before.gemv_aliased_weight_bytes, offset == 0);
        if offset == 0 {
            assert_eq!(after.gemv_aliased_weight_bytes - before.gemv_aliased_weight_bytes, (K * ROWS) as u64);
        }
        assert!(after.peak_allocated_bytes <= after.peak_reserved_bytes && after.peak_reserved_bytes <= budget);
        assert_eq!(after.retained_gemv_heap_bytes, 0);
    }
    // Rebind different logical subranges of one VM extent across fenced steps.
    let mut pages = ProjectionTile::new(64 << 10).unwrap();
    let run = |pages: &ProjectionTile, start, value: i64| {
        pages.visit(start..start + 8 * K, |buf| {
            // SAFETY: i8 and u8 have identical layout.
            let weights = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<i8>(), buf.len()) };
            let mut out = [0; 8];
            assert!(gemv(weights, &x, &mut out, &|| Ok(())).unwrap());
            assert_eq!(out, [3 * value * K as i64; 8]);
        });
    };
    let width = 12_288;
    let chunk = pages.chunk_bytes(width, (4 << 20) / width);
    assert!(chunk <= 4 << 20 && chunk.is_multiple_of(width));
    assert!(chunk.is_multiple_of(pages.pages.as_ref().unwrap().page_size));
    let hits = metal_buffer_stats().weight_registration_hits;
    let mut marker = 0;
    {
        let _job = crate::fused::metal::RegistrationJob::enter(&mut marker);
        pages[..8 * K].fill(1);
        pages[8 * K..].fill(5);
        run(&pages, 0, 1);
        assert_eq!(metal_buffer_stats().retained_weight_registration_bytes, 64 << 10);
        run(&pages, 8 * K, 5);
        pages.fill(7);
        run(&pages, 0, 7);
        assert_eq!(metal_buffer_stats().weight_registration_hits - hits, 2);
        let mut other = ProjectionTile::new(32 << 10).unwrap();
        other.fill(9);
        run(&other, 0, 9);
        assert_eq!(metal_buffer_stats().retained_weight_registration_bytes, 96 << 10);
        run(&pages, 0, 7);
        run(&other, 0, 9);
        assert_eq!(metal_buffer_stats().weight_registration_hits - hits, 4);
        let mut replacement = ProjectionTile::new(64 << 10).unwrap();
        replacement.fill(11);
        run(&replacement, 0, 11);
        assert_eq!(metal_buffer_stats().retained_weight_registration_bytes, 64 << 10);
        drop(other); // previously evicted; releasing it leaves the replacement intact
        assert_eq!(metal_buffer_stats().retained_weight_registration_bytes, 64 << 10);
        run(&replacement, 0, 11);
        assert_eq!(metal_buffer_stats().weight_registration_hits - hits, 5);
    }
    assert_eq!(metal_buffer_stats().retained_weight_registration_bytes, 0);
    {
        let _job = crate::fused::metal::RegistrationJob::enter(&mut marker);
        run(&pages, 0, 7);
        set_metal_buffer_budget(96 << 10).unwrap();
        assert_eq!(metal_buffer_stats().retained_weight_registration_bytes, 0);
        run(&pages, 0, 7);
        assert_eq!(metal_buffer_stats().retained_weight_registration_bytes, 64 << 10);
        drop(pages);
        assert_eq!(metal_buffer_stats().retained_weight_registration_bytes, 0);
    }

    // Reconfigure between two fenced commands that share the same host mapping.
    tile.visit(0..K * ROWS, |buf| {
        // SAFETY: i8 and u8 have identical layout.
        let weights = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<i8>(), buf.len()) };
        let reduced = std::cell::Cell::new(false);
        assert!(
            !gemv(weights, &x, &mut vec![0; ROWS], &|| {
                if !reduced.get() && metal_buffer_stats().retained_gemv_heap_bytes != 0 {
                    set_metal_buffer_budget(1).unwrap();
                    reduced.set(true);
                }
                Ok(())
            })
            .unwrap()
        );
        assert!(reduced.get());
        assert_eq!(metal_buffer_stats().retained_gemv_heap_bytes, 0);
    });
}
