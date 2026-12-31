//! Bar-close emulator (at-ops clock): moves only the wall clock forward, by EMU_AHEAD_S seconds (LD_PRELOAD). The monotonic clock and sleeps stay as they are — Rust sleeps and waits by the monotonic clock.
//! The emu stage of the Dockerfile builds it directly with rustc (it is no crate). It is not in the operating images.
use std::ffi::{c_char, c_int, c_long, c_void};
use std::sync::atomic::{AtomicI64, Ordering::Relaxed};

#[repr(C)]
pub struct Pair { s: i64, n: i64 }
extern "C" {
    fn syscall(n: c_long, ...) -> c_long;
    fn getenv(k: *const c_char) -> *const c_char;
    fn atol(s: *const c_char) -> c_long;
}
const GETTIME: c_long = if cfg!(target_arch = "x86_64") { 228 } else { 113 };
static AHEAD: AtomicI64 = AtomicI64::new(i64::MIN);

fn ahead() -> i64 {
    let v = AHEAD.load(Relaxed);
    if v != i64::MIN { return v }
    let v = unsafe { let p = getenv(c"EMU_AHEAD_S".as_ptr()); if p.is_null() { 0 } else { atol(p) as i64 } };
    AHEAD.store(v, Relaxed);
    v
}
#[no_mangle]
pub unsafe extern "C" fn clock_gettime(c: c_int, t: *mut Pair) -> c_int {
    let r = syscall(GETTIME, c as c_long, t) as c_int;
    if r == 0 && (c == 0 || c == 5) { (*t).s += ahead() }      // 0 = REALTIME, 5 = REALTIME_COARSE
    r
}
#[no_mangle]
pub unsafe extern "C" fn gettimeofday(v: *mut Pair, _zone: *mut c_void) -> c_int {
    let r = clock_gettime(0, v);
    if r == 0 { (*v).n /= 1000 }
    r
}
#[no_mangle]
pub unsafe extern "C" fn time(p: *mut i64) -> i64 {
    let mut t = Pair { s: 0, n: 0 };
    if clock_gettime(0, &mut t) != 0 { return -1 }
    if !p.is_null() { *p = t.s }
    t.s
}
