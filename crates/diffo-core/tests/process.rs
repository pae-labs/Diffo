//! A worker is a long-running process that answers one line with one line.
//! The fake worker below misbehaves in a named way when a request asks it to.

use std::path::Path;
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};
use std::time::{Duration, Instant};

use diffo_core::process::{Exit, Failure, Incident, Worker};
use serde::Deserialize;
use serde_json::json;

const FAKE: &str = r#"
checked=0
first=1
while IFS= read -r line; do
  if [ "$first" = 1 ]; then first=0; if [ "${DIFFO_PROCESS_TEST_SLOW_START:-0}" = 1 ]; then sleep 0.6; fi; fi
  case "$line" in
    *'"startup"'*)  checked=$((checked + 1))
                    printf '{"pid":%s,"token":"%s"}\n' "$$" "${DIFFO_PROCESS_TEST_TOKEN:-unset}" ;;
    *'"checked"'*)  printf '{"pid":%s,"checks":%s}\n' "$$" "$checked" ;;
    *'"crash"'*)    kill -SEGV $$ ;;
    *'"exit"'*)     exit 3 ;;
    *'"once"'*)     printf '{"pid":%s}\n' "$$"; exit 0 ;;
    *'"hang"'*)     exec sleep 1000 ;;
    *'"partial"'*)  printf '{"pid":%s' "$$"; exec sleep 1000 ;;
    *'"garbage"'*)  echo 'not json' ;;
    *'"empty"'*)    echo ;;
    *'"two"'*)      printf '{"pid":%s}\n{"pid":%s}\n' "$$" "$$" ;;
    *'"late"'*)     printf '{"pid":%s}\n' "$$"; sleep 0.2; printf '{"pid":%s}\n' "$$" ;;
    *'"big"'*)      head -c 9000000 /dev/zero | tr '\0' 'a'; echo ;;
    *'"protocol"'*) echo '{"protocol_error":"unknown op"}' ;;
    *'"deaf"'*)     printf '{"pid":%s}\n' "$$"; exec sleep 1000 ;;
    *'"cwd"'*)      printf '{"cwd":"%s"}\n' "$PWD" ;;
    *)              printf '{"pid":%s,"got":%s}\n' "$$" "$line" ;;
  esac
done
"#;

const PATIENT: Duration = Duration::from_secs(10);
const SHORT: Duration = Duration::from_millis(200);

#[derive(Debug, Deserialize)]
struct Reply {
    pid: u32,
    got: Option<serde_json::Value>,
}

fn fake() -> Worker {
    Worker::new(["sh", "-c", FAKE], "/")
}

fn ask(worker: &mut Worker, what: &str) -> Result<Reply, Failure> {
    worker.request(&json!({ "do": what }), PATIENT)
}

/// The incident a request ends in. Panics on an answer or a configuration error.
fn incident(worker: &mut Worker, what: &str, timeout: Duration) -> Incident {
    match worker.request::<_, Reply>(&json!({ "do": what }), timeout) {
        Err(Failure::Incident(incident)) => incident,
        other => panic!("expected an incident from {what:?}, got {other:?}"),
    }
}

fn pid(worker: &mut Worker) -> u32 {
    ask(worker, "answer").expect("a healthy worker answers").pid
}

fn is_alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// After an incident the old process is gone and the next request gets a fresh one.
fn assert_replaced(worker: &mut Worker, old: u32) {
    assert!(!is_alive(old), "the old process is still running");
    assert_ne!(pid(worker), old);
}

#[test]
fn answers_requests_in_turn_from_one_process() {
    let mut worker = fake();
    let request = json!({"do": "answer", "text": "héllo ✓ \\ \" 𝄞", "n": "-9223372036854775809"});
    let first: Reply = worker.request(&request, PATIENT).unwrap();
    let second: Reply = worker.request(&request, PATIENT).unwrap();
    assert_eq!(first.got, Some(request.clone()));
    assert_eq!(second.got, Some(request));
    assert_eq!(
        first.pid, second.pid,
        "a worker is started once, not per request"
    );
}

