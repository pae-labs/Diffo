//! Owns the Lean worker and its Linux SysV coverage map for one fuzz campaign.

use std::io;
use std::time::Duration;

use diffo_core::process::Worker;
use libafl_bolts::ownedref::OwnedMutSlice;
use libafl_bolts::shmem::{ShMem, ShMemId, ShMemProvider, UnixShMem, UnixShMemProvider};
use serde::Deserialize;
use serde_json::json;

use crate::FuzzError;

const MAP_SIZE: usize = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CoverageInfo {
    guard_count: usize,
    map_size: usize,
}

fn validate_info(info: CoverageInfo) -> io::Result<()> {
    if info.map_size != MAP_SIZE {
        return Err(io::Error::other(format!(
            "Lean coverage map size is {}, expected {MAP_SIZE}",
            info.map_size
        )));
    }
    if !(1..MAP_SIZE).contains(&info.guard_count) {
        return Err(io::Error::other(format!(
            "Lean coverage guard count {} must be between 1 and {}",
            info.guard_count,
            MAP_SIZE - 1
        )));
    }
    Ok(())
}

fn allocate_map() -> io::Result<UnixShMem> {
    let mut provider = UnixShMemProvider::new().map_err(io::Error::other)?;
    // LibAFL's new_shmem loses the segment ID when its shmat fails. Keep
    // the ID here so we can remove the segment even when attaching fails.
    // SAFETY: IPC_PRIVATE creates a fresh segment accessible only to its owner.
    let id = unsafe {
        libc::shmget(
            libc::IPC_PRIVATE,
            MAP_SIZE,
            libc::IPC_CREAT | libc::IPC_EXCL | libc::SHM_R | libc::SHM_W,
        )
    };
    if id < 0 {
        return Err(io::Error::last_os_error());
    }
    let map = provider.shmem_from_id_and_size(ShMemId::from_int(id), MAP_SIZE);
    // Linux allows replacement workers to attach while the parent is still
    // mapped. If attachment failed, removal frees the segment immediately.
    // SAFETY: This ID belongs to our segment; IPC_RMID takes no buffer.
    if unsafe { libc::shmctl(id, libc::IPC_RMID, std::ptr::null_mut()) } != 0 {
        return Err(io::Error::other(format!(
            "cannot mark Lean coverage segment for removal: {}",
            io::Error::last_os_error()
        )));
    }
    map.map_err(io::Error::other)
}

/// An instrumented Lean worker and the one map all its processes attach to.
pub struct LeanCoverageSession {
    // Field drop order stops the worker before unmapping the segment.
    worker: Worker,
    map: UnixShMem,
}

impl LeanCoverageSession {
    /// Allocates the map and confirms coverage before a campaign can begin.
    /// Each replacement process must pass the same check before its first request.
    pub fn start(mut worker: Worker, timeout: Duration) -> Result<Self, FuzzError> {
        let startup_error = |source| FuzzError::Spawn {
            role: "lean".into(),
            source,
        };
        let map = allocate_map().map_err(startup_error)?;
        worker.stop();
        let worker = worker
            .with_env("DIFFO_LEAN_COVERAGE_SHMID", map.id().as_str())
            .with_env("DIFFO_LEAN_COVERAGE_MAP_SIZE", MAP_SIZE.to_string())
            // The ordinary adapter decodes `value` before rejecting unknown ops.
            .with_startup_check(
                &json!({"op": "coverage_info", "value": {"none": null}}),
                validate_info,
            );
        let mut session = Self { worker, map };
        session.worker.start(timeout).map_err(startup_error)?;
        Ok(session)
    }

    /// Borrows the worker and a raw map handle for the feedback observer.
    ///
    /// # Safety
    /// Access the map only between synchronous worker requests. Do not hold a
    /// slice or reference into the map while the subprocess can write it.
    /// Keep the worker in the session so it stops before the map is released.
    pub(crate) unsafe fn parts(&mut self) -> (&mut Worker, OwnedMutSlice<'_, u8>) {
        // SAFETY: The session owns the MAP_SIZE-byte mapping for the duration
        // of the borrow; the caller ensures the parent and child access it in turns.
        let map = unsafe { OwnedMutSlice::from_raw_parts_mut(self.map.as_mut_ptr(), MAP_SIZE) };
        (&mut self.worker, map)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    const TIMEOUT: Duration = Duration::from_secs(5);
    const SHIM: &str = r#"
while IFS= read -r request; do
    case "$request" in
        *'"coverage_info"'*) printf '%s\n' "$1" ;;
        *'"identity"'*) printf '{"pid":%s,"shmid":%s,"size":%s}\n' \
            "$$" "$DIFFO_LEAN_COVERAGE_SHMID" "$DIFFO_LEAN_COVERAGE_MAP_SIZE" ;;
    esac
