import { Fragment, useMemo, useState, type ReactNode } from 'react'
import { arr, cap, obj, txt, bytes, normEvidence, loc, role, type Fields } from './data'
import {
  format,
  items,
  labelOf,
  number,
  words,
  type Area,
  type Atlas,
  type Link,
  type SourceFile,
} from './atlas'
import { Icon } from './scene'

type Go = (id: string) => void
const tabs = ['Files', 'Paths', 'Contracts', 'Tests', 'History'] as const
export type Tab = (typeof tabs)[number]
const review = (v: unknown) =>
  v === 'current' ? 'Reviewed' : v === 'earlier_snapshot' ? 'Earlier review' : cap(txt(v))
const empty: Record<Tab, string> = {
  Files: 'No admitted files.',
  Paths: 'No supported call paths here.',
  Contracts: 'No contracts supplied for this area.',
  Tests: 'No declared tests or resolved test calls here.',
  History: 'No investigation has been retained for this area.',
}

function Rows({ label, values }: { label: string; values: unknown }) {
  return (
    <>
      {words(values).map((v, i) => (
        <p key={i}>
          <b>{label}</b> {v}
        </p>
      ))}
    </>
  )
}

function Terms({ fact }: { fact: Fields }) {
  const d = fact
  return (
    <>
      {arr(d.when).map((w, i) => (
        <p className="guard" key={i}>
          When <code>{txt(w.config)}</code> is {words(w.any_of).join(' or ')}
        </p>
      ))}
      <p>{txt(d.statement)}</p>
      {d.description && <p className="small">{txt(d.description)}</p>}
      {arr(d.bounds).map((b, i) => (
        <p key={i}>
          <code>{[b.measure, b.op, b.limit, b.unit].map((x) => txt(x)).join(' ')}</code>
        </p>
      ))}
      <Rows label="Before" values={d.pre} />
      <Rows label="After" values={d.post} />
      {Object.entries(obj(d.errors)).map(([k, v]) => (
        <p key={k}>
          <b>On {k}</b> {txt(v)}
        </p>
      ))}
      {d.because && (
        <p>
          <b>Why</b> {txt(d.because)}
        </p>
      )}
      <Rows label="Considered" values={d.alternatives} />
    </>
  )
}
function Binding({ fact, at, test }: { fact: Fields; at: string; test?: boolean }) {
  const purposes = obj(fact.purposes)
  return (
    <>
      <p>
        {test && <b>Declared test </b>}
        <code>{at}</code>
      </p>
      {Object.hasOwn(purposes, at) && <p className="small">{txt(purposes[at])}</p>}
    </>
  )
}
function Contract({ fact }: { fact: Fields }) {
  return (
    <>
      <Terms fact={fact} />
      {words(fact.at).map((ref) => (
        <Binding key={ref} at={ref} fact={fact} />
      ))}
      {words(fact.tests).map((ref) => (
        <Binding key={'test-' + ref} at={ref} test fact={fact} />
      ))}
      <Rows label="Gap" values={fact.gaps} />
      {!!(fact.changed || fact.missing) && (
        <p className="guard">
          {number(fact.changed)} changed · {number(fact.missing)} missing references
        </p>
      )}
      <Rows label="Changed input" values={fact.changed_refs} />
      {arr(fact.relations).map((x, i) => (
        <p key={i}>
          {cap(txt(x.kind))} → {txt(x.to)}
        </p>
      ))}
    </>
  )
}
function History({ item }: { item: Fields }) {
  const fields = [
    ['Preserve', 'must_hold'],
    ['Decision', 'decision'],
    ['Why', 'reason'],
    ['Alternative', 'alternative'],
    ['Risk', 'caveat'],
    ['Revisit', 'revisit'],
    ['Check', 'check'],
    ['Last result', 'latest_result'],
  ]
  return (
    <>
      <p className="small">
        {txt(item.record_id)} · {item.active ? 'Latest report' : 'Earlier report'} ·{' '}
        {items(number(item.attempts), 'attempt')}
      </p>
      {fields.map(([name, key]) =>
        item[key] ? (
          <p key={key}>
            <b>{name}</b> {txt(item[key])}
          </p>
        ) : null
      )}
      <Rows label="Entry" values={item.entries} />
      <Rows label="Test" values={item.tests} />
    </>
  )
}
function Native({ site }: { site: Fields }) {
  return (
    <>
      <p className="small">
        {txt(site.basis)} {site.deferred ? ' · deferred callback' : ''}
        {site.guarded ? ' · guarded' : ''}
      </p>
      {site.build_guard && (
        <p>
          Build condition {txt(site.build_guard)} at L{number(site.guard_line)}
        </p>
      )}
      {site.receiver_declaration ? (
        <p>
          Receiver declared at <code>{txt(site.receiver_declaration)}</code>
        </p>
      ) : (
        !!site.receiver_line && <p>Receiver declared at L{number(site.receiver_line)}</p>
      )}
      {site.declaration && (
        <p>
          Declaration <code>{txt(site.declaration)}</code>
        </p>
      )}
      {arr(site.checks).map((c, i) => (
        <p key={i}>
          {c.kind === 'enclosing' ? 'Enclosing assertion' : 'Following check on the same receiver'} ·{' '}
          {txt(c.name)} · L{number(c.line)}:{number(c.column)}
        </p>
      ))}
    </>
  )
}
export function SourcePath({ link, area, go }: { link: Link; area?: Area; go?: Go }) {
  const peer = link.from_area === area?.id ? link.to_area : link.from_area
  return (
    <>
      <p>
        <b>At </b>
        <code>{txt(link.from)}</code> · line {link.line}
        {link.cpp ? ':' + number(link.cpp.column) : ''}
      </p>
      {arr(link.via)
        .map(normEvidence)
        .map((e, i) => (
          <p key={i}>
            {role(e)} <code>{loc(e)}</code>
          </p>
        ))}
      <p>
        <b>To </b>
        <code>{txt(link.to)}</code>
      </p>
      {link.cpp && <Native site={link.cpp} />}
      <p className="small">
        {link.kind === 'test'
          ? 'A test references this operation. No execution result is implied.'
          : 'Check that the active build uses this binding.'}
      </p>
      {link.restricted && (
        <p className="changed">
          {link.from_area} reports a dependency restriction on {link.to_area}.
        </p>
      )}
      {go && peer !== area?.id && (
        <button className="action" onClick={() => go(peer)}>
          Open {labelOf(peer)} <Icon name="arrow" />
        </button>
      )}
    </>
  )
}