#[test]
fn runs_in_the_given_directory_and_finds_a_relative_program_there() {
    #[derive(Debug, Deserialize)]
    struct Cwd {
        cwd: String,
    }
    let mut worker = Worker::new(["./sh", "-c", FAKE], "/bin");
    let reply: Cwd = worker.request(&json!({"do": "cwd"}), PATIENT).unwrap();
    // `/bin` is a link on some systems, and the shell reports where it leads.
    assert_eq!(
        Path::new(&reply.cwd),
        std::fs::canonicalize("/bin").unwrap()
    );
}

#[test]
fn a_relative_directory_still_finds_its_program() {
    #[derive(Debug, Deserialize)]
    struct Cwd {
        cwd: String,
    }
    // Cargo runs this test in the package directory, so the path is relative
    // to it. `diffo run targets/pyform-range` names a target the same way.
    let dir = Path::new("tests/fixtures/target");
    let mut worker = Worker::new(["bin/worker"], dir);
    let reply: Cwd = worker.request(&json!({}), PATIENT).unwrap();
    assert_eq!(Path::new(&reply.cwd), std::fs::canonicalize(dir).unwrap());
}

#[test]
fn a_program_that_cannot_start_is_a_configuration_error_not_an_incident() {
    let mut worker = Worker::new(["./no-such-diffo-worker"], "/");
    match ask(&mut worker, "answer") {
        Err(Failure::Spawn(error)) => assert_eq!(error.kind(), std::io::ErrorKind::NotFound),
        other => panic!("expected a spawn failure, got {other:?}"),
    }
}

#[test]
fn child_environment_and_one_startup_check_are_reused_after_a_crash() {
    let parent_token = std::env::var_os("DIFFO_PROCESS_TEST_TOKEN");
    let mut worker = fake()
        .with_env("DIFFO_PROCESS_TEST_TOKEN", "configured-child")
        .with_startup_check(&json!({"do": "startup"}), |reply: serde_json::Value| {
            if reply["token"] != "configured-child" {
                return Err(std::io::Error::other("missing configured child environment"));
            }
            Ok(())
        });
    worker.start(PATIENT).unwrap();
    worker.start(PATIENT).unwrap(); // An already running worker is not checked again.
    let query = json!({"do": "checked"});
    let first: serde_json::Value = worker.request(&query, PATIENT).unwrap();
    let old = first["pid"].as_u64().unwrap() as u32;
    assert_eq!(first["checks"], 1);
    assert_eq!(
        incident(&mut worker, "crash", PATIENT),
        Incident::Exited(Exit::Signal(11))
    );
    assert!(!is_alive(old));
    let new: serde_json::Value = worker
        .request_refusing(&query, PATIENT, |_| true)
        .unwrap()
        .unwrap();
    assert_ne!(new["pid"], old);
    assert_eq!(new["checks"], 1);

    let sibling: serde_json::Value = fake()
        .request(&json!({"do": "startup"}), PATIENT)
        .unwrap();
    assert_eq!(
        sibling["token"],
        parent_token
            .as_deref()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("unset")
    );
    assert_eq!(std::env::var_os("DIFFO_PROCESS_TEST_TOKEN"), parent_token);
}

#[test]
fn a_rejected_restart_check_is_fatal_and_kills_the_new_process() {
    let rejected_pid = Arc::new(AtomicU32::new(0));
    let checked = rejected_pid.clone();
    let mut worker = fake().with_startup_check(
        &json!({"do": "startup"}),
        move |reply: Reply| {
            if checked.swap(reply.pid, Ordering::Relaxed) == 0 {
                Ok(())
            } else {
                Err(std::io::Error::other("wrong startup configuration"))
            }
        },
    );
    let old = pid(&mut worker);
    assert_eq!(
        incident(&mut worker, "exit", PATIENT),
        Incident::Exited(Exit::Code(3))
    );
    match ask(&mut worker, "answer") {
        Err(Failure::Spawn(error)) => assert_eq!(error.to_string(), "wrong startup configuration"),
        other => panic!("expected a fatal startup failure, got {other:?}"),
    }
    let rejected = rejected_pid.load(Ordering::Relaxed);
    assert_ne!(rejected, old);
    assert!(!is_alive(rejected));
}

