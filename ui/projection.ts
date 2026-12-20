// Adapted from AEL v0.3.0 ui/src/atlas/projection.ts (Apache-2.0).
// Roll up folders, preserve path counts, and omit redundant arrows only at
// rest. Each underlying edge remains available on hover and in area details.
import { type Area, type Peer, type Atlas, labelOf } from './atlas'

export interface Layers {
  calls: boolean
  tests: boolean
  declared: boolean
  restrictions: boolean
}
export interface Group {
  key: string
  title: string
  areas: Area[]
  files: number
  kind: 'Area' | 'Path' | 'Group' | 'Outside view' | 'Symbol'
  source?: { at: string; id: string }
}
export interface Edge extends Peer {
  id: string
  src: string
  dst: string
  route: boolean
}
export interface Projection {
  nodes: Group[]
  edges: Edge[]
  center?: string
  count: number
}
const LEGIBLE = 24

function group(areas: Area[], title?: string): Group {
  const one = areas.length === 1
  return {
    key: 'n' + areas[0].index,
    title: one ? labelOf(areas[0].id) : (title ?? 'Areas'),
    areas,
    files: areas.reduce((n, g) => n + g.files.length, 0),
    kind: one ? (areas[0].declared ? 'Area' : 'Path') : 'Group',
  }
}
function splitPaths(areas: Area[]): Group[] {
  if (areas.length <= LEGIBLE) return areas.map((a) => group([a]))
  let common = labelOf(areas[0].id).split('/')
  for (const a of areas) {
    const path = labelOf(a.id).split('/')
    let i = 0
    while (i < common.length && path[i] === common[i]) i++
    if (i < common.length) common = common.slice(0, i)
  }
  const folders = new Map<string, Area[]>()
  for (const a of areas) {
    const tail = labelOf(a.id).split('/').slice(common.length)
    const bucket = tail.length > 1 && tail[0] ? tail[0] + '/' : 'Other paths'
    const list = folders.get(bucket)
    if (list) list.push(a)
    else folders.set(bucket, [a])
  }
  if (folders.size > 1 && folders.size <= LEGIBLE) {
    const result = [...folders].map(([title, items]) => group(items, title))
    // Open the largest folder automatically when its contents are legible.
    const largest = result.reduce((a, b) => (a.areas.length > b.areas.length ? a : b))
    if (largest.areas.length > 1 && result.length + largest.areas.length - 1 <= LEGIBLE)
      result.splice(result.indexOf(largest), 1, ...largest.areas.map((a) => group([a])))
    return result
  }
  // A flat tree can have tens of thousands of siblings. Range groups
  // strictly decrease in size and preserve every member, even singletons.
  const ordered = [...areas].sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0))
  const per = Math.max(2, Math.ceil(ordered.length / Math.min(16, Math.ceil(Math.sqrt(ordered.length)))))
  const result: Group[] = []
  for (let i = 0; i < ordered.length; i += per) {
    const members = ordered.slice(i, i + per)
    const short = (a: Area) => labelOf(a.id).split('/').slice(common.length).join('/').replace(/\/$/, '')
    result.push(group(members, short(members[0]) + ' – ' + short(members[members.length - 1])))
  }
  return result
}