function FileDetail({ file: f }: { file: SourceFile }) {
  const [message, setMessage] = useState('Copy anchor')
  return (
    <>
      <p>
        {cap(f.basis)} · {items(f.functions, 'function')} · {items(f.calls, 'call')} ·{' '}
        {items(f.tests, 'test-source function')}
      </p>
      {!!f.assertions && <p>{items(f.assertions, 'assertion site')}</p>}
      {!!f.conditional && <p>{items(f.conditional, 'variant-aware function')}</p>}
      {!!f.unavailable && <p>{items(f.unavailable, 'unavailable body')}</p>}
      <code>{f.anchor}</code>
      <button
        className="action"
        onClick={async () => {
          try {
            await navigator.clipboard.writeText(f.anchor)
            setMessage('Copied')
          } catch {
            setMessage('Select the anchor to copy it')
          }
        }}
      >
        <Icon name="copy" />
        {message}
      </button>
    </>
  )
}

function Detail({
  label,
  tail,
  warn = false,
  children,
}: {
  label: string
  tail: string
  warn?: boolean
  children: ReactNode
}) {
  return (
    <details className="pm-record">
      <summary>
        <Icon name="next" size={12} />
        <span className="ell" title={label}>
          {label}
        </span>
        <span className={'tail ' + (warn ? 'guard' : '')}>{tail}</span>
      </summary>
      <div className="pm-body">{children}</div>
    </details>
  )
}

type TestRef = { ref: string; owners: Fields[] }
type Declaration = { from: string; to: string; declared: true }
type Row = Fields | SourceFile | Link | TestRef | Declaration
function labelFor(link: Link) {
  return link.cpp
    ? txt(link.cpp.caller) + ' → ' + txt(link.cpp.callee)
    : link.from.split('#').pop() + ' → ' + link.to.split('#').pop()
}

