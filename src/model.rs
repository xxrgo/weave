//! Shared evidence contract for the terminal, JSON clients and inspection views.
use serde::{Deserialize, Serialize};

pub const SCHEMA: u8 = 1;
pub(crate) const WITHHELD: &str = "selected source withheld by sensitive-input protection";
pub const MAX_EVIDENCE: usize = 8;

/// Reported, non-overlapping elapsed times. Integer microseconds keep a
/// target comparison exact, including at sub-millisecond boundaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SerialTiming {
    pub total_us: u64,
    pub part_us: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_us: Option<u64>,
}

impl SerialTiming {
    /// Parse after CLI processing so a malformed observation is never echoed
    /// in a value-parser diagnostic. Keep the original three-value contract.
    pub fn supplied(
        serial: Option<&str>,
        split: Option<&str>,
    ) -> Result<Option<Self>, &'static str> {
        let (s, targeted) = match (serial, split) {
            (None, None) => return Ok(None),
            (Some(s), None) => (s, true),
            (None, Some(s)) => (s, false),
            _ => return Err("supply one serial observation"),
        };
        fn micros(text: &str) -> Option<u64> {
            let (whole, fraction) = text.trim().split_once('.').unwrap_or((text.trim(), ""));
            if fraction.len() > 3
                || !whole
                    .bytes()
                    .chain(fraction.bytes())
                    .all(|b| b.is_ascii_digit())
            {
                return None;
            }
            let sub = if fraction.is_empty() {
                0
            } else {
                fraction.parse::<u64>().ok()? * 10u64.pow(3 - fraction.len() as u32)
            };
            whole
                .parse::<u64>()
                .ok()?
                .checked_mul(1000)?
                .checked_add(sub)
        }
        let bad = "expected --split-ms TOTAL,PART or --serial-ms TOTAL,PART,TARGET in milliseconds with at most three decimals. Part must be within total. Total and any target must be positive";
        let mut parts = s.split(',').map(micros);
        let t = Self {
            total_us: parts.next().flatten().ok_or(bad)?,
            part_us: parts.next().flatten().ok_or(bad)?,
            target_us: targeted
                .then(|| parts.next().flatten().ok_or(bad))
                .transpose()?,
        };
        (parts.next().is_none() && t.valid())
            .then_some(Some(t))
            .ok_or(bad)
    }
}

/// An exact upper bound relative to the reported time, never a prediction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ratio {
    pub numerator: u64,
    pub denominator: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimeBound {
    #[serde(flatten)]
    pub timing: SerialTiming,
    pub floor_us: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outside_needed_us: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_speedup: Option<Ratio>,
    pub evidence_index: usize,
}

impl SerialTiming {
    pub fn valid(self) -> bool {
        const MAX_EXACT: u64 = (1 << 53) - 1;
        self.total_us > 0
            && self.total_us <= MAX_EXACT
            && self.target_us.is_none_or(|n| (1..=MAX_EXACT).contains(&n))
            && self.part_us <= self.total_us
    }
    pub fn bound(self, index: usize) -> TimeBound {
        let floor_us = self.total_us.saturating_sub(self.part_us);
        TimeBound {
            timing: self,
            floor_us,
            outside_needed_us: self.target_us.map(|n| floor_us.saturating_sub(n)),
            max_speedup: (self.target_us.is_none() && floor_us != 0).then_some(Ratio {
                numerator: self.total_us,
                denominator: floor_us,
            }),
            evidence_index: index,
        }
    }
}

