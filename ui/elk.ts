// Adapted from AEL v0.3.0 ui/src/atlas/elk.ts (Apache-2.0).
// Weave runs the layered layout offline. Only opaque IDs and coordinates
// enter a local worker, never source, paths, report text or HTML.
import Elk from 'elkjs/lib/elk-api.js'
import type { ElkExtendedEdge, ElkNode } from 'elkjs/lib/elk-api'
import type { Box, Point } from './camera'

export interface PlacedNode {
  key: string
  box: Box
}
export interface AtlasGeometry {
  width: number
  height: number
  nodes: PlacedNode[]
  edges: { id: string; points: Point[] }[]
}
const MARGIN = 10
const OPTIONS: Record<string, string> = {
  'elk.algorithm': 'layered',
  'elk.direction': 'DOWN',
  'elk.edgeRouting': 'ORTHOGONAL',
  'elk.hierarchyHandling': 'INCLUDE_CHILDREN',
  'elk.layered.crossingMinimization.strategy': 'LAYER_SWEEP',
  'elk.layered.nodePlacement.strategy': 'BRANDES_KOEPF',
  'elk.spacing.nodeNode': '20',
  'elk.layered.spacing.nodeNodeBetweenLayers': '32',
  'elk.spacing.edgeNode': '14',
  'elk.spacing.edgeEdge': '10',
  'elk.layered.spacing.edgeNodeBetweenLayers': '12',
  'elk.layered.spacing.edgeEdgeBetweenLayers': '8',
  'elk.spacing.componentComponent': '24',
  'elk.aspectRatio': '0.95',
  'elk.padding': `[top=${MARGIN},left=${MARGIN},bottom=${MARGIN},right=${MARGIN}]`,
  'elk.json.shapeCoords': 'ROOT',
  'elk.json.edgeCoords': 'ROOT',
  'elk.randomSeed': '1',
  // Edges into one node share their last run: fewer channels between ranks.
  'elk.layered.mergeEdges': 'true',
}

let engine: InstanceType<typeof Elk> | undefined
const workerSource = document.getElementById('layout-worker')?.textContent
function elk() {
  if (!workerSource) throw Error('Missing Workbench layout worker')
  if (!engine) {
    engine = new Elk({
      algorithms: ['layered'],
      workerFactory: () => {
        const url = URL.createObjectURL(new Blob([workerSource], { type: 'text/javascript' }))
        try {
          return new Worker(url, { name: 'Weave map layout' })
        } finally {
          URL.revokeObjectURL(url)
        }
      },
    })
  }
  return engine
}

export async function layoutAtlas(
  nodes: { key: string; w: number; h: number }[],
  links: { id: string; src: string; dst: string }[],
  across: boolean
): Promise<AtlasGeometry> {
  const edges: ElkExtendedEdge[] = links.map((e) => ({ id: e.id, sources: [e.src], targets: [e.dst] }))
  const layoutOptions = across
    ? { ...OPTIONS, 'elk.direction': 'RIGHT' }
    : { ...OPTIONS, 'elk.spacing.nodeNode': '14', 'elk.layered.spacing.nodeNodeBetweenLayers': '28' }
  const out = await elk().layout<ElkNode>({
    id: 'root',
    layoutOptions,
    edges,
    children: nodes.map((n) => ({ id: n.key, width: n.w, height: n.h })),
  })
  return {
    width: Math.ceil(out.width ?? 0),
    height: Math.ceil(out.height ?? 0),
    nodes: (out.children ?? []).map((n) => ({
      key: n.id,
      box: { x: n.x ?? 0, y: n.y ?? 0, w: n.width ?? 0, h: n.height ?? 0 },
    })),
    edges: (out.edges ?? []).flatMap((e) => {
      const s = e.sections?.[0]
      return s ? [{ id: e.id, points: simplify([s.startPoint, ...(s.bendPoints ?? []), s.endPoint]) }] : []
    }),
  }
}

/** Drops repeated points and those in the middle of a straight run. */
function simplify(pts: readonly Point[]): Point[] {
  const out: Point[] = []
  for (const p of pts) {
    const last = out.at(-1)
    if (last !== undefined && Math.abs(last.x - p.x) < 0.01 && Math.abs(last.y - p.y) < 0.01) {
      continue
    }
    const before = out.at(-2)
    if (
      before !== undefined &&
      last !== undefined &&
      ((Math.abs(before.x - last.x) < 0.01 && Math.abs(last.x - p.x) < 0.01) ||
        (Math.abs(before.y - last.y) < 0.01 && Math.abs(last.y - p.y) < 0.01))
    ) {
      out[out.length - 1] = p
      continue
    }
    out.push({ x: p.x, y: p.y })
  }
  return out
}

