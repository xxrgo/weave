import { useMemo, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { flushSync } from 'react-dom'
import { Camera, type View } from './camera'
import { entryPath, glyph, loc, type Finding } from './data'
import { h, byKey } from './dom'
import { graphLayout, type Card, type Layout, type Relation, type Selection } from './layout'
import { route } from './paths'
import { Wire } from './scene'

export type SavedView = { compact: boolean; view: View }
export interface Focus extends Selection {
  e: number
  edge: Relation | null
  trace: boolean
}
type Actions = {
  onNode: (card: Card) => void
  onEdge: (link: Relation) => void
}
export function isActive(n: Card, s: Focus) {
  return s.goal >= 0
    ? n.goal === s.goal && !!n.check === (s.extra === 'check')
    : n.key === (s.extra || 'ev-' + s.e)
}

function relationships(layout: Layout, selected: Card | undefined, edge: Relation | null, trace: boolean) {
  const nodes = new Set<Card>()
  const links = new Set<Relation>()
  if (selected) nodes.add(selected)
  if (edge) links.add(edge)
  else if (selected) {
    for (const link of layout.links) if (link.a === selected || link.b === selected) links.add(link)
    if (trace) {
      // Direction never reverses at a shared callee. Siblings are separate callers.
      for (const start of ['a', 'b'] as const) {
        const seen = new Set([selected])
        for (const n of seen)
          for (const link of layout.links)
            if (link.directed && link[start] === n) {
              seen.add(link[start === 'a' ? 'b' : 'a'])
              links.add(link)
            }
      }
    }
  }
  for (const link of links) {
    nodes.add(link.a)
    nodes.add(link.b)
  }
  return { nodes, links }
}

type DiagramProps = Actions & {
  finding: Finding
  layout: Layout
  focus: Focus
  compact: boolean
  camera: Camera
}
function Diagram({ finding, layout, focus, compact, camera, onNode, onEdge }: DiagramProps) {
  const [hover, setHover] = useState<Card>()
  const [wire, setWire] = useState<Relation>()
  const over = hover && layout.boxes.includes(hover) ? hover : undefined
  const picked = layout.boxes.find((n) => isActive(n, focus))
  const active = over ?? picked
  const edge = wire && layout.links.includes(wire) ? wire : over ? null : focus.edge
  const highlight = !!edge || (!!active && (focus.trace || !!over))
  const near = relationships(layout, active, edge, focus.trace)
  const lines = useMemo(
    () =>
      layout.links.map((link) => ({
        link,
        ...route(link, layout),
        label: [link.a.name, link.word, link.b.name].join(' '),
      })),
    [layout]
  )
  return (
    <>
      <svg className="wires" aria-hidden="true" width={layout.width} height={layout.height}>
        {lines.map(({ link, d, arrow, label, marker }, i) => (
          <Wire
            key={i}
            d={d}
            arrow={arrow}
            label={label}
            arrowhead={marker && link.directed}
            dashed={link.subtle}
            dotted={link.text}
            hot={near.links.has(link)}
            dim={highlight && !near.links.has(link)}
            onClick={() => onEdge(link)}
            onHover={(on) => setWire(on ? link : undefined)}
          />
        ))}
      </svg>
      {lines.map(({ link, x, y, label }, i) => {
        const hot = near.links.has(link)
        const css = [
          'edge',
          link.change ? 'changed' : '',
          link.spine ? 'dot-link' : '',
          compact && link.a.y === link.b.y ? 'tight' : '',
          hot ? 'hot' : '',
          highlight && !hot ? 'dim' : '',
        ].join(' ')
        return (
          <button
            type="button"
            key={i}
            className={css}
            style={{ left: x, top: y }}
            aria-label={label}
            title={link.info}
            data-key={'edge-' + i}
            onClick={() => onEdge(link)}
            onFocus={(e) => {
              if (e.target.matches(':focus-visible')) setWire(link)
            }}
            onBlur={() => setWire(undefined)}
            onPointerEnter={() => setWire(link)}
            onPointerLeave={() => setWire(undefined)}
          >
            {!link.spine && link.word}
          </button>
        )
      })}
      {layout.groups.map((g) => (
        <div className="cluster" key={g.label} style={{ top: g.y, width: layout.width }}>
          <span>{g.label}</span>
        </div>
      ))}
      {layout.boxes.map((n) => {
        const ev = n.ev == null ? undefined : finding.evidence[n.ev]
        const label = [n.label, n.name, ev ? loc(ev) : n.desc, n.ref, n.tag].filter(Boolean).join(' · ')
        const css = [
          'node',
          n.multi ? 'multiline' : '',
          n.short ? 'short-row' : '',
          highlight && !near.nodes.has(n) ? 'dim' : '',
          active === n ? 'hot' : '',
          near.nodes.has(n) ? 'connected' : '',
        ].join(' ')
        return (
          <button
            key={n.key}
            type="button"
            className={css}
            data-key={'dg-' + n.key}
            aria-pressed={picked === n}
            title={label}
            aria-label={label}
            data-part={n.part}
            data-role={ev?.symbol ? ev.role : undefined}
            data-color={n.tone}
            data-text={n.text || undefined}
            data-revision={n.ref || undefined}
            data-change={n.change || undefined}
            onPointerEnter={(e) => {
              if (e.pointerType !== 'touch' && !e.buttons) setHover(n)
            }}
            onPointerLeave={() => setHover(undefined)}
            onFocus={(e) => {
              if (e.target.matches(':focus-visible')) {
                camera.reveal(n)
                setHover(n)
              }
            }}
            onBlur={() => setHover(undefined)}
            onClick={() => onNode(n)}
            style={{ top: n.y, left: n.x, width: n.w, height: n.h }}
          >
            <span className="line type">
              <span
                aria-hidden="true"
                className="node-mark"
                data-glyph={ev ? glyph(ev) : n.check ? 'test' : n.goal != null ? 'aim' : 'box'}
              />
              <span className="ell" data-state={n.tag}>
                {n.label}
              </span>
              {(n.ref || n.tag) && <span className="ref ell">{n.ref || n.tag}</span>}
            </span>
            <span className={'lines ' + (n.mono ? 'symbol' : 'phrase')}>
              {n.short
                ? n.name.split(/(?<=[_.\/-])/).map((part, i) => (
                    <span key={i}>
                      {i > 0 && <wbr />}
                      {part}
                    </span>
                  ))
                : n.name}
            </span>
            {n.desc && <span className="sub">{n.desc}</span>}
          </button>
        )
      })}
    </>
  )
}

export function mountDiagram(
  graph: HTMLElement,
  legend: HTMLElement,
  f: Finding,
  focus: Focus,
  actions: Actions,
  saved: SavedView | null
) {
  const plane = h('div', { class: 'plane' })
  graph.replaceChildren(plane)
  const root = createRoot(plane)
  const camera = new Camera(graph, plane, ({ view }) => {
    const label = byKey('zoom-reset')
    if (label) label.textContent = Math.round(view.k * 100) + '%'
  })
  let compact = false
  let layout: Layout
  let occurrence = ''
  const entry = entryPath(f)
  const draw = () => {
    if (!layout) return
    for (const { i } of entry)
      byKey('dg-ev-' + i)?.setAttribute(
        'aria-pressed',
        String(i === focus.e && focus.goal < 0 && !focus.extra)
      )
    flushSync(() =>
      root.render(
        <Diagram
          finding={f}
          layout={layout}
          focus={{ ...focus }}
          compact={compact}
          camera={camera}
          {...actions}
        />
      )
    )
  }
  const redraw = (force = false) => {
    const width = graph.clientWidth,
      height = graph.clientHeight
    if (!width || !height) return
    const small = width < 490 || (width < 600 && height < 500)
    const changed = !layout || small !== compact
    if (changed || force) {
      const index = layout && focus.edge ? layout.links.indexOf(focus.edge) : -1
      compact = small
      layout = graphLayout(f, compact, focus)
      if (index >= 0) focus.edge = layout.links[index] ?? null
      plane.classList.toggle('compact', compact)
      Object.assign(plane.style, { width: layout.width + 'px', height: layout.height + 'px' })
      const key = (style: string, name: string) =>
        h('span', { class: 'line' }, h('i', { class: style }), name)
      const items = []
      if (layout.links.some((l) => !l.text && !l.subtle))
        items.push(
          key(
            '',
            f.knowledge || f.shared
              ? 'Reported relationship'
              : f.kind === 'reuse'
                ? 'Local guard'
                : 'Source evidence'
          )
        )
      if (layout.links.some((l) => l.subtle))
        items.push(
          key(
            'subtle',
            f.kind === 'branch'
              ? 'Other revision'
              : f.shared
                ? 'Matching report'
                : f.kind === 'diagnostic'
                  ? 'Possible link'
                  : 'Name match'
          )
        )
      if (layout.links.some((l) => l.text)) items.push(key('text', 'Text only'))
      legend.replaceChildren(...items)
      legend.hidden = !items.length
      draw()
    }
    camera.resize(
      layout,
      { width, height: graph.clientHeight },
      changed,
      saved?.compact === compact ? saved.view : undefined,
      compact ? 20 : 48
    )
    saved = null
  }
  const observer = new ResizeObserver(() => redraw())
  observer.observe(graph)
  redraw()
  return {
    camera,
    get layout() {
      return layout
    },
    update() {
      const check = focus.extra === 'check' ? focus.goal + '/' + focus.check : ''
      if (check !== occurrence && f.shared?.goals.some((g) => g.checks.length > 1)) redraw(true)
      else draw()
      occurrence = check
    },
    reveal() {
      const selected = layout?.boxes.find((n) => isActive(n, focus))
      if (selected) camera.reveal(selected)
    },
    dispose(): SavedView {
      observer.disconnect()
      camera.destroy()
      root.unmount()
      return { compact, view: camera.state }
    },
  }
}
