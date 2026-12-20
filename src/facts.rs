//! Storage-independent syntax observations. Lines are one-based and inclusive.
//! Names are lexical, never a guarantee that dynamic dispatch reaches a target.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Identity shared by extraction and resolution. Unknown files have no
/// language pack and cannot participate in a syntactic join.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Pack {
    Rust,
    Python,
    JavaScript,
    Cpp,
    CSharp,
    Lua,
    Text,
}

/// Chunk-local names and the exact value a Lua module returns. A selector
/// in exports is a lexical candidate, never the result of executing require.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LuaFile {
    /// A reference preceding a chunk-local declaration may use a global.
    pub hidden: BTreeSet<(usize, String)>,
    pub script: Option<usize>,
    pub scoped: BTreeMap<usize, Vec<Import>>,
    pub tables: BTreeMap<String, u32>,
    pub returned_table: Option<(String, u32)>,
    pub exports: BTreeMap<String, (String, u32)>,
    pub locals: BTreeSet<String>,
}

/// Snapshot-local positions. Never serialize these across changes to
/// file order or membership.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Site {
    pub file: usize,
    pub function: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Edge {
    pub owner: Site,
    pub index: usize,
}

#[derive(Debug, Default)]
pub(crate) struct NameIndex {
    pub test_files: BTreeSet<usize>,
    pub definitions: BTreeMap<String, Vec<Site>>,
    pub renamed: BTreeMap<String, Vec<Edge>>,
    pub callers: BTreeMap<String, Vec<Edge>>,
    /// Candidate returned fields by operation, including explicit renames.
    pub field_sources: BTreeMap<String, Vec<(usize, usize)>>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Syntax {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lua: Option<Box<LuaFile>>,
    /// Local call indices (producer, reader, argument slot) for a direct
    /// local binding. A pair says nothing about which implementation runs.
    pub result_uses: BTreeMap<usize, Vec<(usize, usize, usize)>>,
    /// Direct prefix reassignments by function, then (parameter, line).
    /// Even an empty map is explicit. A cache lacking this observation
    /// predates the comparison and must be rebuilt on first use.
    pub input_prefixes: BTreeMap<usize, Vec<(usize, u32)>>,
    /// Annotation-only origins keyed by the exact binding in `imports`.
    /// These imports cannot resolve a call.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub type_imports: Vec<(usize, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub receivers: Vec<Receiver>,
    /// Explicit writes through self that can replace a declared Python method.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub replaced_methods: BTreeMap<String, BTreeSet<String>>,
    /// Paired structural observations scoped to this file. Function indices
    /// are local to the exact source digest, never shared between files.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relations: Vec<Relation>,
    /// Sparse, in (function, call) order. No per-call storage on other paths.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub result_branches: Vec<ResultBranch>,
    /// Only this optional comparison reached its limit. The function
    /// boundaries and unrelated call facts remain usable.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub result_branch_limit: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub field_sources: Vec<FieldSource>,
    /// Module-level Python class heads, including ambiguous or unsupported bases.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub class_heads: Vec<ClassHead>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub serial_steps: Vec<SerialStep>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub array_uses: Vec<ArrayUse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member_file: Option<Box<MemberFile>>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub masked: BTreeSet<String>,
    /// Undecorated module-level Python classes with no explicit bases.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plain_classes: Vec<String>,
    pub functions: Vec<Function>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<NamedItem>,
    /// Local-only observations, excluded from cross-language bindings.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cpp_work: Vec<Function>,
    /// Native navigation stays outside general-language resolution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpp: Option<Box<CppFile>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cpp_items: Vec<NamedItem>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cpp_partial: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<Box<TranslationUnit>>,
    pub literals: Vec<Literal>,
    /// One entry per binding. A shadowed, scoped or aliased import can
    /// invalidate a name match, but cannot establish an origin.
    pub imports: Vec<Import>,
    /// Explicit named ES exports. The local name is the exported spelling.
    /// These are not bindings in the forwarding module's lexical scope.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reexports: Vec<Import>,
    /// Explicit package surface. Never inferred from a matching basename.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modules: Vec<(String, bool)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commonjs: Option<Vec<String>>,
    /// Direct calls inside top-level callback bodies. No implicit edge
    /// connects registration to invocation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub callbacks: Vec<Callback>,
    /// Function and call indexes inside an asserted expression in a test.
    /// A call on the same line, in another statement, does not qualify.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub test_inputs: Vec<(usize, usize)>,
    /// True when syntax recovery, depth or work limits could have lost facts.
    pub incomplete: bool,
}

/// A field in a returned literal or a named constructor input. Its value
/// is one operation on the function's sole, unmodified input.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct FieldSource {
    pub function: usize,
    pub field: String,
    pub operation: String,
    pub line: u32,
    /// The only local between the calculation and the returned field,
    /// with the exact line that reads it. All other writes veto the link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<(String, u32)>,
    /// A receiver operation needs an explicit comparable input type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receiver_type: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Receiver {
    pub init: usize,
    pub field: String,
    pub ty: String,
    pub annotation: u32,
    pub assignment: u32,
    /// Writes one level deeper, e.g. self.channel.send = replacement.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub replaced: BTreeSet<String>,
}

