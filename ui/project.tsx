import { attachPanes } from './panes'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { AreaRecords, AreaInspector, Coverage, ReviewMeter, SourcePath, type Tab } from './area'
import { indexMap, labelOf, format, items, type Area, type Atlas } from './atlas'
import { load, txt, cap } from './data'
import { wordmark } from './dom'
import { type Group, type Edge, type Layers, neighborhood, system, partition } from './projection'
import { Icon } from './scene'
import { SystemGraph } from './system'
import { trace } from './trace'

const layerNames: Record<keyof Layers, string> = {
  calls: 'Calls',
  declared: 'Declared',
  tests: 'Test refs',
  restrictions: 'Restrictions',
}
type Page = { area?: string; trail: string[]; tab: Tab; filter: string; symbol?: string; peer?: string }
function fromHash(atlas: Atlas): Page {
  const p = new URLSearchParams(location.hash.slice(1))
  const area = p.get('area') ?? ''
  const tab = p.get('tab') ?? 'Files'
  return {
    area: atlas.byID.has(area) ? area : undefined,
    trail: p.getAll('group'),
    tab: ['Files', 'Paths', 'Contracts', 'Tests', 'History'].includes(tab) ? (tab as Tab) : 'Files',
    filter: p.get('find') ?? '',
    symbol: p.get('symbol') ?? undefined,
    peer: p.get('peer') ?? undefined,
  }
}

function ProjectStats({ atlas }: { atlas: Atlas }) {
  const s = atlas.summary
  return (
    <section className="stats">
      <h3>Project overview</h3>
      <dl>
        {[
          ['Areas', atlas.areas.length],
          ['Files', atlas.coverage.files],
          ['Call paths', atlas.calls],
          ['Test references', atlas.tests],
        ].map(([label, n]) => (
          <div key={label}>
            <dt>{label}</dt>
            <dd>{format(Number(n))}</dd>
          </div>
        ))}
      </dl>
      <div className="pm-bar small">
        <span>{format(s.reviewed)} reviewed</span>
        {!!s.changed && <span className="guard">{format(s.changed)} changed</span>}
      </div>
      <ReviewMeter reviewed={s.reviewed} changed={s.changed} total={atlas.coverage.files} />
      <p className="small">
        {items(s.declared, 'declared area')} · {items(s.bound_tests, 'bound test')}
      </p>
    </section>
  )
}

function Summary({
  atlas,
  subject,
  open,
  go,
}: {
  atlas: Atlas
  subject?: Group
  open: (n: Group) => void
  go: (id: string) => void
}) {
  const area = subject?.areas.length === 1 ? subject.areas[0] : undefined
  const list = area ? area.peers.filter((p) => p.from === area.id).sort((a, b) => b.calls - a.calls) : []
  return (
    <>
      {!subject && <ProjectStats atlas={atlas} />}
      {subject && (
        <section className="preview-node">
          <div className="pm-bar small">
            <span>{subject.kind}</span>
            <span>{items(subject.files, 'file')}</span>
          </div>
          <h2>{subject.title}</h2>
          {area?.purpose && <p>{area.purpose}</p>}
          {area && (
            <div className="pm-counts">
              <span>
                <b>{format(area.data.incoming)}</b> incoming
              </span>
              <span>
                <b>{format(area.data.outgoing)}</b> outgoing
              </span>
              <span>
                <b>{format(area.data.checks)}</b> {area.data.checks === 1 ? 'test call' : 'test calls'}
              </span>
            </div>
          )}
          <button className="enter" onClick={() => open(subject)}>
            {area ? 'Explore area' : 'Explore ' + items(subject.areas.length, 'area')} <Icon name="arrow" />
          </button>
        </section>
      )}
      {area && list.length > 0 && (
        <section>
          <h3>Dependencies</h3>
          {list.map((p) => (
            <button className="pm-open" key={p.to} disabled={!atlas.byID.has(p.to)} onClick={() => go(p.to)}>
              <Icon name="box" />
              <span className="ell">{labelOf(p.to)}</span>
              <span className="count">
                {p.calls ? items(p.calls, 'call') : p.declared ? 'Declared' : items(p.tests, 'test ref')}
              </span>
            </button>
          ))}
        </section>
      )}
      {(!area || !list.length) && (
        <section>
          <h3>{subject && !area ? 'Inside this group' : 'Most connected'}</h3>
          {[...(subject && !area ? subject.areas : atlas.areas)]
            .sort((a, b) => b.peers.length - a.peers.length)
            .slice(0, 8)
            .map((a) => (
              <button className="pm-open" key={a.id} title={a.id} onClick={() => go(a.id)}>
                <Icon name={a.declared ? 'box' : 'folder'} />
                <span className="ell">{labelOf(a.id)}</span>
                <span className="count">{items(a.peers.length, 'link')}</span>
              </button>
            ))}
        </section>
      )}
      {subject && <ProjectStats atlas={atlas} />}
      <Coverage atlas={atlas} />
    </>
  )
}

