//! Distinct inputs in saved Diffo observation logs.
//!
//! `diffo-input-coverage [--limit N] ABI FILE...` reads one `<unit>.jsonl.gz`
//! per seed, takes each row's `value`, and prints JSON: how many distinct
//! inputs each file holds, how many the files hold together, and, where the
//! input domain is finite, what fraction that is. Every million rows a file
//! notes its distinct count so far, which shows when new inputs stopped
//! appearing. An interval list has no compact key; those are counted as
//! 128-bit hashes of the value text.

use flate2::read::MultiGzDecoder;
use memchr::memmem;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::fs::File;
use std::hash::{BuildHasherDefault, Hasher};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::thread;
use std::time::Instant;

const SNAPSHOT_ROWS: u64 = 1_000_000;
const INT_TAG: &[u8] = b"\"int\":\"";
/// The size of the cycle domain: an even position takes eight values and an
/// odd one nine, so a pair of positions takes 72, for each of four lengths.
const CYCLE_DOMAIN: u128 = 72 + 5_184 + 373_248 + 26_873_856;
/// Where the keys of each cycle length start, four bits per position; index
/// 5 ends the last range.
const CYCLE_BASE: [u128; 6] = [0, 0, 256, 65_792, 16_843_008, 4_311_810_304];
/// Intervals with endpoints from -127 to 127, either order.
const INTERVAL_DOMAIN: u64 = 255 * 255;

/// A fast hasher for fixed-size integer keys.
#[derive(Default)]
struct Fx(u64);

impl Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 = (self.0.rotate_left(5) ^ byte as u64).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }

    fn write_u64(&mut self, integer: u64) {
        self.0 = (self.0.rotate_left(5) ^ integer).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    fn write_u128(&mut self, integer: u128) {
        self.write_u64(integer as u64);
        self.write_u64((integer >> 64) as u64);
    }
}

type Set = HashSet<u128, BuildHasherDefault<Fx>>;

/// Per file, for interval lists: every single interval seen anywhere in a
/// sequence, as a bitmap, and the distinct sequences of each length.
#[derive(Default)]
struct Lists {
    intervals: Vec<u64>,
    by_len: Vec<Set>,
}

impl Lists {
    fn new() -> Self {
        Lists {
            intervals: vec![0; (INTERVAL_DOMAIN as usize + 63) / 64],
            by_len: (0..=8).map(|_| Set::default()).collect(),
        }
    }
}

struct Seed {
    file: PathBuf,
    rows: u64,
    skipped: u64,
    set: Set,
    /// The row, numbered from 0, that added the last new input.
    last_new_row: u64,
    snapshots: Vec<(u64, u64)>,
    lists: Lists,
}

#[derive(Clone, Copy)]
enum Abi {
    Bezout,
    Scalar,
    Digits,
    Int8Pair,
    Cycle,
    Intervals,
}

impl Abi {
    fn parse(name: &str) -> Option<Abi> {
        Some(match name {
            "u64-bezout" => Abi::Bezout,
            "i32-f64" => Abi::Scalar,
            "f64-digits-out" => Abi::Digits,
            "julia-int8-pair" => Abi::Int8Pair,
            "cyclic-constraint-rows" => Abi::Cycle,
            "interval-set-trace" => Abi::Intervals,
            _ => return None,
        })
    }

    fn domain(self) -> Option<u64> {
        match self {
            Abi::Scalar => Some(1 << 32),
            Abi::Int8Pair => Some(65_536),
            Abi::Cycle => Some(CYCLE_DOMAIN as u64),
            _ => None,
        }
    }

    /// The key one value maps to.
    fn key(self, value: &[u8], lists: &mut Lists) -> u128 {
        let text = String::from_utf8_lossy;
        match self {
            Abi::Bezout => {
                let ([a, b], n) = ints::<2>(value);
                assert_eq!(n, 2, "{}", text(value));
                ((a as u128) << 64) | b as u128
            }
            Abi::Scalar => {
                let ([q], _) = ints::<1>(value);
                (q + (1 << 31)) as u128
            }
            Abi::Digits => {
                let ([bits], _) = ints::<1>(value);
                bits as u128
            }
            Abi::Int8Pair => {
                let ([a, b], n) = ints::<2>(value);
                assert_eq!(n, 2, "{}", text(value));
                ((a + 128) * 256 + b + 128) as u128
            }
            Abi::Cycle => cycle_key(value),
            Abi::Intervals => {
                let key = hash128(value);
                let (xs, n) = ints::<16>(value);
                lists.by_len[n / 2].insert(key);
                for pair in xs[..n].chunks_exact(2) {
                    let index = ((pair[0] + 127) * 255 + pair[1] + 127) as usize;
                    lists.intervals[index / 64] |= 1 << (index % 64);
                }
                key
            }
        }
    }
}