impl Syntax {
    pub fn replaced(&self, owner: &str, method: &str) -> bool {
        self.replaced_methods
            .get(owner)
            .is_some_and(|set| set.contains("*") || set.contains(method))
    }
}

/// Maximum number of file-local comparisons inspected in one investigation.
pub(crate) const RELATION_BUDGET: usize = 128;

/// A test of one unpacked position followed by two different first uses
/// of other positions. Offsets and bit positions are zero-based. No
/// assumption about the producer, possible values or runtime reachability.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ResultBranch {
    pub site: (usize, usize),
    pub width: usize,
    pub tested: usize,
    pub condition: u32,
    pub shared: u8,
    pub yes: (u32, BranchUse),
    pub other: (u32, BranchUse),
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", content = "callee", rename_all = "snake_case")]
pub enum BranchUse {
    Return,
    Assign,
    Pass(String),
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum Relation {
    /// Two direct calls pass a generated sequence and a locally ordered
    /// input to the same parameter. Rebind both calls before presenting it.
    InputOrder {
        generated: (usize, usize),
        ordered: (usize, usize),
        sort: u32,
        slot: usize,
        producer: usize,
        visit: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keyed: Option<(u32, u32)>,
    },
    /// The first consumer has a later call to the second. Both unpack
    /// results of the same spelling. Neither data flow nor execution follows.
    Composed {
        first: (usize, usize),
        second: (usize, usize),
        link: usize,
        width: usize,
        /// A simple local from the unpack passed directly to the next call.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        passed: Option<usize>,
    },
    StateChoice(Box<StateChoice>),
    ResultParts(Box<ResultParts>),
    /// Local (function, call) indices. If the second effect lives in a
    /// helper, the immediately following call in the first method must
    /// resolve to that helper before this comparison is shown.
    Effects {
        first: (usize, usize),
        second: (usize, usize),
        reader: (usize, usize),
    },
    SavedRange(Box<SavedRange>),
    StateInstall {
        installer: usize,
        line: u32,
        caller: usize,
        index: usize,
    },
    Rebuild {
        method: usize,
        create: u32,
        visit: u32,
        insert: MemberCall,
        destination: usize,
        replace: u32,
        copy: usize,
        cloned: Vec<u32>,
    },
    SharedStart {
        readers: [GuardedCall; 2],
    },
    Conversion {
        entry: usize,
        create: u32,
        factory: usize,
        convert: u32,
        converter: usize,
        setup: MemberCall,
        transfer: u32,
        readers: [usize; 2],
    },
    Policy {
        readers: [PolicyUse; 2],
        check: String,
    },
    Selection {
        selector: usize,
        visit: u32,
        choose: u32,
        caller: usize,
        call: u32,
        read: u32,
        other: usize,
        collection: u32,
        traverse: u32,
        member: String,
    },
}

/// A direct unpack, optionally through one local and a missing-value exit.
/// The span begins at the method name and includes the unpack. Both names
/// are identical to the producer's, so keep only their source coordinates.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Unpack {
    pub function: usize,
    pub line: u32,
    pub column: u32,
    pub end: u32,
}

