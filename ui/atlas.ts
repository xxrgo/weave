// Project the serialized evidence once. The browser never sees graph.v1.
// Keep edge references for exact drill-down; do not copy every path into
// each summary, search hit or diagram.
import { arr, txt, nat, obj, type Fields } from './data'

export interface SourceFile {
  path: string
  basis: string
  review: string
  anchor: string
  functions: number
  tests: number
  calls: number
  assertions: number
  unavailable: number
  conditional: number
}
export interface Link {
  from_area: string
  to_area: string
  from: string
  to: string
  kind: 'test' | 'call'
  line: number
  restricted: boolean
  cpp?: Fields
  via?: Fields[]
}
export type Peer = {
  from: string
  to: string
  declared: boolean
  calls: number
  tests: number
  restricted: number
}
export type Area = {
  id: string
  index: number
  data: Fields
  declared: boolean
  purpose: string
  files: SourceFile[]
  facts: Fields[]
  goals: Fields[]
  links: Link[]
  peers: Peer[]
  stale: boolean
  gap: boolean
  search: string
}
export type Atlas = ReturnType<typeof indexMap>
export const number = (v: unknown) => nat(v) ?? 0
export const words = (v: unknown) => arr(v).map((a) => txt(a))
export const labelOf = (name: string) => name.replace(/^\.\//, '')
export const format = (n: number) => n.toLocaleString('en-US')
export const items = (n: number, noun: string) => format(n) + ' ' + noun + (n === 1 ? '' : 's')

function records(values: unknown, field: string) {
  return new Map(
    arr(values)
      .map(obj)
      .map((item) => [txt(item[field]), item])
  )
}
function resolve(values: unknown, bank: Map<string, Fields>) {
  return words(values)
    .map((id) => bank.get(id))
    .filter((v): v is Fields => !!v)
}

export function indexMap(data: Fields) {
  const definitions = records(data.contracts, 'id')
  const history = records(data.goals, 'record_id')
  const files = new Map<string, Area>()
  const byID = new Map<string, Area>()
  const areas = arr(data.areas).map((item, index) => {
    const row = obj(item),
      id = txt(row.id)
    const facts = resolve(row.contracts, definitions)
    const stale =
      facts.some((c) => number(c.changed) + number(c.missing) > 0) ||
      number(row.changed) > 0 ||
      number(row.pending) > 0
    const members = arr(row.files).map(obj) as SourceFile[]
    const purpose = txt(row.purpose)
    const area: Area = {
      id,
      index,
      data: row,
      declared: row.basis === 'reported',
      purpose,
      files: members,
      facts,
      goals: resolve(row.goals, history),
      links: [],
      peers: [],
      stale,
      gap: !!row.next || !members.length || stale,
      search: [id, purpose, ...members.map((f) => f.path), ...facts.map((c) => c.id)]
        .join('\n')
        .toLowerCase(),
    }
    for (const file of members) files.set(file.path, area)
    byID.set(id, area)
    return area
  })
  const connections = new Map<string, Peer>()
  const pair = (from: string, to: string) => {
    const key = from + '\0' + to
    let peer = connections.get(key)
    if (!peer) {
      peer = { from, to, declared: false, calls: 0, tests: 0, restricted: 0 }
      connections.set(key, peer)
      byID.get(from)?.peers.push(peer)
      byID.get(to)?.peers.push(peer)
    }
    return peer
  }
  for (const area of areas) {
    for (const dest of words(area.data.uses)) if (area.id !== dest) pair(area.id, dest).declared = true
    for (const src of words(area.data.used_by)) if (area.id !== src) pair(src, area.id).declared = true
  }

  let calls = 0,
    tests = 0,
    restricted = 0
  for (const link of arr(data.links) as Link[]) {
    const from = byID.get(link.from_area),
      to = byID.get(link.to_area)
    from?.links.push(link)
    if (to !== from) to?.links.push(link)
    if (link.via?.length) {
      const attached = new Set([from, to])
      for (const step of link.via) {
        const a = files.get(step.path)
        if (a && !attached.has(a)) {
          a.links.push(link)
          attached.add(a)
        }
      }
    }
    if (link.kind === 'test') tests++
    else calls++
    if (link.restricted) restricted++
    if (link.from_area === link.to_area) continue
    const p = pair(link.from_area, link.to_area)
    if (link.kind === 'test') p.tests++
    else p.calls++
    if (link.restricted) p.restricted++
  }
  const peers = [...connections.values()]
  const summary = obj(data.summary),
    coverage = obj(data.coverage)
  const unresolved = Object.entries(obj(data.unresolved)).map(([reason, n]) => ({ reason, n: number(n) }))
  const issues = words(coverage.reasons)
  return {
    data,
    areas,
    byID,
    files,
    peers,
    calls,
    tests,
    restricted,
    summary,
    coverage,
    issues,
    unresolved,
    partial: data.status === 'partial',
    snapshot: txt(data.snapshot),
    mode: txt(data.mode),
    skipped: number(data.skipped_calls),
    gaps: areas.filter((a) => a.gap).length,
  }
}
