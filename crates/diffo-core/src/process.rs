//! Worker processes: start one, send a line, read a line, give up on time.
//!
//! A generator, a driver, and a Lean adapter are each a long-running process
//! that reads one JSON object per line on standard input and writes one per
//! line on standard output. A worker that crashes, hangs, or answers anything
//! but one complete line has not answered. That is an [`Incident`]: a fact
//! about the process, never a result of the program under test. After an
//! incident the process is killed, and the next request starts a fresh one.
//!
//! Unix only, like the pilot it replaces.

use std::ffi::OsString;
use std::fmt;
use std::io::{self, Read, Write};
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde::de::DeserializeOwned;

/// The longest answer a worker may give, newline included.
pub const MAX_REPLY_BYTES: usize = 8 * 1024 * 1024;

/// How long a process that closed a pipe gets to finish exiting before we
/// stop waiting to learn how it died.
const EXIT_GRACE: Duration = Duration::from_millis(200);

/// How long the worker of a target directory gets to answer the first line it
/// is sent after it starts: its startup check, or else its first request.
/// Loading a Lean model that imports all of Mathlib takes about ten seconds;
/// a request's own deadline is for the observation, not for that.
pub const STARTUP_TIMEOUT: Duration = Duration::from_secs(60);

/// Why a request got no answer.
#[derive(Debug)]
pub enum Failure {
    /// The worker could not be started. This is a configuration error. It
    /// must stop a run: counting it per input would report inputs as tested
    /// when nothing ran.
    Spawn(io::Error),
    Incident(Incident),
}

/// A running worker failed to deliver one complete answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Incident {
    /// The worker did not read the request in time.
    WriteTimeout,
    /// The worker read the request and did not finish a line in time.
    ReadTimeout,
    /// The process ended before answering.
    Exited(Exit),
    /// The worker closed a pipe and kept running.
    Closed,
    /// The answer passed [`MAX_REPLY_BYTES`].
    Oversized,
    /// More than one line came back for one request.
    Unframed,
    /// Output was already waiting before the request was sent.
    Unsolicited,
    Io(io::ErrorKind),
    /// One line came back and it is not an answer of the expected shape.
    Malformed(String),
    /// The line is not JSON at all. The pilot names the exception this
    /// raises: `json.JSONDecodeError` (a `ValueError`, but its own type name
    /// is what `type(exc).__name__` gives).
    BadJson,
    /// The line is valid JSON but not an object, or it refused the request.
    NotAnObject,
    /// The worker itself said the request was not one it understands.
    ProtocolError(String),
}

/// How a process ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    Code(i32),
    Signal(i32),
}

impl fmt::Display for Incident {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Incident::WriteTimeout => f.write_str("did not read the request in time"),
            Incident::ReadTimeout => f.write_str("did not answer in time"),
            Incident::Exited(Exit::Code(code)) => write!(f, "exited with code {code}"),
            Incident::Exited(Exit::Signal(signal)) => write!(f, "was killed by signal {signal}"),
            Incident::Closed => f.write_str("closed a pipe while still running"),
            Incident::Oversized => write!(f, "answered with more than {MAX_REPLY_BYTES} bytes"),
            Incident::Unframed => f.write_str("sent more than one line for one request"),
            Incident::Unsolicited => f.write_str("sent output that no request asked for"),
            Incident::Io(kind) => write!(f, "pipe error: {kind}"),
            Incident::Malformed(why) => write!(f, "sent a line that is not an answer: {why}"),
            Incident::BadJson => f.write_str("sent a line that is not JSON"),
            Incident::NotAnObject => f.write_str("sent a line that is not a JSON object"),
            Incident::ProtocolError(text) => write!(f, "reported a protocol error: {text}"),
        }
    }
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Failure::Spawn(error) => write!(f, "could not start the worker: {error}"),
            Failure::Incident(incident) => write!(f, "the worker {incident}"),
        }
    }
}

impl std::error::Error for Failure {}

type StartupValidator = dyn Fn(&[u8]) -> io::Result<()> + Send;

