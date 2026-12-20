import type { Box } from './camera'
import type { Layout, Relation } from './layout'

export function route(link: Relation, layout: Layout) {
  const { a, b } = link
  const mid = (n: Box) => n.x + n.w / 2,
    cy = (n: Box) => n.y + n.h / 2
  const rail = layout.width / 2
  let p: number[][],
    x: number,
    y: number,
    marker = true
  if (link.otherArm) {
    // The two paths are alternatives. Route around the first use
    // without drawing a dependency from it to the second use.
    const side = mid(a) < rail ? 1 : -1,
      edge = mid(a) + (side * a.w) / 2,
      lane = (rail + edge) / 2
    x = mid(b) + (side * b.w) / 4
    y = b.y - (b.y - a.y - 2 * a.h) / 4
    p = [
      [edge, cy(a)],
      [lane, cy(a)],
      [lane, y],
      [mid(b), y],
      [mid(b), b.y],
    ]
  } else if (link.spine) {
    const top = a.x === b.x ? a : mid(a) === rail ? a : b,
      item = top === a ? b : a
    const end = mid(item) < rail ? item.x + item.w : item.x
    p = [
      [rail, top.y + top.h],
      [rail, cy(item)],
      [end, cy(item)],
    ]
    if (top === b) p.reverse()
    x = (rail + end) / 2
    y = cy(item)
    marker = false
  } else if (cy(a) === cy(b)) {
    const right = a.x < b.x
    p = [
      [a.x + (right ? a.w : 0), cy(a)],
      [b.x + (right ? 0 : b.w), cy(b)],
    ]
    x = (p[0][0] + p[1][0]) / 2 + (right ? -3 : 3)
    y = cy(a)
  } else {
    const down = a.y < b.y
    const wide = Math.abs(mid(a) - mid(b)) > a.w * 0.85
    const port = (n: Box, peer: Box) => mid(n) + (mid(n) === rail ? Math.sign(mid(peer) - mid(n)) * 28 : 0)
    const from = port(a, b),
      to = port(b, a)
    const start = a.y + (down ? a.h : 0),
      end = b.y + (down ? 0 : b.h),
      turn = (start + end) / 2
    if (wide) {
      const out = a.x < b.x ? 1 : -1
      p = [
        [mid(a) + (out * a.w) / 2, cy(a)],
        [rail, cy(a)],
        [rail, cy(b)],
        [mid(b) - (out * b.w) / 2, cy(b)],
      ]
      x = rail
      y = turn
      if (b.y === 0) {
        const entry = mid(b) - out * b.w * 0.33,
          bend = end + (start - end) * 0.26
        p = [
          [mid(a) + (out * a.w) / 2, cy(a)],
          [rail, cy(a)],
          [rail, bend],
          [entry, bend],
          [entry, end],
        ]
        y = layout.width < 500 ? turn + 6 : (bend + cy(a)) / 2
      } else {
        const departure = mid(a) + out * a.w * 0.32
        p = [
          [departure, start],
          [departure, turn],
          [rail, turn],
          [rail, cy(b)],
          [mid(b) - (out * b.w) / 2, cy(b)],
        ]
        y = layout.width < 500 ? turn : (turn + cy(b)) / 2
      }
    } else {
      p =
        from === to
          ? [
              [from, start],
              [to, end],
            ]
          : [
              [from, start],
              [from, turn],
              [to, turn],
              [to, end],
            ]
      x = (from + to) / 2
      y = turn
    }
  }
  return { x, y, ...rounded(p), marker }
}
export function rounded(p: number[][]) {
  // Round right angles without bending the endpoint into the node.
  const near = (point: number[], next: number[], dist: number) => {
    const len = Math.hypot(next[0] - point[0], next[1] - point[1]) || 1
    const t = Math.min(dist, len / 2) / len
    return [point[0] + (next[0] - point[0]) * t, point[1] + (next[1] - point[1]) * t]
  }
  let d = 'M' + p[0]
  for (let j = 1; j < p.length - 1; j++) {
    d += ' L' + near(p[j], p[j - 1], 7) + ' Q' + p[j] + ' ' + near(p[j], p[j + 1], 7)
  }
  const end = p[p.length - 1],
    prev = p[p.length - 2]
  d += ' L' + end

  const angle = (180 * Math.atan2(end[1] - prev[1], end[0] - prev[0])) / Math.PI
  return { d, arrow: 'translate(' + end + ') rotate(' + angle + ')' }
}
