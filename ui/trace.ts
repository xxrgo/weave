// One-hop source navigation over the map’s reported source links. Keep the original
// anchor and the owning area even if two labels have the same spelling.
import { type Area, type Link } from './atlas'
import { type Group, type Edge, type Projection } from './projection'

const PAGE = 8
export function trace(area: Area, anchor: string, page: number, selected?: string) {
  const adjacent = new Map<string, { id: string; links: Link[] }>()
  const sites: Link[] = []
  for (const link of area.links) {
    if (link.from !== anchor && link.to !== anchor) continue
    sites.push(link)
    // A recursive call is still available in the path list. Never draw it
    // as a dependency on a second implementation with the same anchor.
    if (link.from === link.to) continue
    const out = link.from === anchor
    const name = out ? link.to : link.from
    let peer = adjacent.get(name)
    if (!peer) {
      peer = { id: out ? link.to_area : link.from_area, links: [] }
      adjacent.set(name, peer)
    }
    peer.links.push(link)
  }
  function symbol(at: string, id: string, key: string): Group {
    const title = at.includes('#') ? at.slice(at.indexOf('#') + 1) : at.split('/').pop() || at
    return { title, key, areas: [], kind: 'Symbol', files: 0, source: { at, id } }
  }
  const nodes = [symbol(anchor, area.id, 'focus')]
  const edges: Edge[] = []
  // A path picked from the records may be on a later neighbor page.
  // Give that exact direction its own view before expanding the context.
  const focused = selected
    ? (sites.find((l) => l.from === anchor && l.to === selected) ??
      sites.find((l) => l.to === anchor && l.from === selected))
    : undefined
  const parts = [...adjacent]
    .filter(([at]) => !focused || at === selected)
    .sort((a, b) => b[1].links.length - a[1].links.length)
  const pages = Math.ceil(parts.length / PAGE)
  const current = Math.max(0, Math.min(pages - 1, page))
  for (const [at, peer] of parts.slice(current * PAGE, (current + 1) * PAGE)) {
    const key = 'p' + nodes.length
    nodes.push(symbol(at, peer.id, key))
    for (const out of [true, false]) {
      const links = peer.links.filter((l) => (l.from === anchor) === out)
      if (!links.length) continue
      const { from, to } = links[0]
      const tests = links.filter((l) => l.kind === 'test').length
      edges.push({
        src: out ? 'focus' : key,
        dst: out ? key : 'focus',
        id: key + (out ? 'out' : 'in'),
        restricted: links.filter((l) => l.restricted).length,
        declared: false,
        tests,
        calls: links.length - tests,
        route: true,
        from,
        to,
      })
    }
  }
  const graph: Projection = { nodes, edges, center: 'focus', count: adjacent.size + 1 }
  return { graph, pages, current, sites, focused }
}