struct StartupCheck {
    line: Vec<u8>,
    validate: Box<StartupValidator>,
}

/// A worker's command line, and its process while one is running.
pub struct Worker {
    argv: Vec<OsString>,
    cwd: PathBuf,
    env: Vec<(OsString, OsString)>,
    startup_check: Option<StartupCheck>,
    startup_timeout: Option<Duration>,
    /// How long the first process that answered took to answer its first
    /// request, startup included. Bounds the startup of its replacements.
    startup_cost: Option<Duration>,
    running: Option<Running>,
}

impl Worker {
    /// Describes a worker. Nothing starts until [`Worker::start`] or a request.
    ///
    /// A program named with a directory part, such as `vendor/cpython/python`,
    /// is looked up relative to `cwd`. A bare name is looked up on `PATH`.
    ///
    /// # Panics
    /// If `argv` is empty.
    pub fn new<I, S>(argv: I, cwd: impl Into<PathBuf>) -> Worker
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        let argv: Vec<OsString> = argv.into_iter().map(Into::into).collect();
        assert!(!argv.is_empty(), "a worker needs a program to run");
        Worker {
            argv,
            cwd: cwd.into(),
            env: Vec::new(),
            startup_check: None,
            startup_timeout: None,
            startup_cost: None,
            running: None,
        }
    }

    /// Sets an environment variable only for this worker's future processes.
    pub fn with_env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    /// Confirms each future process has started before sending it normal requests.
    ///
    /// A failed exchange, malformed reply, or rejected answer is a startup error.
    pub fn with_startup_check<Q: Serialize, A: DeserializeOwned>(
        mut self,
        request: &Q,
        validate: impl Fn(A) -> io::Result<()> + Send + 'static,
    ) -> Self {
        self.startup_check = Some(StartupCheck {
            line: request_line(request),
            validate: Box::new(move |reply| {
                let answer = decode(reply).map_err(startup_error)?;
                validate(answer)
            }),
        });
        self
    }

    /// Gives each new process its own time to answer its first line
    /// ([`STARTUP_TIMEOUT`] for the workers of a target directory). Without
    /// it, a start shares the deadline of the request that starts it.
    pub fn with_startup_timeout(mut self, timeout: Duration) -> Self {
        self.startup_timeout = Some(timeout);
        self
    }

    /// Starts and checks the process now, unless it is already running. The
    /// check gets the startup timeout when that is longer than `timeout`.
    pub fn start(&mut self, timeout: Duration) -> io::Result<()> {
        let timeout = timeout.max(self.startup_timeout.unwrap_or_default());
        self.start_by(Instant::now() + timeout)
    }

    /// Whether the next request starts a process on time of its own, so that
    /// a caller with one deadline for several requests should not charge it.
    pub(crate) fn starts_on_its_own_time(&self) -> bool {
        self.startup_timeout.is_some() && self.running.is_none()
    }

    fn start_by(&mut self, deadline: Instant) -> io::Result<()> {
        if self.running.is_some() {
            return Ok(());
        }
        let mut running = Running::start(&self.argv, &self.cwd, &self.env)?;
        if let Some(check) = &self.startup_check {
            let reply = running
                .exchange(check.line.clone(), deadline)
                .map_err(startup_error)?;
            (check.validate)(&reply)?;
        }
        self.running = Some(running);
        Ok(())
    }

    /// Starts the process unless one is running, and returns the deadline of
    /// the request that follows.
    ///
    /// By default a start shares that request's deadline. With a startup
    /// timeout the start has its own, and the request counts from when the
    /// process answered its startup check. A worker without a startup check
    /// is waited for by its first request instead, which gets the startup time.
    ///
    /// That first request cannot tell a slow start from a slow input. Once one
    /// process has answered, a replacement gets twice what that start took on
    /// top of `timeout`, so that a run of hanging inputs does not wait out the
    /// whole startup timeout after every kill.
    fn begin(&mut self, timeout: Duration) -> io::Result<Instant> {
        let Some(startup) = self.startup_timeout else {
            let deadline = Instant::now() + timeout;
            return self.start_by(deadline).map(|()| deadline);
        };
        if self.running.is_none() {
            self.start_by(Instant::now() + startup)?;
            if self.startup_check.is_none() {
                let longest = startup.max(timeout);
                let allowed = self
                    .startup_cost
                    .map_or(longest, |cost| (timeout + cost * 2).min(longest));
                return Ok(Instant::now() + allowed);
            }
        }
        Ok(Instant::now() + timeout)
    }

    /// Ends a request: a failure stops the process, and the first answer from
    /// a process started at `fresh` records what a start costs.
    fn settle(&mut self, fresh: Option<Instant>, answered: bool) {
        if !answered {
            self.stop();
        } else if let Some(started) = fresh {
            self.startup_cost.get_or_insert_with(|| started.elapsed());
        }
    }

    /// Sends one request and reads its one answer, within `timeout` of the
    /// process being up. Starts the process first if none is running.
    ///
    /// The request must encode as JSON; ours always do.
    pub fn request<Q: Serialize, A: DeserializeOwned>(
        &mut self,
        request: &Q,
        timeout: Duration,
    ) -> Result<A, Failure> {
        let line = request_line(request);
        let fresh = self.running.is_none().then(Instant::now);
        let deadline = self.begin(timeout).map_err(Failure::Spawn)?;
        let running = self.running.as_mut().expect("just started");
        let outcome = running
            .exchange(line, deadline)
            .and_then(|reply| decode(&reply));
        self.settle(fresh, outcome.is_ok());
        outcome.map_err(Failure::Incident)
    }

    /// Like [`Worker::request`], but a `{"protocol_error": ...}` refusal
    /// that `is_refusal` accepts is an expected answer, not an incident:
    /// it comes back as `Ok(None)` — the text is handed to `is_refusal` —
    /// and the process stays up.
    ///
    /// Used by `diffo-fuzz`: the generator's `fuzz` op refuses
    /// buffers that draw no value with exactly `no sample for <unit> in
    /// <N> bytes` (see [`crate::message::is_overrun_refusal`]) — a
    /// Hypothesis overrun is the common case, not a failure — and its
    /// request loop keeps serving the next request after a refusal
    /// (`diffo_hypothesis.protocol.serve`). Killing the generator on every
    /// overrun would restart it thousands of times a run. Any *other*
    /// refusal — an unknown op, an unknown unit, malformed hex — is a bug
    /// or a broken worker, and stays the incident [`Worker::request`]
    /// reports, stopping the process; so does every non-refusal incident —
    /// a crash, a timeout, a malformed reply.
    pub fn request_refusing<Q: Serialize, A: DeserializeOwned>(
        &mut self,
        request: &Q,
        timeout: Duration,
        is_refusal: impl Fn(&str) -> bool,
    ) -> Result<Option<A>, Failure> {
        let line = request_line(request);
        let fresh = self.running.is_none().then(Instant::now);
        let deadline = self.begin(timeout).map_err(Failure::Spawn)?;
        let running = self.running.as_mut().expect("just started");
        let outcome =
            running
                .exchange(line, deadline)
                .and_then(|reply| match decode::<A>(&reply) {
                    Ok(answer) => Ok(Some(answer)),
                    Err(Incident::ProtocolError(why)) if is_refusal(&why) => Ok(None),
                    Err(incident) => Err(incident),
                });
        self.settle(fresh, outcome.is_ok());
        outcome.map_err(Failure::Incident)
    }

    /// Kills the process, if one is running. The next request starts another.
    pub fn stop(&mut self) {
        self.running = None;
    }
}