#[test]
fn a_panicking_startup_validator_never_publishes_the_candidate() {
    let candidate_pid = Arc::new(AtomicU32::new(0));
    let checked = candidate_pid.clone();
    let mut worker = fake().with_startup_check(
        &json!({"do": "startup"}),
        move |reply: Reply| {
            assert_ne!(
                checked.swap(reply.pid, Ordering::Relaxed),
                0,
                "the first candidate panics during validation"
            );
            Ok(())
        },
    );
    let initial = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| worker.start(PATIENT)));
    assert!(initial.is_err());
    let rejected = candidate_pid.load(Ordering::Relaxed);
    assert_ne!(rejected, 0, "startup must have reached the validator");
    assert!(!is_alive(rejected), "the rejected child was not reaped");
    let replacement = pid(&mut worker);
    assert_ne!(replacement, rejected);
    assert_eq!(replacement, candidate_pid.load(Ordering::Relaxed));
}

#[test]
fn a_startup_protocol_refusal_is_not_an_expected_request_refusal() {
    let mut worker = fake().with_startup_check(&json!({"do": "protocol"}), |_: Reply| Ok(()));
    match worker.request_refusing::<_, Reply>(&json!({"do": "answer"}), PATIENT, |_| true) {
        Err(Failure::Spawn(error)) => assert!(error.to_string().contains("unknown op")),
        other => panic!("expected a fatal startup failure, got {other:?}"),
    }
}

#[test]
fn a_crash_names_its_signal() {
    let mut worker = fake();
    let old = pid(&mut worker);
    assert_eq!(
        incident(&mut worker, "crash", PATIENT),
        Incident::Exited(Exit::Signal(11))
    );
    assert_replaced(&mut worker, old);
}

#[test]
fn an_exit_names_its_code() {
    let mut worker = fake();
    let old = pid(&mut worker);
    assert_eq!(
        incident(&mut worker, "exit", PATIENT),
        Incident::Exited(Exit::Code(3))
    );
    assert_replaced(&mut worker, old);
}

#[test]
fn a_worker_that_left_after_its_last_answer_is_an_incident_for_the_next_request() {
    let mut worker = fake();
    let old = ask(&mut worker, "once").unwrap().pid;
    assert_eq!(
        incident(&mut worker, "answer", PATIENT),
        Incident::Exited(Exit::Code(0))
    );
    assert_replaced(&mut worker, old);
}

#[test]
fn a_hang_times_out_and_the_process_is_killed() {
    let mut worker = fake();
    let old = pid(&mut worker);
    let start = Instant::now();
    assert_eq!(incident(&mut worker, "hang", SHORT), Incident::ReadTimeout);
    assert!(
        start.elapsed() < SHORT + Duration::from_secs(2),
        "took {:?}",
        start.elapsed()
    );
    assert_replaced(&mut worker, old);
}

/// A fake that takes 0.6 s to come up: longer than [`SHORT`], far shorter than
/// the startup timeout a target's workers get.
fn slow_to_start() -> Worker {
    fake()
        .with_env("DIFFO_PROCESS_TEST_SLOW_START", "1")
        .with_startup_timeout(Duration::from_secs(5))
}

#[test]
fn a_startup_check_absorbs_a_slow_start_and_the_request_keeps_its_deadline() {
    let mut worker =
        slow_to_start().with_startup_check(&json!({"do": "startup"}), |_: Reply| Ok(()));
    let start = Instant::now();
    assert_eq!(incident(&mut worker, "hang", SHORT), Incident::ReadTimeout);
    assert!(
        start.elapsed() < Duration::from_millis(600) + SHORT + Duration::from_secs(2),
        "the request waited out the startup time too: {:?}",
        start.elapsed()
    );
}

#[test]
fn without_a_startup_check_the_first_request_waits_for_the_process() {
    let mut worker = slow_to_start();
    let first = pid(&mut worker);
    let start = Instant::now();
    assert_eq!(incident(&mut worker, "hang", SHORT), Incident::ReadTimeout);
    assert!(
        start.elapsed() < SHORT + Duration::from_secs(2),
        "later requests still have only their own deadline: {:?}",
        start.elapsed()
    );
    assert_replaced(&mut worker, first);
}

