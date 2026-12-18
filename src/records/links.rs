//! Map optional interpretation to individually revalidated anchors. No disk reads.
use super::{Record, valid};
use crate::{foundations::*, model::Evidence, snapshot::Snapshot};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};

/// These are additions to the v1 envelope. Old records remain byte-for-byte
/// valid without a declaration, and never acquire an explicit dependency.
#[derive(Clone, Default, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Declaration {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<crate::model::SerialTiming>,
    pub intent_id: Option<IntentId>,
    pub structure: Option<String>,
    pub must_hold: Option<String>,
    pub may_improve: Option<String>,
    pub measure: Option<String>,
    pub operation: Option<String>,
    pub decision: Option<String>,
    pub why: Option<String>,
    pub decision_ref: Option<String>,
    pub premise: Option<PremiseId>,
    pub premise_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternative_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_at: Option<String>,
    pub behavior_at: Option<String>,
    pub intent_at: Option<String>,
    pub inputs: Vec<usize>,
}

fn key_ok(key: &str) -> bool {
    (1..=80).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

fn id(prefix: &str, value: &str) -> String {
    format!(
        "{prefix}-{}",
        &blake3::hash(value.as_bytes()).to_hex()[..16]
    )
}

impl Declaration {
    pub fn extra_sources(&self) -> impl Iterator<Item = &String> {
        [
            &self.premise_at,
            &self.behavior_at,
            &self.intent_at,
            &self.alternative_at,
            &self.handoff_at,
        ]
        .into_iter()
        .flatten()
    }

    pub(super) fn valid_for(&self, r: &Record) -> bool {
        self.serial.is_none_or(|t| {
            t.valid() && self.inputs.len() == 1 && r.anchors.iter().any(|a| a.check)
        }) && self.intent_id.as_ref().is_none_or(|v| key_ok(&v.0))
            && self.premise.as_ref().is_none_or(|v| key_ok(&v.0))
            && self.premise.is_some() == self.premise_at.is_some()
            && !self.inputs.is_empty()
            && self.inputs.len() <= r.anchors.len()
            && self
                .inputs
                .iter()
                .all(|&n| r.anchors.get(n).is_some_and(|a| !a.check))
            && self.alternative_at.as_ref().is_none_or(|s| {
                s.split_once(':')
                    .is_some_and(|(_, selector)| !selector.is_empty())
            })
            && self.extra_sources().all(|s| r.index_of(s).is_some())
            && [
                &self.structure,
                &self.must_hold,
                &self.may_improve,
                &self.measure,
                &self.operation,
                &self.decision,
                &self.why,
                &self.decision_ref,
            ]
            .into_iter()
            .flatten()
            .all(|s| valid(s, 240))
    }
}

impl Record {
    pub(super) fn alternative_index(&self) -> Option<usize> {
        self.index_of(self.declaration.as_ref()?.alternative_at.as_deref()?)
    }

    fn index_of(&self, location: &str) -> Option<usize> {
        let (path, selector) = location.split_once(':').unwrap_or((location, ""));
        let path = path.replace('\\', "/");
        self.anchors
            .iter()
            .position(|a| !a.check && a.path == path && a.selector == selector)
    }

    pub fn declare(mut self, mut declaration: Declaration, primary: &[String]) -> Result<Self> {
        if declaration == Declaration::default() {
            return Ok(self);
        }
        if declaration.premise.is_some() && declaration.premise_at.is_none() {
            ensure!(
                primary.len() == 1,
                "choose one --premise-at for a shared premise with several inputs"
            );
            declaration.premise_at = Some(primary[0].clone());
        }
        for p in [
            &mut declaration.premise_at,
            &mut declaration.alternative_at,
            &mut declaration.handoff_at,
            &mut declaration.behavior_at,
            &mut declaration.intent_at,
        ]
        .into_iter()
        .flatten()
        {
            let (path, selector) = p.split_once(':').unwrap_or((p, ""));
            let path = path.replace('\\', "/");
            *p = if selector.is_empty() {
                path
            } else {
                format!("{path}:{selector}")
            };
        }
        for p in primary {
            declaration
                .inputs
                .push(self.index_of(p).context("missing primary source")?);
        }
        declaration.inputs.sort_unstable();
        declaration.inputs.dedup();
        ensure!(
            declaration.valid_for(&self),
            "invalid report. Use short single lines and IDs with letters, numbers, dots, underscores or hyphens"
        );
        self.declaration = Some(declaration);
        self.id = self.fingerprint()?;
        Ok(self)
    }

    pub fn intent_id(&self) -> IntentId {
        self.declaration
            .as_ref()
            .and_then(|d| d.intent_id.clone())
            .unwrap_or_else(|| IntentId(id("goal", &self.goal.trim().to_lowercase())))
    }

    pub(super) fn premise(&self) -> Option<(&PremiseId, usize)> {
        let d = self.declaration.as_ref()?;
        Some((
            d.premise.as_ref()?,
            self.index_of(d.premise_at.as_deref()?)?,
        ))
    }

    pub(super) fn same_identity(&self, other: &Record) -> bool {
        if let (Some((a, i)), Some((b, j))) = (self.premise(), other.premise())
            && a == b
        {
            let (one, two) = (&self.anchors[i], &other.anchors[j]);
            return one.path == two.path && one.selector == two.selector;
        }
        true
    }

    pub fn resolve(&self, snapshot: &Snapshot) -> Resolution {
        let declaration = self.declaration.as_ref();
        let behavior = declaration.and_then(|d| self.index_of(d.behavior_at.as_deref()?));
        let guarantee = declaration.and_then(|d| self.index_of(d.intent_at.as_deref()?));
        let caller = declaration.and_then(|d| self.index_of(d.handoff_at.as_deref()?));
        let premise = self.premise().map(|(_, i)| i);
        let alternative = self.alternative_index();
        let slots = self
            .anchors
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let (mut e, digest) = a.current(snapshot)?;
                let kind = if a.check {
                    "check"
                } else if let Some(role) = a.handoff_role() {
                    role
                } else if a.follow.is_some() {
                    "dependency"
                } else if Some(i) == caller {
                    "handoff"
                } else if Some(i) == alternative {
                    "alternative"
                } else if Some(i) == premise {
                    "premise"
                } else if Some(i) == behavior {
                    "behavior"
                } else if Some(i) == guarantee {
                    "guarantee"
                } else if premise.is_some() {
                    "architecture"
                } else {
                    "premise"
                };
                let changed = digest != a.digest;
                e.role = format!("{}_{kind}", if changed { "changed" } else { "recorded" });
                Some((changed, e))
            })
            .collect();
        Resolution {
            slots,
            recheck: self.history.latest(snapshot),
        }
    }
}