fn request_line(request: &impl Serialize) -> Vec<u8> {
    let mut line = serde_json::to_vec(request).expect("a request encodes as JSON");
    line.push(b'\n');
    line
}

fn startup_error(incident: Incident) -> io::Error {
    io::Error::other(format!("startup check failed: the worker {incident}"))
}

fn decode<A: DeserializeOwned>(reply: &[u8]) -> Result<A, Incident> {
    // Three levels, the ones the pilot distinguishes. First a syntax pass:
    // json.loads raises json.JSONDecodeError on a line that is not JSON at
    // all, and converts any other number without complaint, so the pass
    // validates without converting (`RawValue`), and 1e400 stays JSON.
    let whole = serde_json::from_slice::<Box<serde_json::value::RawValue>>(reply)
        .map_err(|_| Incident::BadJson)?;
    let text = whole.get();
    // json.loads hands back a dict or it is protocol_error; a dict starts
    // with `{`.
    let first = text.bytes().find(|byte| !byte.is_ascii_whitespace());
    if first != Some(b'{') {
        return Err(Incident::NotAnObject);
    }
    // The refusal check is membership of the key, whatever it carries and
    // however often it appears. A derived struct would reject a repeated
    // `protocol_error` field, while json.loads keeps decoding and the
    // pilot reports protocol_error, so the object's entries are read
    // directly and the last occurrence wins.
    if let Some(why) = refusal_text(text) {
        return Err(Incident::ProtocolError(why));
    }
    // An object that does not match the expected answer's schema is an
    // outcome or q reply the classifier names.
    serde_json::from_slice(reply).map_err(|error| Incident::Malformed(error.to_string()))
}

