import { attachPanes } from './panes'
import {
  type Child,
  $,
  h,
  s,
  icon,
  btn,
  keyButton,
  byKey,
  focusKey,
  spacer,
  sep,
  count,
  flag,
  field,
  disclose,
  logo,
} from './dom'
import {
  indicesOf,
  type ReportBundle,
  type Report,
  type Evidence,
  type Finding,
  type Fields,
  type LabeledReport,
  role,
  loc,
  lines,
  anchor,
  plural,
  category,
  glyph,
  entryPath,
  base,
  identity,
  describe,
  title,
  subject,
  findingIcon,
  subtitle,
  compare,
  has,
  arr,
  obj,
  txt,
  nat,
  cap,
  bytes,
  normEvidence,
  shortLoc,
} from './data'
import { graphLayout, type Card, type Relation } from './layout'
import { type Focus, type SavedView, mountDiagram, isActive } from './evidence'

type SearchItem = { name: string; meta: string; terms: string | null; glyph: string } & (
  { f: Finding; i?: number; goal?: number; experiment?: undefined } | { experiment: number }
)

export function mountReport(DATA: ReportBundle) {
  const app = $('app'),
    dialog = $('dialog') as HTMLDialogElement,
    surface = $('surface')
  attachPanes(app)
  const narrow = matchMedia('(max-width:720px)'),
    drawer = matchMedia('(max-width:1030px)')
  const S: Focus & { r: number; f: number; mode: string } = {
    r: 0,
    f: 0,
    e: 0,
    goal: -1,
    check: 0,
    extra: '',
    edge: null,
    mode: 'graph',
    trace: false,
  }
  const selectedNode = (n: Card) => isActive(n, S)
  let map: ReturnType<typeof mountDiagram> | null = null
  const highlight = () => map?.update()
  const fit = () => map?.camera.fit()
  const zoom = (by: number) => map?.camera.zoom(by)
  function breakName(value: string) {
    // Prefer identifier boundaries to splitting a name mid-word. Word
    // breaks are elements, so selecting or copying keeps the exact symbol.
    return value.split(/(?<=[_.\/-])/).map((part, i) => [i ? h('wbr') : null, part])
  }
  const rep = () => DATA.reports[S.r].report
  // Source is optional and never loaded from a path in the page.
  let showLines: boolean | undefined
  function sourceText(line: string, language: string) {
    if (language !== 'rust') return line
    return line
      .split(/(\b(?:true|false|if|return|let|fn)\b|!=|==)/g)
      .map((token, i) =>
        i % 2
          ? h('span', { class: /^(true|false|!=|==)$/.test(token) ? 'literal' : 'keyword' }, token)
          : token
      )
  }
  function sourceLines(e: Evidence) {
    if (e.branch || e.revision || !e.line || !e.digest || !rep().snapshot || e.basis !== 'syntax')
      return null
    const active = e.line
    for (const entry of DATA.excerpts) {
      const { start, lines, snapshot, path, digest, language } = obj(entry)
      if (
        snapshot !== rep().snapshot ||
        path !== e.path ||
        digest !== e.digest ||
        typeof start !== 'number' ||
        !Number.isSafeInteger(start) ||
        start < 1 ||
        !Array.isArray(lines) ||
        lines.length > 7 ||
        start > active ||
        active >= start + lines.length ||
        !lines.every((v) => typeof v === 'string' && v.length <= 320)
      )
        continue
      const indent = Math.min(...lines.map((s: string) => s.search(/\S/)).filter((i) => i >= 0))
      const label = 'L' + start + '–' + (start + lines.length - 1)
      const body = h(
        'div',
        { class: 'source-body', 'data-lines': label },
        lines.map((s: string, i) => {
          const n = start + i
          return h(
            'div',
            { class: 'source-line', 'data-active': n === active ? 'yes' : undefined },
            h('span', { class: 'lineno', 'aria-hidden': 'true' }, n),
            h('code', null, sourceText(s.slice(indent), txt(language, 32).toLowerCase()))
          )
        })
      )
      const fold = disclose(
        ['Source', spacer(), h('span', { class: 'mono' }, label)],
        body,
        showLines ?? !narrow.matches
      )
      fold.className = 'source-peek'
      fold.addEventListener('toggle', () => {
        if (fold.isConnected) showLines = fold.open
      })
      return fold
    }
    return null
  }
  const finding = () => rep().findings[S.f]
  const ownsSource = () => S.goal < 0 && !S.extra
  const current = () =>
    S.extra === 'check'
      ? finding()?.shared?.goals[S.goal]?.checks[S.check]
      : ownsSource()
        ? finding()?.evidence[S.e]
        : null
  function defaultMode(f: Finding) {
    // A bare text hit or a single location is more useful as a location than as a graph.
    return f && !f.knowledge && !f.shared && (f.evidence.length < 2 || f.kind === 'text')
      ? 'outline'
      : 'graph'
  }
  const label = () => DATA.reports[S.r].label
  /* A record can keep its identity while a premise gets a new fingerprint. */
  function readHash() {
    const q = new URLSearchParams(location.hash.slice(1))
    if (DATA.reports[Number(q.get('r'))]) S.r = Number(q.get('r'))
    const r = rep(),
      id = q.get('f'),
      record = q.get('record')
    let index = record ? r.findings.findIndex((f) => f.recordId === record) : -1
    if (index < 0 && id) index = r.findings.findIndex((f, i) => (f.id || 'i' + i) === id)
    S.f = Math.max(0, index)
    const f = finding(),
      e = Number(q.get('e'))
    const absent = !!(id && index < 0)
    S.e = !absent && f?.evidence[e] ? e : 0
    S.goal = !absent && q.has('goal') && f?.shared?.goals[Number(q.get('goal'))] ? Number(q.get('goal')) : -1
    S.extra = ''
    const extra = q.get('part')
    if (extra && !absent && f) {
      if (S.goal >= 0) {
        S.check = Number(q.get('check'))
        S.extra = extra === 'check' && f.shared?.goals[S.goal].checks[S.check] ? 'check' : ''
      } else if (
        graphLayout(f, false, S).boxes.some(
          (n) => n.key === extra && n.goal === undefined && !Number.isInteger(n.ev)
        )
      )
        S.extra = extra
    }
    const mode = q.get('view')
    S.mode = mode === 'graph' || mode === 'outline' ? mode : defaultMode(f)
    S.edge = null
    const outdated = q.has('at') && q.get('at') !== r.snapshot
    return absent
      ? 'The linked finding is absent. Showing the current report.'
      : outdated
        ? 'The checkout has changed since this link was saved. These sources are from the newer report.'
        : ''
  }
  function saveHash(push = false) {
    const f = finding(),
      q = new URLSearchParams()
    q.set('r', String(S.r))
    if (f) {
      q.set('f', f.id || 'i' + S.f)
      if (f.recordId) q.set('record', f.recordId)
      q.set('e', String(S.e))
      if (S.goal >= 0) q.set('goal', String(S.goal))
      if (S.extra) q.set('part', S.extra)
      if (S.extra === 'check') q.set('check', String(S.check))
      q.set('view', S.mode)
    }
    if (rep().snapshot) q.set('at', rep().snapshot)
    const hash = '#' + q
    if (location.hash === hash) return
    try {
      if (push) history.pushState(null, '', hash)
      else history.replaceState(null, '', hash)
    } catch (_) {
      /* Some local file readers prohibit this. */
    }
  }
  function go(index: number, evidence = 0, report = S.r, goal = -1, keepMap = false) {
    const r = DATA.reports[report].report
    S.r = report
    S.f = r.findings[index] ? index : 0
    S.e = finding()?.evidence[evidence] ? evidence : 0
    S.goal = finding()?.shared?.goals[goal] ? goal : -1
    if (!keepMap) {
      S.extra = ''
      S.mode = defaultMode(finding())
    }
    if (S.extra === 'check' && !current()) S.extra = ''
    S.edge = null
    if (drawer.matches) app.classList.add('hide-left')
    render('', keepMap, true)
  }
  function switchReport(i: number) {
    if (i === S.r || !DATA.reports[i]) return
    const f = finding(),
      next = f && compare(f, DATA.reports[i].report)
    const e = f?.evidence[S.e],
      id = f?.shared?.goals[S.goal]?.id
    let target = 0
    if (next && e) {
      const same = (item: Evidence) =>
        item.path === e.path &&
        item.symbol === e.symbol &&
        item.role.replace(/^(changed|recorded)_/, '') === e.role.replace(/^(changed|recorded)_/, '')
      target =
        next.evidence[S.e] && same(next.evidence[S.e]) ? S.e : Math.max(0, next.evidence.findIndex(same))
    }
    const goal = id ? next?.shared?.goals.findIndex((g) => g.id === id) : -1
    go(next?.index || 0, target, i, goal, !!next)
    focusKey('tab-' + i)
  }
  function navigate(delta: number) {
    const i = S.f + delta
    if (rep().findings[i]) {
      go(i)
      focusKey('f-' + i)
    }
  }
  function togglePanel(side: 'left' | 'right', show?: boolean) {
    const hidden = 'hide-' + side
    app.classList.toggle(hidden, show === undefined ? !app.classList.contains(hidden) : !show)
    if (side === 'right') app.classList.remove('expanded')
    if (drawer.matches && side === 'left' && !app.classList.contains(hidden)) {
      focusKey('f-' + S.f)
    }
    refreshPanels()
  }
  function refreshPanels() {
    for (const side of ['left', 'right']) {
      const b = byKey('toggle-' + side)
      if (b) b.setAttribute('aria-expanded', flag(!app.classList.contains('hide-' + side)))
    }
    const expanded = app.classList.contains('expanded')
    const b = byKey('expand')
    if (b) {
      b.replaceChildren(icon(expanded ? 'down' : 'up', 16))
      b.title = expanded ? 'Show graph' : 'Expand inspector'
      b.setAttribute('aria-label', b.title)
    }
  }
  function topBar() {
    $('top').replaceChildren(
      h(
        'div',
        { class: 'line scope' },
        keyButton('toggle-left', 'Toggle explorer', () => togglePanel('left'), 'left', {
          'aria-controls': 'explorer',
        }),
        logo(),
        h('span', { class: 'slash' }, '/'),
        h(
          'span',
          { class: 'line name' },
          icon(DATA.reports.length > 1 ? 'compare' : 'branch', 14),
          h('span', { class: 'ell' }, DATA.reports.length > 1 ? 'What if' : label())
        ),
        rep().snapshot
          ? btn('snapshot', 'Report details', showCoverage, rep().snapshot.slice(0, 8), 'mono')
          : null
      ),
      btn(
        'jump',
        'Jump to a finding or location',
        showJump,
        [
          icon('search'),
          h('span', { class: 'ell' }, 'Find a symbol, file or finding'),
          spacer(),
          h('kbd', null, /Mac/.test(navigator.platform) ? '⌘ K' : 'Ctrl K'),
        ],
        'jump'
      ),
      h(
        'div',
        { class: 'line utilities' },
        keyButton('toggle-right', 'Toggle inspector', () => togglePanel('right'), 'right', {
          'aria-controls': 'inspector',
        }),
        sep(),
        keyButton(
          'theme',
          'Switch color theme',
          () => {
            const light = document.documentElement.classList.toggle('light')
            byKey('theme')?.replaceChildren(icon(light ? 'moon' : 'sun', 16))
          },
          document.documentElement.classList.contains('light') ? 'moon' : 'sun'
        )
      )
    )
    refreshPanels()
  }
  function differences(other: LabeledReport) {
    const a = rep().findings,
      b = other.report.findings
    const changed = a.filter((f) => {
      const same = compare(f, other.report)
      return same && same.id !== f.id
    })
    const unique = a.filter((f) => !compare(f, other.report)),
      missing = b.filter((f) => !compare(f, rep()))
    return { changed, unique, missing, unchanged: a.length - changed.length - unique.length }
  }
  function renderVersions(warning: string) {
    const t = $('versions'),
      list = DATA.reports
    t.replaceChildren()
    if (list.length > 1) {
      const tabs = h('div', { class: 'tabs', role: 'tablist', 'aria-label': 'Reports' })
      list.forEach((r, i) => {
        const b = btn(
          'tab-' + i,
          r.label,
          () => switchReport(i),
          [icon(i ? 'route' : 'branch', 14), r.label, h('small', null, r.report.findings.length)],
          'tab',
          {
            role: 'tab',
            tabindex: i === S.r ? 0 : -1,
            'aria-selected': flag(i === S.r),
            'aria-controls': 'app',
          }
        )
        b.addEventListener('keydown', (ev) => {
          if (ev.key !== 'ArrowLeft' && ev.key !== 'ArrowRight') return
          ev.preventDefault()
          switchReport((i + list.length + (ev.key === 'ArrowLeft' ? -1 : 1)) % list.length)
        })
        tabs.append(b)
      })
      const other = S.r === 0 ? 1 : 0,
        d = differences(list[other])
      const message = d.changed.length
        ? plural(d.changed.length, 'record') + ' with changed evidence'
        : d.unique.length || d.missing.length
          ? d.unique.length + ' only here · ' + d.missing.length + ' only there'
          : DATA.replay
            ? 'Revisit original experiment'
            : plural(d.unchanged, 'finding') + ' unchanged'
      const n = d.changed.length || d.unique.length + d.missing.length
      const compareBtn = btn(
        'changes',
        message,
        () => showChanges(other),
        [
          h('span', { class: 'long ell' }, message),
          h('span', { class: 'short' }, n ? n + ' changed' : DATA.replay ? 'Revisit' : 'Same'),
          icon('next', 12),
        ],
        'line'
      )
      t.append(
        h(
          'div',
          { class: 'versions line' },
          tabs,
          h('section', { class: 'compare', 'aria-label': 'Report comparison' }, compareBtn)
        )
      )
    }
    if (warning) t.append(h('div', { class: 'notice', role: 'status' }, warning))
  }
  function renderFooter() {
    const r = rep(),
      c = r.coverage,
      problem = r.status === 'partial' || r.schema !== 1 || r.droppedFindings
    const bits = [
      h(
        'span',
        { class: 'line ' + (problem ? 'guard' : '') },
        icon(problem ? 'guard' : 'info', 13),
        describe(r)
      ),
      sep(),
      h('span', null, c.files === null ? 'Unknown scope' : plural(c.files, 'file')),
      h('span', { class: 'wide' }, '·  ' + bytes(c.bytes)),
      h('span', { class: 'wide' }, '·  ' + (c.parsed ?? '?') + ' parsed'),
      h('span', { class: 'narrow-hide' }, '·  ' + (c.text ?? '?') + ' text index'),
    ]
    const limits = c.reasons.filter((x) => !scopeNote(x)).length
    if (c.skipped || limits)
      bits.push(
        h(
          'span',
          { class: 'guard narrow-hide' },
          c.skipped ? c.skipped + ' skipped' : plural(limits, 'limit')
        )
      )
    $('status').replaceChildren(
      btn('coverage', 'Report coverage and snapshot', showCoverage, bits, 'line'),
      spacer(),
      h('span', { class: 'status-text line' }, icon('lock', 12), 'Read only'),
      sep(),
      h('span', { class: 'secondary status-text' }, cap(r.mode)),
      btn('keys', 'Keyboard shortcuts', showKeys, [icon('keyboard', 15), 'Shortcuts'], 'line shortcut-btn')
    )
  }

  function renderExplorer() {
    const r = rep(),
      f = finding(),
      tree = h('div', { class: 'scroll tree' }),
      files = new Map<string, { e: Evidence; i: number }[]>()
    const hits = r.findings.map((entry, i) => {
      const other = DATA.reports.length > 1 ? compare(entry, DATA.reports[S.r === 0 ? 1 : 0].report) : null
      const status = DATA.reports.length > 1 && !other ? ' · only here' : ''
      const b = btn(
        'f-' + i,
        entry.summary || subject(entry),
        () => go(i),
        [
          icon(findingIcon(entry), 15, 'tone'),
          h(
            'span',
            null,
            h('b', null, subject(entry)),
            h('small', { class: entry.kind === 'reopen' ? 'changed' : '' }, subtitle(entry), status)
          ),
        ],
        'finding',
        {
          'aria-current': flag(i === S.f),
          tabindex: i === S.f ? 0 : -1,
          'data-color': entry.standing === 'recheck' ? 'change' : 'type',
        }
      )
      b.addEventListener('keydown', (ev) => {
        if (!['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight'].includes(ev.key)) return
        ev.preventDefault()
        navigate(ev.key === 'ArrowUp' || ev.key === 'ArrowLeft' ? -1 : 1)
      })
      return b
    })
    const section = (label: string, n: number, body: Child) =>
      tree.append(disclose([label, count(n)], body, true, 'group-title'))
    section(
      'Findings',
      hits.length,
      hits.length
        ? hits
        : h(
            'p',
            { class: 'tree-note' },
            r.scan?.evidence.length
              ? 'No findings. See the experiment in the report.'
              : 'No locations in this report.'
          )
    )
    f?.evidence.forEach((e, i) => {
      const group = JSON.stringify([e.path, e.branch, e.revision])
      if (!files.has(group)) files.set(group, [])
      files.get(group)!.push({ e, i })
    })
    const folders = Array.from(files.values()).map((entries) => {
      const file = entries[0].e,
        path = file.path || 'Unknown file'
      const name = base(path),
        dir = path.slice(0, path.length - name.length)
      const header = [
        icon('file', 14),
        h(
          'span',
          { class: 'ell', title: path },
          name,
          dir ? h('small', { class: 'muted' }, '  ' + dir) : null,
          file.branch ? h('small', { class: 'guard' }, '  ' + file.branch) : null
        ),
        count(entries.length),
      ]
      const locations = entries
        .sort((a, b) => (a.e.line ?? 0) - (b.e.line ?? 0))
        .map(({ e, i }) =>
          btn(
            'ol-' + i,
            role(e) + ' · ' + (e.symbol ? e.symbol + ' · ' : '') + loc(e),
            () => select(i, 'ol-' + i),
            [
              s(
                'svg',
                { class: 'tree-branch', 'aria-hidden': 'true', focusable: 'false' },
                s('path', { d: 'M.5 0V7C.5 12 3 14.5 8 14.5H13' }),
                s('line', { x1: 0.5, y1: 7, x2: 0.5, y2: '100%' })
              ),
              icon(glyph(e), 14, 'tone'),
              h(
                'span',
                { class: 'leaf-name' },
                h('span', { class: 'leaf-role' }, role(e)),
                breakName(e.symbol || role(e))
              ),
              h('span', { class: 'count' }, e.line ? 'L' + e.line : '—'),
            ],
            'leaf',
            { 'data-color': category(e), 'aria-pressed': flag(S.e === i && ownsSource()) }
          )
        )
      return disclose(header, locations, true, 'file-title')
    })
    if (folders.length) section('Files', files.size, folders)
    if (f?.shared?.goals.length && !f.shared.goals.every((g) => r.findings.some((x) => x.recordId === g.id)))
      section(
        f.shared.explicit ? 'Linked goals' : 'Matching reports',
        f.shared.count ?? f.shared.goals.length,
        f.shared.goals.map((g, i) =>
          btn(
            'goal-' + i,
            g.goal,
            () => selectGoal(i),
            [icon('aim', 14, 'tone'), h('span', null, g.goal)],
            'finding',
            { 'aria-pressed': flag(S.goal === i), 'data-color': 'test' }
          )
        )
      )
    if (f?.dropped)
      tree.append(h('p', { class: 'tree-note' }, f.dropped + ' further locations omitted from this view.'))
    const fold = keyButton(
      'fold',
      'Collapse or expand files',
      () => {
        const close = folders.some((d) => d.open)
        folders.forEach((d) => {
          d.open = !close
        })
      },
      'collapse',
      { disabled: !folders.length }
    )
    $('explorer').replaceChildren(
      h(
        'div',
        { class: 'strip' },
        h('h2', null, 'Explorer'),
        fold,
        keyButton('close-left', 'Hide explorer', () => togglePanel('left', false), 'cross')
      ),
      tree
    )
    byKey('f-' + S.f)?.scrollIntoView({ block: 'nearest' })
  }
  function renderTools() {
    const f = finding(),
      graph = S.mode === 'graph',
      running = !!f && graph
    const mode = (key: string, name: string, glyph: string) =>
      btn(key, name, () => switchMode(key), [icon(glyph), name], 'viewtab', {
        'aria-pressed': flag(S.mode === key),
        disabled: !f,
      })
    $('tools').replaceChildren(mode('graph', 'Graph', 'tree'), mode('outline', 'Outline', 'list'), spacer())
    if (!running) return
    $('tools').append(
      btn(
        'trace',
        'Highlight connected locations',
        () => {
          S.trace = !S.trace
          byKey('trace')?.setAttribute('aria-pressed', flag(S.trace))
          highlight()
        },
        [icon('trace', 14), h('span', { class: 'trace-name' }, 'Trace')],
        'action',
        { 'aria-pressed': flag(S.trace) }
      ),
      sep(),
      keyButton('zoom-out', 'Zoom out', () => zoom(1 / 1.2), 'minus'),
      btn('zoom-reset', 'Reset to 100%', () => map?.camera.reset(), '100%', 'zoom-value'),
      keyButton('zoom-in', 'Zoom in', () => zoom(1.2), 'plus'),
      btn('fit', 'Fit graph', fit, [icon('fit', 13), h('span', null, 'Fit')], 'action fit')
    )
  }
  function switchMode(mode: string) {
    if (mode === S.mode) return
    S.mode = mode
    renderTools()
    renderSurface(true)
    saveHash(true)
    focusKey(mode)
  }
  function renderInspectorTools() {
    const f = finding(),
      n = f?.evidence.length || 0
    $('inspector-tools').replaceChildren(
      h('h2', null, 'Inspector'),
      f?.check || f?.shared?.goals.length
        ? btn(
            'to-check',
            'Jump to check',
            () => {
              const check = $('reading').querySelector<HTMLElement>('[data-check]')
              if (!check) return
              check.scrollIntoView({ block: 'start' })
              check.focus({ preventScroll: true })
            },
            ['Check', icon('down', 11)],
            'action to-check'
          )
        : '',
      n && ownsSource() ? h('span', { class: 'small mono' }, S.e + 1 + ' / ' + n) : '',
      keyButton('prev', 'Previous source', () => select(S.e - 1, 'prev'), 'prev', { disabled: S.e === 0 }),
      keyButton('next', 'Next source', () => select(S.e + 1, 'next'), 'next', { disabled: S.e + 1 >= n }),
      keyButton(
        'expand',
        'Expand inspector',
        () => {
          app.classList.toggle('expanded')
          refreshPanels()
        },
        'up',
        { id: 'expand' }
      ),
      keyButton('close-right', 'Hide inspector', () => togglePanel('right', false), 'cross')
    )
    refreshPanels()
  }
  function select(i: number, key: string | null = null, edge: Relation | null = null) {
    if (!finding()?.evidence[i]) return
    S.e = i
    S.goal = -1
    S.edge = edge
    S.extra = ''
    selectInPlace(key)
  }
  function selectGoal(i: number, key: string | null = null, check = -1, edge: Relation | null = null) {
    const f = finding(),
      g = f?.shared?.goals[i]
    if (!g) return
    const index = f.evidence.findIndex((e) => loc(e) === loc(f.shared!.source))
    if (index >= 0) S.e = index
    S.goal = i
    S.edge = edge
    S.check = check
    S.extra = g.checks[check] ? 'check' : ''
    selectInPlace(key)
  }
  function selectInPlace(key?: string | null) {
    if (drawer.matches) app.classList.add('hide-left')
    app.classList.remove('hide-right')
    const f = finding(),
      selected = byKey('ol-' + S.e)
    f.evidence.forEach((_, i) => {
      for (const name of ['ol-', 'row-'])
        byKey(name + i)?.setAttribute('aria-pressed', flag(i === S.e && ownsSource()))
    })
    f.shared?.goals.forEach((_, i) => byKey('goal-' + i)?.setAttribute('aria-pressed', flag(i === S.goal)))
    if (selected && !drawer.matches && ownsSource()) {
      selected.closest('details')!.open = true
      selected.scrollIntoView({ block: 'nearest' })
    }
    refreshPanels()
    highlight()
    renderInspector()
    map?.reveal()
    if (key) focusKey(key)
    const selectedSource = current()
    $('announce').textContent = selectedSource
      ? loc(selectedSource)
      : S.goal >= 0
        ? (f.shared?.goals[S.goal].goal ?? '')
        : map?.layout?.boxes.find(selectedNode)?.name || subject(f)
    saveHash(true)
  }
  function trail(f: Finding) {
    const path = entryPath(f)
    if (!path.length) return null
    const nav = h('nav', { class: 'entry-path', 'aria-label': 'Entry path' })
    path.forEach(({ e, i }, j) => {
      const key = 'dg-ev-' + i
      const label = e.role === 'via_call' ? e.symbol : loc(e)
      if (j) nav.append(icon('next', 11))
      nav.append(
        btn(
          key,
          role(e) + ' · ' + label + ' · ' + loc(e),
          () => select(i, key),
          [icon(glyph(e), 13, 'tone'), h('span', { class: 'mono ell' }, label)],
          'line',
          { 'data-color': category(e), 'aria-pressed': flag(i === S.e) }
        )
      )
    })
    if (path.some((x) => x.e.role !== 'span')) {
      const producer =
        f.kind === 'ordering'
          ? f.evidence.findIndex((e) => e.role === 'producer_order' || e.role === 'order_check')
          : -1
      const target = producer < 0 ? 0 : producer
      const e = f.evidence[target]
      nav.append(
        icon('next', 11),
        btn(
          'route-target',
          'Inspect ' + (e.symbol || loc(e)),
          () => select(target, 'route-target'),
          e.symbol || loc(e),
          'mono ell'
        )
      )
    }
    return nav
  }

  function showGraph(restore: SavedView | null) {
    const f = finding()
    const graph = h('figure', {
      class: 'diagram',
      tabindex: 0,
      'aria-label': 'Evidence graph. Use arrow keys to pan, plus or minus to zoom, and 0 to fit.',
    })
    const caption = h(
      'div',
      { class: 'graph-caption' },
      h(
        'div',
        { class: 'line' },
        h('b', null, title(f)),
        icon('next', 11),
        h('span', { class: 'ell', title: subject(f) }, subject(f))
      ),
      h('span', { class: 'secondary' }, plural(f.evidence.length, 'location'))
    )
    const legend = h('div', { class: 'legend' })
    surface.replaceChildren(caption, ...[trail(f)].filter(exists), graph, legend)
    map = mountDiagram(
      graph,
      legend,
      f,
      S,
      {
        onNode(node) {
          const key = 'dg-' + node.key
          if (node.goal != null) selectGoal(node.goal, key, node.checkIndex)
          else if (node.ev != null && node.key === 'ev-' + node.ev) select(node.ev, key)
          else {
            S.edge = null
            S.goal = -1
            S.extra = node.key
            selectInPlace(key)
          }
        },
        onEdge(link) {
          const n = link.a.goal !== undefined ? link.a : link.b
          if (n.goal !== undefined) selectGoal(n.goal, null, link.b.checkIndex, link)
          else {
            const ev = link.ev ?? link.b.ev ?? link.a.ev
            if (ev != null) select(ev, null, link)
            else {
              S.edge = link
              selectInPlace()
            }
          }
        },
      },
      restore
    )
  }
  function exists<T>(value: T | null | undefined | false): value is T {
    return value !== null && value !== undefined && value !== false
  }
  function sourceButton(e: Evidence, i: number) {
    const k = 'near-' + i
    return btn(
      k,
      role(e) + ' · ' + loc(e),
      () => select(i),
      [icon(glyph(e), 14), role(e), h('span', { class: 'mono' }, shortLoc(e, 27))],
      '',
      { 'data-color': category(e) }
    )
  }
  function origin(f: Finding) {
    const e = current()
    if (!e) return null
    const basis = e.text
      ? 'Text only'
      : e.basis === 'syntax'
        ? 'Syntax'
        : cap(e.basis ?? '') || 'Unknown basis'
    const copied = h('span', { class: 'copy-status', role: 'status' })
    const path = h('span', { class: 'mono' }, loc(e))
    const copy = keyButton(
      'copy',
      e.branch ? 'Copy branch location' : 'Copy source anchor',
      async () => {
        const value = e.branch ? loc(e) + ' · ' + e.branch + ' ' + (e.revision || '') : anchor(e)
        try {
          await navigator.clipboard.writeText(value)
          copied.textContent = 'Copied'
          copy.replaceChildren(icon('ok', 14))
        } catch (_) {
          path.textContent = value
          const range = document.createRange()
          range.selectNodeContents(path)
          window.getSelection()?.removeAllRanges()
          window.getSelection()?.addRange(range)
          copied.textContent = 'Text selected'
        }
      },
      'copy'
    )
    const meta = h(
      'dl',
      { class: 'info' },
      field('Role', e.role, true),
      field('Lines', lines(e)),
      e.column ? field('Column', String(e.column)) : null,
      field('Basis', e.basis),
      field('Branch', e.branch, true),
      field('Revision', e.revision, true),
      field('BLAKE3', e.digest, true),
      field('Snapshot', rep().snapshot, true),
      field('Finding', f.id, true),
      field('Record', f.recordId, true)
    )
    const near = f.evidence
      .map((x, i) => ({ x, i }))
      .filter(
        ({ x, i }) =>
          i !== S.e && e.symbol && x.symbol === e.symbol && e.path === x.path && e.revision === x.revision
      )
    return h(
      'section',
      { class: 'origin', 'aria-label': 'Evidence origin', 'data-color': category(e) },
      h(
        'div',
        { class: 'line type' },
        icon(glyph(e), 15),
        role(e),
        spacer(),
        h('span', { class: 'small' }, basis)
      ),
      e.symbol ? h('h3', null, breakName(e.symbol)) : null,
      h(
        'div',
        { class: 'line at' },
        path,
        copy,
        keyButton('source-details', 'Source details', () => modal('Source details', meta), 'info'),
        copied
      ),
      e.revision || e.branch
        ? h(
            'div',
            { class: 'branch' },
            icon('branch', 13),
            ' ',
            e.branch || 'Recorded revision',
            ' ',
            e.revision?.slice(0, 12)
          )
        : null,
      e.text && f.kind !== 'text' && !f.knowledge && !f.shared
        ? h('p', { class: 'small' }, 'Only the location is confirmed. A binding has not been verified.')
        : null,
      sourceLines(e),
      near.length
        ? h(
            'div',
            { class: 'nearby' },
            near.map(({ x, i }) => sourceButton(x, i))
          )
        : null
    )
  }
  // Inline symbol jumps use complete reported names. Never interpret prose as markup.
  function prose(value: string, f: Finding) {
    const out = h('p', { class: 'prose' })
    const names = new Map<string, number>()
    f.evidence.forEach((e, i) => {
      if (e.symbol && e.symbol.length >= 3 && !names.has(e.symbol)) names.set(e.symbol, i)
    })
    if (!names.size) {
      out.textContent = value
      return out
    }
    const tokens = Array.from(names.keys()).sort((a, b) => b.length - a.length)
    let start = 0,
      next = 0,
      steps = 0
    while (next < value.length && steps++ < 128) {
      let pos = value.length,
        name
      for (const word of tokens) {
        const i = value.indexOf(word, next)
        if (i >= 0 && i < pos) {
          pos = i
          name = word
        }
      }
      if (!name) break
      next = pos + name.length
      if (/\w/.test(value[pos - 1] || '') || /\w/.test(value[next] || '')) continue
      const i = names.get(name)!
      // Keep punctuation attached when a long identifier wraps within a button.
      const suffix = /^[.,;:?!]+(?=\s|$)/.exec(value.slice(next))?.[0] ?? ''
      next += suffix.length
      out.append(
        value.slice(start, pos),
        btn(
          null,
          name + ' · ' + loc(f.evidence[i]),
          () => select(i),
          [h('span', null, breakName(name)), suffix],
          '',
          {
            'data-color': category(f.evidence[i]),
          }
        )
      )
      start = next
    }
    out.append(value.slice(start))
    return out
  }
  function narrative(f: Finding, active?: string) {
    const piece = (cls: string, glyph: string, label: string, value?: string | null) =>
      value
        ? [
            h(
              'h4',
              { class: 'line ' + cls, tabindex: -1, 'data-check': cls === 'check' },
              icon(glyph, 14),
              label
            ),
            prose(value, f),
          ]
        : null
    const props = { class: 'report', id: 'finding-detail', 'aria-label': 'Finding' }
    if (f.knowledge) {
      const r = obj(f.knowledge.reasoning),
        intent = obj(f.knowledge.intent)
      const constraints = [active === 'reasoning' ? null : r.blocker, r.caveat]
        .map((v) => txt(v, 512))
        .filter(exists)
      const preserve = intent.state === 'changed' ? 'Reconfirm' : 'Preserve'
      return h(
        'section',
        props,
        piece('guarantee', 'lock', preserve, active === 'intent' ? null : txt(intent.must_hold, 512)),
        piece('risk', 'guard', 'Constraint', constraints.join(' ')),
        piece('alternative', 'branch', 'Alternative', txt(r.alternative, 512)),
        piece('check', 'test', 'Check', f.check),
        disclose(
          'Original finding',
          [f.summary, f.alternative, f.objection, f.check].filter(exists).map((value) => prose(value, f))
        )
      )
    }
    return h(
      'section',
      props,
      h('h3', null, title(f), f.standing && f.kind !== 'probe' ? h('small', null, cap(f.standing)) : null),
      f.summary ? prose(f.summary, f) : null,
      rep().scan?.evidence.length ? experimentPanel(rep()) : null,
      piece('risk', 'guard', 'Constraint', f.objection),
      piece(
        'alternative',
        'branch',
        f.kind === 'probe'
          ? 'Investigate'
          : f.kind === 'result_branch'
            ? 'How the outputs are used'
            : 'Approach',
        f.alternative
      ),
      piece('check', 'test', 'Check', f.kind === 'shared' && f.shared ? null : f.check),
      rep().scan && !rep().scan?.evidence.length && !['lookup', 'file'].includes(f.kind)
        ? piece('guarantee', 'aim', 'Whole operation', rep().scan?.check)
        : null,
      f.affected.length ? h('h4', { class: 'line' }, icon('aim', 14), 'Independent checks') : null,
      f.affected.map((a) =>
        disclose(
          a.goal,
          [
            h('p', null, a.reason),
            a.guard && a.guard !== a.check ? h('p', null, h('small', null, 'Guarantee '), a.guard) : null,
            a.prior ? h('p', null, h('small', null, 'Prior option '), a.prior) : null,
            a.risk ? h('p', null, h('small', null, 'Risk '), a.risk) : null,
            a.retry ? h('p', null, h('small', null, 'Retry if '), a.retry) : null,
            h('p', null, a.check),
            a.tests.map((t) => h('p', { class: 'mono' }, loc(t))),
            h('p', null, 'Record ', a.id),
          ],
          true
        )
      )
    )
  }
  function stateLabel(state: unknown, prefix = '') {
    const label = txt(state, 24) || 'unknown'
    const change = label === 'changed' || label === 'unresolved'
    return h('span', { class: 'signal' + (change ? ' ' + label : '') }, prefix + label)
  }
  function knowledge(f: Finding) {
    const data = f.knowledge
    if (!data) return null
    const intent = obj(data.intent),
      arch = obj(data.architecture),
      behavior = obj(data.behavior)
    const reason = obj(data.reasoning),
      premise = obj(reason.premise)
    function line(label: string, v: unknown) {
      return v ? h('p', null, h('small', null, label), txt(v, 512)) : null
    }
    function facet(label: string, state: unknown, parts: Child[]) {
      const id = 'facet-' + label.toLowerCase()
      return h(
        'section',
        { class: 'facet', 'aria-label': label, id },
        h(
          'h4',
          { class: 'line' },
          label,
          stateLabel(state, label === 'Reasoning' && premise.id ? 'premise ' : '')
        ),
        parts.some(Boolean) ? parts : h('p', { class: 'muted' }, 'No detail recorded.')
      )
    }
    const edges = arr(data.relations).slice(0, 24).map(obj)
    function noun(n: Fields) {
      return h('span', { title: txt(obj(n).id, 120) }, cap(txt(obj(n).kind, 24)))
    }
    return h(
      'section',
      { class: 'knowledge', 'aria-label': 'Reported project knowledge' },
      h('h3', null, 'Recorded context'),
      h(
        'p',
        { class: 'small' },
        f.recheck ? 'These states compare against the original report.' : 'Status tracks the cited inputs.'
      ),
      facet('Intent', intent.state, [
        line('Outcome', intent.outcome),
        line('Guarantee', intent.must_hold),
        line('Objective', intent.may_improve),
        line('Measure', intent.measure),
      ]),
      facet('Architecture', arch.state, [line('Structure', arch.structure)]),
      facet('Behavior', behavior.state, [
        line('Operation', behavior.operation),
        arr(behavior.checks).length ? line('Check inputs', behavior.check_state) : null,
      ]),
      facet('Reasoning', premise.state, [
        line('Premise', premise.id),
        line('Decision', reason.decision),
        line('Reason', reason.why),
        line('Prior option', reason.alternative),
        line(
          'Compare',
          arr(reason.alternative_evidence).slice(0, 3).map(normEvidence).filter(exists).map(loc).join(' → ')
        ),
        line('Blocker', reason.blocker),
        line('Risk', reason.caveat),
        line('Revisit when', reason.revisit),
      ]),
      disclose(edges.length ? plural(edges.length, 'relationship') : 'Record details', [
        h(
          'ul',
          { class: 'relation-list' },
          edges.map((v) =>
            h(
              'li',
              null,
              noun(v.from),
              ' ',
              h('b', null, txt(v.kind, 40).replace(/_/g, ' ')),
              ' ',
              noun(v.to),
              ' · ',
              txt(v.state, 24),
              indicesOf(v.evidence_indices)
                .slice(0, 8)
                .map((i) => {
                  if (!Number.isInteger(i) || !f.evidence[i]) return null
                  return btn(null, loc(f.evidence[i]), () => select(i), loc(f.evidence[i]), 'mono')
                })
            )
          )
        ),
        h(
          'dl',
          { class: 'info' },
          field('Intent', txt(intent.id, 128), true),
          field('Architecture', txt(arch.id, 128), true),
          field('Behavior', txt(behavior.id, 128), true),
          field('Reasoning', txt(reason.id, 128), true),
          field('Decision', txt(reason.decision_ref, 320), true),
          field('Premise digest', txt(premise.recorded_digest, 256), true),
          field('Recorded at', txt(data.recorded_snapshot, 256), true)
        ),
      ])
    )
  }

  function goalDetails(f: Finding) {
    const shared = f.shared
    if (!shared?.goals.length) return null
    const chosen =
      S.goal >= 0
        ? S.goal
        : Math.max(
            0,
            shared.goals.findIndex((g) => g.id === f.recordId)
          )
    const g = shared.goals[chosen]
    const other = rep().findings.find((x) => g.id && g.id === x.recordId)
    const row = (label: string, v: Child) =>
      v ? [h('h4', { tabindex: -1, 'data-check': label === 'Check' }, label), h('p', null, v)] : null
    return h(
      'section',
      { class: 'related', 'aria-label': 'Shared inputs' },
      h(
        'h3',
        null,
        shared.explicit ? plural(shared.count, 'goal') + ' linked to ' + shared.premise : 'Matching reports'
      ),
      h(
        'p',
        { class: 'sub' },
        h('span', { class: 'mono' }, loc(shared.source)),
        shared.changed ? (shared.checkedDigest ? ' · changed since check' : ' · changed') : ' · unchanged'
      ),
      shared.goals.map((v, i) =>
        btn('related-' + i, v.goal, () => selectGoal(i), [icon('aim', 14), v.goal], '', {
          'aria-pressed': flag(i === chosen),
        })
      ),
      (shared.count ?? 0) > shared.goals.length
        ? h('p', { class: 'small' }, 'First ' + shared.goals.length + ' goals in this report.')
        : null,
      row('Why', g.reason),
      row('Guarantee', g.guard),
      row('Operation', g.operation),
      row('Check', g.check),
      g.checks.map((e, i) =>
        btn(
          'goal-check-' + i,
          (e.symbol || role(e)) + ' · ' + loc(e),
          () => selectGoal(chosen, null, i),
          [
            e.symbol ? breakName(e.symbol) : null,
            h(
              'small',
              { class: e.role === 'changed_check' ? 'changed' : '' },
              loc(e),
              e.role === 'changed_check' ? ' · changed' : ''
            ),
          ],
          'goal-check',
          { 'aria-pressed': flag(S.extra === 'check' && S.check === i) }
        )
      ),
      g.changedInput ? h('p', { class: 'changed' }, 'An independent source changed.') : null,
      g.others ? h('p', { class: 'small' }, plural(g.others, 'other input') + ' to check separately.') : null,
      other && other !== f
        ? btn(
            'open-goal',
            'Inspect this record',
            () => go(other.index),
            ['Inspect this record', icon('next', 13)],
            'line'
          )
        : null,
      disclose(
        'Goal details',
        h(
          'dl',
          { class: 'info' },
          field('Intent', g.intent, true),
          field('Record', g.id, true),
          field('Behavior', g.state),
          field('Reference', g.ref, true),
          field('Recorded at', g.snapshot, true),
          field('Shared digest', shared.digest, true),
          field('Checked digest', shared.checkedDigest, true)
        )
      )
    )
  }
  function edgeDetails(link: Relation) {
    const buttons = [link.a, link.b]
      .filter((n) => Number.isInteger(n.ev))
      .map((n) => sourceButton(finding().evidence[n.ev!], n.ev!))
    return h(
      'section',
      { class: 'edge-info', 'aria-label': 'Relationship' },
      h('h3', null, link.a.label + ' · ' + link.word + ' · ' + link.b.label),
      h('p', null, link.info),
      h('div', { class: 'nearby' }, buttons)
    )
  }
  function timing(f: Finding) {
    const t = f.timing
    if (!t || !f.evidence[t.evidence_index]) return null
    const decimal = (n: bigint) =>
      n / 1000n + ('.' + String(n % 1000n).padStart(3, '0')).replace(/\.?0+$/, '')
    const ms = (n: number) => decimal(BigInt(n)) + ' ms'
    const targeted = t.target_us !== undefined
    const floor = h('div', { class: 'timing-floor' }),
      target = targeted ? h('div', { class: 'timing-target' }) : null
    floor.style.width = (t.floor_us / t.total_us) * 100 + '%'
    if (target) target.style.left = Math.min(100, (t.target_us / t.total_us) * 100) + '%'
    const reason = !targeted
      ? t.floor_us
        ? 'At most ' +
          decimal((1000n * BigInt(t.total_us) - 1n) / BigInt(t.floor_us) + 1n) +
          '× the original rate. A split alone cannot locate the remaining work.'
        : 'Zero remaining time gives no finite speedup bound.'
      : t.outside_needed_us
        ? ms(t.outside_needed_us) + ' must come from outside this step.'
        : t.total_us <= t.target_us
          ? 'The reported workload already meets the target.'
          : 'The arithmetic alone cannot establish a speedup.'
    return h(
      'section',
      { class: 'timing', 'aria-label': 'Reported serial timing' },
      h('h3', null, 'Reported serial timing'),
      btn(
        'timing-source',
        'Inspect timed source',
        () => select(t.evidence_index),
        loc(f.evidence[t.evidence_index]),
        'mono'
      ),
      h('div', { class: 'timing-track', 'aria-hidden': 'true' }, floor, target),
      h(
        'dl',
        { class: 'info' },
        field('Total', ms(t.total_us)),
        field('Selected step', ms(t.part_us)),
        field('If skipped', ms(t.floor_us)),
        targeted ? field('Target', ms(t.target_us)) : null
      ),
      h('p', { class: t.outside_needed_us ? 'guard' : '' }, reason),
      h('p', { class: 'small' }, 'Assumes one critical path, no overlap and no change in other work.')
    )
  }
  function connections(f: Finding) {
    if (!f.connections?.length) return null
    const group = h(
      'section',
      { class: 'related', 'aria-label': 'Connected evidence' },
      h('h3', null, f.recordId ? 'Live investigations' : 'Reported goals on this path')
    )
    for (const edge of f.connections) {
      const next = rep().findings[edge.index],
        cite = f.evidence[edge.at]
      const state = next.recheck
        ? title(next)
        : next.kind === 'reopen'
          ? 'Recheck'
          : edge.report
            ? 'Reported'
            : 'Source'
      group.append(
        btn(
          'linked-' + edge.index,
          subject(next),
          () => go(edge.index, edge.to),
          [h('strong', null, subject(next)), h('small', null, state, ' / ', loc(cite))],
          'goal-check'
        )
      )
    }
    return group
  }
  function checkResult(f: Finding) {
    const c = f.recheck
    if (!c) return null
    const state =
      c.state === 'current'
        ? 'Cited inputs match this check.'
        : c.state === 'historical'
          ? 'This historical pass covers only the cited check. Recheck the complete outcome.'
          : c.state === 'baseline'
            ? 'This observation belongs to the baseline. Replay the check on the proposal.'
            : c.state === 'prior'
              ? 'An earlier observation matches the selected inputs. Replay the check on the proposal.'
              : c.state === 'changed'
                ? 'Inputs changed after this check. Repeat it before relying on the result.'
                : 'Some check inputs are unavailable. Resolve them before relying on the result.'
    return h(
      'section',
      { class: 'related', 'aria-label': 'Latest reported check' },
      h('h3', null, 'Latest reported check'),
      h('p', null, h('strong', null, cap(c.result)), ' · ', c.observation),
      h('p', { class: 'small' }, state),
      disclose(
        'Check evidence',
        [
          h('dl', { class: 'info' }, field('Result ID', c.id, true), field('Snapshot', c.snapshot, true)),
          c.missing.map((x) => h('p', { class: 'changed' }, 'Unavailable · ', h('code', null, x))),
          c.evidence.map((e) =>
            h(
              'p',
              { class: e.role.startsWith('changed_') ? 'changed' : 'small' },
              cap(e.role),
              ' · ',
              h('code', null, loc(e))
            )
          ),
        ],
        c.state !== 'current'
      )
    )
  }
  function challengesPanel() {
    if (!S.r) return null
    const original = DATA.replay ? DATA.reports[0].report.scan : null
    const at = original?.evidence?.[0]
    if (!at && !DATA.challenges?.length) return null
    return h(
      'section',
      { class: 'related', 'aria-label': 'Challenge the proposal' },
      h('h3', null, 'Challenge the proposal'),
      at
        ? disclose(
            'Original experiment · ' + loc(at),
            [h('p', null, DATA.replay), h('p', null, original.check), h('p', null, original.follow)],
            true
          )
        : null,
      DATA.challenges.map((c, i) =>
        disclose(
          'Original path · ' + loc(c.at),
          [
            h('p', null, c.next),
            c.branch.map(([label, e]) => h('p', null, label + ' · ', h('code', null, loc(e)), ' ', e.symbol)),
            c.check ? h('p', null, c.check) : null,
            c.obligations.map((g) =>
              h(
                'div',
                { class: 'goal-check' },
                h('strong', null, g.need || g.id),
                g.route.length === 2
                  ? h('p', null, 'Proposed call · ', h('code', null, g.route.map(loc).join(' → ')))
                  : null,
                g.changed.map((e) => h('p', null, 'Proposed change · ', h('code', null, loc(e)))),
                [
                  ['Prior option', g.option],
                  ['Blocker', g.blocker],
                  ['Risk', g.risk],
                  ['Retry if', g.retry],
                  ['Check', g.check],
                ]
                  .filter(([, v]) => v)
                  .map(([label, v]) => h('p', null, h('strong', null, label + ' · '), v))
              )
            ),
          ],
          i === 0
        )
      )
    )
  }
  const evidenceNotes = new Set([
    'limited C++ analysis',
    'conditional C++ paths analyzed separately',
    'C++ definitions for navigation only',
    'C++ test references do not establish execution',
    'C++ data and directives for navigation only',
  ])
  function scopeNote(x: string) {
    return evidenceNotes.has(x)
  }
  function coverageGroups(reasons: string[]) {
    const missing = reasons.filter((x) => !scopeNote(x)),
      notes = reasons.filter(scopeNote)
    return [
      missing.length
        ? h(
            'section',
            { 'aria-label': 'Coverage limits' },
            h('h3', { class: 'guard' }, 'Coverage limits'),
            missing.map((x) => h('p', null, coverageHint(x)))
          )
        : null,
      notes.length
        ? h(
            'section',
            { 'aria-label': 'Evidence notes' },
            h('h3', null, 'Evidence notes'),
            notes.map((x) => h('p', { class: 'small' }, coverageHint(x)))
          )
        : null,
    ]
  }
  function coverageHint(reason: string) {
    switch (reason) {
      case 'C++ data limit':
        return 'Some C++ data references were truncated. Inspect the source for additional uses.'
      case 'C++ data and directives for navigation only':
        return 'Data and directives · Check scope, include order and the active build.'
      case 'C++ test references do not establish execution':
        return 'Test references locate checks. Verify execution separately.'
      case 'C++ syntax incomplete':
        return 'Some C++ syntax could not be read reliably. Inspect the affected source.'
      case 'unsupported C++ declarators':
        return 'Some C++ signatures could not be resolved.'
      case 'file limit':
      case 'byte limit':
        return reason + ' · Prioritize a source with --anchor or select a smaller checkout with --root.'
      case 'file size limit':
        return 'File size limit · A file over 4 MiB was excluded. Check it separately.'
      case 'limited C++ analysis':
        return 'C++ · Local syntax and selected links. Verify macro expansion, dispatch and build flags independently.'
      case 'conditional C++ paths analyzed separately':
        return 'Conditional C++ · Multiple flag settings parsed. Select a function to compare source views.'
      case 'C++ definitions for navigation only':
        return 'C++ declarations and tests · Use file#name to locate a definition. Check test execution separately.'
      case 'text only for unparsed sources':
        return 'Text only · Use file:line or read the source. A name match does not establish a binding.'
      case 'some C++ functions could not be analyzed':
        return 'Some C++ functions could not be analyzed. Anchor the relevant file to inspect the missing lines.'
      case 'non-UTF-8 source':
        return 'Non-UTF-8 source · Inspect it in its original encoding.'
      case 'sensitive input excluded':
        return 'Sensitive input excluded · These files stay private.'
      default:
        return reason
    }
  }
  function stopsPanel(r: Report) {
    const scope = r.coverage.scope
    if (!scope || (!scope.stops.length && !scope.next)) return null
    return h(
      'section',
      { class: 'related', 'aria-label': 'Where to continue' },
      h('h3', null, 'Where to continue'),
      scope.next ? h('p', null, scope.next) : null,
      scope.stops.map((step, i) =>
        disclose(
          cap(step.reason) + ' · ' + loc(step.at),
          [
            step.via ? h('p', { class: 'small' }, 'Reached from ', h('code', null, loc(step.via))) : null,
            h('p', null, step.next),
          ],
          i === 0
        )
      )
    )
  }
  function cppProof(info: Fields) {
    const p = obj(info),
      checks = arr(p.checks).slice(0, 6).map(obj)
    return h(
      'div',
      { class: 'small' },
      h(
        'p',
        null,
        txt(p.basis, 64),
        p.deferred ? ' · deferred callback' : '',
        p.guarded ? ' · guarded' : '',
        p.build_guard ? ' · build condition ' + txt(p.build_guard, 160) + ' at L' + nat(p.guard_line) : ''
      ),
      p.receiver_declaration
        ? h('p', null, 'Receiver declared at ', h('code', null, txt(p.receiver_declaration, 1024)))
        : p.receiver_line
          ? h('p', null, 'Receiver declared at L', nat(p.receiver_line))
          : null,
      p.declaration ? h('p', null, 'Declaration ', h('code', null, txt(p.declaration, 1024))) : null,
      checks.map((c) =>
        h(
          'p',
          null,
          c.kind === 'enclosing' ? 'Enclosing assertion' : 'Following check on the same receiver',
          ' · ',
          txt(c.name, 84),
          ' · L',
          nat(c.line),
          ':',
          nat(c.column)
        )
      )
    )
  }
  function cppPanel(r: Report) {
    if (!r.cpp) return null
    const n = r.cpp,
      choices = arr(n.overloads).slice(0, 16)
    const routes = (key: string, label: string, peer: string) => {
      const list = arr(n[key])
      if (!list.length) return null
      const group = list
        .slice(0, 32)
        .map(obj)
        .map((c) =>
          disclose(
            h(
              'span',
              null,
              c.test ? 'Test source · ' : '',
              txt(c[peer], 1024),
              ' · call L',
              nat(c.line),
              ':',
              nat(c.column)
            ),
            [
              h('p', null, h('code', null, txt(c.from, 1024)), ' → ', h('code', null, txt(c.to, 1024))),
              cppProof(c),
            ]
          )
        )
      return disclose(
        label + ' · ' + list.length,
        [
          ...group,
          list.length > 32 ? h('p', { class: 'small' }, 'See --json for the remaining sites.') : null,
        ],
        true
      )
    }
    return h(
      'section',
      { class: 'related', 'aria-label': 'C++ navigation' },
      h('h3', null, choices.length ? 'C++ overloads' : 'C++ source links'),
      h(
        'p',
        { class: 'small' },
        choices.length
          ? 'Choose one source range.'
          : 'Verify build flags and dispatch. References to tests do not establish execution.'
      ),
      choices.map((x) => h('p', null, h('code', null, txt(x, 1024)))),
      routes('callers', 'Incoming', 'from'),
      routes('callees', 'Outgoing', 'to'),
      arr(n.unresolved_sites).length
        ? disclose(
            'Unresolved call sites',
            arr(n.unresolved_sites)
              .slice(0, 64)
              .map(obj)
              .map((v) =>
                h(
                  'p',
                  { class: 'small' },
                  txt(v.name, 128),
                  ' at L',
                  nat(v.line),
                  ':',
                  nat(v.column),
                  ' · ',
                  txt(v.reason, 96)
                )
              )
          )
        : null,
      Object.entries(obj(n.unresolved))
        .slice(0, 16)
        .map(([key, num]) => h('p', { class: 'small' }, 'Unresolved · ', txt(key, 96), ' · ', nat(num))),
      nat(n.omitted) ? h('p', { class: 'guard' }, nat(n.omitted), ' additional sites omitted.') : null
    )
  }
  function cppDataPanel(r: Report) {
    const d = r.dataSites,
      claim = r.buildClaim,
      sites = arr(d?.sites).slice(0, 32).map(obj)
    if (!claim && !sites.length && !d?.limited) return null
    return h(
      'section',
      { class: 'related', 'aria-label': 'C++ data and build evidence' },
      claim
        ? h(
            'div',
            null,
            h('h3', null, 'Reported compiler evidence'),
            h(
              'p',
              null,
              txt(claim.compiler, 64),
              ' · ',
              h('code', null, txt(claim.source, 512), ':', nat(claim.line), ':', nat(claim.column)),
              ' → ',
              h('code', null, txt(claim.target, 512), ':', nat(claim.start), '-', nat(claim.end))
            ),
            h('p', { class: 'small' }, 'External claim. Confirm the compiler, configuration and origin.'),
            disclose('Configuration digest', [h('code', null, txt(claim.config, 64))])
          )
        : null,
      sites.length ? h('h3', null, 'C++ data and directives') : null,
      sites.length
        ? h(
            'p',
            { class: 'small' },
            'Source candidates · Verify scope, directive order and the active build.'
          )
        : null,
      d?.limited
        ? h('p', { class: 'guard' }, 'Partial reference list. Inspect the source for other paths or uses.')
        : null,
      sites.map((v) =>
        disclose(
          h(
            'span',
            null,
            cap(txt(v.kind, 32).replaceAll('_', ' ')),
            ' · ',
            txt(v.name, 128),
            v.test ? ' · test source' : ''
          ),
          [
            h('p', null, h('code', null, txt(v.path, 512), ':', nat(v.line))),
            v.conditional
              ? h('p', { class: 'small' }, 'Guard L', nat(v.guard), ' · ', txt(v.condition, 160))
              : null,
            v.preview ? h('code', null, txt(v.preview, 160)) : null,
          ]
        )
      )
    )
  }
  function cppCoverage(c: Fields | null) {
    if (!c) return null
    return h(
      'section',
      { 'aria-label': 'C++ coverage' },
      h('h3', null, 'C++ coverage'),
      h(
        'dl',
        { class: 'info' },
        field('Parsed files', nat(c.syntax_files)),
        field('Text only', nat(c.text_files)),
        field('Definitions', nat(c.definitions)),
        field('Call expressions', nat(c.call_sites)),
        nat(c.data_limited_files) ? field('Data references limited', nat(c.data_limited_files)) : null,
        Object.entries(obj(c.file_kinds))
          .slice(0, 10)
          .map(([kind, n]) => field('Files · ' + txt(kind, 32), nat(n))),
        field('Variant-aware', nat(c.variant_functions)),
        field('Skipped bodies', nat(c.unavailable)),
        field('Unsupported signatures', nat(c.unsupported_declarators)),
        field('Partial files', nat(c.partial_files)),
        field('Guarded definitions', nat(c.guarded_definitions)),
        field('Deferred call sites', nat(c.deferred_calls)),
        field('Test files', nat(c.test_files)),
        field('Test-source functions', nat(c.test_definitions)),
        field('Assertion sites', nat(c.assertion_sites))
      ),
      h(
        'p',
        { class: 'small' },
        'A call expression can have no known target. Test-source functions include helpers.'
      )
    )
  }
  function followPanel(r: Report) {
    if (!r.follow.length) return null
    return h(
      'section',
      { class: 'related', 'aria-label': 'Continue investigation' },
      h('h3', null, 'Continue investigation'),
      h(
        'p',
        { class: 'small' },
        'Copy a reference for ',
        h('code', null, 'weave scan --anchor'),
        '. Verify each binding.'
      ),
      r.follow.map((edge, i) => {
        const state = h('span', { class: 'copy-status', role: 'status' })
        const line = btn(
          'follow-' + i,
          'Copy ' + edge.anchor,
          async () => {
            try {
              await navigator.clipboard.writeText(edge.anchor)
              state.textContent = 'Copied'
            } catch (_) {
              state.textContent = 'Select the reference to copy'
            }
          },
          [
            h(
              'small',
              null,
              cap(edge.relation),
              ' / ',
              loc(edge.from),
              edge.other ? ' + ' + loc(edge.other) : ''
            ),
            h('span', { class: 'mono' }, edge.anchor),
            edge.via.map((v) => h('small', null, role(v), ' ', loc(v))),
            state,
          ],
          'goal-check'
        )
        return line
      })
    )
  }
  function declaredTerms(value: Fields) {
    const d = obj(value)
    return [
      arr(d.when)
        .slice(0, 16)
        .map((v) =>
          h(
            'p',
            { class: 'guard' },
            h('strong', null, 'When '),
            h('code', null, txt(obj(v).config, 185)),
            ' is ',
            arr(obj(v).any_of)
              .slice(0, 64)
              .map((x) => txt(x, 96))
              .join(' or ')
          )
        ),
      h('p', null, txt(d.statement, 520)),
      d.description ? h('p', { class: 'small' }, txt(d.description, 8192)) : null,
      arr(d.bounds)
        .slice(0, 16)
        .map((v) =>
          h(
            'p',
            null,
            h(
              'code',
              null,
              txt(obj(v).measure, 185),
              ' ',
              txt(obj(v).op, 4),
              ' ',
              txt(obj(v).limit, 45),
              ' ',
              txt(obj(v).unit, 80)
            )
          )
        ),
      arr(d.pre)
        .slice(0, 128)
        .map((v) => h('p', null, h('strong', null, 'Before  '), txt(v, 520))),
      arr(d.post)
        .slice(0, 128)
        .map((v) => h('p', null, h('strong', null, 'After  '), txt(v, 520))),
      Object.entries(obj(d.errors))
        .slice(0, 128)
        .map(([key, v]) => h('p', null, h('strong', null, 'On ', txt(key, 160), '  '), txt(v, 520))),
    ]
  }
  function declaredPurpose(data: Fields, key: string) {
    const purposes = obj(obj(data).purposes)
    return has(purposes, key) ? h('p', { class: 'small' }, txt(purposes[key], 520)) : null
  }
  function decisionPanel(q: Fields, change?: Fields) {
    const points = arr(q.steps)
      .slice(0, 257)
      .concat(q.peer ? [q.peer] : [])
    const row = (point: Fields, peer = q.peer) => {
      const step = obj(point)
      return h(
        'p',
        { class: 'small' },
        point === peer ? 'Other user · ' : 'Declared · ',
        txt(step.id, 190),
        ' · ',
        txt(step.relation, 88),
        ' · ',
        txt(step.state, 26),
        step.conditional ? ' · check conditions' : '',
        step.at ? h('code', null, ' · ', txt(step.at, 640)) : null,
        step.test ? h('code', null, ' · test ', txt(step.test, 640)) : null
      )
    }
    return disclose(
      'Revisit · ' + (change ? txt(change, 64) + ' · ' : '') + txt(q.decision, 190),
      [
        declaredTerms({
          statement: 'Reported alternative · ' + txt(q.alternative, 490),
          when: q.when,
          bounds: q.bounds,
        }),
        h(
          'p',
          null,
          'Would the objection still hold if a dependency changed? Preserve the guarantee and test other readers.'
        ),
        points.length > 7
          ? [
              points.slice(0, 3).map((v) => row(v)),
              disclose(
                'Inspect ' + (points.length - 5) + ' intervening links',
                points.slice(3, -2).map((v) => row(v))
              ),
              points.slice(-2).map((v) => row(v)),
            ]
          : points.map((v) => row(v)),
        q.other
          ? disclose(
              'Also verify',
              arr(q.other.steps)
                .slice(0, 257)
                .concat(q.other.peer ? [q.other.peer] : [])
                .map((v) => row(v, q.other.peer)),
              true
            )
          : null,
        q.limited
          ? h('p', { class: 'small' }, 'Showing a selection. Check the full decision in the map.')
          : null,
      ],
      !change
    )
  }
  function projectContext(r: Report) {
    const c = r.context
    if (!c) return null
    const a = obj(c.area),
      name = txt(a.id, 480)
    const reason = obj(a.reasons)
    const detail = (item: Fields) => {
      const d = obj(item)
      return disclose(txt(d.id, 196), [
        declaredTerms(d),
        d.because ? h('p', null, txt(d.because, 520)) : null,
        arr(d.at)
          .slice(0, 6)
          .map((v) => [h('p', { class: 'mono small' }, txt(v, 650)), declaredPurpose(d, txt(v, 650))]),
        arr(d.tests)
          .slice(0, 6)
          .map((v) => [
            h('p', null, 'Declared test · ', h('code', null, txt(v, 650))),
            declaredPurpose(d, txt(v, 650)),
          ]),
        arr(d.gaps)
          .slice(0, 6)
          .map((v) => h('p', { class: 'guard' }, txt(v, 520))),
        d.changed || d.missing
          ? h(
              'p',
              { class: 'changed' },
              'Revisit · ',
              nat(d.changed) || 0,
              ' changed, ',
              nat(d.missing) || 0,
              ' unavailable'
            )
          : null,
      ])
    }
    return h(
      'section',
      { class: 'related', 'aria-label': 'Project context' },
      h('h3', null, 'Project context'),
      h('p', { class: 'mono small' }, txt(c.entry, 650)),
      h('p', null, h('strong', null, name), a.basis === 'reported' ? ' · Reported area' : ' · Path group'),
      a.purpose ? h('p', null, txt(a.purpose, 520)) : null,
      a.parent ? h('p', { class: 'small' }, 'Parent · ', txt(a.parent, 96)) : null,
      arr(a.forbids)
        .slice(0, 16)
        .map((v) => {
          const id = txt(v, 98),
            parent = obj(a.inherited)
          return h(
            'p',
            { class: 'guard' },
            'Restricted dependency · ',
            id,
            has(parent, id) ? ' · inherited from ' + txt(parent[id], 96) : '',
            has(reason, id) ? ' · ' + txt(reason[id], 520) : ''
          )
        }),
      arr(a.rules)
        .slice(0, 16)
        .map((v) => disclose(txt(obj(v).entity, 190), declaredTerms(v))),
      arr(c.contracts).slice(0, 3).map(detail),
      c.reconsider ? decisionPanel(obj(c.reconsider)) : null,
      arr(c.routes)
        .slice(0, 3)
        .map((v) => {
          const path = obj(v),
            target = obj(path.area)
          return disclose(cap(txt(path.direction, 30)) + ' · ' + txt(target.id, 480), [
            arr(path.steps)
              .slice(0, 8)
              .map((step) =>
                h(
                  'p',
                  { class: obj(step).restricted ? 'guard' : 'small' },
                  h('code', null, txt(obj(step).from, 650)),
                  ' L',
                  nat(obj(step).line),
                  ' → ',
                  h('code', null, txt(obj(step).to, 650))
                )
              ),
            target.purpose ? h('p', null, txt(target.purpose, 520)) : null,
            arr(target.rules).slice(0, 4).map(declaredTerms),
            arr(path.contracts).slice(0, 1).map(detail),
            arr(path.goals)
              .slice(0, 2)
              .map((g) =>
                h(
                  'div',
                  null,
                  h('p', null, h('b', null, txt(obj(g).goal, 256)), ' · ', txt(obj(g).state, 24)),
                  h('p', null, txt(obj(g).must_hold, 260)),
                  h('p', null, txt(obj(g).check, 260)),
                  h('code', null, txt(obj(g).record_id, 64))
                )
              ),
          ])
        }),
      c.limited
        ? h('p', { class: 'small' }, 'Showing selected paths. See the project map for more context.')
        : null,
      c.revision ? h('p', { class: 'small' }, 'Reported map · ', txt(c.revision, 30)) : null
    )
  }
  function designPanel() {
    if (!DATA.design) return null
    const d = obj(DATA.design)
    const names = (xs: unknown) =>
      arr(xs)
        .slice(0, 128)
        .map((n) => txt(n, 64))
        .join(', ')
    const needs = (xs: unknown) =>
      arr(xs)
        .map((g) =>
          arr(g)
            .map((v) => txt(v, 64))
            .join(' or ')
        )
        .join(' + ')
    return h(
      'section',
      { class: 'related', 'aria-label': 'Proposed changes' },
      h('h3', null, 'Proposed · ', txt(d.focus, 64)),
      h('p', { class: 'small' }, 'Untested. Dependencies were supplied for this comparison.'),
      d.limited
        ? h(
            'p',
            { class: 'guard' },
            d.search_limited
              ? 'Some choices remain unexplored. Use include to keep a route and test another change.'
              : 'Partial source or map coverage.'
          )
        : null,
      Object.entries(obj(d.coverage))
        .slice(0, 129)
        .map(([name, root]) =>
          ['current', 'proposed'].map((phase) => {
            const reasons = arr(obj(obj(root)[phase]).reasons).slice(0, 64)
            if (!reasons.length) return null
            return h(
              'p',
              { class: 'guard' },
              txt(name, 64),
              ' · ',
              phase,
              ' · ',
              reasons.map((r) => txt(r, 512)).join(', ')
            )
          })
        ),
      arr(d.changed_projects).length
        ? h('p', { class: 'changed' }, 'Changed projects · ', names(d.changed_projects))
        : null,
      arr(d.unresolved).length
        ? h('p', { class: 'changed' }, 'Missing evidence · ', names(d.unresolved))
        : null,
      arr(d.routes)
        .slice(0, 8)
        .map((r, i) =>
          disclose(
            'Test together · ' + names(obj(r).together),
            [
              arr(obj(r).cycles).map((g) => h('p', null, 'Cycle · ', names(g))),
              arr(obj(r).closed).map((x) =>
                h(
                  'p',
                  { class: 'guard' },
                  'Closed here · ',
                  txt(obj(x).id, 64),
                  obj(x).reason === 'incompatible_requirements'
                    ? ' · requirements conflict across '
                    : ' needs an available provider from ',
                  names(obj(x).blocked_by)
                )
              ),
              arr(obj(r).also).map((x) =>
                h(
                  'p',
                  null,
                  'Revisit ',
                  txt(obj(x).id, 64),
                  ' via ',
                  names(obj(x).via),
                  obj(x).add
                    ? arr(obj(x).add).length > 1
                      ? ' · try adding ' + names(obj(x).add)
                      : ''
                    : ' · unresolved combination · needs ' + needs(obj(x).needs)
                )
              ),
            ],
            i === 0
          )
        ),
      arr(d.objections)
        .slice(0, 8)
        .map((v) => decisionPanel(obj(v), obj(v).change)),
      arr(d.blocked).map((b) =>
        h(
          'p',
          { class: 'guard' },
          txt(obj(b).id, 64),
          obj(b).conflicts_with ? ' conflicts with ' + txt(obj(b).conflicts_with, 64) : ' is fixed'
        )
      ),
      h('p', null, txt(d.check, 512)),
      disclose(
        'Inspect changes',
        arr(d.changes)
          .slice(0, 128)
          .map((v) => {
            const x = obj(v),
              ref = (e: Fields, role: string) =>
                e ? h('p', null, role, ' · ', h('code', null, loc(normEvidence(e)))) : null
            return disclose(txt(x.id, 64) + ' · ' + txt(x.state, 32), [
              h('p', null, txt(x.project, 64)),
              ref(x.at, 'Current'),
              ref(x.proposed, 'Proposed'),
              ref(x.test, 'Replay'),
              x.test_state && x.test_state !== 'located'
                ? h(
                    'p',
                    { class: 'guard' },
                    'Check · ',
                    txt(x.test_state, 32),
                    '. Compare the procedures separately.'
                  )
                : null,
              ref(x.proposed_test, 'Proposed check'),
              x.test_binding
                ? [
                    ref(x.test_binding.call, 'Check call'),
                    ref(x.test_binding.before, 'Original target'),
                    ref(x.test_binding.after, 'Proposed target'),
                  ]
                : null,
              arr(x.needs).length ? h('p', null, 'Needs · ', needs(x.needs)) : null,
              arr(x.callers).map((e) => ref(e, 'Caller')),
              arr(x.proposed_callers).map((e) => ref(e, 'Proposed caller')),
              arr(x.revisit).map((id) => h('code', null, 'weave ask --anchor ' + txt(id, 32))),
            ])
          })
      ),
      h('p', { class: 'mono small' }, 'Comparison · ', txt(d.trial, 64))
    )
  }
  function renderInspector() {
    const f = finding()
    renderInspectorTools()
    const reading = $('reading')
    if (!f) {
      reading.replaceChildren(
        ...[designPanel(), projectContext(rep()), cppDataPanel(rep()), coveragePanel()].filter(exists)
      )
    } else {
      const list = [designPanel(), S.edge ? edgeDetails(S.edge) : null, origin(f), checkResult(f), timing(f)]
      const facets = knowledge(f)
      let active
      if (facets && S.goal < 0) {
        const part = graphLayout(f, false, S).boxes.find(selectedNode)?.part
        active = part === 'premise' ? 'reasoning' : part === 'check' ? 'behavior' : part
        const selected = active && facets.querySelector('#facet-' + active)
        if (selected) {
          list.push(h('section', { class: 'active-facet' }, selected))
          facets.querySelector('h3')!.textContent = 'Other recorded context'
        }
      }
      const related = goalDetails(f)
      const highlightGoal = related && (S.goal >= 0 || f.kind === 'shared')
      if (highlightGoal) list.push(related)
      list.push(connections(f), narrative(f, active), facets)
      if (!highlightGoal) list.push(related)
      list.push(
        projectContext(rep()),
        challengesPanel(),
        stopsPanel(rep()),
        cppDataPanel(rep()),
        cppPanel(rep()),
        followPanel(rep())
      )
      reading.replaceChildren(...list.filter(exists))
    }
    reading.scrollTop = 0
  }
  function coveragePanel() {
    const r = rep(),
      c = r.coverage
    return h(
      'section',
      { 'aria-label': 'Coverage' },
      h('h3', null, 'Report details'),
      h(
        'dl',
        { class: 'info' },
        field('Scope', label()),
        field('Mode', cap(r.mode)),
        field('Status', describe(r)),
        field('Inputs', c.files !== null ? plural(c.files, 'file') + ' · ' + bytes(c.bytes) : 'Unknown'),
        field('Parsed', c.parsed),
        field('Text only', c.text),
        field('Skipped', c.skipped),
        field('Schema', r.schema),
        field('Snapshot', r.snapshot, true)
      ),
      cppCoverage(c.cpp),
      c.scope
        ? h(
            'section',
            { 'aria-label': 'Selected scope' },
            h('h3', null, 'Selected scope'),
            h(
              'dl',
              { class: 'info' },
              field('Entry', cap(c.scope.entry)),
              field('General syntax', c.scope.parsed),
              field('Local C++', c.scope.local),
              field('Incomplete', c.scope.partial),
              field('Text only', c.scope.other),
              field('Documents', c.scope.docs),
              field('Usable functions', c.scope.usable),
              field('Unavailable', c.scope.lost),
              c.scope.conditional ? field('Variant-aware C++', c.scope.conditional) : null,
              c.scope.declarations ? field('Declaration files', c.scope.declarations) : null,
              c.scope.testFiles ? field('Test sources', c.scope.testFiles) : null,
              c.scope.testDefinitions ? field('Test-source definitions', c.scope.testDefinitions) : null,
              c.scope.assertionSites ? field('Assertion sites', c.scope.assertionSites) : null
            ),
            c.scope.gaps.map((g) =>
              h('p', null, g.reason, ' / ', h('code', null, g.path, g.line ? ':' + g.line : ''), ' ', g.next)
            ),
            stopsPanel(r),
            c.scope.omitted
              ? h('p', null, c.scope.omitted, ' more gaps. Narrow the source path to inspect them.')
              : null
          )
        : null,
      c.excluded.length ? h('h3', null, 'Excluded from checkout') : null,
      c.excluded.map(([k, v]) => h('p', null, k, ' / ', v)),
      coverageGroups(c.reasons),
      r.schema !== 1
        ? h('p', { class: 'guard' }, 'Unexpected report version. Some data may be missing.')
        : null,
      r.droppedFindings ? h('p', null, plural(r.droppedFindings, 'finding') + ' omitted.') : null,
      h(
        'p',
        { class: 'small' },
        'This page contains a read-only snapshot. Source locations refer to the captured revision.'
      )
    )
  }
  function experimentPanel(r: Report) {
    const n = r.scan
    if (!n?.evidence.length) return null
    return h(
      'section',
      { class: 'related experiment', 'aria-label': 'Experiment' },
      h(
        'h3',
        { class: 'line' },
        icon('test', 15, 'accent'),
        'Experiment',
        n.metric ? ' · ' + n.metric.replace(/_/g, ' ') : ''
      ),
      h('p', null, n.check),
      h('p', null, n.follow),
      h('p', { class: 'small' }, 'Verify the source bindings'),
      h(
        'ul',
        null,
        n.evidence.map((e, i) =>
          h(
            'li',
            { tabindex: -1, 'data-key': 'experiment-' + i },
            h('code', null, loc(e)),
            h('span', null, role(e), e.symbol ? ' · ' + e.symbol : '')
          )
        )
      )
    )
  }
  function empty(r: Report) {
    const n = r.next
    return h(
      'section',
      { class: 'scroll quiet' },
      h('h1', null, describe(r)),
      h(
        'p',
        null,
        'No finding in ' + (r.coverage.files !== null ? plural(r.coverage.files, 'file') : 'this scan') + '.'
      ),
      coverageGroups(r.coverage.reasons),
      challengesPanel(),
      experimentPanel(r),
      cppDataPanel(r),
      cppPanel(r),
      followPanel(r),
      n
        ? [
            h('h2', null, 'Missing observation', n.metric ? ' · ' + n.metric.replace(/_/g, ' ') : ''),
            h('p', null, n.check),
            h('p', null, n.follow),
          ]
        : r.scan
          ? null
          : h(
              'p',
              null,
              'Look up the operation in the project. Use a verified file, symbol or diagnostic with ',
              h('code', null, 'weave ask --anchor'),
              ' to narrow the question.'
            )
    )
  }
  function outline(f: Finding) {
    const body = f.evidence.map((e, i) => {
      const key = 'row-' + i
      const tr = h(
        'tr',
        { 'data-color': category(e) },
        h(
          'td',
          null,
          btn(key, loc(e), () => select(i, key), loc(e), 'mono', {
            'aria-pressed': flag(i === S.e && ownsSource()),
          })
        ),
        h('td', { class: 'mono' }, e.symbol || '—'),
        h('td', { class: 'tone' }, role(e)),
        h(
          'td',
          null,
          e.text ? 'Text only' : cap(e.basis ?? ''),
          e.branch ? ' · ' + e.branch : '',
          e.revision ? ' · ' + e.revision.slice(0, 10) : ''
        )
      )
      tr.addEventListener('click', (ev) => {
        if (ev.target instanceof Element && !ev.target.closest('button')) select(i, key)
      })
      return tr
    })
    const links = arr(f.knowledge?.relations).slice(0, 24).map(obj)
    return h(
      'div',
      { class: 'outline scroll', tabindex: '0' },
      h('h3', null, title(f), ' · ', f.summary),
      h(
        'table',
        { 'aria-label': 'Evidence outline' },
        h(
          'thead',
          null,
          h(
            'tr',
            null,
            ['Source', 'Symbol', 'Role', 'Basis'].map((x) => h('th', { scope: 'col' }, x))
          )
        ),
        h('tbody', null, body)
      ),
      f.shared
        ? [
            h('h3', null, f.shared.explicit ? 'Goals linked to ' + f.shared.premise : 'Matching reports'),
            f.shared.goals.map((g, i) =>
              btn('outline-goal-' + i, g.goal, () => selectGoal(i), [icon('aim', 13), g.goal], 'line')
            ),
          ]
        : null,
      links.length
        ? [
            h('h3', null, 'Recorded relationships'),
            links.map((r) =>
              h(
                'p',
                { class: 'line' },
                cap(txt(obj(r.from).kind, 32)),
                txt(r.kind, 40).replace(/_/g, ' '),
                cap(txt(obj(r.to).kind, 32)),
                stateLabel(r.state)
              )
            ),
          ]
        : null
    )
  }
  let savedMap: SavedView | null = null
  function renderSurface(keep: boolean) {
    if (map) savedMap = map.dispose()
    if (!keep) savedMap = null
    map = null
    const f = finding()
    if (!f) surface.replaceChildren(empty(rep()))
    else if (S.mode === 'outline') surface.replaceChildren(outline(f))
    else showGraph(savedMap)
  }

  function modal(name: string, content: Child) {
    dialog.setAttribute('aria-label', name)
    dialog.replaceChildren(
      h(
        'div',
        { class: 'strip' },
        h('h2', null, name),
        keyButton('dismiss', 'Close', () => dialog.close(), 'cross')
      ),
      h('div', { class: 'content' }, content)
    )
    dialog.showModal()
  }
  function showCoverage() {
    modal('Coverage and snapshot', coveragePanel())
  }
  function showKeys() {
    const keys = [
      ['Find a symbol, file or finding', 'Ctrl / ⌘ K', '/'],
      ['Next or previous finding', 'J', 'K'],
      ['Next or previous source', 'N', 'P'],
      ['Switch reports', '[', ']'],
      ['Graph or outline', 'G', 'O'],
      ['Trace selection', 'T'],
      ['Zoom', '−', '+'],
      ['Fit graph', '0'],
      ['Pan when graph has focus', '←', '↑', '↓', '→'],
      ['Keyboard shortcuts', '?'],
      ['Close dialog or explorer', 'Esc'],
    ]
    modal(
      'Keyboard shortcuts',
      keys.map(([label, ...parts]) =>
        h(
          'div',
          { class: 'shortcut' },
          h('span', null, label),
          parts.map((x) => h('kbd', null, x))
        )
      )
    )
  }
  function showChanges(i: number) {
    const r = DATA.reports[i],
      d = differences(r)
    const jump = (f: Finding, r: number) =>
      btn(
        null,
        f.summary,
        () => {
          dialog.close()
          go(f.index, 0, r)
        },
        [icon(findingIcon(f)), subject(f)],
        'result'
      )
    modal('Compare reports', [
      h('p', null, d.unchanged + ' unchanged · ' + d.changed.length + ' changed'),
      DATA.replay ? h('p', null, DATA.replay) : null,
      d.changed.length
        ? [h('h3', null, 'Records with changed evidence'), d.changed.map((f) => jump(f, S.r))]
        : null,
      d.unique.length ? [h('h3', null, 'Only in ' + label()), d.unique.map((f) => jump(f, S.r))] : null,
      d.missing.length ? [h('h3', null, 'Only in ' + r.label), d.missing.map((f) => jump(f, i))] : null,
      h(
        'p',
        { class: 'small' },
        'Saved decisions follow their record ID. Other findings match by kind and source fingerprint.'
      ),
    ])
  }
  function showJump() {
    const input = h('input', {
      id: 'jumpinput',
      type: 'search',
      'aria-label': 'Find a symbol, file or finding',
      placeholder: 'Find a symbol, file or finding',
      autocomplete: 'off',
      spellcheck: 'false',
      'aria-controls': 'jumpitems',
      'aria-autocomplete': 'list',
    })
    const list = h('div', {
      id: 'jumpitems',
      class: 'results scroll',
      role: 'listbox',
      'aria-label': 'Matches',
    })
    const items: SearchItem[] = []
    for (const f of rep().findings) {
      items.push({
        f,
        name: subject(f),
        meta: title(f),
        terms: [f.summary, f.id, f.recordId, f.shared?.premise].join(' '),
        glyph: findingIcon(f),
      })
      f.evidence.forEach((e, i) =>
        items.push({
          f,
          i,
          name: e.symbol || role(e),
          meta: loc(e),
          terms: [e.role, e.branch, e.revision, role(e)].join(' '),
          glyph: glyph(e),
        })
      )
      f.affected.forEach((a) => {
        const ev = f.evidence.findIndex((e) => e.symbol === a.entry.symbol && e.path === a.entry.path)
        items.push({
          f,
          i: ev >= 0 ? ev : 0,
          name: a.goal,
          meta: 'Independent check',
          terms: a.reason + ' ' + a.check,
          glyph: 'aim',
        })
      })
      f.shared?.goals.forEach((g, goal) =>
        items.push({ f, goal, name: g.goal, meta: g.intent, terms: g.reason, glyph: 'aim' })
      )
    }
    rep().scan?.evidence.forEach((e, i) =>
      items.push({
        experiment: i,
        name: e.symbol || role(e),
        meta: loc(e),
        terms: 'Experiment ' + role(e),
        glyph: glyph(e),
      })
    )
    let selected = 0,
      hits: SearchItem[] = []
    function pick(item: SearchItem) {
      if (!item) return
      dialog.close()
      app.classList.remove('hide-right', 'expanded')
      if (item.experiment !== undefined) {
        if (drawer.matches) app.classList.add('hide-left')
        refreshPanels()
        byKey('experiment-' + item.experiment)?.focus()
        return
      }
      if (item.f.index === S.f && item.i !== undefined) select(item.i)
      else if (item.f.index === S.f && item.goal !== undefined) selectGoal(item.goal)
      else go(item.f.index, item.i || 0, S.r, item.goal)
      if (item.i !== undefined) focusKey(S.mode === 'outline' ? 'row-' + item.i : 'dg-ev-' + item.i)
    }
    function mark() {
      Array.from(list.children).forEach((el, i) => el.setAttribute('aria-selected', flag(i === selected)))
      if (hits.length) {
        const item = list.children[selected]
        input.setAttribute('aria-activedescendant', item.id)
        item.scrollIntoView({ block: 'nearest' })
      } else input.removeAttribute('aria-activedescendant')
    }
    function search() {
      const query = input.value.toLowerCase().trim().split(/\s+/)
      const results = items.filter((item) => {
        const line = [item.name, item.meta, item.terms].join(' ').toLowerCase()
        return query.every((k) => line.includes(k))
      })
      selected = 0
      hits = results.slice(0, 80)
      list.replaceChildren(
        ...hits.map((item, i) =>
          btn(
            null,
            item.name + ' · ' + item.meta,
            () => pick(item),
            [
              icon(item.glyph, 14),
              h('span', { class: 'label ell' }, item.name),
              h('span', { class: 'mono ell' }, item.meta),
            ],
            'result',
            { role: 'option', id: 'hit-' + i, tabindex: '-1' }
          )
        )
      )
      if (!hits.length) list.append(h('p', { class: 'muted' }, 'No match in this report.'))
      if (results.length > 80)
        list.append(h('p', { class: 'small' }, 'First 80 matches. Type more to narrow the list.'))
      mark()
    }
    input.addEventListener('input', search)
    input.addEventListener('keydown', (ev) => {
      if (ev.key === 'Enter') {
        ev.preventDefault()
        pick(hits[selected])
      }
      if (hits.length && (ev.key === 'ArrowDown' || ev.key === 'ArrowUp')) {
        ev.preventDefault()
        selected = (selected + (ev.key === 'ArrowDown' ? 1 : -1) + hits.length) % hits.length
        mark()
      }
    })
    dialog.setAttribute('aria-label', 'Find in report')
    dialog.replaceChildren(
      h(
        'div',
        { class: 'line strip' },
        icon('search', 16),
        input,
        keyButton('dismiss', 'Close', () => dialog.close(), 'cross')
      ),
      list
    )
    dialog.showModal()
    input.focus()
    search()
  }
  function render(warning = '', keep = false, push = false) {
    const r = rep()
    document.title = 'Weave · ' + (finding() ? subject(finding()) : describe(r)) + ' · ' + label()
    topBar()
    renderVersions(warning)
    renderExplorer()
    renderTools()
    renderFooter()
    renderInspector()
    renderSurface(keep)
    saveHash(push)
  }
  $('scrim').addEventListener('click', () => togglePanel('left', false))
  dialog.addEventListener('click', (ev) => {
    if (ev.target !== dialog) return
    const r = dialog.getBoundingClientRect()
    if (ev.clientX < r.left || ev.clientX > r.right || ev.clientY < r.top || ev.clientY > r.bottom)
      dialog.close()
  })
  app.classList.toggle('hide-left', drawer.matches)
  drawer.addEventListener('change', () => togglePanel('left', !drawer.matches))
  narrow.addEventListener('change', () => {
    app.classList.remove('expanded')
    showLines = undefined
    const fold = document.querySelector<HTMLDetailsElement>('.source-peek')
    if (fold) fold.open = !narrow.matches
    refreshPanels()
  })
  window.addEventListener('hashchange', () => {
    const previous = finding(),
      warning = readHash()
    if (dialog.open) dialog.close()
    render(warning, !!previous && !!finding() && identity(previous) === identity(finding()))
  })
  document.addEventListener('keydown', (ev) => {
    if (dialog.open || ev.altKey || ev.defaultPrevented) return
    if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === 'k') {
      ev.preventDefault()
      showJump()
      return
    }
    if (ev.ctrlKey || ev.metaKey) return
    const action: Record<string, () => void> = {
      '/': showJump,
      '?': showKeys,
      j: () => navigate(1),
      k: () => navigate(-1),
      '[': () => switchReport((S.r + DATA.reports.length - 1) % DATA.reports.length),
      ']': () => switchReport((S.r + 1) % DATA.reports.length),
      n: () => select(S.e + 1),
      p: () => select(S.e - 1),
      g: () => switchMode('graph'),
      o: () => switchMode('outline'),
      t: () => byKey('trace')?.click(),
      '0': fit,
      '+': () => zoom(1.2),
      '=': () => zoom(1.2),
      '-': () => zoom(1 / 1.2),
      Escape: () => {
        if (drawer.matches) togglePanel('left', false)
        if (app.classList.contains('expanded')) byKey('expand')?.click()
      },
    }
    if (has(action, ev.key)) {
      ev.preventDefault()
      action[ev.key]()
    }
  })
  render(readHash())
}