function EdgeSummary({
  atlas,
  edge,
  src,
  dst,
  close,
  go,
}: {
  atlas: Atlas
  edge: Edge
  src: Group
  dst: Group
  close: () => void
  go: (id: string, tab?: Tab, filter?: string) => void
}) {
  const [page, setPage] = useState(0)
  const links = useMemo(() => {
    const from = new Set(src.areas.map((a) => a.id)),
      to = new Set(dst.areas.map((a) => a.id))
    return src.areas.flatMap((a) =>
      a.links.filter(
        (l) =>
          from.has(l.from_area) &&
          to.has(l.to_area) &&
          (l.kind === 'test' ? edge.tests > 0 : edge.calls > 0 || (!!edge.restricted && l.restricted))
      )
    )
  }, [edge, src, dst])
  const offset = page * 12
  const peers = useMemo(() => {
    const from = new Set(src.areas.map((a) => a.id)),
      to = new Set(dst.areas.map((a) => a.id))
    return atlas.peers.filter((p) => p.declared && from.has(p.from) && to.has(p.to))
  }, [atlas, src, dst])
  return (
    <section>
      <div className="pm-bar">
        <h3>Relationship</h3>
        <button className="icon" aria-label="Close relationship" onClick={close}>
          <Icon name="cross" />
        </button>
      </div>
      <h2>
        {src.title} → {dst.title}
      </h2>
      {edge.declared && (
        <details>
          <summary>Declared · {peers.length}</summary>
          {peers.map((p) => (
            <p key={p.from + '→' + p.to}>
              {p.from} → {p.to}
            </p>
          ))}
        </details>
      )}
      {!!edge.restricted && (
        <p className="changed">{items(edge.restricted, 'reported restriction')} to check</p>
      )}
      {!links.length ? (
        <p>Declared dependency. No matching source path in this layer.</p>
      ) : (
        <>
          <p>{items(links.length, 'source path')} · verify the active build</p>
          <div className="pm-bar">
            <button className="action" disabled={!page} onClick={() => setPage(page - 1)}>
              Previous
            </button>
            <span className="small">
              {offset + 1}–{Math.min(offset + 12, links.length)}
            </span>
            <button
              className="action"
              disabled={offset + 12 >= links.length}
              onClick={() => setPage(page + 1)}
            >
              Next
            </button>
          </div>
          {links.slice(offset, offset + 12).map((l, i) => (
            <details key={i + offset} open={!i}>
              <summary>
                {l.from.split('#').pop()} → {l.to.split('#').pop()}
              </summary>
              <SourcePath link={l} />
              <button
                className="action"
                onClick={() => go(l.from_area, l.kind === 'test' ? 'Tests' : 'Paths', l.from)}
              >
                Open caller <Icon name="arrow" />
              </button>
            </details>
          ))}
        </>
      )}
    </section>
  )
}

