import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { Camera, type Box, type View } from './camera'
import { detour, elbow, pack, layoutAtlas, type AtlasGeometry } from './elk'
import { format, items } from './atlas'
import { type Group, type Edge, type Projection } from './projection'
import { rounded } from './paths'
import { Icon, Wire } from './scene'

interface Props {
  graph: Projection
  layoutGraph?: Projection
  selected?: Group
  pick: (node: Group) => void
  open: (node: Group) => void
  inspect: (edge: Edge) => void
  onPreview?: (node?: Group) => void
}

function text(edge: Edge) {
  return [
    edge.calls ? items(edge.calls, 'call') : '',
    edge.tests ? items(edge.tests, 'test reference') : '',
    edge.declared ? 'Declared' : '',
    edge.restricted ? items(edge.restricted, 'restriction to check') : '',
  ]
    .filter(Boolean)
    .join(' · ')
}

// Display the shortest distinguishing suffix. Keep the complete path in
// the title, the inspector, search index and accessible name.
function cardTitle(node: Group, nodes: Group[], overview: boolean) {
  if (node.kind !== 'Path') return node.title
  const path = node.title.replace(/\/$/, '')
  const parts = path.split('/')
  let start = Math.max(0, parts.length - (overview ? 1 : 2))
  while (
    start > 0 &&
    nodes.some((n) => n !== node && n.title.replace(/\/$/, '').endsWith('/' + parts.slice(start).join('/')))
  )
    start--
  return parts.slice(start).join('/') + (node.title.endsWith('/') ? '/' : '')
}

function geometry(graph: Projection) {
  const { nodes, edges, center } = graph
  const sizes = nodes.map((node) => {
    const heading = cardTitle(node, nodes, !center)
    const width = 56 + heading.length * 7.3
    // Keep the directory and file count on the first line, the distinct name below.
    const directory = node.kind === 'Path' ? node.title.length - heading.length : 0
    const floor = node.areas.length > 1 ? 150 : node.files > 999 || directory > 4 ? 140 : 108
    const w = node.source
      ? Math.min(262, Math.max(155, width))
      : center
        ? node.key === center
          ? 185
          : 164
        : Math.min(220, Math.max(floor, width - 30))
    return { key: node.key, w, h: node.source ? 69 : node.areas.length > 1 ? 64 : 53 }
  })
  // This first frame is also the offline fallback if browser policy disables
  // workers. All cards and the same drill-down commands remain accessible.
  const cols = Math.max(1, Math.ceil(Math.sqrt(sizes.length * 0.65)))
  const w = Math.max(150, ...sizes.map((n) => n.w)) + 46
  const grid: AtlasGeometry = {
    width: w * cols,
    height: Math.ceil(sizes.length / cols) * 112,
    edges: [],
    nodes: sizes.map(({ key, w: width, h }, i) => ({
      key,
      box: {
        x: w * (i % cols) + (w - width) / 2,
        y: Math.floor(i / cols) * 112 + 20,
        w: width,
        h,
      },
    })),
  }
  return {
    grid,
    layout: () =>
      layoutAtlas(
        sizes,
        edges.filter((e) => e.route),
        !!center
      ),
  }
}

function useDrawing(graph: Projection) {
  const input = useMemo(() => geometry(graph), [graph])
  const [result, setResult] = useState<{ input: typeof input; layout: AtlasGeometry; failed: boolean }>()
  useEffect(() => {
    let live = true
    // A worker that fails to start may never settle its layout promise.
    // Keep the map usable even in file viewers with a restrictive policy.
    const fallback = () => {
      if (live) setResult({ input, layout: input.grid, failed: true })
    }
    const timeout = window.setTimeout(fallback, 4000)
    input
      .layout()
      .then((layout) => {
        if (live) setResult({ input, layout, failed: false })
      }, fallback)
      .finally(() => clearTimeout(timeout))
    return () => {
      live = false
      clearTimeout(timeout)
    }
  }, [input])
  const active = result?.input === input ? result : undefined
  return { drawing: active?.layout ?? input.grid, loading: !active, failed: active?.failed }
}