impl TimeBound {
    pub fn summary(self) -> String {
        fn ms(n: u64) -> String {
            format!("{}.{:03}", n / 1000, n % 1000)
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string()
        }
        let t = self.timing;
        let total = ms(t.total_us);
        let part = ms(t.part_us);
        let floor = ms(self.floor_us);
        let Some(goal) = t.target_us else {
            let limit = if self.floor_us == 0 {
                "no finite speedup bound".to_owned()
            } else {
                // Round upwards so the displayed ceiling never understates it.
                let thousandths = (1000 * t.total_us).div_ceil(self.floor_us);
                format!("at most {}× the original rate", ms(thousandths))
            };
            return format!(
                "Removing all {part} ms of this step from {total} ms would leave {floor} ms with other work fixed ({limit})."
            );
        };
        let target = ms(goal);
        if t.total_us <= goal {
            return format!(
                "The reported {total} ms already meets the {target} ms target on this workload."
            );
        }
        if let Some(needed) = self.outside_needed_us.filter(|n| *n > 0) {
            format!(
                "Removing all {part} ms of this step from {total} ms would leave {floor} ms. The {target} ms target needs at least {} ms saved elsewhere.",
                ms(needed)
            )
        } else {
            format!(
                "The reported {total} ms must fall by {} ms to reach {target} ms. The selected step accounts for {part} ms. Removing it entirely would leave {floor} ms.",
                ms(t.total_us - goal)
            )
        }
    }
    pub fn check(self) -> &'static str {
        if self.timing.target_us.is_none() {
            return if self.floor_us == 0 {
                "Measure the whole operation with the replacement. Check for shifted work, errors and effects."
            } else {
                "The split cannot locate the remaining cost. Trace it on this workload. Which part could disappear while preserving the outcome?"
            };
        }
        if self
            .timing
            .target_us
            .is_some_and(|goal| self.timing.total_us <= goal)
        {
            "Repeat the representative workload and check the slow cases before spending more effort."
        } else if self.outside_needed_us.is_some_and(|n| n > 0) {
            "Verify the serial split. Trace the largest contributor outside this step before optimizing its internals."
        } else {
            "Measure the end-to-end result with the work omitted in a controlled trial. Check output, errors and effects before relying on that route."
        }
    }
    pub const ASSUMPTION: &'static str = "Reported times must describe one serial critical path. Parallel overlap or changes to other work invalidate this bound.";
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Coverage {
    /// File admission by pack, independent of recovery or route completeness.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub packs: std::collections::BTreeMap<crate::facts::Pack, usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpp: Option<CppCoverage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<ScopeCoverage>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub excluded: std::collections::BTreeMap<String, usize>,
    pub files: usize,
    pub text_files: usize,
    pub syntax_files: usize,
    pub bytes: usize,
    pub skipped: usize,
    pub reasons: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeCoverage {
    /// File admission by pack, independent of recovery or route completeness.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub packs: std::collections::BTreeMap<crate::facts::Pack, usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stops: Vec<RouteStop>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
    pub intact: usize,
    pub local_cpp: usize,
    pub documents: usize,
    pub unparsed: usize,
    pub incomplete: usize,
    pub usable_functions: usize,
    pub skipped_functions: usize,
    #[serde(default)]
    pub conditional_functions: usize,
    #[serde(default)]
    pub declaration_files: usize,
    #[serde(default)]
    pub test_source_files: usize,
    #[serde(default)]
    pub test_call_sites: usize,
    #[serde(default)]
    pub assertion_sites: usize,
    #[serde(default)]
    pub test_definitions: usize,
    pub entry: Option<String>,
    pub gaps: Vec<Gap>,
    pub omitted: usize,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gap {
    pub path: String,
    pub line: Option<u32>,
    pub reason: String,
    #[serde(default)]
    pub next: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RouteStop {
    pub at: Evidence,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub via: Option<Evidence>,
    pub reason: String,
    pub next: String,
}

impl Coverage {
    pub(crate) fn exclude(&mut self, reason: &str) {
        self.skipped += 1;
        *self.excluded.entry(reason.to_owned()).or_default() += 1;
    }

    pub fn note(&mut self, reason: &str) {
        if !self.reasons.iter().any(|r| r == reason) {
            self.reasons.push(reason.to_owned());
            self.reasons.sort();
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub path: String,
    pub line: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
    pub basis: String,
    pub symbol: String,
    pub role: String,
    /// BLAKE3 of the exact bytes from which this observation was extracted.
    pub digest: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedGoal {
    pub intent_id: crate::foundations::IntentId,
    pub reason: String,
    pub decision_ref: Option<String>,
    pub recorded_snapshot: String,
    pub must_hold: Option<String>,
    pub operation: Option<String>,
    pub behavior_state: crate::foundations::State,
    pub checks: Vec<Evidence>,
    pub check_changed: bool,
    pub other_input_changed: bool,
    pub goal: String,
    pub record_id: String,
    pub check: String,
    pub other_inputs: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SharedPremise {
    pub premise_id: Option<crate::foundations::PremiseId>,
    pub link: String,
    pub recorded_digest: String,
    /// Present when the shared reminder compares against a later check.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_digest: Option<String>,
    pub source: Evidence,
    pub changed: bool,
    pub goal_count: usize,
    pub goals: Vec<SharedGoal>,
}

/// A current report attached to one observed entry, never an inferred
/// relationship between reported premises.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Affected {
    pub record_id: String,
    pub intent_id: crate::foundations::IntentId,
    pub goal: String,
    pub must_hold: Option<String>,
    pub reason: String,
    pub alternative: Option<String>,
    pub caveat: Option<String>,
    pub revisit: Option<String>,
    pub check: String,
    pub entry: Evidence,
    pub tests: Vec<Evidence>,
}

/// References into a live finding and an independently resolved report.
/// The join means "the cited source overlaps", never "this caused the goal".
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceLink {
    pub live: usize,
    pub recorded: usize,
}

/// A caller-reported check against selected inputs. A current result
/// confirms matching evidence only. Weave never runs the supplied check.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recheck {
    pub id: String,
    pub record_id: String,
    pub snapshot: String,
    pub standing: String,
    pub result: String,
    pub observation: String,
    pub state: String,
    pub evidence: Vec<Evidence>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Connection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recheck: Option<Recheck>,
    pub record_id: String,
    pub standing: String,
    pub links: Vec<SourceLink>,
    pub foundations: crate::foundations::Foundations,
    pub evidence: Vec<Evidence>,
    pub check: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_bound: Option<TimeBound>,
}

/// Positions are one-based, as shown in the terminal. Each reader cites a
/// contiguous triple in the finding (unpack and test, true use, other use).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputComparison {
    pub width: usize,
    pub tested: usize,
    pub used: Vec<usize>,
    pub readers: Vec<OutputReader>,
}

impl OutputComparison {
    pub(crate) fn different_uses(&self) -> bool {
        matches!(self.readers.as_slice(), [a,b]
            if a.then_use != b.then_use || a.other_use != b.other_use)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputReader {
    pub test_index: usize,
    pub then_use: crate::facts::BranchUse,
    pub other_use: crate::facts::BranchUse,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_use: Option<Box<OutputComparison>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recheck: Option<Recheck>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub connections: Vec<Connection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub affected: Vec<Affected>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_bound: Option<TimeBound>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foundations: Option<Box<crate::foundations::Foundations>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shared: Option<SharedPremise>,
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub record_id: Option<String>,
    pub kind: String,
    pub standing: String,
    pub summary: String,
    pub alternative: String,
    pub objection: String,
    pub check: String,
    pub evidence: Vec<Evidence>,
}

impl Finding {
    /// Concrete work relationships that can support a stronger experiment
    /// than a single unbound call, in an entry, route or compact report.
    pub(crate) fn work_experiment(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "growth"
                | "ordering"
                | "amplification"
                | "selection"
                | "demand"
                | "scan"
                | "batch"
                | "rebuild"
                | "drain"
                | "overlap"
        )
    }

    pub fn finish(mut self) -> Self {
        self.evidence.truncate(MAX_EVIDENCE);
        let mut hash = blake3::Hasher::new();
        hash.update(self.kind.as_bytes());
        if let Some(bound) = self.time_bound {
            let t = bound.timing;
            for n in [
                t.total_us,
                t.part_us,
                // Zero cannot be supplied. Preserve all previous identifiers.
                t.target_us.unwrap_or_default(),
                bound.evidence_index as u64,
            ] {
                hash.update(&n.to_le_bytes());
            }
        }
        if let Some(id) = &self.record_id {
            hash.update(id.as_bytes());
        }
        for result in self
            .recheck
            .iter()
            .chain(self.connections.iter().filter_map(|c| c.recheck.as_ref()))
        {
            hash.update(result.id.as_bytes());
            hash.update(result.state.as_bytes());
            for e in &result.evidence {
                hash.update(e.role.as_bytes());
                hash.update(&e.line.to_le_bytes());
            }
        }
        if let Some(shared) = &self.shared {
            if let Some(digest) = &shared.checked_digest {
                hash.update(digest.as_bytes());
            }
            for goal in &shared.goals {
                hash.update(goal.record_id.as_bytes());
            }
            hash.update(&shared.goal_count.to_le_bytes());
        }
        for c in &self.connections {
            hash.update(c.record_id.as_bytes());
            hash.update(c.standing.as_bytes());
            for e in &c.evidence {
                hash.update(e.role.as_bytes());
                hash.update(&e.line.to_le_bytes());
            }
            for link in &c.links {
                hash.update(&(link.live as u32).to_le_bytes());
                hash.update(&(link.recorded as u32).to_le_bytes());
            }
        }
        for goal in &self.affected {
            hash.update(goal.record_id.as_bytes());
            hash.update(goal.entry.digest.as_bytes());
            hash.update(&goal.entry.line.to_le_bytes());
        }
        for e in &self.evidence {
            for s in [&e.path, &e.role, &e.digest, &e.symbol] {
                hash.update(s.as_bytes());
                hash.update(&[0]);
            }
            hash.update(&e.line.to_le_bytes());
            hash.update(&e.column.unwrap_or(0).to_le_bytes());
            if let Some(rev) = &e.revision {
                hash.update(rev.as_bytes());
            }
        }
        self.id = hash.finalize().to_hex()[..16].to_owned();
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Observation {
    pub metric: String,
    pub check: String,
    pub follow_up: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<Evidence>,
}

/// The check and obligations refer to the baseline. Any proposed
/// call or change is explicitly marked. No check runs in a projection.
#[derive(Debug, Serialize)]
pub struct Challenge {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<Evidence>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<BranchChange>,
    pub previous: String,
    pub reason: &'static str,
    pub at: Evidence,
    pub next: &'static str,
    pub check: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub obligations: Vec<Obligation>,
}

/// The old guard and displaced definition are baseline references.
/// The proposed call and selected declaration belong to the overlay.
#[derive(Debug, Serialize)]
pub struct BranchChange {
    pub guard: Evidence,
    pub displaced: Evidence,
    pub proposed_call: Evidence,
    pub selected: Evidence,
}

#[derive(Debug, Serialize)]
pub struct ProposedUse {
    pub call: Evidence,
    pub target: Evidence,
}

#[derive(Debug, Serialize)]
pub struct Obligation {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proposed_use: Option<ProposedUse>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alternative: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocker: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caveat: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revisit: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changed: Vec<Evidence>,
    pub record_id: String,
    pub must_hold: Option<String>,
    pub check: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Follow {
    /// Named import and re-export sites that establish the target.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub via: Vec<Evidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub also_from: Option<Evidence>,
    pub relation: String,
    pub anchor: String,
    pub from: Evidence,
    pub to: Evidence,
}
/// Component declarations come from a supplied map. A folder alone gives
/// navigation, never a purpose or a policy.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AreaRule {
    pub entity: String,
    pub statement: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub when: Vec<Condition>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bounds: Vec<RuleBound>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}
/// A condition in a declaration. Supplying a map never establishes the
/// project's active configuration, including its default.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Condition {
    pub config: String,
    pub any_of: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleBound {
    pub measure: String,
    pub op: String,
    pub limit: serde_json::Number,
    pub unit: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeclaredLink {
    pub kind: String,
    pub to: String,
}
/// A declaration supplied by a caller. It is never a verified implementation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Contract {
    pub id: String,
    pub kind: String,
    pub statement: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scope: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub at: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tests: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub because: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternatives: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relations: Vec<DeclaredLink>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub when: Vec<Condition>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bounds: Vec<RuleBound>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pre: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub post: Vec<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub errors: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub purposes: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "empty_count")]
    pub omitted_code: usize,
    #[serde(default, skip_serializing_if = "empty_count")]
    pub omitted_tests: usize,
}
fn empty_count(n: &usize) -> bool {
    *n == 0
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoundContract {
    #[serde(flatten)]
    pub declaration: Contract,
    pub changed: usize,
    pub missing: usize,
    pub changed_refs: Vec<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AreaLabel {
    pub id: String,
    pub basis: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forbids: Vec<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub reasons: std::collections::BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<AreaRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub inherited: std::collections::BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AreaLink {
    /// Named import and re-export sites that establish the target.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub via: Vec<Evidence>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpp: Option<Box<CppProof>>,
    pub from_area: String,
    pub to_area: String,
    pub from: String,
    pub line: u32,
    pub to: String,
    pub kind: String,
    pub restricted: bool,
}

/// The full report and all earlier attempts remain available by record ID.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MappedGoal {
    pub record_id: String,
    pub goal: String,
    pub intent_id: String,
    pub active: bool,
    pub attempts: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub premise: Option<String>,
    pub state: String,
    pub entries: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub must_hold: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternative: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caveat: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revisit: Option<String>,
    pub check: String,
    pub tests: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_result: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AreaRoute {
    pub direction: String,
    pub steps: Vec<AreaLink>,
    pub area: AreaLabel,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub goals: Vec<MappedGoal>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contracts: Vec<BoundContract>,
}
/// A declared relation, independent of syntax or observed execution.
/// Only currently resolvable references can be printed as anchors.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionStep {
    pub id: String,
    pub relation: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test: Option<String>,
    pub conditional: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionBranch {
    pub steps: Vec<DecisionStep>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peer: Option<DecisionStep>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reconsider {
    pub decision: String,
    pub alternative: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub when: Vec<Condition>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bounds: Vec<RuleBound>,
    pub steps: Vec<DecisionStep>,
    /// An independent relation *into* the last step, never a call from it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peer: Option<DecisionStep>,
    /// A distinct declared path to a different live check or reader.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other: Option<DecisionBranch>,
    pub limited: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectContext {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub transient: bool,
    pub entry: String,
    pub area: AreaLabel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<AreaRoute>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub contracts: Vec<BoundContract>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reconsider: Option<Reconsider>,
    pub limited: bool,
}

/// Counts supplied for a single workload. Locations live in the investigation
/// so no unverified path, source text or external tool payload is echoed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Work {
    pub made: u64,
    pub used: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Branch {
    pub line: u32,
    pub yes: u64,
    pub no: u64,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reported {
    pub calls: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub work: Option<Work>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<Branch>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpp_data: Option<Box<CppData>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpp_build: Option<Box<ReportedBuild>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpp: Option<Box<CppNavigation>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reported: Option<Reported>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<ProjectContext>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub follow: Vec<Follow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub investigation: Option<Observation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_observation: Option<Observation>,
    pub schema: u8,
    pub status: String,
    pub mode: String,
    pub snapshot: String,
    pub coverage: Coverage,
    pub findings: Vec<Finding>,
}

impl Report {
    pub fn new(mode: &str, snapshot: &str, coverage: Coverage, findings: Vec<Finding>) -> Self {
        let status = if !coverage.reasons.is_empty() {
            "partial"
        } else if findings.is_empty() {
            "no_match"
        } else {
            "found"
        };
        Self {
            cpp: None,
            cpp_data: None,
            cpp_build: None,
            reported: None,
            context: None,
            next_observation: None,
            investigation: None,
            follow: vec![],
            schema: SCHEMA,
            status: status.to_owned(),
            mode: mode.to_owned(),
            snapshot: snapshot.to_owned(),
            coverage,
            findings,
        }
    }
}

/// Keep source-controlled labels on one bounded line, including in a terminal.
pub fn compact(s: &str, max: usize) -> String {
    let mut s = s.chars().filter(|c| !c.is_control() && !matches!(c,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    ));
    let mut out: String = s.by_ref().take(max).collect();
    if s.next().is_some() {
        out.push('…');
    }
    out
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CppCoverage {
    #[serde(default)]
    pub data_limited_files: usize,
    #[serde(default)]
    pub file_kinds: std::collections::BTreeMap<String, usize>,
    pub files: usize,
    pub syntax_files: usize,
    pub text_files: usize,
    pub test_files: usize,
    pub definitions: usize,
    pub test_definitions: usize,
    pub declarations: usize,
    pub call_sites: usize,
    pub assertion_sites: usize,
    pub test_call_sites: usize,
    pub deferred_calls: usize,
    pub guarded_calls: usize,
    pub unavailable: usize,
    pub variant_functions: usize,
    pub unsupported_declarators: usize,
    pub partial_files: usize,
    pub guarded_definitions: usize,
    pub build_dependent_calls: usize,
}
#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CppNavigation {
    pub selected: String,
    pub unresolved_sites: Vec<CppUnresolved>,
    pub overloads: Vec<String>,
    pub callers: Vec<CppRoute>,
    pub callees: Vec<CppRoute>,
    pub unresolved: std::collections::BTreeMap<String, usize>,
    pub omitted: usize,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CppRoute {
    pub from: String,
    pub line: u32,
    pub to: String,
    #[serde(flatten)]
    pub proof: CppProof,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CppProof {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_guard: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guard_line: Option<u32>,
    pub caller: String,
    pub callee: String,
    pub column: u32,
    pub expression_line: u32,
    pub expression_column: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub receiver_declaration: Option<String>,
    pub basis: String,
    pub test: bool,
    pub deferred: bool,
    pub guarded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub receiver_line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub declaration: Option<String>,
    pub checks: Vec<CppWitness>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CppWitness {
    pub kind: String,
    pub line: u32,
    pub column: u32,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CppUnresolved {
    pub name: String,
    pub line: u32,
    pub column: u32,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CppData {
    pub category: String,
    pub basis: String,
    pub limited: bool,
    pub sites: Vec<CppDataSite>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CppDataSite {
    pub path: String,
    pub line: u32,
    pub end: u32,
    pub kind: String,
    pub name: String,
    pub test: bool,
    pub conditional: bool,
    pub guard: Option<u32>,
    pub condition: Option<String>,
    pub preview: String,
}
/// The input schema has no way to assert verification. Only the client
/// constructs this envelope, and no compiler is invoked by a scan.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportedBuild {
    pub verified: bool,
    pub claim: CppBuild,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CppBuild {
    pub version: u8,
    pub compiler: String,
    pub config: String,
    pub snapshot: String,
    pub source: String,
    pub line: u32,
    pub column: u32,
    pub target: String,
    pub start: u32,
    pub end: u32,
}