/// The integers of a tagged value: each `"int":"N"`, in order.
fn ints<const N: usize>(value: &[u8]) -> ([i128; N], usize) {
    let mut out = [0i128; N];
    let (mut n, mut rest) = (0, value);
    while let Some(at) = memmem::find(rest, INT_TAG) {
        let from = at + INT_TAG.len();
        let to = memchr::memchr(b'"', &rest[from..]).expect("closed string") + from;
        out[n] = std::str::from_utf8(&rest[from..to])
            .expect("ASCII digits")
            .parse()
            .expect("an integer");
        n += 1;
        rest = &rest[to..];
    }
    (out, n)
}

/// A cycle's positions: even ones in `[1, 8]`, odd ones in `[-8, 0]`, four bits each.
fn cycle_key(value: &[u8]) -> u128 {
    let (xs, n) = ints::<8>(value);
    assert!(
        n == 2 || n == 4 || n == 6 || n == 8,
        "{}",
        String::from_utf8_lossy(value)
    );
    let key = (0..n).fold(0u128, |key, i| {
        let x = xs[i];
        let code = if i % 2 == 0 {
            assert!((1..=8).contains(&x), "{}", String::from_utf8_lossy(value));
            x - 1
        } else {
            assert!((-8..=0).contains(&x), "{}", String::from_utf8_lossy(value));
            x + 8
        };
        key | ((code as u128) << (4 * i))
    });
    CYCLE_BASE[n / 2] + key
}

/// Two passes with different constants: a 128-bit hash of the value text.
fn hash128(text: &[u8]) -> u128 {
    fn pass(text: &[u8], basis: u64, prime: u64) -> u64 {
        text.iter().fold(basis, |hash, &byte| {
            (hash ^ byte as u64).wrapping_mul(prime)
        })
    }
    (pass(text, 0xcbf2_9ce4_8422_2325, 0x100_0000_01b3) as u128)
        | ((pass(text, 0x9e37_79b9_7f4a_7c15, 0xff51_afd7_ed55_8ccd) as u128) << 64)
}

/// A row's `value` object; rows without one record an incident.
fn value_of(line: &[u8]) -> Option<&[u8]> {
    let start = memmem::find(line, b"\"value\":")? + 8;
    let end = memmem::find(&line[start..], b",\"original\":")? + start;
    Some(&line[start..end])
}

fn scan(abi: Abi, file: PathBuf, limit: Option<u64>) -> Seed {
    let path = file.display().to_string();
    let gzip = File::open(&file).unwrap_or_else(|error| panic!("{path}: {error}"));
    let mut lines = BufReader::with_capacity(
        1 << 20,
        MultiGzDecoder::new(BufReader::with_capacity(1 << 20, gzip)),
    );
    let mut seed = Seed {
        file,
        rows: 0,
        skipped: 0,
        set: Set::default(),
        last_new_row: 0,
        snapshots: Vec::new(),
        lists: Lists::new(),
    };
    let mut line = Vec::with_capacity(8192);
    while limit.is_none_or(|limit| seed.rows < limit) {
        line.clear();
        if lines.read_until(b'\n', &mut line).expect("read") == 0 {
            break;
        }
        let Some(value) = value_of(&line) else {
            seed.skipped += 1;
            continue;
        };
        let key = abi.key(value, &mut seed.lists);
        if seed.set.insert(key) {
            seed.last_new_row = seed.rows;
        }
        seed.rows += 1;
        if seed.rows % SNAPSHOT_ROWS == 0 {
            seed.snapshots.push((seed.rows, seed.set.len() as u64));
        }
    }
    seed.snapshots.push((seed.rows, seed.set.len() as u64));
    seed
}

/// The first snapshot row at which a file held `target` distinct inputs.
fn rows_to(snapshots: &[(u64, u64)], target: u64) -> Option<u64> {
    snapshots
        .iter()
        .find(|(_, distinct)| *distinct >= target)
        .map(|(rows, _)| *rows)
}

/// The size of the sorted list's distinct values.
fn distinct_sorted(values: &[u64]) -> usize {
    values.windows(2).filter(|pair| pair[0] != pair[1]).count() + usize::from(!values.is_empty())
}

