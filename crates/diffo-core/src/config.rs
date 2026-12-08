//! A target directory's `diffo.toml` and `compare.toml`.
//!
//! People or agents write these files, so reading them is strict. A table the
//! tool does not know is refused, because ignoring it would run something
//! other than what the file says. The one exception is a side's build record
//! (tag, build command, build time and memory), which is kept as written.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::process::{STARTUP_TIMEOUT, Worker};

/// A target file that could not be read or does not make sense.
#[derive(Debug)]
pub struct ConfigError {
    pub file: PathBuf,
    pub message: String,
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}: {}", self.file.display(), self.message)
    }
}

impl std::error::Error for ConfigError {}

/// Everything specific to one evaluated project.
#[derive(Debug)]
pub struct Target {
    pub dir: PathBuf,
    pub manifest: Manifest,
    pub policy: Policy,
}

fn read_config<T>(
    path: PathBuf,
    parse: impl FnOnce(&str) -> Result<T, String>,
) -> Result<T, ConfigError> {
    std::fs::read_to_string(&path)
        .map_err(|error| error.to_string())
        .and_then(|text| parse(&text))
        .map_err(|message| ConfigError {
            file: path,
            message,
        })
}

impl Target {
    /// Reads `diffo.toml` and `compare.toml` from `dir`.
    pub fn load(dir: &Path) -> Result<Target, ConfigError> {
        let manifest = Manifest::load(dir)?;
        let policy = read_config(dir.join("compare.toml"), |text| {
            Policy::from_toml(text, &manifest)
        })?;
        Ok(Target {
            dir: dir.to_path_buf(),
            manifest,
            policy,
        })
    }

    /// The original-side driver. Like every worker, it runs in the target directory.
    pub fn original(&self) -> Worker {
        Worker::new(&self.manifest.original.run, &self.dir).with_startup_timeout(STARTUP_TIMEOUT)
    }

    /// The Lean adapter.
    pub fn lean(&self) -> Worker {
        Worker::new(&self.manifest.lean.run, &self.dir).with_startup_timeout(STARTUP_TIMEOUT)
    }

    /// The optional instrumented Lean adapter for edge-guided fuzzing.
    pub fn lean_coverage(&self) -> Option<Worker> {
        Some(
            Worker::new(self.manifest.lean.coverage_run.as_ref()?, &self.dir)
                .with_startup_timeout(STARTUP_TIMEOUT),
        )
    }

    pub fn generator(&self, name: &str) -> Option<Worker> {
        Some(
            Worker::new(self.manifest.generators.get(name)?, &self.dir)
                .with_startup_timeout(STARTUP_TIMEOUT),
        )
    }
}

/// `diffo.toml`: the two pinned sides, the generators, and the test units.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub original: Side,
    #[serde(deserialize_with = "deserialize_lean_side")]
    pub lean: Side,
    /// Each generator's command line, by name.
    pub generators: BTreeMap<String, Vec<String>>,
    #[serde(rename = "unit", default)]
    pub units: Vec<Unit>,
}

/// One side of the comparison, pinned to a commit.
#[derive(Clone, Debug, Deserialize)]
pub struct Side {
    pub repo: String,
    /// A full commit hash. A tag or a branch can move, so it is not a pin.
    pub commit: String,
    /// The command line of the worker, relative to the target directory.
    pub run: Vec<String>,
    /// Optional command line for an instrumented worker; used only for Lean.
    #[serde(skip)]
    pub coverage_run: Option<Vec<String>>,
    /// The build record. Kept for people; the tool does not interpret it.
    #[serde(flatten)]
    pub other: BTreeMap<String, toml::Value>,
}

fn deserialize_lean_side<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Side, D::Error> {
    // Only Lean reserves this key; on the original side it is still opaque metadata.
    let mut side = Side::deserialize(deserializer)?;
    if let Some(command) = side.other.remove("coverage_run") {
        side.coverage_run = Some(
            command
                .try_into()
                .map_err(|error| serde::de::Error::custom(format!("[lean] coverage_run: {error}")))?,
        );
    }
    Ok(side)
}

/// One theorem under test.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Unit {
    /// The short name that generators and the policy use.
    pub name: String,
    /// The full Lean name that the driver and the adapter are asked about.
    pub theorem: String,
}