/// The text of a `protocol_error` refusal, however often the key repeats.
fn refusal_text(text: &str) -> Option<String> {
    struct Refusal(Option<String>);

    impl<'de> serde::Deserialize<'de> for Refusal {
        fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct Text;
            impl<'de> serde::de::Visitor<'de> for Text {
                type Value = Option<String>;
                fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                    f.write_str("a JSON object")
                }
                fn visit_map<A: serde::de::MapAccess<'de>>(
                    self,
                    mut entries: A,
                ) -> Result<Self::Value, A::Error> {
                    let mut why = None;
                    while let Some((key, value)) =
                        entries.next_entry::<String, Box<serde_json::value::RawValue>>()?
                    {
                        if key == "protocol_error" {
                            let raw = value.get();
                            why = Some(
                                serde_json::from_str::<String>(raw)
                                    .unwrap_or_else(|_| raw.to_string()),
                            );
                        }
                    }
                    Ok(why)
                }
            }
            deserializer.deserialize_any(Text).map(Refusal)
        }
    }

    serde_json::from_str::<Refusal>(text).ok().and_then(|r| r.0)
}

/// What the two pipe threads report.
enum Event {
    Wrote(io::Result<()>),
    Read(Vec<u8>),
    /// End of the worker's output.
    End,
    ReadFailed(io::ErrorKind),
}

/// One live process. A thread per pipe does the blocking I/O, so that the
/// caller can always give up at its deadline.
struct Running {
    child: Child,
    to_writer: Sender<Vec<u8>>,
    events: Receiver<Event>,
}

