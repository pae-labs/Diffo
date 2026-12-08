//! SysV edge-map attachment for a single-threaded instrumented target.

use std::mem::MaybeUninit;

use libafl_targets::{EDGES_MAP, EDGES_MAP_ALLOCATED_SIZE, EDGES_MAP_PTR};

const MAP_SIZE: usize = 64 * 1024;
const _: () = assert!(EDGES_MAP_ALLOCATED_SIZE == MAP_SIZE);
static mut SHARED_MAP: *mut u8 = std::ptr::null_mut();

/// Attach once after sanitizer constructors and before any instrumented requests.
/// The parent owns the segment; the kernel detaches it at process exit.
///
/// # Safety
/// No coverage callbacks or other attachment calls may run concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn diffo_coverage_attach(shmid: u32, map_size: u32) -> u8 {
    if map_size as usize != MAP_SIZE {
        return 0;
    }
    let Ok(shmid) = libc::c_int::try_from(shmid) else {
        return 0;
    };
    let mut stat = MaybeUninit::<libc::shmid_ds>::uninit();
    // SAFETY: shmctl initializes stat on success; shmat takes a kernel-selected address.
    unsafe {
        if libc::shmctl(shmid, libc::IPC_STAT, stat.as_mut_ptr()) != 0
            || stat.assume_init().shm_segsz != MAP_SIZE
        {
            return 0;
        }
        let map = libc::shmat(shmid, std::ptr::null(), 0);
        if map.addr() == usize::MAX {
            return 0;
        }
        SHARED_MAP = map.cast();
    }
    1
}

/// Enable shared-map writes during a request; otherwise use LibAFL's private map.
///
/// # Safety
/// A shared map must already be attached. No coverage callbacks or attachment
/// calls may run concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn diffo_coverage_window(enabled: u8) {
    unsafe {
        EDGES_MAP_PTR = if enabled != 0 {
            SHARED_MAP
        } else {
            (&raw mut EDGES_MAP).cast()
        };
    }
}
