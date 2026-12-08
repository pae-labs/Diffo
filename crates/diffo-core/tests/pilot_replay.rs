//! Drives the pilot's real workers through this crate and compares every
//! answer with what the pilot recorded.
//!
//! Ignored by default: it needs the pinned CPython and Lean builds under
//! `targets/pyform-range/` and a recorded run under `runs/rangeslice-A/`,
//! neither of which is checked into the repository.
//!
//! ```sh
//! cargo test -p diffo-core --test pilot_replay -- --ignored
//! DIFFO_REPLAY_ROWS=all cargo test -p diffo-core --test pilot_replay -- --ignored
//! ```

use std::collections::BTreeSet;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use diffo_core::config::Target;
use diffo_core::message::{
    Answer, Description, GeneratorRequest, Holds, QAnswer, Request, Samples,
};
use diffo_core::value::Value;
use serde::Deserialize;

const TIMEOUT: Duration = Duration::from_secs(30);

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn target() -> Target {
    Target::load(&repository().join("targets/pyform-range")).unwrap()
}

/// One row of the pilot's raw log. Rows the pilot omitted, or that ended in
/// an incident, lack some of these fields.
#[derive(Deserialize)]
struct Row {
    id: u64,
    value: Option<Value>,
    original: Option<Answer>,
    lean: Option<Answer>,
    q: Option<QAnswer>,
}

fn rows_to_replay() -> Option<usize> {
    match std::env::var("DIFFO_REPLAY_ROWS").as_deref() {
        Ok("all") => None,
        Ok(count) => Some(
            count
                .parse()
                .expect("DIFFO_REPLAY_ROWS is a number or `all`"),
        ),
        Err(_) => Some(2000),
    }
}

/// Replays one unit's log. Returns how many rows were compared, and how many
/// of those asked about Q.
fn replay(generator: &str, unit: &str) -> (usize, usize) {
    let target = target();
    let theorem = &target.manifest.unit(unit).unwrap().theorem;
    let log = repository().join(format!("runs/rangeslice-A/{generator}/{unit}.jsonl.gz"));
    let mut zcat = Command::new("zcat")
        .arg(&log)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let lines = BufReader::new(zcat.stdout.take().unwrap()).lines();
    let limit = rows_to_replay().unwrap_or(usize::MAX);

    let (mut original, mut lean) = (target.original(), target.lean());
    let (mut compared, mut asked_q) = (0, 0);
    for line in lines.take(limit) {
        let row: Row = serde_json::from_str(&line.unwrap()).unwrap();
        let (Some(value), Some(recorded_original), Some(recorded_lean)) =
            (&row.value, &row.original, &row.lean)
        else {
            continue;
        };
        let at = format!("{generator}/{unit} row {}", row.id);
        let run = Request::Run { theorem, value };
        let from_original: Answer = original.request(&run, TIMEOUT).expect(&at);
        let from_lean: Answer = lean.request(&run, TIMEOUT).expect(&at);
        assert_eq!(&from_original, recorded_original, "{at}");
        assert_eq!(&from_lean, recorded_lean, "{at}");

        let both_took_it = !matches!(from_original, Answer::Rejected(_))
            && !matches!(from_lean, Answer::Rejected(_));
        assert_eq!(row.q.is_some(), both_took_it, "{at}");
        if let Some(recorded_q) = &row.q {
            let check = Request::CheckQ {
                theorem,
                value,
                output: &from_original,
            };
            let from_q: QAnswer = lean.request(&check, TIMEOUT).expect(&at);
            assert_eq!(&from_q, recorded_q, "{at}");
            asked_q += 1;
        }
        compared += 1;
    }
    let _ = zcat.kill();
    let _ = zcat.wait();
    (compared, asked_q)
}

#[test]
#[ignore = "needs the pinned builds and a recorded pilot run"]
fn both_sides_answer_as_the_pilot_recorded() {
    let units: Vec<String> = target()
        .manifest
        .units
        .iter()
        .map(|u| u.name.clone())
        .collect();
    let mut campaigns = Vec::new();
    for generator in ["primary", "independent"] {
        for unit in &units {
            let name = unit.clone();
            let run = std::thread::spawn(move || replay(generator, &name));
            campaigns.push((generator, unit.clone(), run));
        }
    }
    let (mut total, mut total_q) = (0, 0);
    for (generator, unit, run) in campaigns {
        let (compared, asked_q) = run.join().expect("a campaign failed");
        println!("{generator}/{unit}: {compared} rows, {asked_q} with Q");
        assert!(compared > 0, "{generator}/{unit} compared nothing");
        total += compared;
        total_q += asked_q;
    }
    println!("total: {total} rows, {total_q} with Q");
}

#[test]
#[ignore = "needs the workspace Python environment"]
fn both_generators_speak_the_format() {
    let target = target();
    for name in ["primary", "independent"] {
        let mut generator = target.generator(name).unwrap();
        for unit in &target.manifest.units {
            let unit = unit.name.as_str();
            let at = format!("{name}/{unit}");
            let description: Description = generator
                .request(&GeneratorRequest::Describe { unit }, TIMEOUT)
                .expect(&at);
            let ids: BTreeSet<&str> = description
                .restrictions
                .iter()
                .map(|r| r.id.as_str())
                .collect();
            assert!(!ids.is_empty(), "{at}");

            let seeds: Samples = generator
                .request(&GeneratorRequest::Seeds { unit }, TIMEOUT)
                .expect(&at);
            assert!(!seeds.samples.is_empty(), "{at}");
            let request = GeneratorRequest::Generate {
                unit,
                seed: u64::MAX,
                count: 50,
            };
            let drawn: Samples = generator.request(&request, TIMEOUT).expect(&at);
            assert_eq!(drawn.samples.len(), 50, "{at}");

            for value in seeds.samples.iter().chain(&drawn.samples) {
                assert!(matches!(value, Value::Record(_)), "{at}");
                let holds: Holds = generator
                    .request(&GeneratorRequest::Check { unit, value }, TIMEOUT)
                    .expect(&at);
                let checked: BTreeSet<&str> = holds.holds.keys().map(String::as_str).collect();
                assert_eq!(checked, ids, "{at}");
            }
        }
    }
}
