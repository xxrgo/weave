// Source evidence, reported relationships and hypotheses retain distinct
// direction and link semantics. A change of focus never reorders the graph.
import {
  indicesOf,
  arr,
  base,
  category,
  entryPath,
  has,
  loc,
  obj,
  role,
  shortLoc,
  subject,
  title,
  txt,
  type Fields,
  type Finding,
} from './data'
import type { Box } from './camera'

export interface Selection {
  goal: number
  check: number
  extra: string
}
interface Caption {
  key: string
  label: string
  name: string
  tone: string
  ev?: number | null
  goal?: number
  check?: boolean
  checkIndex?: number
  ref?: string | null
  tag?: string
  mono?: boolean
  text?: boolean
  desc?: string
  part?: string
  change?: boolean
  short?: boolean
}
export type Card = Caption & Box & { multi: boolean }
type Endpoint = Card | null | undefined
interface LinkOptions {
  directed?: boolean
  subtle?: boolean
  text?: boolean
  spine?: boolean
  change?: boolean
  ev?: number | null
  otherArm?: boolean
}
export interface Relation extends LinkOptions {
  a: Card
  b: Card
  word: string
  info: string
}
export type Layout = ReturnType<typeof graphLayout>

/* Only typed relations get directed arrows. An assertion cited by a
   finding need not belong to either caller, so it has its own group. */