#[test]
fn a_replacement_gets_the_measured_start_and_not_the_whole_startup_timeout() {
    let mut worker = slow_to_start().with_startup_timeout(Duration::from_secs(60));
    pid(&mut worker);
    assert_eq!(incident(&mut worker, "hang", SHORT), Incident::ReadTimeout);
    // The next input hangs too, on a process that has just been started.
    let start = Instant::now();
    assert_eq!(incident(&mut worker, "hang", SHORT), Incident::ReadTimeout);
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "a hang after a restart waited out the startup timeout: {:?}",
        start.elapsed()
    );
    // A replacement that is merely as slow as the first still answers.
    pid(&mut worker);
}

#[test]
fn an_explicit_start_gets_the_startup_timeout() {
    let mut worker =
        slow_to_start().with_startup_check(&json!({"do": "startup"}), |_: Reply| Ok(()));
    worker.start(SHORT).unwrap();
}

#[test]
fn without_a_startup_timeout_starting_shares_the_request_deadline() {
    let mut worker = fake().with_env("DIFFO_PROCESS_TEST_SLOW_START", "1");
    assert_eq!(incident(&mut worker, "answer", SHORT), Incident::ReadTimeout);
    // The next request starts a fresh process, which is just as slow.
    assert_eq!(incident(&mut worker, "answer", SHORT), Incident::ReadTimeout);
}

#[test]
fn half_a_line_is_not_an_answer() {
    let mut worker = fake();
    let old = pid(&mut worker);
    assert_eq!(
        incident(&mut worker, "partial", SHORT),
        Incident::ReadTimeout
    );
    assert_replaced(&mut worker, old);
}

#[test]
fn garbage_is_an_incident_and_the_process_is_not_reused() {
    let mut worker = fake();
    let old = pid(&mut worker);
    // A line that is not JSON at all is its own level: the pilot's
    // json.loads raises ValueError.
    assert!(matches!(
        incident(&mut worker, "garbage", PATIENT),
        Incident::BadJson
    ));
    assert_replaced(&mut worker, old);
    let old = pid(&mut worker);
    assert!(matches!(
        incident(&mut worker, "empty", PATIENT),
        Incident::BadJson
    ));
    assert_replaced(&mut worker, old);
}

#[test]
fn two_lines_for_one_request_is_an_incident() {
    let mut worker = fake();
    let old = pid(&mut worker);
    assert_eq!(incident(&mut worker, "two", PATIENT), Incident::Unframed);
    assert_replaced(&mut worker, old);
}

#[test]
fn a_line_nobody_asked_for_is_not_taken_as_the_next_answer() {
    let mut worker = fake();
    let old = ask(&mut worker, "late").unwrap().pid;
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(
        incident(&mut worker, "answer", PATIENT),
        Incident::Unsolicited
    );
    assert_replaced(&mut worker, old);
}

#[test]
fn an_answer_past_the_size_limit_is_cut_off() {
    let mut worker = fake();
    let old = pid(&mut worker);
    assert_eq!(incident(&mut worker, "big", PATIENT), Incident::Oversized);
    assert_replaced(&mut worker, old);
}

#[test]
fn a_worker_s_own_protocol_error_is_reported_with_its_text() {
    let mut worker = fake();
    let old = pid(&mut worker);
    assert_eq!(
        incident(&mut worker, "protocol", PATIENT),
        Incident::ProtocolError("unknown op".to_string())
    );
    assert_replaced(&mut worker, old);
}

#[test]
fn a_worker_that_stops_reading_cannot_block_the_tool() {
    let mut worker = fake();
    let old = ask(&mut worker, "deaf").unwrap().pid;
    // Far more than a pipe holds, so the write cannot finish.
    let request = json!({"do": "answer", "padding": "x".repeat(4 << 20)});
    let start = Instant::now();
    match worker.request::<_, Reply>(&request, SHORT) {
        Err(Failure::Incident(Incident::WriteTimeout)) => {}
        other => panic!("expected a write timeout, got {other:?}"),
    }
    assert!(
        start.elapsed() < SHORT + Duration::from_secs(2),
        "took {:?}",
        start.elapsed()
    );
    assert_replaced(&mut worker, old);
}

#[test]
fn stopping_or_dropping_a_worker_kills_its_process() {
    let mut worker = fake();
    let first = pid(&mut worker);
    worker.stop();
    assert!(!is_alive(first));
    worker.stop();

    let second = pid(&mut worker);
    assert_ne!(second, first);
    drop(worker);
    assert!(!is_alive(second));
}