function Sketch({
  nodes,
  frame,
  active,
  go,
}: {
  nodes: AtlasGeometry
  frame: Box
  active?: string
  go: (x: number, y: number) => void
}) {
  const { width, height } = nodes
  return (
    <svg
      className="sketch"
      viewBox={'0 0 ' + width + ' ' + height}
      aria-hidden="true"
      onPointerDown={(e) => {
        const m = e.currentTarget.getScreenCTM()
        if (!m) return
        const p = new DOMPoint(e.clientX, e.clientY).matrixTransform(m.inverse())
        go(Math.min(width, Math.max(0, p.x)), Math.min(height, Math.max(0, p.y)))
      }}
    >
      {nodes.nodes.map(({ key, box }) => (
        <rect
          key={key}
          x={box.x}
          y={box.y}
          width={box.w}
          height={box.h}
          className={key === active ? 'picked' : ''}
        />
      ))}
      <rect
        x={frame.x}
        y={frame.y}
        width={frame.w}
        height={frame.h}
        className="lens"
        vectorEffect="non-scaling-stroke"
      />
    </svg>
  )
}

function endpoints(nodes: Group[], key: string) {
  return nodes.find((n) => n.key === key)
}

export function SystemGraph({ graph, layoutGraph = graph, selected, pick, open, inspect, onPreview }: Props) {
  const vp = useRef<HTMLDivElement>(null)
  const plane = useRef<HTMLDivElement>(null)
  const camera = useRef<Camera | null>(null)
  const [position, setPosition] = useState<{ view: View; screen: { width: number; height: number } }>()
  const [hover, setHover] = useState<Group>()
  const [hoverEdge, setOverLink] = useState<Edge>()
  const overLink = graph.edges.find((e) => e.id === hoverEdge?.id)
  const { drawing: raw, loading, failed } = useDrawing(layoutGraph)
  const [aspect, setAspect] = useState(1)
  const drawing = useMemo(
    () =>
      loading || layoutGraph.center
        ? raw
        : pack(
            raw,
            layoutGraph.edges.filter((e) => e.route),
            aspect
          ),
    [layoutGraph, loading, raw, aspect]
  )
  const centered = !!graph.center
  const cards = useMemo(() => new Map(drawing.nodes.map((n) => [n.key, n.box])), [drawing])
  const lines = useMemo(() => {
    const obstacles = [...cards.values()]
    const paths = new Map(drawing.edges.map((e) => [e.id, e.points]))
    return graph.edges.map((edge) => {
      const a = cards.get(edge.src)!,
        b = cards.get(edge.dst)!
      const points = paths.get(edge.id) ?? elbow(a, b)
      const curve = paths.has(edge.id) ? undefined : detour(points, a, b, obstacles)
      return { edge, line: curve ?? rounded(points.map((p) => [p.x, p.y])) }
    })
  }, [graph, drawing, cards])

  useLayoutEffect(() => {
    if (!vp.current || !plane.current) return
    const viewport = vp.current
    const controller = new Camera(viewport, plane.current, setPosition)
    camera.current = controller
    let first = true
    const size = () => {
      const width = viewport.clientWidth,
        height = viewport.clientHeight
      if (width && height) {
        setAspect(Math.round((width / height) * 5) / 5 || 0.2)
        controller.resize(drawing, { width, height }, first, undefined, 24)
        if (first && !loading) {
          const floor = width <= 520 ? 0.94 : centered ? 0.76 : 0.7
          if (controller.state.k < floor) {
            const byDegree = new Map(layoutGraph.nodes.map((n) => [n.key, 0]))
            for (const edge of layoutGraph.edges) {
              byDegree.set(edge.src, byDegree.get(edge.src)! + 1)
              byDegree.set(edge.dst, byDegree.get(edge.dst)! + 1)
            }
            const main = [...drawing.nodes].sort(
              (a, b) => byDegree.get(b.key)! - byDegree.get(a.key)! || a.box.y - b.box.y
            )[0]
            const primary =
              drawing.nodes.find((n) => n.key === layoutGraph.center) ?? (width <= 520 ? main : undefined)
            const top = [...drawing.nodes].sort((a, b) => a.box.y - b.box.y)
            const row = top.filter((n) => n.box.y <= top[0].box.y + 12)
            const left = Math.min(...row.map((n) => n.box.x))
            const right = Math.max(...row.map((n) => n.box.x + n.box.w))
            const idealX = primary ? primary.box.x + primary.box.w / 2 : (left + right) / 2
            const half = width / (floor * 2)
            const x =
              half * 2 >= drawing.width
                ? drawing.width / 2
                : Math.min(drawing.width - half, Math.max(half, idealX))
            const y =
              height / floor > drawing.height
                ? drawing.height / 2
                : Math.min(
                    drawing.height - height / floor / 2,
                    Math.max(height / floor / 2, primary ? primary.box.y + primary.box.h / 2 : 0)
                  )
            controller.zoom(floor / controller.state.k, undefined, false)
            controller.center({ x, y }, false)
          }
        }
        first = false
      }
    }
    size()
    const observer = new ResizeObserver(size)
    observer.observe(viewport)
    return () => {
      observer.disconnect()
      controller.destroy()
      camera.current = null
    }
  }, [drawing, centered, loading, layoutGraph])
  useLayoutEffect(() => {
    const box = selected && cards.get(selected.key)
    if (box) camera.current?.reveal(box)
  }, [selected, cards])
  useEffect(() => {
    if (!hover || !onPreview) return
    const delay = window.setTimeout(() => onPreview(hover), 140)
    return () => {
      clearTimeout(delay)
      onPreview()
    }
  }, [hover, onPreview])
  const active = graph.nodes.find((n) => n.key === (hover ?? selected)?.key)
  const hot = (e: Edge) => (overLink ? e === overLink : e.src === active?.key || e.dst === active?.key)
  const neighbors = new Set([active?.key])
  for (const e of graph.edges)
    if (hot(e)) {
      neighbors.add(e.src)
      neighbors.add(e.dst)
    }
  const lens = position && {
    x: -position.view.x / position.view.k,
    y: -position.view.y / position.view.k,
    w: position.screen.width / position.view.k,
    h: position.screen.height / position.view.k,
  }
  const classes = 'map-canvas' + (centered ? ' local-graph' : '')
  const tinyFit =
    !centered && position && position.screen.width <= 520 && position.view.auto && position.view.k < 0.7
  function readCard(b: Box) {
    if (!position || !tinyFit) return
    const aim = (at: number, size: number, world: number) =>
      world <= size ? world / 2 : Math.min(world - size / 2, Math.max(size / 2, at))
    camera.current?.center(
      {
        x: aim(b.x + b.w / 2, position.screen.width, drawing.width),
        y: aim(b.y + b.h / 2, position.screen.height, drawing.height),
      },
      true,
      1
    )
  }
  // Grow a one-hop diagram with its busiest rank. Leave room for path
  // details below it and keep explicit Fit available on small screens.
  const height = centered ? 'clamp(230px,' + Math.ceil(drawing.height * 0.94 + 98) + 'px,56vh)' : undefined
  return (
    <div className={classes} style={{ height }}>
      <div className="map-zoom" role="group" aria-label="Map zoom">
        <button aria-label="Zoom out" title="Zoom out" onClick={() => camera.current?.zoom(1 / 1.2)}>
          <Icon name="minus" />
        </button>
        <button
          className="map-scale"
          aria-label="Reset to 100%"
          title="Reset to 100%"
          onClick={() => camera.current?.reset()}
        >
          {Math.round(100 * (position?.view.k ?? 1))}%
        </button>
        <button aria-label="Zoom in" title="Zoom in" onClick={() => camera.current?.zoom(1.2)}>
          <Icon name="plus" />
        </button>
        <button className="map-fit" title="Fit graph" onClick={() => camera.current?.fit()}>
          Fit
        </button>
      </div>
      <div
        className="diagram"
        tabIndex={0}
        ref={vp}
        role="group"
        aria-label={centered ? 'Area dependencies' : 'System graph'}
        aria-busy={loading}
        onKeyDown={(e) => {
          if (e.key === '0') camera.current?.fit()
          if (e.key === '+' || e.key === '=') camera.current?.zoom(1.2)
          if (e.key === '-') camera.current?.zoom(1 / 1.2)
        }}
        onPointerLeave={() => {
          setHover(undefined)
          setOverLink(undefined)
        }}
      >
        <div
          className={'plane map-plane' + (loading ? ' arranging' : '')}
          ref={plane}
          style={{ width: drawing.width, height: drawing.height }}
        >
          <svg className="wires" width={drawing.width} height={drawing.height} aria-hidden="true">
            {lines.map(({ edge, line }) => {
              const lit = hot(edge)
              if (!edge.route && !lit) return null
              return (
                <Wire
                  key={edge.id}
                  {...line}
                  arrowhead
                  hot={lit}
                  dim={!!(overLink || active) && !lit}
                  dashed={!edge.calls && edge.declared}
                  dotted={!edge.calls && !edge.declared && !!edge.tests}
                  restricted={!!edge.restricted}
                  label={text(edge)}
                  onHover={(on) => setOverLink(on ? edge : undefined)}
                  onClick={() => inspect(edge)}
                />
              )
            })}
          </svg>
          {graph.nodes.map((node) => {
            const b = cards.get(node.key)!
            const current = graph.center === node.key
            const peer = centered && !current
            const link = peer ? graph.edges.find((e) => e.src === node.key || e.dst === node.key) : undefined
            const only = link?.declared && !link.calls
            const group = node.areas.length > 1
            const type = peer
              ? link?.dst === node.key
                ? node.source
                  ? 'Callee'
                  : 'Dependency'
                : link?.tests && !link.calls
                  ? 'Test reference'
                  : 'Caller'
              : current
                ? node.source
                  ? 'Selected symbol'
                  : 'Selected area'
                : node.kind
            const label = type + ' ' + node.title
            const related = neighbors.has(node.key)
            const dim = (active || overLink) && !related
            const picked = current || selected?.key === node.key
            const accent = link?.restricted
              ? 'change'
              : link?.tests && !link.calls
                ? 'test'
                : node.source
                  ? current
                    ? 'type'
                    : 'call'
                  : node.kind === 'Area'
                    ? 'call'
                    : group
                      ? 'test'
                      : node.kind === 'Outside view'
                        ? 'neutral'
                        : 'type'
            const heading = cardTitle(node, graph.nodes, !centered)
            const prefix =
              !centered && type === 'Path' && node.title.endsWith(heading)
                ? node.title.slice(0, -heading.length)
                : ''
            const classes = [
              'map-node',
              peer ? 'pm-peer' : '',
              only ? 'declared' : '',
              dim ? 'dim' : '',
              related ? 'connected' : '',
              current ? 'root-area' : '',
            ].join(' ')
            return (
              <button
                key={node.key}
                className={classes}
                data-graph-key={node.key}
                title={(node.source?.at ?? label) + (link ? ' · ' + text(link) : '')}
                aria-label={label}
                aria-pressed={picked}
                disabled={!node.areas.length && !node.source}
                data-color={accent}
                style={{ left: b.x, top: b.y, width: b.w, height: b.h }}
                onPointerEnter={(e) => {
                  if (e.pointerType !== 'touch' && !e.buttons) setHover(node)
                }}
                onPointerLeave={() => setHover(undefined)}
                onFocus={(e) => {
                  if (e.target.matches(':focus-visible')) {
                    camera.current?.reveal(b)
                    setHover(node)
                  }
                }}
                onBlur={() => setHover(undefined)}
                onClick={() => {
                  setHover(undefined)
                  readCard(b)
                  pick(node)
                }}
                onDoubleClick={() => {
                  if (!centered) open(node)
                }}
              >
                <span className="map-kind">
                  <Icon
                    name={node.source ? 'code' : group ? 'stack' : node.kind === 'Path' ? 'folder' : 'box'}
                    size={14}
                  />
                  {prefix ? <span className="map-prefix ell">{prefix}</span> : type}
                  {group ? (
                    <Icon name="arrow" size={12} />
                  ) : (
                    !peer &&
                    !node.source && (
                      <span className="map-tally">
                        {format(node.files)} {node.files === 1 ? 'file' : 'files'}
                      </span>
                    )
                  )}
                </span>
                <strong>{heading}</strong>
                {node.source && (
                  <span className="map-info">{node.source.at.split('#')[0].split('/').pop()}</span>
                )}
                {group && (
                  <span className="map-info">
                    {format(node.areas.length)} areas · {format(node.files)} files
                  </span>
                )}
                {peer && link && (
                  <span className="map-badge">{only ? 'Declared' : format(link.calls + link.tests)}</span>
                )}
              </button>
            )
          })}
        </div>
      </div>
      {lens && !centered && (lens.w < drawing.width || lens.h < drawing.height) && (
        <Sketch
          nodes={drawing}
          frame={lens}
          active={active?.key}
          go={(x, y) => camera.current?.center({ x, y })}
        />
      )}
      <div className="map-caption" aria-live="polite">
        {failed && <span>Grid view · layout worker unavailable</span>}
        {tinyFit ? (
          <span>Select a card to zoom in</span>
        ) : overLink && !centered ? (
          [
            endpoints(graph.nodes, overLink.src)?.title,
            ' → ',
            endpoints(graph.nodes, overLink.dst)?.title,
            ' · ',
            text(overLink),
          ]
        ) : (
          <>
            {graph.edges.some((e) => e.calls > 0) && (
              <span>
                <i />
                Calls
              </span>
            )}
            {graph.edges.some((e) => e.declared && !e.calls) && (
              <span>
                <i className="dash" />
                Dashed · declared only
              </span>
            )}
            {graph.edges.some((e) => e.tests && !e.calls && !e.declared) && (
              <span>
                <i className="dots" />
                Test references
              </span>
            )}
            {graph.edges.some((e) => e.restricted > 0) && (
              <span className="changed">
                <i />
                Check restriction
              </span>
            )}
            {!graph.edges.length &&
              (graph.nodes[0]?.source
                ? 'No other resolved symbols for this anchor'
                : 'No cross-area links in this view')}
          </>
        )}
      </div>
    </div>
  )
}