impl Drop for Running {
    fn drop(&mut self) {
        // Killing a process that already exited fails harmlessly.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Running {
    fn start(argv: &[OsString], cwd: &Path, env: &[(OsString, OsString)]) -> io::Result<Running> {
        // The standard library leaves open which directory a relative program
        // path is resolved in, and `cwd` may itself be relative. Make the path
        // absolute here, so that it means the same before and after the child
        // changes directory.
        let program = Path::new(&argv[0]);
        let program = if program.components().count() > 1 {
            std::path::absolute(cwd.join(program))?
        } else {
            program.to_path_buf()
        };
        let mut command = Command::new(program);
        for (key, value) in env {
            command.env(key, value);
        }
        let mut child = command
            .args(&argv[1..])
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut stdin = child.stdin.take().expect("stdin is piped");
        let mut stdout = child.stdout.take().expect("stdout is piped");

        // Bounded, so that a worker that never stops writing fills its pipe
        // instead of our memory.
        let (events_from_reader, events): (SyncSender<Event>, _) = mpsc::sync_channel(16);
        let events_from_writer = events_from_reader.clone();
        let (to_writer, requests) = mpsc::channel::<Vec<u8>>();
        let running = Running {
            child,
            to_writer,
            events,
        };

        thread::spawn(move || {
            for line in requests {
                let result = stdin.write_all(&line).and_then(|()| stdin.flush());
                let failed = result.is_err();
                if events_from_writer.send(Event::Wrote(result)).is_err() || failed {
                    break;
                }
            }
        });
        thread::spawn(move || {
            let mut buffer = vec![0; 64 * 1024];
            loop {
                let event = match stdout.read(&mut buffer) {
                    Ok(0) => Event::End,
                    Ok(n) => Event::Read(buffer[..n].to_vec()),
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => Event::ReadFailed(error.kind()),
                };
                let last = !matches!(event, Event::Read(_));
                if events_from_reader.send(event).is_err() || last {
                    break;
                }
            }
        });
        Ok(running)
    }

    /// Sends `line` and returns the answer without its newline.
    fn exchange(&mut self, line: Vec<u8>, deadline: Instant) -> Result<Vec<u8>, Incident> {
        // A worker speaks only when spoken to. Anything already waiting would
        // otherwise be taken as the answer to this request.
        match self.events.try_recv() {
            Err(TryRecvError::Empty) => {}
            Ok(Event::Read(_)) | Ok(Event::Wrote(_)) => return Err(Incident::Unsolicited),
            Ok(Event::ReadFailed(kind)) => return Err(Incident::Io(kind)),
            Ok(Event::End) | Err(TryRecvError::Disconnected) => return Err(self.ended()),
        }
        if self.to_writer.send(line).is_err() {
            return Err(self.ended());
        }

        let mut reply = Vec::new();
        let (mut written, mut complete) = (false, false);
        while !(written && complete) {
            let left = deadline.saturating_duration_since(Instant::now());
            let event = match self.events.recv_timeout(left) {
                Ok(event) => event,
                Err(RecvTimeoutError::Timeout) if written => return Err(Incident::ReadTimeout),
                Err(RecvTimeoutError::Timeout) => return Err(Incident::WriteTimeout),
                Err(RecvTimeoutError::Disconnected) => return Err(self.ended()),
            };
            match event {
                Event::Wrote(Ok(())) => written = true,
                Event::Wrote(Err(error)) if error.kind() == io::ErrorKind::BrokenPipe => {
                    return Err(self.ended());
                }
                Event::Wrote(Err(error)) => return Err(Incident::Io(error.kind())),
                Event::ReadFailed(kind) => return Err(Incident::Io(kind)),
                Event::End => return Err(self.ended()),
                Event::Read(chunk) => {
                    if complete {
                        return Err(Incident::Unframed);
                    }
                    reply.extend_from_slice(&chunk);
                    if reply.len() > MAX_REPLY_BYTES {
                        return Err(Incident::Oversized);
                    }
                    match reply.iter().position(|&byte| byte == b'\n') {
                        None => {}
                        Some(newline) if newline + 1 == reply.len() => complete = true,
                        Some(_) => return Err(Incident::Unframed),
                    }
                }
            }
        }
        reply.pop();
        Ok(reply)
    }

    /// The worker closed a pipe. Find out whether and how it died.
    fn ended(&mut self) -> Incident {
        let give_up = Instant::now() + EXIT_GRACE;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => return Incident::Exited(Exit::from(status)),
                Ok(None) if Instant::now() < give_up => thread::sleep(Duration::from_millis(1)),
                Ok(None) => return Incident::Closed,
                Err(error) => return Incident::Io(error.kind()),
            }
        }
    }
}

