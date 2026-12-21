// Only the wire format is open ended. Normalize untrusted fields before
// using them for labels, graph identity or navigation.
export type Fields = Record<string, any>
export type Evidence = ReturnType<typeof normEvidence>
export type Finding = ReturnType<typeof normFinding>
export type Report = ReturnType<typeof normReport>
export type LabeledReport = { label: string; report: Report }
export type ReportBundle = Extract<ReturnType<typeof load>, { reports: LabeledReport[] }>
type Connection = { index: number; to: number; at: number; report: boolean }

const MAXF = 8000
const STRIP =
  /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f-\u009f\u061c\u200b-\u200f\u202a-\u202e\u2066-\u2069\ufeff]/g
const KINDS: Record<string, [string, string]> = {
  dispatch_pair: ['Dp', 'Shared read'],
  typed_recipients: ['Tr', 'Two recipients'],
  repeated_order: ['Ro', 'Repeated ordering'],
  result_branch: ['Ou', 'Output use'],
  ordered_projection: ['Op', 'Ordered result'],
  ordering_policy: ['Kp', 'Key evaluation'],
  partitions: ['Gp', 'Group construction'],
  runtime_surface: ['Ts', 'Runtime support'],
  serial_callback: ['Cb', 'Callback sequence'],
  rollback: ['Rb', 'Rollback'],
  recovery: ['Er', 'Error boundary'],
  receiver_use: ['Rc', 'Receiver lifetime'],
  mapping: ['Mp', 'Mapping expansion'],
  selection_pair: ['Sl', 'Selection and invocation'],
  representation: ['Rp', 'Representation'],
  consumers: ['Us', 'Producer uses'],
  ordering: ['Or', 'Ordering'],
  alternative: ['Al', 'Alternative'],
  drain: ['Dr', 'Queue'],
  overlap: ['Ov', 'Overlap'],
  demand: ['Dm', 'Demand'],
  scan: ['Sc', 'Repeated search'],
  selection: ['Sl', 'Selection'],
  area: ['Ar', 'Investigation area'],
  rebuild: ['Rb', 'Rebuild'],
  batch: ['Bt', 'Batch'],
  amplification: ['Am', 'Nested work'],
  route: ['Rt', 'Route'],
  bypass: ['Bp', 'Bypass'],
  opportunity: ['Op', 'Opportunity'],
  boundary: ['Bd', 'Boundary'],
  growth: ['Gr', 'Growth'],
  reuse: ['Ru', 'Reuse'],
  repeat: ['Rp', 'Repeat'],
  branch: ['Br', 'Branch'],
  lookup: ['Lk', 'Lookup'],
  diagnostic: ['Dx', 'Diagnostic'],
  reopen: ['Ro', 'Reopen'],
  record: ['Rc', 'Record'],
  probe: ['?', 'Investigation'],
  contrast: ['Ct', 'Branch contrast'],
  text: ['Tx', 'Text occurrence'],
  shared: ['Sh', 'Shared premise'],
  file: ['Fi', 'File'],
}
export const has = function (o: object, k: string) {
  return Object.prototype.hasOwnProperty.call(o, k)
}

/* ---------- untrusted input normalisation ---------- */
export function txt(v: unknown, max?: number) {
  let s =
    typeof v === 'string'
      ? v
      : (typeof v === 'number' && isFinite(v)) || typeof v === 'boolean'
        ? String(v)
        : ''
  s = s.replace(STRIP, '')
  if (max && s.length > max) s = s.slice(0, max) + '…'
  return s
}
export function nat(v: unknown) {
  return typeof v === 'number' && isFinite(v) && v >= 0 ? Math.floor(v) : null
}
export function arr(v: unknown): Fields[] {
  return Array.isArray(v) ? v : []
}
export function obj(v: unknown): Fields {
  return v && typeof v === 'object' && !Array.isArray(v) ? (v as Fields) : {}
}
export function opt(o: Fields, k: string, max: number) {
  return o[k] === undefined || o[k] === null ? null : txt(o[k], max) || null
}