type Trace = (link: Link) => void
function RecordRow({
  row,
  tab,
  area,
  atlas,
  go,
  trace,
}: {
  row: Row
  tab: Tab
  area: Area
  atlas: Atlas
  go: Go
  trace: Trace
}) {
  if (tab === 'Files') {
    const f = row as SourceFile
    return (
      <Detail label={f.path} tail={review(f.review)} warn={f.review === 'changed'}>
        <FileDetail file={f} />
      </Detail>
    )
  }
  if (tab === 'History') {
    const record = row as Fields
    return (
      <Detail label={txt(record.goal)} tail={review(record.state)}>
        <History item={record} />
      </Detail>
    )
  }
  if (tab === 'Contracts') {
    const fact = row as Fields
    const changed = !!(number(fact.changed) + number(fact.missing))
    return (
      <Detail label={txt(fact.id)} tail={changed ? 'Revisit' : cap(txt(fact.kind))} warn={changed}>
        <Contract fact={fact} />
      </Detail>
    )
  }
  if ('declared' in row) {
    const other = row.from === area.id ? row.to : row.from
    return (
      <Detail label={row.from + ' → ' + row.to} tail="Declared">
        <p>The supplied architecture names this dependency. Inspect the source to establish a call.</p>
        {atlas.byID.has(other) && (
          <button className="action" onClick={() => go(other)}>
            Open {labelOf(other)} <Icon name="arrow" />
          </button>
        )}
      </Detail>
    )
  }
  if ('ref' in row) {
    const { ref, owners } = row as TestRef
    return (
      <Detail label={ref} tail="Declared">
        <p>Declared test reference. Check the actual result.</p>
        {owners.map((owner) => (
          <Fragment key={owner.id}>
            <p>Bound to {txt(owner.id)}</p>
            <Binding fact={owner} at={ref} />
          </Fragment>
        ))}
      </Detail>
    )
  }
  const link = row as Link
  const other = link.from_area === area.id ? link.to_area : link.from_area
  return (
    <Detail
      label={labelFor(link)}
      tail={link.restricted ? 'Check restriction' : 'L' + link.line}
      warn={link.restricted}
    >
      <SourcePath link={link} area={area} go={atlas.byID.has(other) ? go : undefined} />
      {(atlas.byID.has(link.from_area) || atlas.byID.has(link.to_area)) && (
        <button className="action" onClick={() => trace(link)}>
          <Icon name="trace" />
          Trace this path
        </button>
      )}
    </Detail>
  )
}

function references(area: Area) {
  const checks = new Map<string, Fields[]>()
  for (const fact of area.facts)
    for (const ref of words(fact.tests)) {
      const list = checks.get(ref)
      if (list) list.push(fact)
      else checks.set(ref, [fact])
    }
  const tests: (TestRef | Link)[] = [...checks].map(([ref, owners]) => ({ ref, owners }))
  const declared: Declaration[] = area.peers
    .filter((p) => p.declared)
    .map((p) => ({ from: p.from, to: p.to, declared: true }))
  const local: Link[] = [],
    cross: Link[] = [],
    restricted: Link[] = []
  for (const l of area.links) {
    if (l.kind === 'test') tests.push(l)
    else if (l.restricted) restricted.push(l)
    else if (l.from_area === l.to_area) local.push(l)
    else cross.push(l)
  }
  const sections: Record<Tab, Row[]> = {
    Files: area.files,
    Paths: [...declared, ...restricted, ...cross, ...local],
    Tests: tests,
    Contracts: area.facts,
    History: area.goals,
  }
  return sections
}