/**
 * A route for an edge the layout left out (one only drawn while an end is lit): out of the
 * upper box's bottom, across halfway between them, into the lower box's top; side by side, from
 * one box's flank into the other's.
 */
export function elbow(a: Box, b: Box): Point[] {
  const ax = a.x + a.w / 2
  const bx = b.x + b.w / 2
  if (a.y + a.h <= b.y) {
    const mid = (a.y + a.h + b.y) / 2
    return simplify([
      { x: ax, y: a.y + a.h },
      { x: ax, y: mid },
      { x: bx, y: mid },
      { x: bx, y: b.y },
    ])
  }
  if (b.y + b.h <= a.y) {
    const mid = (b.y + b.h + a.y) / 2
    return simplify([
      { x: ax, y: a.y },
      { x: ax, y: mid },
      { x: bx, y: mid },
      { x: bx, y: b.y + b.h },
    ])
  }
  const ay = a.y + a.h / 2
  const by = b.y + b.h / 2
  const right = a.x + a.w <= b.x
  const from = right ? a.x + a.w : a.x
  const to = right ? b.x : b.x + b.w
  const mid = (from + to) / 2
  return simplify([
    { x: from, y: ay },
    { x: mid, y: ay },
    { x: mid, y: by },
    { x: to, y: by },
  ])
}

// ELK ranks connected nodes well. For independent components, search for
// shelves that fit the actual viewport. Move each component as a unit so
// no routed path or arrowhead can drift off its port.
export function pack(
  drawing: AtlasGeometry,
  links: { src: string; dst: string; id: string }[],
  aspect: number
): AtlasGeometry {
  const adjacent = new Map(drawing.nodes.map((n) => [n.key, new Set<string>()]))
  for (const e of links) {
    adjacent.get(e.src)?.add(e.dst)
    adjacent.get(e.dst)?.add(e.src)
  }
  const starts = new Map(links.map((e) => [e.id, e.src]))
  const seen = new Set<string>()
  const groups: (Box & Pick<AtlasGeometry, 'nodes' | 'edges'>)[] = []
  for (const n of drawing.nodes) {
    if (seen.has(n.key)) continue
    const keys = new Set([n.key])
    for (const k of keys) {
      seen.add(k)
      for (const id of adjacent.get(k) ?? []) keys.add(id)
    }
    const nodes = drawing.nodes.filter((n) => keys.has(n.key))
    const edges = drawing.edges.filter((e) => keys.has(starts.get(e.id)!))
    const points = edges.flatMap((e) => e.points)
    const x = Math.min(...nodes.map((n) => n.box.x), ...points.map((p) => p.x))
    const y = Math.min(...nodes.map((n) => n.box.y), ...points.map((p) => p.y))
    const w = Math.max(...nodes.map((n) => n.box.x + n.box.w), ...points.map((p) => p.x)) - x
    const h = Math.max(...nodes.map((n) => n.box.y + n.box.h), ...points.map((p) => p.y)) - y
    groups.push({ x, y, w, h, nodes, edges })
  }
  if (groups.length <= 1) return drawing
  groups.sort((a, b) => b.h - a.h || b.w - a.w)
  const gap = 22
  const min = Math.max(...groups.map((g) => g.w))
  const max = groups.reduce((sum, g) => sum + g.w + gap, 0)
  const arrange = (available: number) => {
    const shelves: { x: number; y: number; h: number }[] = []
    const positions = []
    let w = 0,
      h = 0
    for (const g of groups) {
      let row = shelves.find((r) => r.x + g.w <= available)
      if (!row) {
        row = { x: 0, y: h, h: g.h }
        shelves.push(row)
        h += g.h + gap
      }
      positions.push({ x: row.x, y: row.y + (row.h - g.h) / 2, row })
      w = Math.max(w, row.x + g.w)
      row.x += g.w + gap
    }
    h -= gap
    return { positions, w, h, cost: Math.max(w / aspect, h) + 0.04 * (w / aspect + h) }
  }
  let best = arrange(min)
  for (let i = 1; i <= 60; i++) {
    const next = arrange(min + ((max - min) * i) / 60)
    if (next.cost < best.cost) best = next
  }
  const out: AtlasGeometry = { nodes: [], edges: [], width: best.w + MARGIN * 2, height: best.h + MARGIN * 2 }
  groups.forEach((g, i) => {
    const p = best.positions[i]
    const dx = MARGIN + p.x - g.x + (best.w - p.row.x + gap) / 2,
      dy = MARGIN + p.y - g.y
    for (const n of g.nodes)
      out.nodes.push({ key: n.key, box: { ...n.box, x: n.box.x + dx, y: n.box.y + dy } })
    for (const e of g.edges)
      out.edges.push({ id: e.id, points: e.points.map(({ x, y }) => ({ x: x + dx, y: y + dy })) })
  })
  return out
}