done
"#;

    fn shim(info: &str) -> Worker {
        Worker::new(["sh", "-c", SHIM, "sh", info], "/")
    }

    #[test]
    fn session_keeps_one_map_across_worker_restarts() {
        let info = json!({"guard_count": MAP_SIZE - 1, "map_size": MAP_SIZE});
        let mut session = LeanCoverageSession::start(shim(&info.to_string()), TIMEOUT).unwrap();
        let expected_id = i32::from(session.map.id());
        let mut stat = std::mem::MaybeUninit::<libc::shmid_ds>::uninit();
        // SAFETY: IPC_STAT writes to the supplied shmid_ds on success.
        assert_eq!(
            unsafe { libc::shmctl(expected_id, libc::IPC_STAT, stat.as_mut_ptr()) },
            0
        );
        // SAFETY: The preceding IPC_STAT succeeded and initialized stat.
        let mode = unsafe { stat.assume_init() }.shm_perm.mode;
        assert_ne!(
            mode & 0o1000,
            0,
            "the live segment must have Linux's SHM_DEST flag"
        );
        // SAFETY: No map accesses overlap any request, and the worker stays put.
        let (worker, mut map) = unsafe { session.parts() };
        assert_eq!(map.len(), MAP_SIZE);
        let query = json!({"op": "identity"});
        let first: serde_json::Value = worker.request(&query, TIMEOUT).unwrap();
        assert_eq!(first["shmid"], expected_id);
        assert_eq!(first["size"], MAP_SIZE);
        map[17] = 1;
        worker.stop();
        let second: serde_json::Value = worker.request(&query, TIMEOUT).unwrap();
        assert_ne!(second["pid"], first["pid"]);
        assert_eq!(second["shmid"], expected_id);
        assert_eq!(second["size"], MAP_SIZE);
        assert_eq!(map[17], 1, "the session does not clear or replace the map");
    }

    #[test]
    fn session_rejects_invalid_coverage_metadata_at_startup() {
        for (guard_count, map_size, reason) in [
            (1, MAP_SIZE - 1, "map size"),
            (0, MAP_SIZE, "guard count"),
            (MAP_SIZE, MAP_SIZE, "guard count"),
            (MAP_SIZE + 1, MAP_SIZE, "guard count"),
        ] {
            let info = json!({"guard_count": guard_count, "map_size": map_size});
            let result = LeanCoverageSession::start(shim(&info.to_string()), TIMEOUT);
            assert!(matches!(result, Err(FuzzError::Spawn { source, .. })
                if source.to_string().contains(reason)));
        }
    }

    fn pinned_worker(path: &str) -> Worker {
        let target = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../targets/pyform-range");
        Worker::new([path], target)
    }

    #[test]
    #[ignore = "requires the pinned Lean adapter build"]
    fn coverage_startup_rejects_the_pinned_ordinary_adapter() {
        let worker = pinned_worker("lean/.lake/build/bin/diffo-adapter");
        let result = LeanCoverageSession::start(worker, TIMEOUT);
        assert!(matches!(result, Err(FuzzError::Spawn { source, .. })
            if source.to_string().contains("unknown operation: coverage_info")));
    }

    #[test]
    #[ignore = "requires the pinned instrumented Lean adapter build"]
    fn pinned_instrumented_adapter_reattaches_to_the_session_map() {
        let worker = pinned_worker("lean/.lake/build/bin/diffo-adapter-coverage");
        let mut session = LeanCoverageSession::start(worker, TIMEOUT).unwrap();
        // SAFETY: The synchronous request returns before the parent reads the map.
        let (worker, mut map) = unsafe { session.parts() };
        assert!(!map.contains(&1), "startup must not set any bits");
        let run = json!({
            "op": "run", "theorem": "PyLean.RangeSlice.rangeSliceSeq_proven",
            "value": {"record": {
                "a": {"int": "0"}, "b": {"int": "8"}, "s": {"int": "1"},
                "u": {"none": null}, "v": {"none": null}, "t": {"int": "2"}
            }}
        });
        let reply: serde_json::Value = worker.request(&run, TIMEOUT).unwrap();
        assert!(reply.get("ok").is_some());
        assert!(map.contains(&1), "the model did not hit any edges");
        let first_map = map.to_vec();
        worker.stop();
        map.fill(0);
        let replay: serde_json::Value = worker.request(&run, TIMEOUT).unwrap();
        assert_eq!(replay, reply);
        assert_eq!(
            &*map,
            first_map.as_slice(),
            "fresh worker did not replay the same edges"
        );
    }
}
