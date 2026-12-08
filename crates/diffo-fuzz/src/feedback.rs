//! The differential feedback after NEZHA: an input is new when it gives a
//! new pair of outcome kinds.
//!
//! This feedback is independent of binary instrumentation. A pair such as
//! `ok|ok`, `ok|error:ValueError`, or `rejected:budget|rejected:type`
//! says which sides took the input and how their outcomes differ, which
//! is exactly the surface the comparison theorem cares about. The set of
//! pairs seen so far is the map; a corpus entry is interesting the first
//! time it produces a pair that is not in the set.
//!
//! Rows that classify nothing still produce pairs, under pseudo-kinds, so
//! that the map also records where the machinery refused:
//!
//! - an omitted row pairs `omitted:<reason>` with `-` (the pilot's
//!   `driver_budget` and the quarantine's `quarantined`);
//! - an incident row pairs `incident:<role>:<reason>` with `-`, naming
//!   the worker that failed and why.
//!
//! `-` marks the side that is not known: an incident on the driver stops
//! the observation before the Lean side runs, and an omission is not a
//! semantic answer from anyone.
//!
//! The map itself lives in a [`PairMap`] behind an `Rc<RefCell<_>>`: LibAFL
//! runs the executor and the feedback on one thread, one input at a time,
//! so the executor writes the pair it observed and `is_interesting` reads
//! it back, and the run loop can report the map's size on stderr while
//! LibAFL owns the feedback.

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use libafl::Error;
use libafl::feedbacks::Feedback;
#[cfg(target_os = "linux")]
use libafl::feedbacks::{EagerOrFeedback, MaxMapFeedback};
#[cfg(target_os = "linux")]
use libafl::feedback_or;
use libafl::prelude::{BytesInput, ExitKind, StateInitializer};
use libafl_bolts::Named;

use diffo_core::campaign::Row;

#[cfg(target_os = "linux")]
use crate::executor::LeanMapObserver;

/// The feedback's name in logs.
pub const OUTCOME_PAIRS_NAME: &str = "diffo-outcome-pairs";

/// The pair map: the pairs seen so far, plus the one pair the last
/// execution produced and the feedback has not judged yet.
#[derive(Debug, Default)]
pub struct PairMap {
    seen: HashSet<String>,
    last: Option<String>,
}

impl PairMap {
    /// Records the pair the last execution produced, replacing whatever
    /// was there; the executor calls this once per execution.
    pub fn stage(&mut self, pair: String) {
        self.last = Some(pair);
    }

    /// Whether the staged pair is new, recording it when it is. This is
    /// the novelty rule the feedback applies through `is_interesting`.
    pub fn judge_staged(&mut self) -> bool {
        match self.last.take() {
            None => false,
            Some(pair) => self.seen.insert(pair),
        }
    }

    /// Whether one pair is new, recording it when it is.
    pub fn mark(&mut self, pair: &str) -> bool {
        self.seen.insert(pair.to_string())
    }

    /// The distinct pairs seen so far: the map's size, the fuzzer's own
    /// coverage count.
    pub fn distinct_pairs(&self) -> usize {
        self.seen.len()
    }
}

impl std::fmt::Display for PairMap {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} pairs", self.seen.len())
    }
}

/// The pair map, shared between the executor, the feedback, and the run
/// loop.
pub type SharedPair = Rc<RefCell<PairMap>>;

/// The pair key one row shows, as spelled out in the [module](self) docs.
pub fn outcome_pair(row: &Row) -> String {
    match row {
        Row::Classified(classified) => format!(
            "{}|{}",
            classified.classification.original_kind, classified.classification.lean_kind
        ),
        Row::Omitted(omitted) => format!("omitted:{}|-", omitted.omitted.as_str()),
        Row::Incident(incident) => format!(
            "incident:{}:{}|-",
            incident.incident.role(),
            incident.incident.reason()
        ),
    }
}

/// The NEZHA feedback over outcome pairs. The map is shared with the
/// executor and the run loop; this struct only reads it when LibAFL asks
/// whether an execution was interesting.
#[derive(Debug)]
pub struct OutcomePairFeedback {
    map: SharedPair,
}

impl OutcomePairFeedback {
    /// A feedback over a map that starts empty.
    pub fn new(map: SharedPair) -> OutcomePairFeedback {
        OutcomePairFeedback { map }
    }
}

impl Named for OutcomePairFeedback {
    fn name(&self) -> &std::borrow::Cow<'static, str> {
        static NAME: std::borrow::Cow<'static, str> =
            std::borrow::Cow::Borrowed(OUTCOME_PAIRS_NAME);
        &NAME
    }
}