/// One caller returns a slot. Another assigns the slots to receiver fields.
/// Writes are in unpacking order, which can differ from execution order.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ResultParts {
    pub producer: usize,
    /// An explicit final tuple or list, if present. The unpacking itself
    /// does not imply that the producer returns any particular type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<(u32, u32)>,
    pub reader: Unpack,
    pub writer: Unpack,
    pub returned: u32,
    pub slot: usize,
    pub writes: Vec<(String, u32)>,
}

impl ResultParts {
    pub fn involves(&self, function: usize) -> bool {
        [self.producer, self.reader.function, self.writer.function].contains(&function)
    }
}

/// Direct accesses within a single lexical receiver. They establish neither
/// an order of execution nor that a particular write supplies a runtime read.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct FieldUse {
    pub name: String,
    pub writer: usize,
    pub write: u32,
    pub reader: usize,
    pub read: u32,
}

/// Two possible sources for one return. One of the writers also assigns
/// a different field tested by a separate method.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct StateChoice {
    pub alternate: FieldUse,
    pub result: FieldUse,
    pub guard: FieldUse,
}

/// One receiver appends to a buffer. Separate consumers use the recorded
/// boundary to inspect the suffix or detach it. No execution order is implied.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct SavedRange {
    pub writer: usize,
    pub positions: String,
    pub storage: String,
    pub saves: Vec<(MemberCall, MemberCall)>,
    pub read: TailUse,
    pub take: TailUse,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct TailUse {
    pub function: usize,
    pub pop: MemberCall,
    pub use_at: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct PolicyUse {
    pub function: usize,
    pub collection: u32,
    pub input: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<u32>,
    pub read: u32,
    pub call: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct GuardedCall {
    pub function: usize,
    pub guard: u32,
    pub call: MemberCall,
}

/// The method token of the actual expression, not the first call on its line.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct MemberCall {
    pub name: String,
    pub line: u32,
    pub column: u32,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct ClassHead {
    pub name: String,
    pub line: u32,
    /// A single unwrapped path. Absence supplies no inheritance edge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct NamedItem {
    pub name: String,
    pub kind: String,
    pub start: u32,
    pub end: u32,
}
impl NamedItem {
    pub fn selected_by(&self, name: &str) -> bool {
        self.name == name
            || !name.contains("::")
                && self
                    .name
                    .rsplit_once("::")
                    .is_some_and(|(_, tail)| tail == name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Consumption {
    /// Full source offsets for exact comparison in overlays, never rendered.
    pub span: (u32, u32),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_import: Option<(String, u32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrapper: Option<(String, u32, usize, u32, u32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub binding: Option<String>,
    pub unpack: usize,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub returned: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub yielded: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Import {
    pub line: u32,
    /// Python module binding. Never resolve this as a callable import.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    /// Explicit local rename. The written name remains on the call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    pub local: String,
    pub origin: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub require: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Callback {
    pub start: u32,
    pub end: u32,
    pub calls: Vec<Call>,
}

/// Only simple declarations in a known lexical scope. Parameters omit
/// an implicit receiver. Names are retained to rule out shadowed calls.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    /// Source lines of the trailing positional defaults in a simple Python signature.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub defaults: Vec<u32>,
    /// Argument position invoked by the only returned call in a simple adapter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invoked: Option<usize>,
    pub parameters: Vec<String>,
    pub exported: bool,
    pub instance: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Literal {
    pub line: u32,
    pub text: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct SelectionForm {
    pub digest: [u8; 32],
    pub calls: bool,
    pub returns: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct YieldForm {
    pub source: [u8; 32],
    pub whole: bool,
    pub at: u32,
    pub input: u32,
}

/// Source extent of an if and its first arm. A flag is the positional
/// parameter and the boolean that would enter the first arm, if unmodified.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Decision {
    pub line: u32,
    /// Only multi-line tests need an additional endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condition_end: Option<u32>,
    pub then_end: u32,
    pub end: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flag: Option<(usize, bool)>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub then_exits: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub else_exits: bool,
}

/// Python's bare keyword separator changes which slots positional arguments
/// may occupy. The sorted indices refer to lexical_params in declaration order.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct KeywordSlots {
    pub positional: usize,
    pub required: u32,
    pub by_name: Box<[u8]>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Function {
    /// Positional input ordered in place before returning a projection.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordered_input: Option<usize>,
    /// Other resolvers still require Signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyword_only: Option<Box<KeywordSlots>>,
    /// Index of each call taking the preceding call's result and first
    /// input. Syntax checks adjacency before retaining these indices.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shared_reads: Vec<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<Decision>,
    /// A direct use of a call result in the final return expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff: Option<Box<Handoff>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_order: Option<Box<KeyOrder>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ordering: Option<Box<OrderedProjection>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub partition: Option<Box<Partition>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<ReadAlias>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member_flow: Option<Box<MemberFlow>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stored: Vec<(String, String, u32)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub expanded: Vec<(String, String, u32)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recovery: Option<[u32; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection_form: Option<Box<SelectionForm>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub yielded: Vec<YieldForm>,
    /// Simple Python parameter bindings even when a decorator prevents dispatch resolution.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lexical_params: Option<Vec<String>>,
    /// Straight-line result assignment(s) followed by return of the last name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub forwarding: Vec<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub iterated: Vec<(String, u32)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub indexed: Vec<(String, u32)>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<Box<Signature>>,
    /// Enclosing simple class, trait or implementation, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    pub start: u32,
    pub end: u32,
    pub is_test: bool,
    pub calls: Vec<Call>,
    /// Ordered indices of explicitly compared call results.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub compared_calls: Vec<(usize, usize)>,
    /// Lexical assignment targets. An observed write can disqualify reuse.
    pub writes: Vec<(u32, String)>,
    /// Conditions, assertion sites, and early returns/throws, in source order.
    pub guards: Vec<u32>,
    pub loops: Vec<u32>,
    /// Direct iteration sources only, for checking an inner loop's input
    /// against the arguments supplied by its caller.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub visits: Vec<Visit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collection: Option<Box<Collection>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub growth: Vec<Growth>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternative: Option<Box<Alternative>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub work: Vec<Work>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<Box<Pipeline>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpp_branches: Option<Box<CppBranches>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passes: Vec<LoopPass>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<Box<Step>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<Box<ValueFlow>>,
    pub assertions: Vec<u32>,
    /// Names supplied as a collection of inputs by an asserting function.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub listed: Vec<String>,
    pub exits: Vec<u32>,
}

/// Lexical call sites only. Discovery must resolve both ends independently.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Handoff {
    /// Optional sole argument of the producer, a call or adjacent binding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<(String, u32)>,
    pub producer: (String, u32),
    pub line: u32,
    pub output: OutputUse,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum HandoffPart {
    Upstream,
    Producer,
    Consumer,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum OutputUse {
    Member(String),
    Index,
    Argument(String),
}

/// Complete returned collection expressions. A callback body is
/// compared as syntax only. It never becomes a regular delegation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Collection {
    Apply {
        line: u32,
        item: String,
        source: String,
        operation: Call,
    },
    Test {
        line: u32,
        key: String,
        source: String,
        field: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alternative {
    pub kind: Contrast,
    pub here: u32,
    pub there: u32,
    pub peer: String,
    pub start: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preparation: Option<(String, u32)>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Contrast {
    Storage,
    Interface,
    Batch,
    KeyIndex,
    Memo,
    Positions,
    Prepared,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CppFile {
    pub marks: Vec<CppMark>,
    /// Byte offset, byte length, one-based line, possible local binding.
    pub tokens: Vec<(u32, u8, u32, bool, Option<u32>)>,
    pub truncated: bool,
    pub empty: bool,
    pub test: bool,
    pub partial: bool,
    pub includes: Vec<String>,
    pub imports: Vec<String>,
    pub macros: BTreeSet<String>,
    pub types: Vec<String>,
    pub fields: Vec<(String, String, String, u32)>,
    pub functions: Vec<CppDef>,
    pub declarations: Vec<CppDecl>,
    pub unavailable: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CppDecl {
    pub name: String,
    pub signature: String,
    pub region: Option<(u32, String)>,
    pub start: u32,
    pub end: u32,
    pub min: u16,
    pub max: u16,
    pub local: bool,
    pub guarded: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CppDef {
    pub decl: CppDecl,
    pub calls: Vec<CppCall>,
    pub checks: Vec<CppCheck>,
    pub incomplete: bool,
    pub variants: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_views: Option<Box<CppBranches>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CppCall {
    pub name: String,
    pub line: u32,
    pub column: u32,
    pub arity: u16,
    pub receiver: Option<String>,
    pub bound_at: Option<u32>,
    pub field: Option<String>,
    pub expression_line: u32,
    pub expression_column: u32,
    pub deferred: bool,
    pub guarded: bool,
    pub build: bool,
    pub check: Option<(u32, u32)>,
    pub callback: Option<(String, u32)>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CppCheck {
    pub name: String,
    pub receiver: String,
    pub line: u32,
    pub column: u32,
}

/// Coordinates from two syntactically complete views of one definition.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CppBranches {
    pub second: Option<(u32, String)>,
    pub flag: String,
    pub line: u32,
    pub defined: Option<(u32, String)>,
    pub absent: Option<(u32, String)>,
    pub shared: Option<(u32, String)>,
}

/// File-local control and collection edges. The callee index is meaningful
/// only in the exact same immutable file generation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pipeline {
    pub calls: Vec<(u32, usize)>,
    /// A bare selector can collide with a method in a different owner.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ambiguous_anchor: bool,
    /// Unqualified references without a local implementation. These
    /// need a shared header and a matching definition in the snapshot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub external: Vec<(String, usize, u32)>,
    pub orders: Vec<Order>,
    pub projections: Vec<Projection>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranslationUnit {
    pub includes: Vec<String>,
    pub declarations: Vec<Prototype>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prototype {
    pub definition: bool,
    pub name: String,
    pub line: u32,
    pub arity: usize,
    pub digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Order {
    pub key: Option<String>,
    pub line: u32,
    pub sequence: String,
    pub check_only: bool,
    pub shared: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Projection {
    pub shared: bool,
    pub input: String,
    pub output: String,
    pub read: u32,
    pub append: u32,
    pub order: u32,
}

/// The production and consumption of a result can live in different
/// functions. A caller name alone does not bind these observations.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Work {
    Output {
        stage: Stage,
        line: u32,
        demand: Option<(u32, Demand)>,
    },
    Loop {
        outer: u32,
        line: u32,
        action: Action,
        subject: String,
    },
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    Order,
    Materialize,
    Call(String),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Demand {
    First,
    Last,
    Prefix,
    Count,
    Exists,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Search,
    CountMatches(u32),
    Predicate(u32),
    Rebuild,
    Wait,
    Pairs(u32),
    PerItem,
    Dispatch,
    Selected(u32),
    Drain(Option<u32>),
    Overlap,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Visit {
    pub line: u32,
    pub input: String,
    pub item: Option<String>,
}

/// Linked sites in the same loop body. These describe syntax, not run time.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Growth {
    pub outer: u32,
    pub input: String,
    pub collection: String,
    pub work: LoopWork,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoopWork {
    Membership {
        test: u32,
        append: u32,
    },
    Join {
        inner: u32,
        comparison: u32,
        left: String,
        right: String,
    },
}

/// A direct positional call with a loop variable and a separate input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoopPass {
    pub line: u32,
    pub callee: String,
    pub outer: u32,
    pub input: String,
    pub collection: String,
    pub item_slot: usize,
}

/// A possible per-item operation, still missing a caller.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub item_slot: usize,
    pub work: LoopWork,
}
/// A complete simple return expression. No implicit conversions or
/// behavior outside these expressions is assumed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ValueFlow {
    Default {
        line: u32,
        input: String,
        rule: DefaultRule,
    },
    Compose {
        source: String,
        adapter: String,
    },
    Forward {
        target: String,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DefaultRule {
    Truthy,
    Nullish,
    Unwrap,
}
impl Function {
    /// Data-flow checks still need every write. A name collision can be
    /// discounted only for a call proven outside every such binding.
    pub fn shadows(&self, call: &Call) -> bool {
        !call.outside_binding && self.writes.iter().any(|(_, v)| v == &call.name)
    }

    pub fn selected_by(&self, selector: &str) -> bool {
        if self.name == selector {
            return true;
        }
        let Some((owner, name)) = selector
            .rsplit_once("::")
            .or_else(|| selector.rsplit_once('.'))
        else {
            return false;
        };
        self.name == name
            && self.owner.as_deref().is_some_and(|candidate| {
                candidate == owner
                    || (!owner.contains("::")
                        && candidate
                            .rsplit_once("::")
                            .is_some_and(|(_, leaf)| leaf == owner))
            })
    }
}

/// A simple Python attribute assigned immediately before invoking the local
/// name. This observes syntax only. The attribute can be a dynamic callable.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct MethodBinding {
    pub line: u32,
    pub receiver: String,
    pub method: String,
}

/// Missing metadata means ordinary positional arguments. A splat or
/// unsupported shape must never be interpreted as a positional argument.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum KeywordArgs {
    Named(Vec<String>),
    /// The argument values are capped. Only a name/arity check may use this.
    Wide {
        positional: usize,
        names: Vec<String>,
    },
    Unsupported,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub enum RangeInput {
    Bound,
    Length,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Call {
    /// Literal reads of direct arguments after this call, or a sole forwarding return.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_call: Option<Box<AfterCall>>,
    /// One nested range(n) or range(len(x)) in a direct Python assignment
    /// or return. It can disambiguate a measured line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range_input: Option<RangeInput>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outside_binding: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub named: Option<Box<KeywordArgs>>,
    /// A preceding Python assignment or deletion may have rebound this
    /// receiver or the particular attribute being invoked.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub receiver_changed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method_binding: Option<Box<MethodBinding>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub consumption: Option<Box<Consumption>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receiver_alias: Option<u32>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub standalone: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chained: Option<Box<(String, u32)>>,
    /// Straight-line simple constructor assignment, if observed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub construction: Option<Box<(u32, String)>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub assigned: bool,
    /// Return expression with no intervening transformation.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub returned: bool,
    /// A namespace path (e.g. Rust self::item), not a field receiver.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub qualified: bool,
    /// A Lua colon call supplies its receiver as an implicit first argument.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub implicit_self: bool,
    /// Final identifier without a receiver or namespace.
    pub name: String,
    pub line: u32,
    /// Lexical prefix before the final name when available.
    pub receiver: Option<String>,
    /// Compact argument expressions, in source order.
    pub args: Vec<String>,
    /// Enclosing conditions (line numbers) and innermost loop body if any.
    pub guards: Vec<u32>,
    pub loop_line: Option<u32>,
    /// Calls inside anonymous callbacks may execute after their lexical loop.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deferred: bool,
    /// Stable source byte offset of the nearest conditional arm, loop body or
    /// closure. Line numbers cannot distinguish mutually exclusive paths.
    pub region: u32,
    /// A common decision byte offset only for known alternative arms.
    pub choice: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AfterCall {
    Forward,
    Reads(Vec<ArgumentRead>),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArgumentRead {
    pub slot: usize,
    pub line: u32,
    /// None denotes returning the collection itself.
    pub index: Option<u32>,
}

impl Call {
    pub fn keywords(&self) -> Option<&[String]> {
        match self.named.as_deref() {
            None => Some(&[]),
            Some(KeywordArgs::Named(names)) => Some(names),
            Some(KeywordArgs::Unsupported | KeywordArgs::Wide { .. }) => None,
        }
    }

    /// Require each supplied name to fill a distinct unoccupied slot.
    /// The only omissions we can cite are consecutive trailing defaults.
    pub fn omitted(&self, sig: &Signature) -> Option<usize> {
        let n = self.args.len();
        let missing = sig.parameters.len().checked_sub(n)?;
        if missing > sig.defaults.len() || n >= 8 || self.args.iter().any(String::is_empty) {
            return None;
        }
        let names = self.keywords()?;
        let first = n.checked_sub(names.len())?;
        sig.parameters[first..n]
            .iter()
            .all(|p| names.iter().filter(|k| *k == p).count() == 1)
            .then_some(missing)
    }
}

/// Local C++ evidence for independent uses of a returned value.
/// No dispatch edge is implied by a spelling or an owning class.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemberFile {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rollbacks: Vec<Rollback>,
    pub includes: Vec<String>,
    pub classes: Vec<(String, u32)>,
    pub fields: Vec<MemberField>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemberField {
    pub class: String,
    pub field: String,
    pub ty: String,
    pub line: u32,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MemberFlow {
    pub first_input: Option<String>,
    pub namespace: String,
    pub arity: usize,
    pub returns: Vec<(String, u32)>,
    pub dispatches: Vec<Dispatch>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Dispatch {
    pub input: Option<String>,
    pub source: String,
    pub read: u32,
    pub receiver: String,
    pub method: String,
    pub send: u32,
    pub arity: usize,
    pub conditional: bool,
}

/// Lexical facts about collecting, ordering and projecting the same vector.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct OrderedProjection {
    pub collect: u32,
    pub sort: u32,
    pub project: u32,
    pub stable: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Partition {
    pub outer: u32,
    pub filter: u32,
    pub collect: u32,
    pub input: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ReadAlias {
    pub line: u32,
    pub name: String,
    pub base: String,
    pub access: String,
}

/// Bounded producer chain for an observed array operation in TS source.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ArrayUse {
    pub method: String,
    pub line: u32,
    pub origin: u32,
    pub via: Vec<u32>,
    pub year: u16,
    pub negative_index: bool,
}

/// Two sorts can expose the same output shape but evaluate a key differently.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct KeyOrder {
    pub signature: [u8; 32],
    pub cached: bool,
    pub build: u32,
    pub sort: u32,
    pub output: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SerialStep {
    pub input: u32,
    pub loop_line: u32,
    pub invocation: u32,
    pub exit: u32,
    pub throws: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Rollback {
    pub first: u32,
    pub cleanup: u32,
    pub guard: u32,
    pub second: u32,
    pub release: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CppMark {
    pub name: String,
    pub kind: String,
    pub line: u32,
    pub end: u32,
    pub guard: Option<u32>,
    pub offset: u32,
}
impl CppFile {
    pub fn category(&self) -> &'static str {
        if self.partial
            || self.unavailable > 0
            || self.functions.iter().any(|f| f.incomplete && !f.variants)
        {
            "incomplete"
        } else if !self.functions.is_empty() {
            "functions"
        } else if self.empty {
            "empty"
        } else if self.marks.iter().any(|m| m.kind == "include")
            && self
                .marks
                .iter()
                .all(|m| matches!(m.kind.as_str(), "include" | "header_guard" | "condition"))
            && self.types.is_empty()
            && self.declarations.is_empty()
        {
            "wrapper"
        } else if self
            .marks
            .iter()
            .any(|m| matches!(m.kind.as_str(), "data" | "enum" | "define"))
        {
            "data"
        } else if self.marks.iter().any(|m| m.kind == "pragma") {
            "directives"
        } else if !self.declarations.is_empty() || !self.types.is_empty() {
            "declarations"
        } else {
            "unsupported"
        }
    }
}