function Explorer({
  atlas,
  selected,
  go,
  searchRef,
  expanded,
  close,
}: {
  atlas: Atlas
  selected?: string
  go: (id: string, tab?: Tab, filter?: string) => void
  searchRef: React.RefObject<HTMLInputElement | null>
  expanded: boolean
  close: () => void
}) {
  const [query, setQuery] = useState('')
  const [gaps, setGaps] = useState(false)
  const [page, setPage] = useState(0)
  const q = query.trim().toLowerCase()
  const visible = useMemo(
    () => atlas.areas.filter((a) => (!gaps || a.gap) && a.search.includes(q)),
    [atlas, q, gaps]
  )
  const size = 100,
    start = page * size
  const enter = (area: Area) => {
    const file = q && area.files.some((f) => f.path.toLowerCase().includes(q))
    const fact = q && area.facts.some((f) => txt(f.id).toLowerCase().includes(q))
    go(area.id, file ? 'Files' : fact ? 'Contracts' : 'Files', file || fact ? q : '')
  }
  useEffect(() => {
    if (!selected) return
    const index = visible.findIndex((a) => a.id === selected)
    if (index >= 0) setPage(Math.floor(index / size))
  }, [selected])
  return (
    <nav className="pm-nav" id="area-explorer" aria-label="Project areas" data-open={expanded}>
      <div className="pm-nav-head">
        <div className="pm-bar">
          <h3>Explorer</h3>
          <button className="icon" title="Hide areas" aria-label="Hide areas" onClick={close}>
            <Icon name="left" />
          </button>
        </div>
        <label className="pm-search">
          <Icon name="search" />
          <input
            ref={searchRef}
            type="search"
            value={query}
            placeholder="Find an area or file"
            aria-label="Search areas or files"
            onChange={(e) => {
              setQuery(e.target.value)
              setPage(0)
            }}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && visible[0]) enter(visible[0])
              if (e.key === 'Escape') setQuery('')
            }}
          />
          {!query && <kbd>{/Mac/.test(navigator.platform) ? '⌘ K' : 'Ctrl K'}</kbd>}
        </label>
        <div className="pm-tabs">
          {['All', 'Needs review'].map((name, i) => (
            <button
              key={i}
              aria-pressed={gaps === !!i}
              onClick={() => {
                setGaps(!!i)
                setPage(0)
              }}
            >
              {name}
              <span>{format(i ? atlas.gaps : atlas.areas.length)}</span>
            </button>
          ))}
        </div>
      </div>
      {visible.length > size && (
        <div className="pm-bar pagination">
          <button
            className="icon"
            aria-label="Previous areas"
            disabled={!page}
            onClick={() => setPage(page - 1)}
          >
            <Icon name="prev" />
          </button>
          <span className="small">
            {format(start + 1)}–{format(Math.min(start + size, visible.length))} of {format(visible.length)}
          </span>
          <button
            className="icon"
            aria-label="Next areas"
            disabled={start + size >= visible.length}
            onClick={() => setPage(page + 1)}
          >
            <Icon name="next" />
          </button>
        </div>
      )}
      <div className="pm-areas scroll" key={start}>
        {!visible.length && <p className="pm-note">No matching areas.</p>}
        {visible.slice(start, start + size).map((a) => (
          <button
            className="pm-area"
            key={a.id}
            title={a.id}
            aria-label={'Open ' + a.id}
            aria-pressed={a.id === selected}
            onClick={() => enter(a)}
          >
            <Icon name={a.declared ? 'box' : 'folder'} />
            <span className="name ell">{labelOf(a.id)}</span>
            {a.stale && <i className="review-dot" title="Review changed inputs" />}
            <span className="count">{format(a.files.length)}</span>
          </button>
        ))}
      </div>
    </nav>
  )
}