export function AreaRecords({
  atlas,
  area,
  go,
  tab,
  select,
  initialFilter,
  trace,
  symbol,
  edge,
}: {
  atlas: Atlas
  area: Area
  go: Go
  tab: Tab
  select: (tab: Tab) => void
  initialFilter: string
  trace: Trace
  symbol?: string
  edge?: { from: string; to: string }
}) {
  const sections = useMemo(() => references(area), [area])
  const [filter, setFilter] = useState(initialFilter)
  const [page, setPage] = useState(0)
  const rows = useMemo(() => {
    const all = sections[tab]
    if (!symbol || (tab !== 'Paths' && tab !== 'Tests')) return all
    return all.filter(
      (row) =>
        'from' in row &&
        (edge ? row.from === edge.from && row.to === edge.to : row.from === symbol || row.to === symbol)
    )
  }, [sections, tab, symbol, edge])
  const matches = useMemo(() => {
    const query = filter.trim().toLowerCase()
    if (!query) return rows
    return rows.filter((row) => {
      const r = row as Fields
      return [r.path, r.anchor, r.id, r.statement, r.goal, r.ref, r.from, r.to, r.from_area, r.to_area].some(
        (v) => typeof v === 'string' && v.toLowerCase().includes(query)
      )
    })
  }, [rows, filter])
  const offset = page * 40
  return (
    <section className="records" aria-label="Area records">
      <div className="pm-tabs" role="group" aria-label="Area views">
        {tabs.map((name) => (
          <button
            key={name}
            aria-label={name}
            aria-pressed={tab === name}
            onClick={() => {
              select(name)
              setFilter('')
              setPage(0)
            }}
          >
            {name}
            <span>{format(tab === name ? rows.length : sections[name].length)}</span>
          </button>
        ))}
      </div>
      {(rows.length > 40 || filter) && (
        <div className="pm-bar page-tools">
          <input
            type="search"
            value={filter}
            aria-label={'Filter ' + tab}
            placeholder={'Filter ' + tab.toLowerCase()}
            onChange={(e) => {
              setFilter(e.target.value)
              setPage(0)
            }}
          />
          <span className="small">
            {matches.length
              ? format(offset + 1) +
                '–' +
                format(Math.min(offset + 40, matches.length)) +
                ' of ' +
                format(matches.length)
              : 'No matches'}
          </span>
          <button
            className="icon"
            aria-label="Previous page"
            disabled={!page}
            onClick={() => setPage(page - 1)}
          >
            <Icon name="prev" />
          </button>
          <button
            className="icon"
            aria-label="Next page"
            disabled={offset + 40 >= matches.length}
            onClick={() => setPage(page + 1)}
          >
            <Icon name="next" />
          </button>
        </div>
      )}
      {!matches.length ? (
        <p className="pm-note">{filter ? 'No matching records.' : empty[tab]}</p>
      ) : (
        matches
          .slice(offset, offset + 40)
          .map((row, i) => (
            <RecordRow
              key={[area.index, tab, offset + i, filter].join('/')}
              row={row}
              tab={tab}
              atlas={atlas}
              area={area}
              go={go}
              trace={trace}
            />
          ))
      )}
    </section>
  )
}

export function ReviewMeter({
  total,
  reviewed,
  changed,
}: {
  total: number
  reviewed: number
  changed: number
}) {
  return (
    <div className="review-meter" aria-hidden>
      <i style={{ width: (100 * reviewed) / Math.max(1, total) + '%' }} />
      <i className="old" style={{ width: (100 * changed) / Math.max(1, total) + '%' }} />
    </div>
  )
}

export function Coverage({ atlas }: { atlas: Atlas }) {
  const { summary: s, coverage: c, issues, unresolved, skipped } = atlas
  const stats = [
    ['Ambiguous owners withheld', s.ambiguous_owners],
    ['Reviewed on an earlier snapshot', s.unconfirmed],
    ['Previously reviewed paths unavailable', s.missing],
    ['Unmatched ownership selectors', s.unmatched_selectors],
    ['Scopes outside this map', s.unbound_scopes],
    ['Calls beyond budget', skipped],
  ] as const
  return (
    <section id="map-coverage">
      <h3>Project coverage</h3>
      <p>
        {format(c.syntax_files)} parsed · {format(c.text_files)} text only · {format(c.skipped)} skipped
      </p>
      <p>
        {bytes(c.bytes)} · {format(s.assigned_files)} files with declared ownership
      </p>
      {issues.length > 0 && (
        <details>
          <summary>Coverage notes · {issues.length}</summary>
          {issues.map((v) => (
            <p key={v}>{v}</p>
          ))}
          {Object.entries(obj(c.excluded)).map(([k, n]) => (
            <p key={k}>
              {cap(k)} · {number(n)}
            </p>
          ))}
        </details>
      )}
      {stats
        .filter(([, v]) => number(v) > 0)
        .map(([name, v]) => (
          <p key={name} className="guard">
            {name} · {number(v)}
          </p>
        ))}
      {unresolved.length > 0 && (
        <details>
          <summary>Unresolved calls</summary>
          <p>Includes library and runtime calls without a matching local definition.</p>
          {unresolved.map(({ reason, n }) => (
            <p key={reason}>
              {cap(reason)} · {format(n)}
            </p>
          ))}
        </details>
      )}
      {(['code', 'test'] as const).map((name) => {
        const b = obj(s[name + '_bindings'])
        return b.total ? (
          <details key={name}>
            <summary>
              {name === 'code' ? 'Source' : 'Test'} bindings · {b.resolved} / {b.total}
            </summary>
            <p>
              {b.changed} changed · {b.missing} missing · {b.omitted} omitted
            </p>
            {!!b.missing && (
              <p>
                {b.file_unavailable} on unavailable files · {b.selector_unresolved} unresolved in admitted
                files
              </p>
            )}
          </details>
        ) : null
      })}
      {c.cpp && (
        <details>
          <summary>C++ coverage</summary>
          {Object.entries(obj(c.cpp)).flatMap(([k, v]) =>
            typeof v === 'number'
              ? [
                  <p key={k}>
                    {cap(k)} · {format(v)}
                  </p>,
                ]
              : []
          )}
        </details>
      )}
      {s.revision && <p className="small">Reported map · {txt(s.revision)}</p>}
      <p className="small">A review records inspection. Verify test results separately.</p>
    </section>
  )
}