export function partition(areas: Area[]): Group[] {
  if (areas.length <= LEGIBLE) return areas.map((a) => group([a]))
  const declared = areas.filter((a) => a.declared),
    inferred = areas.filter((a) => !a.declared)
  if (declared.length && inferred.length) {
    const roots = partition(declared)
    return [...roots, group(inferred, 'By file path')]
  }
  // Prefer actual parent components if the imported model includes them.
  if (declared.length) {
    const ids = new Map(areas.map((a) => [a.id, a]))
    const byRoot = new Map<string, Area[]>()
    for (const a of areas) {
      let at = a
      const seen = new Set<Area>()
      while (ids.has(at.data.parent) && !seen.has(at)) {
        seen.add(at)
        at = ids.get(at.data.parent)!
      }
      const members = byRoot.get(at.id)
      if (members) members.push(a)
      else byRoot.set(at.id, [a])
    }
    if (byRoot.size > 1 && byRoot.size <= LEGIBLE) return [...byRoot].map(([id, list]) => group(list, id))
  }
  // Preserve the connected part of an otherwise sparse checkout. If
  // every cross-folder call happened inside the first folder, simply
  // collapsing by directory would draw a misleadingly disconnected map.
  const connected = areas.filter((a) => a.peers.length)
  if (!connected.length) return splitPaths(areas)
  const rest = areas.filter((a) => !a.peers.length)
  const result = splitPaths(connected)
  if (rest.length) result.push(group(rest, 'Other areas'))
  // Open the groups that hide the most distinct dependencies. This also
  // handles projects where all connected packages share one path prefix.
  while (result.length < LEGIBLE) {
    let best: Group[] = []
    let slot = -1,
      score = 0
    for (const [i, g] of result.entries()) {
      if (g.areas.length < 2 || !g.areas[0].peers.length) continue
      const next = splitPaths(g.areas)
      if (next.length < 2 || result.length + next.length - 1 > LEGIBLE) continue
      const owner = new Map<string, string>()
      for (const n of next) for (const a of n.areas) owner.set(a.id, n.key)
      let gain = 0
      for (const a of g.areas)
        for (const p of a.peers) {
          if (p.from === a.id && owner.has(p.to) && owner.get(p.to) !== owner.get(p.from)) gain++
        }
      if (gain > score) {
        slot = i
        best = next
        score = gain
      }
    }
    if (slot < 0) break
    result.splice(slot, 1, ...best)
  }
  return result
}

// Test references and declared-only edges never supply a missing call.
// The resting skeleton can shrink within one kind only. Remove edges one
// at a time so cycles do not lose both ways to the same destination.
function reduce(edges: Edge[]) {
  for (const kind of ['calls', 'tests', 'declared'] as const) {
    const set = edges.filter(
      (e) => !e.restricted && (e.calls ? 'calls' : e.tests ? 'tests' : 'declared') === kind
    )
    const next = new Map<string, Edge[]>()
    for (const edge of set) {
      const out = next.get(edge.src)
      if (out) out.push(edge)
      else next.set(edge.src, [edge])
    }
    for (const e of set) {
      const seen = new Set([e.src])
      for (const at of seen) {
        for (const candidate of next.get(at) ?? []) {
          if (candidate !== e && candidate.route) seen.add(candidate.dst)
        }
        if (seen.has(e.dst)) {
          e.route = false
          break
        }
      }
    }
  }
}

function project(nodes: Group[], peers: Peer[], layers: Layers, center?: string): Projection {
  const owner = new Map<string, string>()
  for (const node of nodes) {
    if (node.kind === 'Outside view') owner.set(node.title, node.key)
    for (const area of node.areas) owner.set(area.id, node.key)
  }
  const merged = new Map<string, Edge>()
  for (const peer of peers) {
    const src = owner.get(peer.from),
      dst = owner.get(peer.to)
    if (!src || !dst || src === dst) continue
    const id = src + '-' + dst
    const calls = layers.calls ? peer.calls : 0
    const tests = layers.tests ? peer.tests : 0
    const restricted = layers.restrictions ? peer.restricted : 0
    const declared = layers.declared && peer.declared
    if (!calls && !tests && !declared && !restricted) continue
    let edge = merged.get(id)
    if (!edge) {
      edge = {
        src,
        dst,
        id,
        route: true,
        from: peer.from,
        to: peer.to,
        declared: false,
        calls: 0,
        tests: 0,
        restricted: 0,
      }
      merged.set(id, edge)
    }
    edge.calls += calls
    edge.tests += tests
    edge.restricted += restricted
    edge.declared ||= declared
  }
  const edges = [...merged.values()].sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0))
  if (!center) reduce(edges)
  return { nodes, edges, center, count: owner.size }
}

export function system(atlas: Atlas, areas: Area[], layers: Layers, nodes = partition(areas)) {
  return project(nodes, atlas.peers, layers)
}

export function neighborhood(atlas: Atlas, area: Area): Projection {
  const nearby = new Set<Area>()
  const missing = new Set<string>()
  const root = group([area])
  for (const p of area.peers) {
    if (!p.calls && !p.declared) continue
    const other = p.from === area.id ? p.to : p.from
    const a = atlas.byID.get(other)
    if (a) nearby.add(a)
    else missing.add(other)
  }
  const nodes = [root, ...partition([...nearby])]
  for (const id of missing)
    nodes.push({ key: 'x' + nodes.length, title: id, kind: 'Outside view', areas: [], files: 0 })
  return project(
    nodes,
    area.peers,
    { calls: true, declared: true, tests: false, restrictions: true },
    root.key
  )
}