impl From<ExitStatus> for Exit {
    fn from(status: ExitStatus) -> Exit {
        match (status.code(), status.signal()) {
            (Some(code), _) => Exit::Code(code),
            (None, Some(signal)) => Exit::Signal(signal),
            (None, None) => unreachable!("a reaped Unix process has an exit code or a signal"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The three levels of a decode failure, each with the reason the pilot
    /// writes for it: invalid JSON, valid JSON that is not an object (or a
    /// refusal), and an object that does not match the answer's schema.
    #[test]
    fn decode_distinguishes_the_three_failure_levels() {
        // A line that is not JSON at all is json.loads failing.
        assert!(matches!(
            decode::<serde_json::Value>(b"{bad"),
            Err(Incident::BadJson)
        ));
        // Valid JSON that is not an object.
        assert!(matches!(
            decode::<serde_json::Value>(b"[1,2]"),
            Err(Incident::NotAnObject)
        ));
        // A refusal object.
        assert!(matches!(
            decode::<serde_json::Value>(br#"{"protocol_error":"unknown op"}"#),
            Err(Incident::ProtocolError(_))
        ));
        // A repeated refusal key is still a refusal, as in json.loads.
        assert!(matches!(
            decode::<serde_json::Value>(br#"{"protocol_error":0,"protocol_error":1}"#),
            Err(Incident::ProtocolError(_))
        ));
        // An object that is not a q answer: {"q":"holds","why":null}.
        use crate::message::QAnswer;
        assert!(matches!(
            decode::<QAnswer>(br#"{"q":"holds","why":null}"#),
            Err(Incident::Malformed(_))
        ));
        // An object that is not a run answer.
        use crate::message::Answer;
        assert!(matches!(
            decode::<Answer>(br#"{"cell":"accepted_covered"}"#),
            Err(Incident::Malformed(_))
        ));
        // A real answer decodes.
        assert!(decode::<Answer>(br#"{"ok":{"int":"4"}}"#).is_ok());
    }

    /// A worker that refuses with the generator's two kinds of
    /// `protocol_error` and answers otherwise, so the defined-refusal path,
    /// the keep-serving path, and the other-refusal incident path are all
    /// exercised live.
    #[test]
    fn a_refusing_worker_answers_and_stays_up() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let script = dir.path().join("refusing.py");
        std::fs::write(
            &script,
            r#"import json, sys
for line in sys.stdin:
    request = json.loads(line)
    if request.get("refuse") == "overrun":
        print(json.dumps({"protocol_error": "no sample for u in 3 bytes"}))
    elif request.get("refuse") == "bug":
        print(json.dumps({"protocol_error": "unknown op"}))
    else:
        print(json.dumps({"ok": {"int": "4"}}))
"#,
        )
        .expect("a script");
        let mut worker = Worker::new(["python3", script.to_str().expect("utf-8")], dir.path())
            // The script prints without flushing, and Python buffers a pipe.
            .with_env("PYTHONUNBUFFERED", "1");
        // The predicate the fuzzer uses: only the generator's defined
        // no-sample refusal is an expected answer.
        let overrun = |text: &str| crate::message::is_overrun_refusal("u", text);
        let refused = worker
            .request_refusing::<_, serde_json::Value>(
                &serde_json::json!({"refuse": "overrun"}),
                std::time::Duration::from_secs(5),
                overrun,
            )
            .expect("a refusal is not an incident");
        assert_eq!(refused, None, "the refusal comes back as None");
        // The same process serves the next request: no restart, a real
        // answer, and then another refusal.
        let answered = worker
            .request_refusing::<_, serde_json::Value>(
                &serde_json::json!({}),
                std::time::Duration::from_secs(5),
                overrun,
            )
            .expect("an answer");
        assert_eq!(answered, Some(serde_json::json!({"ok": {"int": "4"}})));
        let refused_again = worker
            .request_refusing::<_, serde_json::Value>(
                &serde_json::json!({"refuse": "overrun"}),
                std::time::Duration::from_secs(5),
                overrun,
            )
            .expect("a refusal is not an incident");
        assert_eq!(refused_again, None);
        // A protocol error that is not the defined refusal is the incident
        // it always was, and stops the worker.
        assert!(matches!(
            worker.request_refusing::<_, serde_json::Value>(
                &serde_json::json!({"refuse": "bug"}),
                std::time::Duration::from_secs(5),
                overrun,
            ),
            Err(Failure::Incident(Incident::ProtocolError(_)))
        ));
        // Through `request`, even the defined refusal is an incident.
        assert!(matches!(
            worker.request::<_, serde_json::Value>(
                &serde_json::json!({"refuse": "overrun"}),
                std::time::Duration::from_secs(5)
            ),
            Err(Failure::Incident(Incident::ProtocolError(_)))
        ));
    }
}