impl<S> StateInitializer<S> for OutcomePairFeedback {}

impl<EM, OT, S> Feedback<EM, BytesInput, OT, S> for OutcomePairFeedback {
    fn is_interesting(
        &mut self,
        _state: &mut S,
        _manager: &mut EM,
        _input: &BytesInput,
        _observers: &OT,
        _exit_kind: &ExitKind,
    ) -> Result<bool, Error> {
        Ok(self.map.borrow_mut().judge_staged())
    }
}

#[cfg(target_os = "linux")]
type LeanCoverageFeedback<'a> =
    EagerOrFeedback<OutcomePairFeedback, MaxMapFeedback<LeanMapObserver<'a>, LeanMapObserver<'a>>>;

#[cfg(target_os = "linux")]
pub(crate) fn lean_coverage_feedback<'a>(
    pair: SharedPair,
    observer: &LeanMapObserver<'a>,
) -> LeanCoverageFeedback<'a> {
    feedback_or!(
        OutcomePairFeedback::new(pair),
        MaxMapFeedback::new(observer)
    )
}

/// An objective that never fires: the fuzzer records findings through the
/// campaign's summary, and no execution is a "crash" in LibAFL's sense.
#[derive(Debug, Default)]
pub struct NopObjective;

impl Named for NopObjective {
    fn name(&self) -> &std::borrow::Cow<'static, str> {
        static NAME: std::borrow::Cow<'static, str> =
            std::borrow::Cow::Borrowed("DiffoNopObjective");
        &NAME
    }
}

impl<S> StateInitializer<S> for NopObjective {}