function Project({ atlas }: { atlas: Atlas }) {
  useEffect(() => attachPanes(document.getElementById('project')!), [])
  const [route, setRoute] = useState(() => fromHash(atlas))
  const [selected, setSelected] = useState<Group>()
  const [preview, setPreview] = useState<Group>()
  const [edge, setEdge] = useState<Edge>()
  const [sourceEdge, setSourceEdge] = useState<Edge>()
  const [symbolPage, setSymbolPage] = useState(0)
  const [drawer, setDrawer] = useState(false)
  const [hideNav, setHideNav] = useState(false)
  const [hideSide, setHideSide] = useState(false)
  const [light, setLight] = useState(false)
  const [layers, setLayers] = useState<Layers>({
    calls: true,
    tests: false,
    declared: true,
    restrictions: true,
  })
  const search = useRef<HTMLInputElement>(null),
    stage = useRef<HTMLElement>(null),
    side = useRef<HTMLElement>(null)
  const area = route.area ? atlas.byID.get(route.area) : undefined
  const { members, crumbs } = useMemo(() => {
    const crumbs: string[] = []
    let members = atlas.areas
    for (const key of route.trail) {
      const node = partition(members).find((n) => n.key === key)
      if (!node || node.areas.length >= members.length) break
      members = node.areas
      crumbs.push(node.title)
    }
    return { members, crumbs }
  }, [atlas, route.trail])
  const symbol =
    area && route.symbol && area.links.some((l) => l.from === route.symbol || l.to === route.symbol)
      ? route.symbol
      : undefined
  const paths = useMemo(
    () => (area && symbol ? trace(area, symbol, symbolPage, route.peer) : null),
    [area, symbol, symbolPage, route.peer]
  )
  // Keep the spatial reference fixed across layer toggles, including
  // while zoomed in. Extra links route between the existing card ports.
  const layoutGraph = useMemo(
    () =>
      paths?.graph ??
      (area
        ? neighborhood(atlas, area)
        : system(atlas, members, { calls: true, tests: false, declared: true, restrictions: true })),
    [atlas, area, members, paths]
  )
  const graph = useMemo(
    () => (area ? layoutGraph : system(atlas, members, layers, layoutGraph.nodes)),
    [atlas, area, members, layers, layoutGraph]
  )
  const change = useCallback((next: Page) => {
    const params = new URLSearchParams()
    for (const group of next.trail) params.append('group', group)
    if (next.area) params.set('area', next.area)
    if (next.tab !== 'Files') params.set('tab', next.tab)
    if (next.filter) params.set('find', next.filter)
    if (next.symbol) {
      params.set('symbol', next.symbol)
      if (next.peer) params.set('peer', next.peer)
    }
    const hash = '#' + params
    if (hash !== location.hash)
      try {
        history.pushState(null, '', hash)
      } catch {
        /* file viewer */
      }
    setRoute(next)
    setSymbolPage(0)
    setSourceEdge(undefined)
    setDrawer(false)
    setEdge(undefined)
    setSelected(undefined)
    setPreview(undefined)
  }, [])
  const go = (id: string, tab: Tab = 'Files', filter = '') => {
    if (atlas.byID.has(id)) change({ ...route, area: id, tab, filter, symbol: undefined, peer: undefined })
  }
  const pivot = (id: string, anchor: string, test = false, peer?: string) => {
    if (!atlas.byID.has(id)) return
    change({ ...route, area: id, symbol: anchor, peer, tab: test ? 'Tests' : 'Paths', filter: '' })
    stage.current?.scrollTo(0, 0)
  }
  const level = (i: number) => change({ trail: route.trail.slice(0, i), tab: 'Files', filter: '' })
  const open = (node: Group) => {
    if (node.source) {
      const { id, at } = node.source
      const owner = atlas.byID.get(id)
      if (!owner) return
      pivot(id, at, !owner.links.some((l) => l.kind === 'call' && (l.from === at || l.to === at)))
    } else if (node.areas.length === 1) go(node.areas[0].id)
    else if (node.areas.length > 1) {
      if (area) go(area.id, 'Paths')
      else change({ trail: [...route.trail, node.key], tab: 'Files', filter: '' })
    }
  }
  const pick = (node: Group) => {
    if (area) {
      open(node)
      return
    }
    setSelected(node)
    setEdge(undefined)
    setHideSide(false)
    if (side.current) side.current.scrollTop = 0
  }
  const inspect = (e: Edge) => {
    if (paths) {
      const tab = e.calls ? 'Paths' : 'Tests'
      if (tab !== route.tab) change({ ...route, tab })
      setSourceEdge(e)
      return
    }
    if (area) {
      const dest = graph.nodes.find((n) => n.key === (e.src === graph.center ? e.dst : e.src))
      go(area.id, 'Paths', dest?.areas.length === 1 ? dest.areas[0].id : '')
      return
    }
    setHideSide(false)
    setEdge(e)
    setPreview(undefined)
    if (side.current) side.current.scrollTop = 0
  }
  const toggleNav = () => {
    if (matchMedia('(max-width:1030px)').matches) setDrawer(!drawer)
    else setHideNav(!hideNav)
  }
  const closeNav = () => {
    if (matchMedia('(max-width:1030px)').matches) setDrawer(false)
    else setHideNav(true)
  }
  useEffect(() => {
    if (stage.current) stage.current.scrollTop = 0
    if (side.current) side.current.scrollTop = 0
    document.querySelector('.pm-main')?.scrollTo(0, 0)
  }, [route.area, route.trail])
  useEffect(() => {
    function hash() {
      setSelected(undefined)
      setPreview(undefined)
      setEdge(undefined)
      setDrawer(false)
      setSourceEdge(undefined)
      setSymbolPage(0)
      setRoute(fromHash(atlas))
    }
    function key(e: KeyboardEvent) {
      if (
        ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') ||
        (e.key === '/' && !(e.target instanceof HTMLInputElement))
      ) {
        e.preventDefault()
        setHideNav(false)
        setDrawer(true)
        requestAnimationFrame(() => {
          search.current?.focus()
          search.current?.select()
        })
      }
      if (e.key === 'Escape') {
        setDrawer(false)
        setPreview(undefined)
        setSelected(undefined)
        setEdge(undefined)
      }
    }
    window.addEventListener('hashchange', hash)
    window.addEventListener('keydown', key)
    return () => {
      window.removeEventListener('hashchange', hash)
      window.removeEventListener('keydown', key)
    }
  }, [atlas])
  const sideTitle = area
    ? 'Area details'
    : edge
      ? 'Connection'
      : selected || preview
        ? 'Selection'
        : 'Summary'
  const navigateTab = (tab: Tab) => {
    if (symbol && (tab === 'Tests' || tab === 'Paths')) change({ ...route, tab, filter: '' })
    else if (area) go(area.id, tab)
  }
  const first = area?.links.find((l) => l.from_area === area.id && l.kind === 'call') ?? area?.links[0]
  const active = preview ?? selected
  const coverage = () => {
    setHideSide(false)
    requestAnimationFrame(() => document.getElementById('map-coverage')?.scrollIntoView({ block: 'start' }))
  }
  return (
    <>
      <header className="pm-head">
        <button
          className="area-toggle"
          aria-label="Choose an area"
          title="Choose an area"
          aria-controls="area-explorer"
          onClick={toggleNav}
        >
          <Icon name="left" />
          <span>Areas</span>
        </button>
        <svg className="brand" viewBox={wordmark.viewBox} role="img" aria-label="Weave">
          {wordmark.paths.map((path, i) => (
            <path key={i} {...path} />
          ))}
        </svg>
        <span className="pm-wide muted">/</span>
        <h1>Project map</h1>
        <code className="pm-wide muted" title={atlas.snapshot}>
          {atlas.snapshot.slice(0, 9)}
        </code>
        <span className="spacer" />
        <button
          className="icon"
          title="Toggle inspector"
          aria-label="Toggle inspector"
          onClick={() => setHideSide(!hideSide)}
        >
          <Icon name="right" />
        </button>
        <button
          className="icon"
          title="Toggle theme"
          aria-label="Toggle theme"
          onClick={() => setLight(document.documentElement.classList.toggle('light'))}
        >
          <Icon name={light ? 'moon' : 'sun'} />
        </button>
      </header>
      <main className={'pm-main' + (hideNav ? ' no-nav' : '') + (hideSide ? ' no-side' : '')}>
        {drawer && (
          <button className="pm-scrim" aria-label="Dismiss areas" onClick={() => setDrawer(false)} />
        )}
        <Explorer
          atlas={atlas}
          selected={area?.id ?? (selected?.areas.length === 1 ? selected.areas[0].id : undefined)}
          go={go}
          searchRef={search}
          expanded={drawer}
          close={closeNav}
        />
        <div
          className="pane-grip"
          role="separator"
          data-side="left"
          tabIndex={0}
          aria-orientation="vertical"
          aria-label="Resize explorer"
        />
        <section
          className={'pm-stage' + (area ? ' area-stage scroll' : '')}
          ref={stage}
          aria-label="Selected area"
        >
          <div className="pm-topline">
            <nav className="breadcrumbs" aria-label="Map levels">
              <button aria-current={!crumbs.length && !area ? 'page' : undefined} onClick={() => level(0)}>
                <Icon name="tree" />
                System map
              </button>
              {crumbs.map((c, i) => (
                <span key={i}>
                  <Icon name="next" size={11} />
                  <button
                    aria-current={i + 1 === crumbs.length && !area ? 'page' : undefined}
                    onClick={() => level(i + 1)}
                  >
                    {c}
                  </button>
                </span>
              ))}
              {area && (
                <span>
                  <Icon name="next" size={11} />
                  <b>{labelOf(area.id)}</b>
                </span>
              )}
            </nav>
            <span className="small mono">
              {area ? items(area.files.length, 'file') : items(graph.count, 'area')}
            </span>
          </div>
          {!members.length ? (
            <p className="pm-note">
              {atlas.data.gaps
                ? 'No further review targets in this selection.'
                : 'No areas in this selection.'}
            </p>
          ) : area ? (
            <div key={area.id} className="area-wrap">
              <div className="area-head">
                <div>
                  <h2>{labelOf(area.id)}</h2>
                  <p>{area.purpose || 'Grouped by file location. Responsibility has not been supplied.'}</p>
                </div>
                <span className="small">{area.declared ? 'Reported area' : 'Path group'}</span>
              </div>
              {first && (
                <div className="source-switch">
                  <button aria-pressed={!symbol} onClick={() => go(area.id)}>
                    Areas
                  </button>
                  <button
                    aria-pressed={!!symbol}
                    onClick={() =>
                      pivot(
                        area.id,
                        first.from_area === area.id ? first.from : first.to,
                        first.kind === 'test'
                      )
                    }
                  >
                    Call graph
                  </button>
                  {paths && (
                    <>
                      <code className="ell" title={symbol}>
                        {symbol}
                      </code>
                      {paths.pages > 1 && (
                        <div className="pm-bar">
                          <button
                            className="icon"
                            aria-label="Previous neighbors"
                            disabled={!paths.current}
                            onClick={() => {
                              setSymbolPage(paths.current - 1)
                              setSourceEdge(undefined)
                            }}
                          >
                            <Icon name="prev" />
                          </button>
                          <span className="small">
                            {paths.current + 1}/{paths.pages}
                          </span>
                          <button
                            className="icon"
                            aria-label="Next neighbors"
                            disabled={paths.current + 1 >= paths.pages}
                            onClick={() => {
                              setSymbolPage(paths.current + 1)
                              setSourceEdge(undefined)
                            }}
                          >
                            <Icon name="next" />
                          </button>
                        </div>
                      )}
                    </>
                  )}
                </div>
              )}
              <SystemGraph graph={graph} pick={pick} open={open} inspect={inspect} />
              {paths && (
                <div className="pm-bar trace-caption">
                  <span>
                    {route.peer && !paths.focused
                      ? 'The selected connection is absent in this report.'
                      : sourceEdge || paths.focused
                        ? 'Showing one connection'
                        : items(paths.sites.length, 'site') + ' at this anchor'}
                  </span>
                  <button
                    className="action"
                    onClick={() =>
                      route.peer
                        ? change({ ...route, peer: undefined })
                        : sourceEdge
                          ? setSourceEdge(undefined)
                          : go(area.id, route.tab)
                    }
                  >
                    {sourceEdge || route.peer ? 'All neighbors' : 'All area paths'}{' '}
                    <Icon name="cross" size={12} />
                  </button>
                </div>
              )}
              <AreaRecords
                key={[route.tab, route.filter, symbol, route.peer, sourceEdge?.id].join('/')}
                area={area}
                atlas={atlas}
                go={go}
                tab={route.tab}
                select={navigateTab}
                initialFilter={route.filter}
                symbol={symbol}
                edge={sourceEdge ?? paths?.focused}
                trace={(l) =>
                  atlas.byID.has(l.from_area)
                    ? pivot(l.from_area, l.from, l.kind === 'test', l.to)
                    : pivot(l.to_area, l.to, l.kind === 'test', l.from)
                }
              />
            </div>
          ) : (
            <>
              <div className="pm-layer-strip" role="group" aria-label="Map layers">
                <span className="small">Layers</span>
                {(Object.keys(layerNames) as (keyof Layers)[]).map((k) => (
                  <button
                    key={k}
                    aria-pressed={layers[k]}
                    onClick={() => {
                      setLayers({ ...layers, [k]: !layers[k] })
                      setEdge(undefined)
                    }}
                  >
                    {layerNames[k]}
                  </button>
                ))}
              </div>
              <SystemGraph
                key={route.trail.join('/')}
                graph={graph}
                layoutGraph={layoutGraph}
                selected={selected}
                pick={pick}
                open={open}
                inspect={inspect}
                onPreview={setPreview}
              />
              {selected && (
                <button className="mobile-open" onClick={() => open(selected)}>
                  Explore {selected.title}
                  <Icon name="arrow" />
                </button>
              )}
            </>
          )}
        </section>
        <div
          className="pane-grip"
          role="separator"
          data-side="right"
          tabIndex={0}
          aria-orientation="vertical"
          aria-label="Resize inspector"
        />
        <aside ref={side} className="pm-side scroll" aria-label="Area details">
          <div className="pm-side-head">
            <h3>{sideTitle}</h3>
            <button className="icon" title="Hide inspector" onClick={() => setHideSide(true)}>
              <Icon name="cross" />
            </button>
          </div>
          {area ? (
            <AreaInspector area={area} atlas={atlas} go={go} select={navigateTab} />
          ) : edge ? (
            <EdgeSummary
              atlas={atlas}
              edge={edge}
              key={edge.id}
              src={graph.nodes.find((g) => g.key === edge.src)!}
              dst={graph.nodes.find((g) => g.key === edge.dst)!}
              close={() => setEdge(undefined)}
              go={go}
            />
          ) : (
            <Summary atlas={atlas} subject={active} open={open} go={go} />
          )}
        </aside>
      </main>
      <footer className="pm-foot">
        <button className={atlas.partial ? 'guard' : 'accent'} onClick={coverage}>
          <Icon name={atlas.partial ? 'guard' : 'ok'} size={13} />
          {atlas.partial ? 'Partial' : 'Coverage'}
        </button>
        <span>{items(atlas.coverage.files, 'file')}</span>
        <span>{items(atlas.calls + atlas.tests, 'path')}</span>
        <span className="pm-wide">
          {atlas.skipped ? items(atlas.skipped, 'skipped call') : 'Call paths are syntax candidates'}
        </span>
        <span className="spacer" />
        <span className="pm-wide">{cap(atlas.mode)}</span>
        <span>
          <Icon name="lock" size={12} />
          Read only
        </span>
      </footer>
    </>
  )
}

const input = load()
document.title = 'Weave · Project map'
document.body.className = 'pm'
const root = document.createElement('div')
root.id = 'project'
document.body.replaceChildren(root)
createRoot(root).render(
  input.project ? (
    <Project atlas={indexMap(input.project)} />
  ) : (
    <p role="alert">The embedded map could not be read.</p>
  )
)