// Adapted from AEL ui/src/atlas/Canvas.tsx. Use curved routes for
// supplemental links only, and leave ELK’s normal channels untouched.
/** Whether orthogonal polyline `pts` crosses the interior of any box in `obstacles`. */
function hitsObstacle(pts: readonly Point[], obstacles: readonly Box[]): boolean {
  for (let i = 1; i < pts.length; i++) {
    const a = pts[i - 1] as Point
    const b = pts[i] as Point
    const minX = Math.min(a.x, b.x)
    const maxX = Math.max(a.x, b.x)
    const minY = Math.min(a.y, b.y)
    const maxY = Math.max(a.y, b.y)
    for (const o of obstacles) {
      if (maxX > o.x + 2 && minX < o.x + o.w - 2 && maxY > o.y + 2 && minY < o.y + o.h - 2) {
        return true
      }
    }
  }
  return false
}

/** A gentle peripheral Bezier curve between `a` and `b` that bows clear of intermediate boxes. */
function bypassCurve(
  a: Box,
  b: Box,
  obstacles: readonly Box[]
): { start: Point; c1: Point; c2: Point; end: Point } {
  const minY = Math.min(a.y, b.y)
  const maxY = Math.max(a.y + a.h, b.y + b.h)
  const between = obstacles.filter((o) => o.y + o.h > minY && o.y < maxY)
  const minLeft = between.reduce((m, o) => Math.min(m, o.x), Math.min(a.x, b.x))
  const maxRight = between.reduce((m, o) => Math.max(m, o.x + o.w), Math.max(a.x + a.w, b.x + b.w))
  const midX = (a.x + a.w / 2 + b.x + b.w / 2) / 2
  const goRight = maxRight - midX <= midX - minLeft
  const start = { x: goRight ? a.x + a.w : a.x, y: a.y + a.h / 2 }
  const end = { x: goRight ? b.x + b.w : b.x, y: b.y + b.h / 2 }
  // Longer spans bow further out so nested arcs stay concentric instead of crossing.
  const span = Math.abs(end.y - start.y)
  const pad = 18 + Math.min(44, span * 0.09)
  const gutterX = goRight ? maxRight + pad : minLeft - pad
  return {
    start,
    c1: { x: gutterX, y: start.y },
    c2: { x: gutterX, y: end.y },
    end,
  }
}

export function detour(points: Point[], a: Box, b: Box, boxes: Box[]) {
  const others = boxes.filter((o) => o !== a && o !== b)
  if (!hitsObstacle(points, others)) return
  // A route between siblings on the same rank bows above them.
  if (Math.abs(a.y - b.y) < Math.min(a.h, b.h) / 2) {
    const left = a.x + a.w / 2,
      right = b.x + b.w / 2
    const y = Math.min(a.y, b.y) - 32
    return {
      d: 'M' + left + ',' + a.y + ' C' + left + ',' + y + ' ' + right + ',' + y + ' ' + right + ',' + b.y,
      arrow: 'translate(' + right + ',' + b.y + ') rotate(90)',
    }
  }
  const { start, c1, c2, end } = bypassCurve(a, b, others)
  const angle = c2.x < end.x ? 0 : 180
  return {
    d:
      'M' +
      start.x +
      ',' +
      start.y +
      ' C' +
      c1.x +
      ',' +
      c1.y +
      ' ' +
      c2.x +
      ',' +
      c2.y +
      ' ' +
      end.x +
      ',' +
      end.y,
    arrow: 'translate(' + end.x + ',' + end.y + ') rotate(' + angle + ')',
  }
}
