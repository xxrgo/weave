//! Typed, project-local knowledge. Text supplied by an agent stays reported.
//! Evidence is attached to the particular input that supports each relation.
use crate::model::Evidence;
use serde::{Deserialize, Serialize};

macro_rules! identity {
    ($($name:ident),*) => {$(
        #[derive(Clone,Debug,PartialEq,Eq,PartialOrd,Ord,Serialize,Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);
    )*}
}
identity!(
    IntentId,
    ArchitectureId,
    BehaviorId,
    ReasoningId,
    PremiseId,
    CheckId
);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum Node {
    Intent(IntentId),
    Architecture(ArchitectureId),
    Behavior(BehaviorId),
    Reasoning(ReasoningId),
    Premise(PremiseId),
    Check(CheckId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RelationKind {
    Uses,
    Preserves,
    ImplementedBy,
    MotivatedBy,
    DependsOn,
    CheckedBy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Reported,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Unknown,
    Unresolved,
    Changed,
    Unchanged,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Relation {
    pub from: Node,
    pub kind: RelationKind,
    pub to: Node,
    pub origin: Origin,
    /// Zero-based references to the parent finding's evidence in anchor order.
    pub evidence_indices: Vec<usize>,
    pub state: State,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Intent {
    pub id: IntentId,
    pub outcome: String,
    pub must_hold: Option<String>,
    pub may_improve: Option<String>,
    pub measure: Option<String>,
    pub state: State,
    pub evidence: Vec<Evidence>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Architecture {
    pub id: ArchitectureId,
    pub structure: Option<String>,
    pub state: State,
    pub evidence: Vec<Evidence>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Behavior {
    pub id: BehaviorId,
    pub operation: Option<String>,
    pub state: State,
    pub evidence: Vec<Evidence>,
    pub checks: Vec<Evidence>,
    pub check_state: State,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Premise {
    pub id: PremiseId,
    pub state: State,
    pub recorded_digest: String,
    pub evidence: Option<Evidence>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reasoning {
    /// Reported candidate followed by any explicitly watched dependencies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternative_evidence: Vec<Evidence>,
    pub id: ReasoningId,
    pub decision: Option<String>,
    pub why: Option<String>,
    pub blocker: Option<String>,
    pub decision_ref: Option<String>,
    pub alternative: Option<String>,
    pub caveat: Option<String>,
    pub revisit: Option<String>,
    pub premise: Option<Premise>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Foundations {
    pub origin: Origin,
    pub recorded_snapshot: String,
    pub intent: Intent,
    pub architecture: Architecture,
    pub behavior: Behavior,
    pub reasoning: Reasoning,
    pub relations: Vec<Relation>,
}

impl Foundations {
    /// Joining requires a grounded declared edge, not a phrase match.
    pub fn dependency(&self) -> Option<&Premise> {
        let p = self.reasoning.premise.as_ref()?;
        self.relations
            .iter()
            .any(|r| {
                r.kind == RelationKind::DependsOn
                    && r.from == Node::Reasoning(self.reasoning.id.clone())
                    && r.to == Node::Premise(p.id.clone())
                    && !r.evidence_indices.is_empty()
                    && matches!(r.state, State::Unchanged | State::Changed)
            })
            .then_some(p)
    }
}