/// What the union holds, beyond its size.
fn facets(abi: Abi, all: &Set, seeds: &[Seed]) -> Value {
    match abi {
        Abi::Bezout => {
            let mut keys = all.iter().copied().collect::<Vec<_>>();
            keys.sort_unstable();
            let mut seconds = keys.iter().map(|key| *key as u64).collect::<Vec<_>>();
            seconds.sort_unstable();
            let lengths = |value: u64| 64 - value.max(1).leading_zeros() as u8;
            let cells = keys
                .iter()
                .map(|key| (lengths((key >> 64) as u64), lengths(*key as u64)))
                .collect::<HashSet<(u8, u8)>>();
            json!({"distinct_first_arguments": distinct_sorted(&keys.iter().map(|key| (key >> 64) as u64).collect::<Vec<_>>()),
                   "distinct_second_arguments": distinct_sorted(&seconds),
                   "bit_length_cells": cells.len(), "bit_length_cells_total": 64 * 64})
        }
        Abi::Scalar => {
            let negative = all.iter().filter(|key| **key < (1 << 31)).count();
            let zero = all.contains(&(1 << 31));
            json!({"negative": negative, "zero": zero, "positive": all.len() - negative - usize::from(zero)})
        }
        Abi::Digits => {
            let mut per_exponent = vec![0u64; 2048];
            for key in all {
                per_exponent[(key >> 52) as usize] += 1;
            }
            json!({"per_exponent": &per_exponent[1..=2046],
                   "exponents_hit": per_exponent.iter().filter(|&&n| n > 0).count(),
                   "lowest_exponent_field": per_exponent.iter().position(|&n| n > 0),
                   "highest_exponent_field": per_exponent.iter().rposition(|&n| n > 0),
                   "most_in_one_exponent": per_exponent.iter().max()})
        }
        Abi::Int8Pair => Value::Null,
        Abi::Cycle => {
            let of_length = |n: usize| {
                all.iter()
                    .filter(|key| (CYCLE_BASE[n / 2]..CYCLE_BASE[n / 2 + 1]).contains(key))
                    .count()
            };
            json!({"distinct_by_length": {"2": of_length(2), "4": of_length(4), "6": of_length(6), "8": of_length(8)}})
        }
        Abi::Intervals => {
            let mut by_len = Vec::new();
            for len in 0..=8 {
                let mut merged = seeds[0].lists.by_len[len].clone();
                for seed in &seeds[1..] {
                    merged.extend(seed.lists.by_len[len].iter().copied());
                }
                by_len.push(merged.len());
            }
            let mut intervals = seeds[0].lists.intervals.clone();
            for seed in &seeds[1..] {
                for (word, other) in intervals.iter_mut().zip(&seed.lists.intervals) {
                    *word |= other;
                }
            }
            json!({"distinct_by_length": by_len,
                   "distinct_intervals": intervals.iter().map(|word| word.count_ones() as u64).sum::<u64>(),
                   "intervals_total": INTERVAL_DOMAIN})
        }
    }
}

fn report(abi: Abi, name: &str, limit: Option<u64>, seeds: Vec<Seed>, started: Instant) -> Value {
    let mut all = seeds[0].set.clone();
    for seed in &seeds[1..] {
        all.extend(seed.set.iter().copied());
    }
    let per_seed = |seed: &Seed| {
        let target = |fraction: f64| {
            rows_to(
                &seed.snapshots,
                (seed.set.len() as f64 * fraction).ceil() as u64,
            )
        };
        let directory = seed
            .file
            .parent()
            .and_then(|dir| dir.parent())
            .and_then(|dir| dir.file_name())
            .map(|name| name.to_string_lossy().into_owned());
        json!({"directory": directory, "rows": seed.rows, "skipped": seed.skipped, "distinct": seed.set.len(),
               "last_new_row": seed.last_new_row, "rows_to_half": target(0.5), "rows_to_90": target(0.9),
               "rows_to_99": target(0.99),
               "snapshots": seed.snapshots.iter().map(|(rows, distinct)| json!([rows, distinct])).collect::<Vec<_>>() })
    };
    let domain = abi.domain();
    json!({"abi": name, "limit": limit, "seeds": seeds.iter().map(per_seed).collect::<Vec<_>>(),
           "rows": seeds.iter().map(|seed| seed.rows).sum::<u64>(), "distinct": all.len(),
           "sum_of_seed_distinct": seeds.iter().map(|seed| seed.set.len()).sum::<usize>(),
           "domain": domain, "coverage": domain.map(|domain| all.len() as f64 / domain as f64),
           "facets": facets(abi, &all, &seeds), "seconds": started.elapsed().as_secs_f64()})
}

fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let (limit, args) = match args.first().map(String::as_str) {
        Some("--limit") => (Some(args[1].parse().expect("--limit N")), &args[2..]),
        _ => (None, &args[..]),
    };
    let name = args[0].clone();
    let abi = Abi::parse(&name).unwrap_or_else(|| panic!("unknown ABI {name}"));
    let started = Instant::now();
    let seeds = thread::scope(|scope| {
        args[1..]
            .iter()
            .map(|file| scope.spawn(move || scan(abi, PathBuf::from(file), limit)))
            .collect::<Vec<_>>()
            .into_iter()
            .map(|handle| handle.join().expect("scan"))
            .collect()
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&report(abi, &name, limit, seeds, started)).expect("JSON")
    );
}