pub struct Resolution {
    slots: Vec<Option<(bool, Evidence)>>,
    pub recheck: Option<crate::model::Recheck>,
}
impl Resolution {
    /// Preserve original positions even when an individual anchor disappeared.
    pub fn indexed(&self) -> Vec<Option<&Evidence>> {
        self.slots
            .iter()
            .map(|v| v.as_ref().map(|pair| &pair.1))
            .collect()
    }

    fn state(&self, indices: &[usize]) -> State {
        if indices.is_empty() {
            return State::Unknown;
        }
        if indices
            .iter()
            .any(|&n| self.slots.get(n).is_none_or(|s| s.is_none()))
        {
            return State::Unresolved;
        }
        if indices
            .iter()
            .any(|&n| self.slots[n].as_ref().is_some_and(|(changed, _)| *changed))
        {
            State::Changed
        } else {
            State::Unchanged
        }
    }
    pub(super) fn changed_at(&self, index: usize) -> bool {
        self.slots
            .get(index)
            .is_some_and(|v| v.as_ref().is_some_and(|(changed, _)| *changed))
    }
    pub fn original_state(&self) -> &'static str {
        if self.slots.iter().any(Option::is_none) {
            "unresolved"
        } else if self.slots.iter().flatten().any(|(changed, _)| *changed) {
            "changed"
        } else {
            "unchanged"
        }
    }
    pub fn standing(&self) -> &'static str {
        match (self.original_state(), &self.recheck) {
            ("unresolved", _) => "unresolved",
            (original, None) => original,
            (_, Some(result)) if result.state == "current" && result.result == "passed" => {
                "rechecked"
            }
            _ => "changed",
        }
    }
    fn evidence(&self, indices: &[usize]) -> Vec<Evidence> {
        indices
            .iter()
            .filter_map(|&n| self.slots.get(n)?.as_ref().map(|(_, e)| e.clone()))
            .collect()
    }
    pub fn visible(&self) -> Vec<Evidence> {
        if self.standing() == "unresolved" {
            return Vec::new();
        }
        self.slots
            .iter()
            .flatten()
            .map(|(_, e)| e.clone())
            .collect()
    }

    pub fn foundations(&self, note: &Record) -> Foundations {
        let d = note.declaration.clone().unwrap_or_default();
        let source = if note.declaration.is_some() {
            d.inputs.clone()
        } else {
            note.anchors
                .iter()
                .enumerate()
                .filter_map(|(i, a)| (!a.check).then_some(i))
                .collect()
        };
        let indices = |path: &Option<String>| {
            path.as_deref()
                .and_then(|p| note.index_of(p))
                .into_iter()
                .collect::<Vec<_>>()
        };
        let guarantee = indices(&d.intent_at);
        let behavior = indices(&d.behavior_at);
        let premise = indices(&d.premise_at);
        let checks = note
            .anchors
            .iter()
            .enumerate()
            .filter_map(|(i, a)| a.check.then_some(i))
            .collect::<Vec<_>>();
        let intent_id = note.intent_id();
        let key = |indexes: &[usize]| {
            indexes
                .iter()
                .map(|&n| {
                    let a = &note.anchors[n];
                    format!("{}:{}", a.path, a.selector)
                })
                .collect::<Vec<_>>()
                .join("\0")
        };
        let arch_id = ArchitectureId(id("structure", &key(&source)));
        let operation_id = BehaviorId(id(
            "operation",
            &format!("{}\0{}", intent_id.0, key(&behavior)),
        ));
        let reason_id = ReasoningId(id(
            "rationale",
            &format!(
                "{}\0{}\0{}",
                intent_id.0,
                arch_id.0,
                d.premise.as_ref().map_or("", |id| &id.0)
            ),
        ));
        let mut relations = Vec::new();
        let mut link = |from: Node, kind: RelationKind, to: Node, refs: &[usize]| {
            if !refs.is_empty() {
                relations.push(Relation {
                    from,
                    kind,
                    to,
                    origin: Origin::Reported,
                    evidence_indices: refs.to_vec(),
                    state: self.state(refs),
                });
            }
        };
        let outcome = Node::Intent(intent_id.clone());
        let structure = Node::Architecture(arch_id.clone());
        let operation = Node::Behavior(operation_id.clone());
        let reason = Node::Reasoning(reason_id.clone());
        if d.structure.is_some() {
            link(
                outcome.clone(),
                RelationKind::Uses,
                structure.clone(),
                &source,
            );
        }
        if d.operation.is_some() {
            if d.structure.is_some() {
                link(
                    operation.clone(),
                    RelationKind::ImplementedBy,
                    structure.clone(),
                    &source,
                );
            }
            if d.must_hold.is_some() {
                link(
                    operation.clone(),
                    RelationKind::Preserves,
                    outcome.clone(),
                    &behavior,
                );
            }
        }
        if d.decision.is_some()
            || d.why.is_some()
            || !note.blocker.is_empty()
            || d.premise.is_some()
        {
            link(
                outcome.clone(),
                RelationKind::MotivatedBy,
                reason.clone(),
                &source,
            );
        }
        let assumption = d.premise.map(|p| {
            link(
                reason,
                RelationKind::DependsOn,
                Node::Premise(p.clone()),
                &premise,
            );
            Premise {
                id: p,
                state: self.state(&premise),
                recorded_digest: note.anchors[premise[0]].digest.clone(),
                evidence: self.evidence(&premise).into_iter().next(),
            }
        });
        for &n in &checks {
            let check = Node::Check(CheckId(id("check", &key(&[n]))));
            let subject = if d.operation.is_some() {
                operation.clone()
            } else {
                outcome.clone()
            };
            link(subject, RelationKind::CheckedBy, check, &[n]);
        }
        Foundations {
            origin: Origin::Reported,
            recorded_snapshot: note.snapshot.clone(),
            relations,
            intent: Intent {
                id: intent_id,
                outcome: note.goal.clone(),
                must_hold: d.must_hold,
                may_improve: d.may_improve,
                measure: d.measure,
                state: self.state(&guarantee),
                evidence: self.evidence(&guarantee),
            },
            architecture: Architecture {
                id: arch_id,
                state: if d.structure.is_some() {
                    self.state(&source)
                } else {
                    State::Unknown
                },
                structure: d.structure,
                evidence: self.evidence(&source),
            },
            behavior: Behavior {
                id: operation_id,
                operation: d.operation,
                state: self.state(&behavior),
                evidence: self.evidence(&behavior),
                checks: self.evidence(&checks),
                check_state: self.state(&checks),
            },
            reasoning: Reasoning {
                alternative_evidence: self.evidence(
                    &note
                        .alternative_index()
                        .into_iter()
                        .chain(
                            note.anchors
                                .iter()
                                .enumerate()
                                .filter_map(|(i, a)| a.follow.map(|_| i)),
                        )
                        .collect::<Vec<_>>(),
                ),
                id: reason_id,
                decision: d.decision,
                why: d.why,
                blocker: (!note.blocker.is_empty()).then(|| note.blocker.clone()),
                decision_ref: d.decision_ref,
                premise: assumption,
                alternative: note.alternative.clone(),
                caveat: note.caveat.clone(),
                revisit: note.revisit.clone(),
            },
        }
    }
}