export function normEvidence(e: Fields) {
  e = obj(e)
  const basis = opt(e, 'basis', 32),
    kind = opt(e, 'kind', 32)
  return {
    path: txt(e.path, 4096),
    line: nat(e.line),
    endLine: nat(e.end_line),
    column: nat(e.column),
    symbol: txt(e.symbol, 1024),
    role: txt(e.role, 256),
    digest: txt(e.digest, 256),
    revision: opt(e, 'revision', 256),
    branch: opt(e, 'branch', 1024),
    basis: basis,
    kind: kind,
    text: basis === 'text' || kind === 'text',
  }
}
export function normShared(v: Fields | null) {
  if (!v || !Array.isArray(v.goals)) return null
  return {
    count: nat(v.goal_count),
    premise: opt(v, 'premise_id', 80),
    explicit: v.link === 'explicit',
    changed: v.changed === true,
    source: normEvidence(v.source),
    digest: txt(v.recorded_digest, 256),
    checkedDigest: opt(v, 'checked_digest', 256),
    goals: arr(v.goals)
      .slice(0, 5)
      .map(function (raw) {
        const item = obj(raw)
        return {
          goal: txt(item.goal, 320),
          check: txt(item.check, 600),
          others: nat(item.other_inputs),
          id: txt(item.record_id, 128),
          intent: txt(item.intent_id, 100),
          ref: opt(item, 'decision_ref', 320),
          snapshot: opt(item, 'recorded_snapshot', 256),
          state: txt(item.behavior_state, 24),
          reason: opt(item, 'reason', 240),
          guard: opt(item, 'must_hold', 240),
          operation: opt(item, 'operation', 240),
          changedCheck: item.check_changed === true,
          changedInput: item.other_input_changed === true,
          checks: arr(item.checks).slice(0, 16).map(normEvidence),
        }
      }),
  }
}
export function normTiming(v: unknown) {
  const t = obj(v)
  const data = [t.total_us, t.part_us, t.floor_us, t.evidence_index]
  if (
    !data.every((n) => Number.isSafeInteger(n) && n >= 0) ||
    !t.total_us ||
    t.total_us - t.part_us !== t.floor_us
  )
    return null
  if (t.target_us === undefined) return t.outside_needed_us === undefined ? t : null
  if (
    !Number.isSafeInteger(t.target_us) ||
    t.target_us <= 0 ||
    Math.max(0, t.floor_us - t.target_us) !== t.outside_needed_us
  )
    return null
  return t
}
export function normOutputs(raw: unknown) {
  const v = obj(raw),
    action = (use: unknown) => {
      const item = obj(use)
      if (item.kind === 'pass') return txt(item.callee, 96)
      if (item.kind === 'return') return 'Return directly'
      if (item.kind === 'assign') return 'Assign directly'
      return ''
    }
  return {
    tested: nat(v.tested),
    readers: arr(v.readers)
      .slice(0, 2)
      .map((raw) => {
        const r = obj(raw)
        return { test: nat(r.test_index), yes: action(r.then_use), other: action(r.other_use) }
      }),
  }
}
export function normFinding(f: Fields, i: number) {
  f = obj(f)
  return {
    connections: [] as Connection[],
    index: i,
    id: txt(f.id, 128),
    recordId: opt(f, 'record_id', 128),
    kind: txt(f.kind, 64),
    standing: txt(f.standing, 64),
    outputs: normOutputs(f.output_use),
    recheck: f.recheck
      ? {
          id: txt(f.recheck.id, 64),
          snapshot: txt(f.recheck.snapshot, 80),
          state: txt(f.recheck.state, 24),
          result: txt(f.recheck.result, 16),
          observation: txt(f.recheck.observation, 400),
          evidence: arr(f.recheck.evidence).slice(0, 16).map(normEvidence),
          missing: arr(f.recheck.missing)
            .slice(0, 16)
            .map((x) => txt(x, 600)),
        }
      : null,
    summary: txt(f.summary, MAXF),
    alternative: txt(f.alternative, MAXF),
    objection: txt(f.objection, MAXF),
    knowledge: f.foundations ? obj(f.foundations) : null,
    shared: normShared(f.shared),
    check: txt(f.check, MAXF),
    evidence: arr(f.evidence).slice(0, 64).map(normEvidence),
    affected: arr(f.affected)
      .slice(0, 3)
      .map((raw) => {
        const a = obj(raw)
        return {
          goal: txt(a.goal, 320),
          id: txt(a.record_id, 128),
          entry: normEvidence(a.entry),
          check: txt(a.check, 600),
          prior: opt(a, 'alternative', 240),
          risk: opt(a, 'caveat', 240),
          retry: opt(a, 'revisit', 240),
          tests: arr(a.tests).slice(0, 8).map(normEvidence),
          guard: opt(a, 'must_hold', 240),
          reason: txt(a.reason, 240),
        }
      }),
    timing: normTiming(f.time_bound),
    dropped: Math.max(0, arr(f.evidence).length - 64),
  }
}
export function normReport(r: Fields) {
  r = obj(r)
  var c = obj(r.coverage)
  // Connections reference two independent evidence lists. Keep their
  // indices local so the reported graph never borrows a live citation.
  const raw = arr(r.findings).slice(0, 1000),
    findings = raw.map(normFinding)
  const saved = new Map<string, Finding>()
  for (const item of findings) {
    if (item.recordId) saved.set(item.recordId, item)
  }
  raw.forEach((item, index) => {
    const from = findings[index]
    arr(obj(item).connections)
      .slice(0, 3)
      .forEach((rawLink) => {
        const note = obj(rawLink),
          id = txt(note.record_id, 64)
        if (!id || !note.foundations) return
        const link = arr(note.links)
          .map(obj)
          .find(
            (e) =>
              Number.isInteger(e.live) &&
              Number.isInteger(e.recorded) &&
              from.evidence[e.live] &&
              arr(note.evidence)[e.recorded]
          )
        if (!link) return
        let target = saved.get(id)
        if (!target) {
          const changed = note.standing === 'recheck'
          target = normFinding(
            {
              ...note,
              kind: changed ? 'reopen' : 'record',
              summary: txt(obj(obj(note.foundations).intent).outcome, 320),
            },
            findings.length
          )

          findings.push(target)
          saved.set(id, target)
        }
        if (!target.evidence[link.recorded] || from === target) return
        from.connections.push({ index: target.index, to: link.recorded, at: link.live, report: true })
        target.connections.push({ index, to: link.live, at: link.recorded, report: false })
      })
  })
  return {
    schema: nat(r.schema),
    status: txt(r.status, 64),
    mode: txt(r.mode, 128),
    snapshot: txt(r.snapshot, 256),
    context: r.context ? obj(r.context) : null,
    cpp: r.cpp ? obj(r.cpp) : null,
    dataSites: r.cpp_data ? obj(r.cpp_data) : null,
    buildClaim: r.cpp_build?.claim ? obj(r.cpp_build.claim) : null,
    follow: arr(r.follow)
      .slice(0, 6)
      .map((x) => {
        const link = obj(x)
        return {
          anchor: txt(link.anchor, 1024),
          relation: txt(link.relation, 80),
          from: normEvidence(link.from),
          via: arr(link.via).slice(0, 10).map(normEvidence),
          to: normEvidence(link.to),
          other: link.also_from ? normEvidence(link.also_from) : null,
        }
      }),
    scan: r.investigation
      ? {
          metric: txt(r.investigation.metric, 80),
          check: txt(r.investigation.check, 512),
          follow: txt(r.investigation.follow_up, 512),
          evidence: arr(r.investigation.evidence).slice(0, 8).map(normEvidence),
        }
      : null,
    next: r.next_observation
      ? {
          metric: txt(r.next_observation.metric, 80),
          check: txt(r.next_observation.check, 512),
          follow: txt(r.next_observation.follow_up, 512),
        }
      : null,
    coverage: {
      cpp: c.cpp ? obj(c.cpp) : null,
      files: nat(c.files),
      bytes: nat(c.bytes),
      skipped: nat(c.skipped),
      parsed: nat(c.syntax_files),
      text: nat(c.text_files),
      scope: c.scope
        ? {
            parsed: nat(c.scope.intact),
            local: nat(c.scope.local_cpp),
            partial: nat(c.scope.incomplete),
            other: nat(c.scope.unparsed),
            docs: nat(c.scope.documents),
            usable: nat(c.scope.usable_functions),
            conditional: nat(c.scope.conditional_functions),
            declarations: nat(c.scope.declaration_files),
            testFiles: nat(c.scope.test_source_files),
            assertionSites: nat(c.scope.assertion_sites),
            testDefinitions: nat(c.scope.test_definitions),
            lost: nat(c.scope.skipped_functions),
            omitted: nat(c.scope.omitted),
            entry: txt(c.scope.entry, 64),
            next: txt(c.scope.next, 400),
            stops: arr(c.scope.stops)
              .slice(0, 6)
              .map((x) => ({
                at: normEvidence(obj(x).at),
                via: obj(x).via ? normEvidence(obj(x).via) : null,
                reason: txt(obj(x).reason, 80),
                next: txt(obj(x).next, 400),
              })),
            gaps: arr(c.scope.gaps)
              .slice(0, 6)
              .map((g) => ({
                path: txt(obj(g).path, 1024),
                line: nat(obj(g).line),
                reason: txt(obj(g).reason, 120),
                next: txt(obj(g).next, 400),
              })),
          }
        : null,
      excluded: Object.entries(obj(c.excluded))
        .slice(0, 16)
        .map(([k, v]) => [txt(k, 128), nat(v)]),
      reasons: arr(c.reasons)
        .slice(0, 64)
        .map(function (x) {
          return txt(x, 512)
        })
        .filter(Boolean),
    },
    findings,
    droppedFindings: Math.max(0, arr(r.findings).length - 1000),
  }
}
export function load() {
  var node = document.getElementById('weave-data')
  var raw = node ? (node.textContent || '').trim() : ''
  if (!raw) return { error: 'empty' }
  let data: Fields
  try {
    data = JSON.parse(raw)
  } catch (_) {
    return { error: 'parse' }
  }
  if (obj(data).project_map && Array.isArray(data.project_map.areas))
    return { project: obj(data.project_map) }
  const list = arr(obj(data).reports).slice(0, 12),
    out: LabeledReport[] = []
  list.forEach(function (x, i) {
    x = obj(x)
    if (!x.report || typeof x.report !== 'object' || Array.isArray(x.report)) return
    out.push({
      label: txt(x.label, 80).replace(/\s+/g, ' ').trim() || 'Report ' + (i + 1),
      report: normReport(x.report),
    })
  })
  const challenges = arr(obj(data).challenges)
    .slice(0, 5)
    .map((x) => ({
      at: normEvidence(obj(x).at),
      next: txt(obj(x).next, 400),
      check: txt(obj(x).check, 1024),
      branch: arr(obj(x).stages)
        .slice(0, 8)
        .map(normEvidence)
        .filter(Boolean)
        .map((e): [string, Evidence] => [cap(e.role.replace(/_/g, ' ')), e])
        .concat(
          obj(x).branch
            ? [
                ['Original guard', 'guard'],
                ['Displaced', 'displaced'],
                ['Proposed call', 'proposed_call'],
                ['Selected', 'selected'],
              ]
                .map(([label, key]): [string, Evidence] => [label, normEvidence(obj(obj(x).branch)[key])])
                .filter(([, e]) => e)
            : []
        ),
      obligations: arr(obj(x).obligations)
        .slice(0, 3)
        .map((y) => ({
          need: txt(obj(y).must_hold, 360),
          check: txt(obj(y).check, 400),
          id: txt(obj(y).record_id, 64),
          option: txt(obj(y).alternative, 240),
          blocker: txt(obj(y).blocker, 240),
          risk: txt(obj(y).caveat, 240),
          route: obj(y).proposed_use
            ? ['call', 'target'].map((key) => normEvidence(obj(obj(y).proposed_use)[key])).filter(Boolean)
            : [],
          retry: txt(obj(y).revisit, 240),
          changed: arr(obj(y).changed).slice(0, 3).map(normEvidence).filter(Boolean),
        })),
    }))
  return out.length
    ? {
        reports: out,
        challenges,
        excerpts: arr(obj(data).excerpts).slice(0, 64),
        design: obj(data).design,
        replay: txt(obj(data).replay_experiment, 256),
      }
    : { error: 'shape' }
}
export function kindInfo(k: string) {
  if (has(KINDS, k)) return { code: KINDS[k][0], label: KINDS[k][1], attr: k }
  return { code: k.slice(0, 2) || '?', label: k || 'Unknown kind', attr: 'other' }
}
export function plural(n: number | null, w: string) {
  return n + ' ' + w + (n === 1 ? '' : 's')
}
export function bytes(n: number | null) {
  if (n === null) return 'unknown'
  if (n < 1024) return n + ' B'
  if (n < 1048576) return (n / 1024).toFixed(1) + ' KiB'
  return (n / 1048576).toFixed(1) + ' MiB'
}
export function tail(str: string, n: number) {
  return str.length > n ? '…' + str.slice(str.length - n + 1) : str
}
export function base(p: string) {
  var i = Math.max(p.lastIndexOf('/'), p.lastIndexOf('\\'))
  return i >= 0 ? p.slice(i + 1) : p
}
export function lines(e: Evidence) {
  if (!e.line) return '?'
  return e.endLine && e.endLine > e.line
    ? e.line + '–' + e.endLine
    : e.line + ((e.column ?? 0) > 1 ? ':' + e.column : '')
}
export function loc(e: Evidence) {
  return (e.path || '(no path)') + ':' + lines(e)
}
export function anchor(e: Evidence) {
  if (e.role === 'file') return e.path
  const span = e.endLine && e.endLine > (e.line ?? 0) ? '-' + e.endLine : ''
  return e.line ? e.path + ':' + e.line + span : e.path
}
export function shortLoc(e: Evidence, n: number) {
  var b = base(e.path) || '(no path)'
  var suffix = ':' + lines(e)
  return tail(b, Math.max(4, n - suffix.length)) + suffix
}
export function cap(str: string) {
  return str ? str.charAt(0).toUpperCase() + str.slice(1).replace(/_/g, ' ') : ''
}
export const identity = (f: Finding) => (f.recordId ? 'record/' + f.recordId : f.id ? 'finding/' + f.id : '')
export const limit = (n: number, min: number, max: number) => Math.min(max, Math.max(min, n))
export function category(e: Evidence) {
  if (/^changed_/.test(e.role)) return 'change'
  if (/^test$|assertion|_check$|test_call|_example/.test(e.role)) return 'test'
  if (/guard|condition|loop|guarantee|^when_|^unpack_test$/.test(e.role)) return 'guard'
  if (/call|literal|_behavior|target/.test(e.role)) return 'call'
  if (e.text) return 'neutral'
  return 'type'
}
export function glyph(e: Evidence) {
  if (/guard|condition|loop|^when_/.test(e.role)) return 'guard'
  if (/assertion|_check$|^test$|test_call|_example/.test(e.role)) return 'test'
  if (/call/.test(e.role)) return 'call'
  if (/premise/.test(e.role)) return 'link'
  if (e.branch) return 'branch'
  return e.text ? 'file' : 'code'
}
export function role(e: Evidence) {
  const roles: Record<string, string> = {
    unpack_test: 'Unpack and test',
    then_use: 'If true',
    other_use: 'Other path',
    changed_producer: 'Changed producer',
    changed_reader: 'Changed reader',
    changed_consumer: 'Changed consumer',
    unresolved_consumer: 'Check consumer binding',
    receiver_field: 'Receiver declaration',
    recipient: 'Recipient method',
    forwarded_value: 'Forwarded value',
    shared_owner: 'Shared owner',
    read_binding: 'State read',
    peer_materialization: 'Other collection',
    peer_output: 'Other result',
    api_call: 'API use',
    library_setting: 'Type library',
    array_origin: 'Array evidence',
    returned_value: 'Value handoff',
    initial_value: 'Starting value',
    outcome: 'Final outcome',
    first_write: 'First append',
    second_write: 'Second append',
    cleanup: 'Undo operation',
    release: 'Release guard',
    producer_origin: 'Producer binding',
    key_read: 'Indexed access',
    argument: 'Passed onward',
    invocation: 'Invoked name',
    iteration: 'Iteration',
    reexport: 'Re-export',
    receiver_alias: 'Receiver copy',
    forwarded_result: 'Forwarded result',
    call: 'Call site',
    peer_call: 'Other call site',
    candidate_definition: 'Candidate definition',
    alternative_definition: 'Existing alternative',
    peer_operation: 'Other operation',
    callback_call: 'Call in callback',
    declaration: 'Shared declaration',
    dependency_loop: 'Loop in dependency',
    stopped_at: 'Unresolved call',
    preparation: 'Prepare state',
    projected_output: 'Append result',
    producer_order: 'Earlier sort',
    order_check: 'Order check',
    projection: 'Input read',
    second_input: 'Other input',
    front_removal: 'Remove front',
    repeated_order: 'Repeated sort',
    overlap: 'Growing prefix',
    ordering: 'Full ordering',
    demand: 'Result used',
    per_item: 'Item operation',
    other_consumer: 'Other consumer',
    search: 'Search',
    skip: 'Skipped items',
    construction: 'Construction',
    wait: 'Wait',
    decision: 'Default policy',
    entry_call: 'Entry point',
    intermediate_call: 'Through',
    producer_call: 'Read here',
    producer: 'Producer',
    consumer_call: 'Passed here',
    consumer: 'Adapter',
    producer_condition: 'Condition to verify',
    next_condition: 'Next decision to check',
    reported_call: 'Measured call site',
    reported_target: 'Measured operation',
    reported_condition: 'Reported outcomes',
    other_call: 'Second caller',
    other_read: 'Other result in use',
    opposite_call: 'Caller with the opposite flag',
    peer_producer: 'Other producer',
    peer_read: 'Same field on another path',
    control_call: 'Count separately',
    field_input: 'Value supplied here',
    field_calculation: 'Common calculation',
    peer_input: 'Other representation',
    peer_field: 'Field read by a second caller',
    fresh_storage: 'New storage',
    source_loop: 'Original input',
    output_write: 'Possible output write',
    mutable_receiver: 'Method takes a mutable receiver',
    receiver_replace: 'Replace the original',
    copy_method: 'Another user of storage',
    member_copy: 'Field copied',
    shared_setup: 'Shared setup',
    setup_guard: 'First use condition',
    setup_call: 'Setup call',
    setup_entry: 'Another route to setup',
    factory_call: 'Earlier call',
    factory: 'Earlier representation',
    conversion_call: 'Conversion call',
    conversion: 'Conversion and field transfer',
    preparation_definition: 'Preparation method',
    earlier_reader: 'Read before conversion',
    later_reader: 'Read after conversion',
    policy_loop: 'Rules visited',
    policy_input: 'Input to check',
    policy_default: 'Absent input replaced',
    policy_call: 'Check applied',
    shared_policy: 'Common check',
    saved_offset: 'Position saved',
    payload_append: 'Buffer extended',
    offset_pop: 'Position retrieved',
    suffix_read: 'Suffix inspected',
    suffix_take: 'Suffix detached',
    state_install: 'Instance dictionary replaced',
    dispatch_check: 'Check actual dispatch',
    selector_call: 'Selection',
    selection_loop: 'Selection order',
    selected_item: 'Item returned',
    selected_field: 'Member selected',
    other_loop: 'Other traversal',
    traversed_field: 'Member visited',
    receiver_type: 'Parameter annotation',
    receiver_store: 'Receiver assignment',
    receiver_import: 'Declared type import',
    annotation_import: 'Type checking import',
    receiver_class: 'Annotated class',
    receiver_defaults: 'Omitted defaults',
    suggested_alternative: 'Proposed alternative',
    alternative_call: 'Work inside the alternative',
    base_method: 'Base method',
    derived_class: 'Derived class',
    base_import: 'Import of base class',
    possible_override: 'Check this override',
    proposed_override: 'Possible override in the proposal',
    proposed_call: 'Possible remaining call',
    proposed_definition: 'Proposed target',
    per_item_call: 'Per-item call',
    per_item_definition: 'Possible helper',
    outer_loop: 'Outer loop',
    inner_loop: 'Inner loop',
    membership: 'Membership test',
    append: 'Append on miss',
    key_match: 'Key comparison',
    competing_call: 'Other call to time',
    test_call: 'Test assertion',
    via_call: 'Caller',
    span: 'Selected lines',
    batch_call: 'Batch call',
    avoidable_call: 'Call before exit',
    timed_source: 'Measured source',
    when_true: 'Active when true',
    when_false: 'Active when false',
    first_example: 'First assertion',
    second_example: 'Second assertion',
    guard: 'Guard',
    boundary_call: 'Boundary call',
    possible_caller: 'Possible caller',
    shared_premise: 'Shared premise',
    test_path_occurrence: 'Text in test path',
    occurrence: 'Text match',
    filename_occurrence: 'Filename match',
    recorded_architecture: 'Architecture',
    recorded_premise: 'Premise',
    recorded_alternative: 'Prior option',
    recorded_dependency: 'Watched dependency',
    changed_alternative: 'Changed option',
    changed_dependency: 'Changed dependency',
    recorded_handoff: 'Watched caller',
    changed_handoff: 'Changed caller',
    recorded_upstream: 'Earlier input',
    changed_upstream: 'Changed earlier input',
    recorded_producer: 'Watched producer',
    recorded_consumer: 'Watched reader',
    first_prefix: 'First input limit',
    second_prefix: 'Second input limit',
    input_again: 'Input and earlier result',
    first_gate: 'First path',
    nested_gate: 'Choice within path',
    later_call: 'Next call',
    other_gate: 'Other path',
    other_condition: 'Other condition',
    returned_call: 'Returned call',
    returned_definition: 'Returned operation',
    recorded_behavior: 'Behavior',
    recorded_guarantee: 'Guarantee',
    recorded_check: 'Check',
  }
  return has(roles, e.role) ? roles[e.role] : cap(e.role) || (e.text ? 'Text match' : 'Source')
}
export function findingIcon(f: Finding) {
  const names: Record<string, string> = {
    ordering: 'compare',
    alternative: 'compare',
    drain: 'repeat',
    overlap: 'repeat',
    demand: 'aim',
    route: 'link',
    scan: 'repeat',
    area: 'trace',
    amplification: 'repeat',
    selection: 'guard',
    rebuild: 'repeat',
    batch: 'call',
    bypass: 'branch',
    opportunity: 'link',
    boundary: 'compare',
    growth: 'repeat',
    interaction: 'test',
    bound: 'aim',
    reuse: 'branch',
    repeat: 'repeat',
    probe: 'aim',
    branch: 'branch',
    record: 'record',
    reopen: 'record',
    shared: 'link',
    contrast: 'compare',
    diagnostic: 'guard',
  }
  return has(names, f.kind) ? names[f.kind] : 'search'
}
export function subject(f: Finding) {
  const main =
    (['probe', 'bypass'].includes(f.kind)
      ? f.evidence.find((e) => e.role === 'target')
      : f.evidence.find((e) => e.role === 'candidate_definition')) || f.evidence[0]
  return (
    txt(obj(f.knowledge?.intent).outcome, 320) ||
    f.shared?.premise ||
    main?.symbol ||
    (main && base(main.path)) ||
    f.summary ||
    kindInfo(f.kind).label
  )
}
export function title(f: Finding) {
  if (f.recheck) {
    if (f.recheck.state === 'historical') return 'Recheck the full outcome'
    if (f.recheck.state === 'baseline') return 'Baseline check only'
    if (f.recheck.state === 'prior') return 'Earlier observation only'
    if (f.recheck.state === 'unresolved') return 'Check input unavailable'
    if (f.recheck.state === 'changed') return 'Changed since check'
    return f.recheck.result === 'passed' ? 'Reported pass' : 'Reported failure'
  }
  if (f.kind === 'reopen') {
    const changes = f.evidence.filter((e) => e.role.startsWith('changed_'))
    if (changes.length === 1) return cap(changes[0].role.slice(8)) + ' changed'
    return changes.length ? plural(changes.length, 'input') + ' changed' : 'Changed inputs'
  }
  const names: Record<string, string> = {
    ordering: 'Order across stages',
    alternative: 'Existing alternative',
    drain: 'Front removal',
    overlap: 'Overlapping ranges',
    demand: 'Work vs. result',
    route: 'Path to trace',
    scan: 'Repeated search',
    area: 'Investigation area',
    amplification: 'Nested work',
    selection: 'Selection boundary',
    rebuild: 'Repeated build',
    batch: 'Per-item wait',
    bypass: 'Forwarding layer',
    opportunity: 'Common decision',
    boundary: 'Value boundary',
    growth: 'Scaling check',
    interaction: 'Combined case',
    bound: 'Serial timing',
    record: 'Saved decision',
    repeat: 'Repeated work',
    contrast: 'Conditional calls',
    probe: 'Investigation',
    text: 'Text match',
    lookup: 'Source',
    shared: f.shared?.explicit ? 'Shared premise' : 'Matching reports',
  }
  return has(names, f.kind) ? names[f.kind] : kindInfo(f.kind).label
}
export function subtitle(f: Finding) {
  if (f.recheck) return title(f)
  if (f.kind === 'record') return 'Recorded inputs match'
  if (f.kind === 'reopen' || f.kind === 'probe') return title(f)
  return title(f) + (f.standing ? ' · ' + f.standing : '')
}
export function compare(f: Finding, r: Report) {
  const id = identity(f)
  return id ? r.findings.find((t) => identity(t) === id) : null
}
export function describe(r: Report) {
  return r.status === 'no_match'
    ? 'No match'
    : r.status === 'partial'
      ? 'Partial'
      : r.status === 'found'
        ? 'Found'
        : 'Unknown status'
}
// Keep the route to a finding distinct from the evidence for its claim.
export function entryPath(f: Finding) {
  const all = f.evidence.map((e, i) => ({ e, i }))
  return ['span', 'test_call', 'callback_call', 'via_call'].flatMap((role) =>
    all.filter((row) => row.e.role === role && (role !== 'span' || f.kind !== 'file'))
  )
}

export function indicesOf(value: unknown): number[] {
  return Array.isArray(value) ? value.filter(Number.isInteger) : []
}