export function graphLayout(f: Finding, compact: boolean, S: Selection) {
  const boxes: Card[] = [],
    links: Relation[] = [],
    groups: { label: string; y: number }[] = []
  const multi = !!(f.shared || f.knowledge)
  const w = compact ? 164 : 260,
    gap = compact ? 64 : 116,
    row = compact ? (multi ? 84 : 66) : multi ? 98 : 78
  const step = w + gap,
    width = w * 2 + gap,
    space = compact ? 35 : 60
  let bottom = 0
  const claimed = new Set(entryPath(f).map((x) => x.i))
  function add(node: Caption, col: number, y: number, height = row, size = w): Card {
    const box = {
      ...node,
      x: Math.round(col * step + (w - size) / 2),
      y,
      w: size,
      h: height,
      multi: multi || node.key === 'finding',
    }
    boxes.push(box)
    bottom = Math.max(bottom, y + height)
    return box
  }
  function src(i: number, col: number, y: number, override: Partial<Caption> = {}) {
    const e = f.evidence[i]
    claimed.add(i)
    return add(
      {
        key: 'ev-' + i,
        ev: i,
        label: role(e),
        name: e.symbol || base(e.path) || role(e),
        desc: e.symbol ? shortLoc(e, compact ? 19 : 42) : loc(e),
        tone: category(e),
        mono: true,
        ref: e.branch || e.revision,
        text: e.text,
        ...override,
      },
      col,
      y
    )
  }
  function join(a: Endpoint, b: Endpoint, word: string, info: string, options: LinkOptions = {}) {
    if (a && b) links.push({ a, b, word, info, subtle: false, directed: true, ...options })
  }
  function pair<T>(list: T[], fn: (v: T, col: number, y: number) => void, y: number) {
    list.forEach((v, i) =>
      fn(
        v,
        i === list.length - 1 && list.length % 2 ? 0.5 : i % 2,
        y + Math.floor(i / 2) * (row + (compact ? 18 : 24))
      )
    )
  }
  function group(label: string, items: number[]) {
    if (!items.length) return
    const y = bottom + (bottom ? (compact ? 33 : 52) : 0)
    groups.push({ label, y })
    if (items.every((i) => f.evidence[i].role === 'assertion')) {
      items.forEach((i, j) => {
        const e = f.evidence[i]
        claimed.add(i)
        add(
          {
            key: 'ev-' + i,
            ev: i,
            label: role(e),
            name: e.symbol || role(e),
            desc: shortLoc(e, 22),
            tone: category(e),
            mono: true,
            short: true,
          },
          0.5,
          y + (compact ? 16 : 25) + j * (compact ? 56 : 65),
          compact ? 51 : 57,
          width
        )
      })
    } else pair(items, (i, col, top) => src(i, col, top), y + (compact ? 19 : 24))
  }
  const indices = f.evidence.map((_, i) => i).filter((i) => !claimed.has(i))
  const ofRole = (name: string) => indices.filter((i) => f.evidence[i].role === name)
  const byRole = (name: string) => ofRole(name)[0]
  const def = byRole('candidate_definition')
  const use =
    f.kind === 'repeat'
      ? [byRole('first_call'), byRole('second_call')]
      : f.kind === 'contrast'
        ? ofRole('alternative_call')
        : [byRole('call'), byRole('peer_call')]
  const byName = (a: Endpoint, b: Endpoint) =>
    join(
      a,
      b,
      'by name',
      'The call names this candidate. Check the runtime binding and arguments before relying on it.',
      { subtle: true }
    )
  const at = (name: string, col: number, level: number) =>
    byRole(name) === undefined ? null : src(byRole(name), col, level * (row + space))

  // Match a layout only when the requisite evidence roles are present.
  // Each builder leaves the remaining locations for the common footer.
  function draw() {
    if (operations()) return
    if (consumers()) return
    if (stages()) return
    if (iteration()) return
    if (navigation()) return
    if (recorded()) return
    citations()
  }

  function operations() {
    if (f.kind === 'typed_recipients' && ofRole('receiver_field').length === 2) {
      const sites = [byRole('consumer_call'), byRole('peer_call')]
      const calls = sites.map((i, col) => (Number.isInteger(i) ? src(i, col, row + space) : null))
      join(
        calls[0],
        calls[1],
        'compare',
        'Matching input types leave runtime identity and timing open. Trace both calls on one change.',
        { subtle: true, directed: false }
      )
      ofRole('receiver_field').forEach((i, col) => {
        const field = src(i, col, 0)
        join(
          field,
          calls[col],
          'type',
          'The shared header declares this field. Check the concrete receiver.',
          {
            subtle: true,
            directed: false,
          }
        )
        const def = indices.find(
          (j) => j > sites[col] && ['target', 'recipient'].includes(f.evidence[j].role)
        )
        if (def !== undefined)
          join(
            calls[col],
            src(def, col, 2 * (row + space)),
            'possible',
            'The field type, method name and argument count match. Confirm actual dispatch.',
            { subtle: true }
          )
      })
    } else if (f.kind === 'dispatch_pair') {
      const source = at('producer', 0.5, 0)
      ofRole('producer_call')
        .slice(0, 2)
        .forEach((i, col) => {
          const read = src(i, col, row + space),
            use = at(col ? 'peer_call' : 'consumer_call', col, 2)
          join(
            source,
            read,
            'read',
            'Check the returned path and its conditions, including any forwarding operation.',
            { subtle: true }
          )
          join(
            read,
            use,
            'input',
            'The local variable is an argument to this call. Check identity and intervening effects.'
          )
        })
    } else if (f.kind === 'runtime_surface') {
      const origin = at('array_origin', 0, 0),
        api = at('api_call', 0, 1),
        cfg = at('library_setting', 1, 1)
      join(origin, api, 'receiver', 'Trace the array-producing expression and confirm its runtime type.', {
        subtle: true,
      })
      join(
        api,
        cfg,
        'check',
        'Check which compiler settings apply. Type coverage and runtime availability require separate tests.',
        { subtle: true, directed: false }
      )
    } else if (f.kind === 'repeated_order') {
      const left = at('first_call', 0, 0),
        right = at('second_call', 1, 0),
        sort = at('ordering', 0.5, 1)
      join(left, sort, 'orders', 'Trace the direct build on this path.', { subtle: true })
      join(
        right,
        sort,
        'orders',
        'The helper may also build this order. Check if both reads still see the same state.',
        { subtle: true }
      )
      join(
        sort,
        at('projection', 0.5, 2),
        'projects',
        'Compare the complete order, ties and range endpoints.'
      )
    } else if (f.kind === 'ordering_policy') {
      const a = at('ordering', 0, 1),
        b = at('peer_operation', 1, 1)
      join(at('materialization', 0, 0), a, 'orders', 'Inspect the original vector and callback.')
      join(at('peer_materialization', 1, 0), b, 'orders', 'Inspect memory retained for keys.')
      join(a, b, 'compare', 'Count key calls and compare callback effects.', {
        directed: false,
        subtle: true,
      })
      join(a, at('projection', 0, 2), 'yields', 'Verify the original order.')
      join(b, at('peer_output', 1, 2), 'yields', 'Check duplicates and ties.')
    } else if (f.kind === 'rollback') {
      const a = at('first_write', 0, 0),
        g = at('guard', 0, 1),
        b = at('second_write', 0, 2),
        cleanup = at('cleanup', 1, 2)
      join(a, g, 'arms', 'The cleanup guard is constructed after the first append.')
      join(g, b, 'then', 'Fail this append during a replay.')
      join(b, cleanup, 'unwind', 'Check whether the guard undoes the first append on failure.', {
        subtle: true,
      })
      join(b, at('release', 0, 3), 'success', 'The successful path releases the guard.')
    } else if (f.kind === 'serial_callback') {
      const cb = at('callback_invocation', 0.5, 1)
      join(at('initial_value', 0, 0), cb, 'input', 'Check the first argument.')
      join(at('outer_loop', 1, 0), cb, 'calls', 'The current callback is explicitly invoked and awaited.')
      join(
        cb,
        at('outcome', 0.5, 2),
        'result',
        'Trace the updated input to the next callback, then to the final result.'
      )
    } else return false
    return true
  }

  function consumers() {
    if (
      ['reuse', 'repeat', 'contrast'].includes(f.kind) &&
      use.length === 2 &&
      use.every(Number.isInteger) &&
      def !== undefined
    ) {
      const guards = ofRole('guard')
      const condition = at('condition', 0.5, 0),
        forwarding = at('forwarding_call', 1, 0)
      const lower = guards.length || condition || forwarding
      const input = use.map((i, col) => {
        const e = f.evidence[i]
        const g = guards.find((j) => f.evidence[j].path === e.path && f.evidence[j].symbol === e.symbol)
        const guard = g !== undefined ? src(g, col, 0) : null
        const caller = src(i, col, lower ? row + space : 0)
        join(
          guard,
          caller,
          'guards',
          'The cited condition precedes this call in the same function. Test both sides of it before sharing work.'
        )
        join(
          condition,
          caller,
          'one arm',
          'Only one of the two arms runs for each evaluation of this condition.'
        )
        if (col === 1)
          join(
            forwarding,
            caller,
            'forwards',
            'This wrapper appears to pass the same arguments along. Confirm the actual binding and effects.',
            { subtle: true }
          )
        return caller
      })
      const target = src(def, 0.5, bottom + space)
      input.forEach((caller) => byName(caller, target))
    } else if (f.kind === 'ordering' && byRole('target') !== undefined) {
      const owner = at('target', 0, 0),
        early = at('producer_order', 1, 0) || at('order_check', 1, 0)
      const input = at('projection', 1, 1),
        append = at('projected_output', 0, 1),
        other = at('second_input', 1, 2),
        sort = at('ordering', 0, 2)
      join(owner, early, 'path', 'Check that the workload reaches this stage.', { subtle: true })
      join(early, input, 'order?', 'Verify the same collection, order, comparator and mutation history.', {
        subtle: true,
      })
      join(input, append, 'projects', 'The appended value uses a value read during this traversal.')
      join(append || input, sort, 'sorts', 'The result is sorted again. Compare merging the runs directly.')
      join(other, sort, 'adds', 'Check where this second input must go when the keys tie.')
    } else if (
      ['selection_pair', 'representation', 'receiver_use'].includes(f.kind) &&
      byRole('alternative_definition') !== undefined
    ) {
      const split = byRole('alternative_definition')
      const left = at('target', 0, 0),
        right = at('alternative_definition', 1, 0)
      join(
        left,
        right,
        'compare',
        'Inspect the two implementations independently. The comparison does not establish a call between them.',
        { directed: false, subtle: true }
      )
      const levels = [1, 1]
      indices
        .filter((i) => !claimed.has(i))
        .forEach((i) => {
          const col = i < split ? 0 : 1
          const item = src(i, col, (row + space) * levels[col]++)
          join(
            col ? right : left,
            item,
            'inspect',
            'Check the cited expression, its inputs and the controlling conditions.',
            { directed: false, subtle: true }
          )
        })
    } else if (f.kind === 'result_branch' && ofRole('unpack_test').length) {
      const source = at('producer_origin', 0.5, 0)
      const tests = ofRole('unpack_test'),
        yes = ofRole('then_use'),
        other = ofRole('other_use')
      const pair = tests.length === 2
      tests.forEach((idx, i) => {
        const reader = f.outputs.readers.find((r) => r.test === idx)
        const label = 'Unpack and test' + (f.outputs.tested ? ' · ' + f.outputs.tested : '')
        const action = (name?: string) => (name ? { name, mono: !name.includes(' ') } : {})
        const test = src(idx, pair ? i : 0.5, row + space, { label })
        join(source, test, 'unpack', 'Verify which values the producer returns on this path.', {
          subtle: true,
        })
        if (yes[i] !== undefined)
          join(
            test,
            src(yes[i], pair ? i : 0, 2 * (row + space), action(reader?.yes)),
            'true',
            'The first statement under the condition uses the cited outputs.'
          )
        if (other[i] !== undefined)
          join(
            test,
            src(other[i], pair ? i : 1, (pair ? 3 : 2) * (row + space), action(reader?.other)),
            'other',
            'Check this use on a different path. A further condition may select it.',
            { otherArm: pair }
          )
      })
    } else if (f.kind === 'consumers' && byRole('target') !== undefined) {
      const left = at('target', 0, 0),
        right = at('alternative_definition', 1, 0)
      const a = at('producer_call', 0, 1),
        b = at('peer_call', 1, 1)
      join(left, a, 'uses', 'Inspect the selected expression and its arguments.')
      join(right, b, 'uses', 'Compare what this consumer needs from the producer.')
      join(
        a,
        b,
        'compare',
        'The two expressions share a lexical origin. Check dispatch and the result on the same inputs.',
        { directed: false, subtle: true }
      )
      const split = byRole('alternative_definition')
      const origins = ofRole('producer_origin')
      origins.forEach((i, k) => {
        const source = src(i, origins.length === 1 ? 0.5 : k, 2 * (row + space))
        if (!k) byName(a, source)
        if (k || origins.length === 1) byName(b, source)
      })
      indices
        .filter((i) => !claimed.has(i))
        .forEach((i) => {
          const col = i < split ? 0 : 1
          join(
            col ? b : a,
            src(i, col, 3 * (row + space)),
            'inspect',
            'Verify this use on the actual path, including any delayed invocation.',
            { subtle: true }
          )
        })
    } else if (f.kind === 'alternative' && byRole('target') !== undefined) {
      const a = at('target', 0, 0),
        b = at('alternative_definition', 1, 0)
      const x = at('operation', 0, 1) || at('call', 0, 1),
        y = at('peer_operation', 1, 1) || at('peer_call', 1, 1)
      const preparation = at('preparation', 1, 2)
      join(
        preparation,
        y || b,
        'prepares',
        'Verify the setup stores the data used by this reader and keeps it fresh.',
        { subtle: true }
      )
      join(
        a,
        b,
        'compare',
        'These are candidates for comparison. A similar implementation cannot establish equivalence.',
        { directed: false, subtle: true }
      )
      if (byRole('peer_call') !== undefined) {
        const test = at('guard', 0.5, 2)
        byName(x, a)
        byName(y, b)
        join(test, x, 'one arm', 'Confirm the condition that selects this implementation.')
        join(test, y, 'other arm', 'Exercise this path with the same input.')
      } else {
        join(a, x, 'uses', 'Inspect how this operation uses the dependency.')
        join(b, y, 'uses', 'Check the peer implementation on the same input.')
      }
    } else return false
    return true
  }

  function stages() {
    if (f.kind === 'demand' && byRole('target') !== undefined) {
      const nested = byRole('producer') !== undefined
      const owner = at('target', 0, 0)
      const caller = at('producer_call', 0, 1),
        producer = at('producer', 1, 1)
      const work = at('ordering', 1, nested ? 2 : 0) || at('materialization', 1, nested ? 2 : 0)
      const need = at('demand', 0, nested ? 2 : 1)
      const peer = at('other_consumer', 1, 0)
      join(owner, caller || work, 'starts', 'The selected operation reaches the work shown here.')
      byName(caller, producer)
      byName(peer, producer)
      join(producer, work, 'builds', 'The candidate producer returns the full result.')
      join(
        work,
        need,
        'consumed',
        'Check how much output is needed and whether producing the rest has observable effects.'
      )
    } else if (
      ['scan', 'batch', 'rebuild', 'area', 'amplification', 'selection', 'drain', 'overlap'].includes(
        f.kind
      ) &&
      byRole('target') !== undefined
    ) {
      const owner = at('target', 0, 0),
        outer = at('outer_loop', 1, 0)
      const stage =
        at('front_removal', 1, 1) ||
        at('overlap', 1, 1) ||
        at('skip', 1, 1) ||
        at('wait', 1, 1) ||
        at('search', 1, 1) ||
        at('construction', 1, 1) ||
        at('inner_loop', 1, 1) ||
        at('per_item', 1, 1)
      const key = at('key_match', 0, 1)
      const sort = at('repeated_order', 0, 1)
      join(
        sort,
        stage,
        'precedes',
        'The loop sorts the same sequence before removing an item. Check tie order.'
      )
      const kept = byRole('skip') !== undefined ? at('per_item', 0, 1) : null
      const target = at('candidate_definition', 0, 1),
        inner = at('dependency_loop', 0, 2)
      join(owner, outer, 'iterates', 'Trace the loop in the representative workload.')
      join(outer, stage, 'per item', 'Check actual counts. A loop can be tiny or exit early.')
      join(stage, key, 'compares', 'The comparison uses both inputs. Check equality, duplicates and order.')
      join(stage, kept, 'retains', 'Measure how many items reach the operation after the guard.')
      byName(stage, target)
      join(target, inner, 'visits', 'Check whether different calls visit the same data.')
      const peer = at('alternative_definition', 1, 2)
      join(
        target || stage,
        peer,
        'compare',
        'Check how this implementation handles duplicates, errors, changes and ordering.',
        { directed: false, subtle: true }
      )
      join(
        at('preparation', 1, 3),
        peer,
        'prepares',
        'Inspect initialization, invalidation and setup cost.',
        {
          subtle: true,
        }
      )
    } else if (f.kind === 'route' && byRole('target') !== undefined) {
      const owner = at('target', 0, 0),
        start = at('entry_call', 1, 0)
      const mid = at('intermediate_call', 1, 1),
        last = at('candidate_definition', 1, 2)
      const condition = at('guard', 0, 1)
      join(owner, start, 'calls', 'The selected operation contains this call.')
      if (mid) {
        byName(start, mid)
        byName(mid, last)
      } else byName(start, last)
      join(condition, mid, 'guards', 'Trace both outcomes of this condition.')
    } else if (f.kind === 'bypass' && byRole('target') !== undefined) {
      const caller = at('caller', 0, 0),
        owner = at('target', 0, 1)
      const forward = at('forward', 0, 2),
        direct = at('direct_call', 1, 2),
        impl = at('candidate_definition', 1, 1)
      byName(caller, owner)
      join(owner, forward, 'forwards', 'The entire body returns a single call with the same argument.')
      byName(forward, impl)
      byName(direct, impl)
    } else if (f.kind === 'opportunity' && byRole('target') !== undefined) {
      const routes = ofRole('entry_call')
      const depth = routes.slice(0, 2).some((i) => f.evidence[i + 1]?.role === 'intermediate_call') ? 2 : 1
      const target = at('target', 0.5, depth)
      const col = routes.length > 2 ? 1 : 0.5
      const policy = at('decision', col, depth + 1) || at('outer_loop', col, depth + 1)
      join(
        target,
        policy,
        byRole('decision') === undefined ? 'iterates' : 'defaults',
        'Check how the operation treats its inputs.'
      )
      routes.forEach((idx, j) => {
        const e = f.evidence[idx],
          goal = f.affected.find((a) => a.entry.path === e.path && a.entry.symbol === e.symbol)
        const col = j % 2,
          dir = j < 2 ? -1 : 1
        const hop = f.evidence[idx + 1]?.role === 'intermediate_call'
        const y = (depth + dir) * (row + space)
        const mid = hop ? src(idx + 1, col, y) : null
        const entry = src(
          idx,
          col,
          y + (hop ? dir * (row + space) : 0),
          goal ? { name: goal.goal, label: e.symbol, mono: false, tone: 'test' } : {}
        )
        byName(entry, mid || target)
        if (mid) byName(mid, target)
      })
      group(
        'Scaling evidence',
        indices.filter((i) => !claimed.has(i))
      )
    } else if (f.kind === 'boundary' && byRole('decision') !== undefined) {
      const entry = at('entry_call', 0.5, 0)
      const owner = at('target', 0.5, entry ? 1 : 0)
      const source = at('producer_call', 0, 1),
        sink = at('consumer_call', 1, 1)
      const producer = at('producer', 0, 2),
        adapter = at('consumer', 1, 2)
      const decision = at('decision', adapter ? 1 : 0.5, adapter ? 3 : entry ? 2 : 1)
      byName(entry, owner)
      join(owner, source, 'reads', 'Inspect what the producer returns before the next conversion.')
      join(source, sink, 'result', 'The producer result is the input to this adapter.')
      byName(source, producer)
      byName(sink, adapter)
      join(
        adapter || owner,
        decision,
        'defaults',
        'Test whether the fallback loses information the caller needs.'
      )
    } else return false
    return true
  }

  function iteration() {
    if (
      (f.kind === 'growth' && byRole('demand') !== undefined) ||
      (f.kind === 'probe' && byRole('per_item_definition') !== undefined)
    ) {
      const owner = at('target', 0, 0),
        outer = at('outer_loop', 1, 0)
      const call = at('per_item_call', 1, 1),
        helper = at('per_item_definition', 0, 1)
      const inner = at('key_match', 0, 2) || at('batch_call', 0, 2)
      const use = at('demand', 1, 2) || at('candidate_definition', 1, 2)
      join(owner, outer, 'visits', 'Check how many items reach the caller on a representative case.')
      join(outer, call, 'per item', 'Verify the iterator, binding and actual number of invocations.')
      byName(call, helper)
      join(helper, inner, 'uses', 'Check the item argument and the independently supplied input.')
      if (byRole('demand') !== undefined)
        join(
          inner,
          use,
          'tests',
          'Check the full predicate, duplicate keys and whether the caller tests for absence.'
        )
      else byName(inner, use)
    } else if (f.kind === 'growth' && byRole('target') !== undefined) {
      const owner = at('target', 0, 0),
        outer = at('outer_loop', 1, 0)
      const call = at('per_item_call', 1, 1),
        helper = at('per_item_definition', 0, 1)
      const level = helper ? 2 : 1
      const scan = at('membership', helper ? 0 : 1, level) || at('inner_loop', helper ? 0 : 1, level)
      const effect = at('append', helper ? 1 : 0, level) || at('key_match', helper ? 1 : 0, level)
      join(outer, call, 'per item', 'The loop passes its item and a separate collection.')
      byName(call, helper)
      join(
        owner,
        outer,
        'iterates',
        'This loop belongs to the selected function. Verify that the workload reaches it.'
      )
      join(
        helper || outer,
        scan,
        helper ? 'checks' : 'per item',
        'Count comparisons as the input grows. Early exits or indexed membership may make this cheap.'
      )
      if (byRole('append') !== undefined)
        join(
          scan,
          effect,
          'on miss',
          'The same collection can grow before the next membership test. Check append order and memory.'
        )
      else
        join(
          scan,
          effect,
          'compares',
          'The condition uses one key from each loop. Check repeated keys and effect order.'
        )
      group('Compare time', ofRole('competing_call'))
    } else if (f.kind === 'interaction' && byRole('target') !== undefined) {
      const owner = at('target', 0.5, 0)
      const flags = indices.filter((i) => /^when_/.test(f.evidence[i].role))
      flags.slice(0, 2).forEach((i, col) => {
        const flag = src(i, col, row + space)
        const example = at(col ? 'second_example' : 'first_example', col, 2)
        join(owner, flag, 'checks', 'This condition refers to a parameter of the selected operation.')
        join(
          flag,
          example,
          'example',
          'The test supplies a value that selects this condition separately. Check if the combined state is reachable.',
          { directed: false }
        )
      })
    } else if (f.kind === 'probe' && byRole('target') !== undefined) {
      const owner = at('target', 0, 0)
      const boundary = at('boundary_call', 1, 0) || at('batch_call', 1, 0) || at('avoidable_call', 1, 0),
        loop = at('loop', 0, 1)
      const operation = at('materialization', boundary ? 0 : 1, boundary ? 1 : 0)
      const endpoint = at('candidate_definition', 1, 1)
      const dep = at('dependency_loop', 1, 1) || at('dependency_guard', 1, 1)
      const exit = at('later_guard', 0, 1)
      join(
        owner,
        boundary || operation,
        'calls',
        'The named operation is called here. The source alone cannot establish its run time.'
      )
      join(
        boundary,
        loop,
        'inside loop',
        'The cited call is inside this loop. Check the actual number of iterations and distinct inputs.',
        { ev: loop?.ev }
      )
      join(
        boundary,
        exit,
        'before exit',
        'The later guard may need the result. Check both outcomes before moving the call.',
        { ev: exit?.ev }
      )
      byName(boundary || operation, endpoint)
      if (boundary && operation)
        join(
          endpoint,
          operation,
          'contains',
          'This candidate reads or builds a collection. Check which elements the caller actually consumes.'
        )
      join(
        boundary,
        dep,
        'candidate',
        'Follow this possible definition to the cited control flow. Verify the binding before using run-time measurements.',
        { subtle: true }
      )
    } else return false
    return true
  }

  function navigation() {
    if (f.kind === 'branch' && f.evidence.length > 1) {
      const branch = src(0, 0, 0)
      const other = at('current_definition', 1, 0) || at('file', 1, 0) || at('occurrence', 1, 0)
      join(
        branch,
        other,
        'compare',
        'This location belongs to another revision. Compare behavior and dependencies before reusing it.',
        { subtle: true, directed: false }
      )
      join(
        branch,
        at('branch_assertion', 0, 1),
        'assertion',
        'This assertion was reported in the branch test. No test result is implied.'
      )
    } else if ((f.kind === 'lookup' || f.kind === 'diagnostic') && f.evidence.length > 1) {
      const caller = at('possible_caller', 0, 0)
      const primary = src(0, 0, caller ? row + space : 0)
      if (f.kind === 'lookup') byName(caller, primary)
      else
        join(
          caller,
          primary,
          'possible caller',
          'The caller names the function containing this literal. Confirm the actual error path.',
          { subtle: true }
        )
      const other = at('ambiguous_definition', 1, caller ? 1 : 0) || at('other_literal', 1, caller ? 1 : 0)
      join(
        primary,
        other,
        'also found',
        'The same name or literal appears in a separate location. Check which path is active.',
        { directed: false, subtle: true }
      )
      const control = at('condition', 0, caller ? 2 : 1) || at('nearby_condition', 0, caller ? 2 : 1)
      join(
        primary,
        control,
        'condition',
        'Inspect the cited condition in the same operation. Its presence does not prove a failing path.',
        { directed: false }
      )
    } else return false
    return true
  }

  function recorded() {
    if (f.kind === 'shared' && f.shared?.goals.length && f.evidence.length) {
      const data = f.shared
      const root = src(0, 0.5, 0, {
        name: data.premise || f.evidence[0].symbol || base(f.evidence[0].path),
        label: !data.explicit ? 'Matching reports' : data.changed ? 'Changed premise' : 'Shared premise',
      })
      const goals = data.goals
      const onlyPair = goals.length <= 2
      if (onlyPair) {
        goals.forEach((g, i) => {
          const col = goals.length === 1 ? 0.5 : i
          const node = add(
            { key: 'g-' + i, goal: i, label: 'Goal', name: g.goal, tone: 'test' },
            col,
            row + space
          )
          join(
            node,
            root,
            data.explicit ? 'depends on' : 'also cites',
            data.explicit
              ? 'The goal explicitly cites this premise at the same recorded source and revision.'
              : 'The reports name the same blocker and input. A dependency has not been established.',
            { subtle: !data.explicit, directed: data.explicit }
          )
          if (g.checks.length) {
            // check_changed is an aggregate. Use the individual citation to
            // avoid labelling an unchanged sibling as changed.
            const chosen =
              S.goal === i && S.extra === 'check'
                ? S.check
                : Math.max(
                    0,
                    g.checks.findIndex((c) => c.role === 'changed_check')
                  )
            const c = g.checks[chosen],
              changed = c.role === 'changed_check'
            const position = g.checks.length > 1 ? ' ' + (chosen + 1) + '/' + g.checks.length : ''
            const check = add(
              {
                key: 'check-' + i,
                goal: i,
                check: true,
                checkIndex: chosen,
                name: c.symbol || base(c.path),
                label: (changed ? 'Changed check' : 'Check') + position,
                desc: shortLoc(c, compact ? 19 : 42),
                tone: changed ? 'change' : 'call',
                mono: true,
              },
              col,
              2 * (row + space)
            )
            join(node, check, 'checked by', g.check, { directed: true })
          }
        })
      } else {
        const y = bottom + space
        goals.forEach((g, i) => {
          const node = add(
            { key: 'g-' + i, goal: i, label: 'Goal', name: g.goal, tone: 'test' },
            i % 2,
            y + Math.floor(i / 2) * (row + 24)
          )
          join(node, root, data.explicit ? 'depends on' : 'also cites', g.reason || f.objection, {
            spine: true,
            directed: data.explicit,
            subtle: !data.explicit,
          })
        })
      }
    } else if (f.knowledge && arr(f.knowledge.relations).length) {
      const k = f.knowledge
      const rels = arr(k.relations).slice(0, 24).map(obj)
      const nodes = new Map<string, Card>()
      type Slot = [number, number, string, unknown, string]
      const slots: Record<string, Slot> = {
        intent: [0, 0, 'Intent', obj(k.intent).outcome, 'test'],
        architecture: [1, 0, 'Architecture', obj(k.architecture).structure, 'call'],
        behavior: [1, 1, 'Behavior', obj(k.behavior).operation, 'type'],
        reasoning: [
          0,
          1,
          'Reasoning',
          obj(k.reasoning).decision || obj(k.reasoning).why || obj(k.reasoning).blocker,
          'guard',
        ],
        premise: [0, 2, 'Premise', obj(obj(k.reasoning).premise).id, 'guard'],
      }
      const checks = rels.filter((r) => r.kind === 'checked_by')
      function part(n: Fields, relation: Fields) {
        n = obj(n)
        const kind = txt(n.kind, 32),
          ident = kind + '/' + txt(n.id, 128)
        if (nodes.has(ident)) return nodes.get(ident)
        let args: Slot
        if (kind === 'check') args = [1, 2, 'Check', null, 'test']
        else if (has(slots, kind)) args = slots[kind]
        else return null
        const [col, level, type, text, tone] = args
        const v = kind === 'premise' ? obj(obj(k.reasoning).premise) : obj(k[kind])
        const bound = kind === 'premise' ? obj(v.evidence) : obj(arr(v.evidence)[0])
        const idx =
          kind === 'check'
            ? indicesOf(relation.evidence_indices)[0]
            : f.evidence.findIndex(
                (e) => e.path === bound.path && e.line === bound.line && e.role === bound.role
              )
        const e = Number.isInteger(idx) ? f.evidence[idx] : null
        const state = txt(kind === 'check' ? relation.state : v.state, 32)
        const change = state === 'changed' || state === 'unresolved'
        const name = txt(text, 320) || e?.symbol || base(e?.path || '') || type
        const node = add(
          {
            key: e && !claimed.has(idx) ? 'ev-' + idx : 'part-' + kind,
            ev: e ? idx : null,
            part: kind,
            label: type,
            name,
            desc: e ? shortLoc(e, compact ? 19 : 40) : '',
            tone: change ? 'change' : tone,
            change,
            mono: kind === 'check' || kind === 'premise',
            tag: state && state !== 'unknown' ? state : '',
          },
          col,
          level * (row + space)
        )
        if (e) claimed.add(idx)
        nodes.set(ident, node)
        return node
      }
      rels.forEach((r) => {
        const a = part(r.from, r)
        if (r.kind === 'checked_by' && checks.length > 1) return
        const b = part(r.to, r),
          word = txt(r.kind, 40).replace(/_/g, ' ')
        const source = indicesOf(r.evidence_indices).find((i) => Number.isInteger(i) && f.evidence[i])
        join(
          a,
          b,
          word,
          'Reported relationship. Supporting input is ' + (txt(r.state, 24) || 'unknown') + '.',
          { ev: source, change: r.state === 'changed' || r.state === 'unresolved' }
        )
      })
      if (checks.length > 1) {
        // Parallel checks share a subject. Stacking their arrows through
        // each other would make one check appear dependent on the next.
        const targets = checks
          .flatMap((r) => indicesOf(r.evidence_indices))
          .filter((i) => Number.isInteger(i) && f.evidence[i] && !claimed.has(i))
        group('Checks for ' + txt(obj(checks[0].from).kind, 24), [...new Set(targets)])
      }
    } else return false
    return true
  }

  function citations() {
    if (indices.length === 1) {
      src(indices[0], 0.5, 0)
    } else if (f.evidence.length) {
      const head = add(
        { key: 'finding', label: title(f), name: f.summary || subject(f), tone: 'type' },
        0.5,
        0,
        row,
        compact ? w + 70 : w + 92
      )
      indices.forEach((i) => {
        const e = f.evidence[i]
        const node = src(i, i % 2, row + space + Math.floor(i / 2) * (row + (compact ? 17 : 24)))
        join(
          head,
          node,
          e.text ? 'text' : e.branch ? 'revision' : 'cites',
          e.text
            ? 'This is a text location. Its execution and binding are unknown.'
            : e.branch
              ? 'This reference comes from a different revision. Check compatibility in isolation.'
              : 'The finding cites this location. Its role is ' + role(e).toLowerCase() + '.',
          { spine: true, subtle: !!(e.branch || e.revision), text: e.text, directed: false }
        )
      })
    }
  }

  draw()
  group(
    'Other locations',
    indices.filter((i) => !claimed.has(i) && f.evidence[i].role !== 'assertion')
  )
  group(
    'Cited assertions',
    indices.filter((i) => !claimed.has(i) && f.evidence[i].role === 'assertion')
  )
  return { boxes, links, groups, width, height: bottom }
}