impl Manifest {
    /// Reads the target manifest without requiring a comparison policy.
    pub fn load(dir: &Path) -> Result<Self, ConfigError> {
        read_config(dir.join("diffo.toml"), Self::from_toml)
    }

    pub fn from_toml(text: &str) -> Result<Manifest, String> {
        let manifest: Manifest = toml::from_str(text).map_err(|error| error.to_string())?;
        for (label, side) in [("original", &manifest.original), ("lean", &manifest.lean)] {
            if side.run.is_empty() {
                return Err(format!("[{label}] run is empty"));
            }
            let commit = &side.commit;
            if commit.len() != 40
                || !commit
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            {
                return Err(format!(
                    "[{label}] commit {commit:?} is not a full 40-digit hash"
                ));
            }
        }
        if let Some(command) = &manifest.lean.coverage_run
            && command.first().is_none_or(String::is_empty)
        {
            return Err("[lean] coverage_run has no program".to_string());
        }
        if let Some((name, _)) = manifest
            .generators
            .iter()
            .find(|(_, command)| command.is_empty())
        {
            return Err(format!("generator {name} has no command"));
        }
        if manifest.units.is_empty() {
            return Err("no [[unit]] is listed".to_string());
        }
        let (mut names, mut theorems) = (BTreeSet::new(), BTreeSet::new());
        for unit in &manifest.units {
            if unit.name.is_empty() || unit.theorem.is_empty() {
                return Err("a [[unit]] has an empty name or theorem".to_string());
            }
            if !names.insert(&unit.name) {
                return Err(format!("two units are named {}", unit.name));
            }
            if !theorems.insert(&unit.theorem) {
                return Err(format!("two units test {}", unit.theorem));
            }
        }
        Ok(manifest)
    }

    pub fn unit(&self, name: &str) -> Option<&Unit> {
        self.units.iter().find(|unit| unit.name == name)
    }
}

/// `compare.toml`: when two answers count as the same.
///
/// Results are equal only if they match exactly. The design sketches named
/// rules that relax this; none exists yet, and a file that has one is refused.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub comparison: Comparison,
    /// For each unit, the errors the original may answer with as a result.
    /// An error outside this list is not a result, it is an incident.
    pub declared_errors: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Comparison {
    pub values: Rule,
    pub errors: Rule,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rule {
    /// The whole tagged value, or the whole error text, must be the same.
    Exact,
}

impl Policy {
    /// Reads a policy and checks it against the units it has to cover.
    pub fn from_toml(text: &str, manifest: &Manifest) -> Result<Policy, String> {
        let policy: Policy = toml::from_str(text).map_err(|error| error.to_string())?;
        for unit in &manifest.units {
            if !policy.declared_errors.contains_key(&unit.name) {
                return Err(format!(
                    "declared_errors has no entry for unit {}",
                    unit.name
                ));
            }
        }
        for (unit, errors) in &policy.declared_errors {
            if manifest.unit(unit).is_none() {
                return Err(format!("declared_errors names {unit}, which is not a unit"));
            }
            if let Some(name) = errors.iter().find(|name| !is_identifier(name)) {
                return Err(format!(
                    "declared_errors.{unit}: {name:?} is not a bare error name"
                ));
            }
        }
        Ok(policy)
    }
    /// Whether the original's policy allows `name` as a result for `unit`.
    pub fn driver_declares(&self, unit: &str, name: &str) -> bool {
        self.declared_errors
            .get(unit)
            .is_some_and(|names| names.iter().any(|declared| declared == name))
    }
}

/// A Python identifier, which is what `str.isidentifier` accepts and what the
/// pilot demands of an error name: an XID_Start character or underscore
/// first, then XID_Continue characters.
///
/// Caveat: the `unicode-ident` tables are one Unicode revision, while the
/// workspace Python's `unicodedata` may be another, so a non-ASCII name could
/// be classified differently across revisions. Error names in practice are
/// ASCII, where the two always agree; chasing version-exactness across
/// Unicode revisions is not worth it.
pub(crate) fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first == '_' || unicode_ident::is_xid_start(first) => {}
        _ => return false,
    }
    chars.all(|c| c == '_' || unicode_ident::is_xid_continue(c))
}