export function AreaInspector({
  atlas,
  area,
  go,
  select,
}: {
  atlas: Atlas
  area: Area
  go: Go
  select: (tab: Tab) => void
}) {
  const { data: a, files, facts, goals } = area
  const decisions = facts.filter((f) => f.kind === 'decision')
  const documented = facts.filter((f) => f.changed || f.missing)
  const blocked = words(a.forbids),
    rules = arr(a.rules)
  const opportunities = arr(atlas.data.opportunities).filter((q) =>
    arr(q.evidence).some((e) => atlas.files.get(e.path) === area)
  )
  return (
    <>
      <section>
        <h3>Review coverage</h3>
        <div className="pm-bar">
          <b>
            {format(a.reviewed)} / {items(files.length, 'file')}
          </b>
          {!!a.changed && <span className="guard">{format(a.changed)} changed</span>}
        </div>
        <ReviewMeter total={files.length} reviewed={a.reviewed} changed={a.changed} />
        {a.next ? (
          <>
            <p>{cap(txt(a.next.reason))}</p>
            <code>{txt(a.next.anchor)}</code>
          </>
        ) : (
          <p>
            {files.length ? 'No remaining file review targets here.' : 'Check the supplied ownership paths.'}
          </p>
        )}
        {!!documented.length && (
          <button className="action" onClick={() => select('Contracts')}>
            {documented.length} contracts to revisit <Icon name="arrow" />
          </button>
        )}
      </section>
      <section>
        <h3>Reported boundaries</h3>
        {a.parent && (
          <button className="action" disabled={!atlas.byID.has(a.parent)} onClick={() => go(a.parent)}>
            Parent · {txt(a.parent)} <Icon name="arrow" />
          </button>
        )}
        {!blocked.length && !rules.length && <p className="small">No reported restrictions or rules here.</p>}
        {blocked.map((k) => (
          <div key={k}>
            <p className="guard">Avoid dependency on {labelOf(k)}</p>
            {Object.hasOwn(obj(a.inherited), k) && <p>Inherited from {txt(a.inherited[k])}</p>}
            {Object.hasOwn(obj(a.reasons), k) && <p>{txt(a.reasons[k])}</p>}
          </div>
        ))}
        {rules.map((rule, i) => (
          <details key={i}>
            <summary>{txt(rule.entity)}</summary>
            <Terms fact={rule} />
          </details>
        ))}
      </section>
      {!!decisions.length && (
        <section>
          <h3>Design decisions</h3>
          {decisions.map((d) => (
            <details key={d.id} open={decisions.length === 1}>
              <summary>{txt(d.id)}</summary>
              <Terms fact={d} />
            </details>
          ))}
        </section>
      )}
      {!!goals.length && (
        <section>
          <h3>Saved investigations</h3>
          {goals.map((item) => (
            <button key={item.record_id} className="pm-open" onClick={() => select('History')}>
              <Icon name="record" />
              {txt(item.goal)}
            </button>
          ))}
        </section>
      )}
      {!!opportunities.length && (
        <section>
          <h3>Questions to test</h3>
          {opportunities.map((q, i) => (
            <details key={i}>
              <summary>{txt(q.summary)}</summary>
              <p>{txt(q.objection)}</p>
              <p>{txt(q.check)}</p>
            </details>
          ))}
        </section>
      )}
      <Coverage atlas={atlas} />
    </>
  )
}