impl<EM, I, OT, S> Feedback<EM, I, OT, S> for NopObjective {
    fn is_interesting(
        &mut self,
        _state: &mut S,
        _manager: &mut EM,
        _input: &I,
        _observers: &OT,
        _exit_kind: &ExitKind,
    ) -> Result<bool, Error> {
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use diffo_core::classify::{Cell, Classification, OutcomeKind, QRow, Rejection, Verdict};
    use diffo_core::message::Answer;
    use diffo_core::record::Omitted;
    use diffo_core::record::{
        Batch, Classified as ClassifiedRow, IncidentRow, Omission, Source, Timings,
    };
    use diffo_core::value::Value;

    /// One classified row per interesting pair, plus one omitted and one
    /// incident row, built without any worker.
    fn row_set() -> Vec<Row> {
        let classified = |original: OutcomeKind, lean: OutcomeKind| {
            Row::Classified(ClassifiedRow {
                id: 0,
                source: Source::Fuzz,
                batch: Batch::Fuzz,
                value: Value::None,
                original: Answer::Ok(Value::None),
                lean: Answer::Ok(Value::None),
                q: None,
                timing_ns: Timings::new(),
                classification: Classification {
                    cell: Cell::AcceptedCovered,
                    original_kind: original,
                    lean_kind: lean,
                    q_row: QRow::Holds,
                    verdict: Verdict::Agree,
                    comparison_rule: None,
                    finding_class: None,
                },
            })
        };
        vec![
            classified(OutcomeKind::Ok, OutcomeKind::Ok),
            classified(
                OutcomeKind::Error("ValueError".into()),
                OutcomeKind::Rejected(Rejection::Precondition),
            ),
            Row::Omitted(Omitted {
                id: 0,
                source: Source::Fuzz,
                batch: Batch::Fuzz,
                value: None,
                original: None,
                omitted: Omission::from(Omission::DRIVER_BUDGET),
                timing_ns: Timings::new(),
            }),
            Row::Incident(IncidentRow {
                id: 0,
                source: Source::Fuzz,
                batch: Batch::Fuzz,
                incident: diffo_core::record::Incident::failure("lean", "input_timeout"),
                timing_ns: Timings::new(),
            }),
        ]
    }

    #[test]
    fn pairs_come_out_of_the_row_shapes() {
        let rows = row_set();
        // A classified row pairs its two outcome kinds.
        assert_eq!(outcome_pair(&rows[0]), "ok|ok");
        assert_eq!(
            outcome_pair(&rows[1]),
            "error:ValueError|rejected:precondition"
        );
        // The omission and incident pseudo-kinds.
        assert_eq!(outcome_pair(&rows[2]), "omitted:driver_budget|-");
        assert_eq!(outcome_pair(&rows[3]), "incident:lean:input_timeout|-");
    }

    #[test]
    fn a_pair_is_new_exactly_once() {
        let mut map = PairMap::default();
        assert!(map.mark("ok|ok"));
        assert!(!map.mark("ok|ok"));
        assert!(map.mark("ok|error:ValueError"));
        assert!(!map.mark("ok|error:ValueError"));
        assert_eq!(map.distinct_pairs(), 2);
    }

    #[test]
    fn the_feedback_judges_the_staged_pair_once() {
        // The executor stages a pair; is_interesting reads it once and
        // clears it, so a second judging does not re-count a stale pair.
        let map: SharedPair = Rc::new(RefCell::new(PairMap::default()));
        let mut feedback = OutcomePairFeedback::new(map.clone());
        let mut state = ();
        map.borrow_mut().stage("ok|rejected:type".into());
        let input = BytesInput::new(vec![1, 2, 3]);
        assert!(
            feedback
                .is_interesting(&mut state, &mut (), &input, &(), &ExitKind::Ok)
                .expect("the feedback answers")
        );
        assert!(map.borrow().distinct_pairs() == 1, "the pair was recorded");
        assert!(
            !feedback
                .is_interesting(&mut state, &mut (), &input, &(), &ExitKind::Ok)
                .expect("the feedback answers"),
            "no staged pair, nothing new"
        );
        // The same pair staged again is not new.
        map.borrow_mut().stage("ok|rejected:type".into());
        assert!(
            !feedback
                .is_interesting(&mut state, &mut (), &input, &(), &ExitKind::Ok)
                .expect("the feedback answers")
        );
        // An execution that staged nothing (a refusal) is never new.
        assert!(
            !feedback
                .is_interesting(&mut state, &mut (), &input, &(), &ExitKind::Ok)
                .expect("the feedback answers")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn lean_edges_and_outcome_pairs_independently_admit_testcases() {
        use libafl::corpus::Corpus as _;
        use libafl::fuzzer::ExecutionProcessor as _;
        use libafl::observers::MapObserver as _;
        use libafl::prelude::{InMemoryCorpus, NopEventManager, QueueScheduler, StdFuzzer, StdState};
        use libafl::state::{HasCorpus as _, HasSolutions as _};
        use libafl_bolts::rands::StdRand;
        use libafl_bolts::tuples::tuple_list;

        use crate::executor::{LEAN_COVERAGE_NAME, LeanMapObserver};
        use crate::{FuzzState, add_seed, covered_edges};

        let pair = SharedPair::default();
        let mut observers = tuple_list!(LeanMapObserver::owned(LEAN_COVERAGE_NAME, vec![0; 8]));
        let mut feedback = lean_coverage_feedback(pair.clone(), &observers.0);
        let mut objective = NopObjective;
        let mut manager = NopEventManager::new();
        let mut state: FuzzState = StdState::new(
            StdRand::with_seed(17),
            InMemoryCorpus::new(),
            InMemoryCorpus::new(),
            &mut feedback,
            &mut objective,
        )
        .unwrap();
        observers.0.set(1, 1);
        for seed in [0, 1] {
            pair.borrow_mut().stage("ok|ok".into());
            add_seed(
                &mut state,
                &mut manager,
                &mut feedback,
                &observers,
                BytesInput::new(vec![seed]),
            )
            .unwrap();
        }
        assert_eq!(state.corpus().count(), 2, "even a redundant seed is kept");
        assert_eq!(covered_edges(&state), 1);

        let mut fuzzer = StdFuzzer::new(QueueScheduler::new(), feedback, objective);
        let cases = [
            ("ok|ok", 1, false),                   // replay the seed
            ("ok|rejected:type", 1, true),         // new pair only
            ("ok|ok", 2, true),                    // new edge only
            ("ok|rejected:precondition", 3, true), // both new
            ("ok|rejected:precondition", 1, false), // both old: pair from previous case
            ("ok|ok", 3, false),                   // both old: edge from that same case
        ];
        let mut expected_count = 2;
        for (i, (kind_pair, edge, admitted)) in cases.into_iter().enumerate() {
            observers.0.reset_map().unwrap();
            observers.0.set(edge, 1);
            pair.borrow_mut().stage(kind_pair.into());
            let input = BytesInput::new(vec![i as u8 + 2]);
            let (_, corpus_id) = fuzzer
                .evaluate_execution(
                    &mut state,
                    &mut manager,
                    &input,
                    &observers,
                    &ExitKind::Ok,
                    false,
                )
                .unwrap();
            assert_eq!(corpus_id.is_some(), admitted, "{kind_pair} at edge {edge}");
            expected_count += usize::from(admitted);
            assert_eq!(state.corpus().count(), expected_count);
        }
        assert_eq!(covered_edges(&state), 3);
        assert_eq!(state.solutions().count(), 0);
    }
}
