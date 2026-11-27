//! Keep a fenced device slot live across weight reads of one immutable activation.
use std::cell::Cell;
thread_local! {
    static JOB: Cell<usize> = const { Cell::new(0) };
    static MAPPED: Cell<Option<(usize, usize, usize)>> = const { Cell::new(None) };
    static CURRENT: Cell<Option<(usize, *const i16, usize)>> = const { Cell::new(None) };
}

pub(super) fn registration_job() -> usize { JOB.get() }

#[cfg(feature = "node")]
pub(crate) struct RegistrationJob<'a> {
    marker: &'a mut u8,
    previous: usize,
    thread_bound: std::marker::PhantomData<std::rc::Rc<()>>,
}
#[cfg(feature = "node")]
impl<'a> RegistrationJob<'a> {
    pub(crate) fn enter(marker: &'a mut u8) -> Self {
        let previous = JOB.replace(std::ptr::from_ref(&*marker) as usize);
        Self { marker, previous, thread_bound: std::marker::PhantomData }
    }
}
#[cfg(feature = "node")]
impl Drop for RegistrationJob<'_> {
    fn drop(&mut self) {
        // SAFETY: the bridge uses the unique job address only for equality.
        unsafe { super::ffi::tir_metal_finish_registration(std::ptr::from_ref(&*self.marker) as usize, std::ptr::null()) };
        JOB.set(self.previous);
    }
}
#[cfg(feature = "node")]
pub(crate) fn forget_mapping(base: *const u8) {
    // SAFETY: this only revokes a registration under the command lock.
    unsafe { super::ffi::tir_metal_finish_registration(0, base) };
}

/// # Safety
/// The slice must lie within one live, dedicated VM mapping. The caller must
/// prevent writes during a command and revoke the mapping before unmapping.
#[cfg(feature = "node")]
pub(crate) unsafe fn with_mapped_weights<T>(weights: &[u8], page: usize, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<(usize, usize, usize)>);
    impl Drop for Restore {
        fn drop(&mut self) { MAPPED.set(self.0); }
    }
    let start = weights.as_ptr() as usize;
    let _restore = Restore(MAPPED.replace(Some((start, start + weights.len(), page))));
    run()
}

pub(super) fn mapped_pages(weights: &[i8]) -> Option<(usize, usize, usize)> {
    let ptr = weights.as_ptr() as usize;
    MAPPED.get().and_then(|(first, end, page)| (first <= ptr && ptr + weights.len() <= end).then_some((page, first, end)))
}

pub(super) struct Slot<'a>(&'a mut u8);
impl<'a> Slot<'a> {
    pub(super) fn new(marker: &'a mut u8) -> Self {
        Self(marker)
    }
    pub(super) fn owner(&self) -> usize {
        std::ptr::from_ref(&*self.0) as usize
    }
}
impl Drop for Slot<'_> {
    fn drop(&mut self) {
        // SAFETY: synchronized release; the bridge never dereferences owner.
        unsafe { super::ffi::tir_metal_finish_gemv(self.owner()) };
    }
}

pub(super) fn owner(x: &[i16]) -> Option<usize> {
    CURRENT.get().filter(|&(_, ptr, len)| ptr == x.as_ptr() && len == x.len()).map(|(owner, _, _)| owner)
}

pub(crate) fn with_streamed_activation<T>(x: &[i16], run: impl FnOnce() -> T) -> T {
    // A reentrant projection temporarily replaces the active borrow. Restore
    // its predecessor even if the visitor unwinds.
    struct Restore(Option<(usize, *const i16, usize)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CURRENT.set(self.0);
        }
    }
    let mut marker = 0;
    let slot = Slot::new(&mut marker);
    let _restore = Restore(CURRENT.replace(Some((slot.owner(), x.as_ptr(), x.len()))));
    run()
}

#[cfg(test)]
#[test]
fn streamed_activation_releases_after_error_and_restores_nested_scope() {
    use super::*;
    // The budget and command counters are process-wide.
    const CHILD: &str = "MISAKA_TEST_STREAMED_ACTIVATION";
    if std::env::var_os(CHILD).is_none() {
        let result = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "fused::metal::activation::streamed_activation_releases_after_error_and_restores_nested_scope"])
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(result.success());
        return;
    }
    if !metal_available() {
        return;
    }
    set_metal_backend(true).unwrap();
    set_metal_buffer_budget(1 << 20).unwrap();
    assert!(projection_available().unwrap());
    const K: usize = 257;
    const ROWS: usize = 130;
    let mut x = vec![2i16; K];
    let y = vec![-1i16; K];
    let w = vec![3i8; ROWS * K];
    let project = |v: &[i16]| {
        let mut result = [0; ROWS];
        assert!(gemv(&w, v, &mut result, &|| Ok(())).unwrap());
        assert_eq!(result, [3 * K as i64 * i64::from(v[0]); ROWS]);
    };
    let before = metal_buffer_stats();
    let interrupted = with_streamed_activation(&x, || {
        project(&x);
        project(&x);
        let after = metal_buffer_stats();
        assert_eq!(after.heap_allocations - before.heap_allocations, 1);
        assert_eq!(after.gemv_buffer_reuses - before.gemv_buffer_reuses, 1);
        assert_eq!(after.gemv_weight_copy_bytes - before.gemv_weight_copy_bytes, 2 * w.len() as u64);
        assert_eq!(after.gemv_activation_copy_bytes - before.gemv_activation_copy_bytes, 2 * K as u64);
        assert_eq!(after.host_to_shared_copy_bytes - before.host_to_shared_copy_bytes, (2 * w.len() + 2 * K) as u64);
        with_streamed_activation(&y, || project(&y));
        assert_eq!(metal_buffer_stats().retained_gemv_heap_bytes, 0);
        project(&x);
        assert!(metal_buffer_stats().retained_gemv_heap_bytes > 0);
        Err::<(), _>("cancelled")
    });
    assert_eq!(interrupted, Err("cancelled"));
    assert_eq!(metal_buffer_stats().retained_gemv_heap_bytes, 0);
    x.fill(5);
    with_streamed_activation(&x, || project(&x));
}
