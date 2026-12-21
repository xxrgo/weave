// Adapted from AEL v0.3.0 ui/src/atlas/{view.ts,Canvas.tsx} (Apache-2.0).
// Weave shares a viewport between fixed evidence diagrams and ELK drawings.
// Only the world transform moves during gestures. React need not redraw edges.
import { limit } from './data'

export type Point = { x: number; y: number }
export type Box = Point & { w: number; h: number }
export type Size = { width: number; height: number }
export type View = Point & { k: number; auto: boolean }
const reduced = () => matchMedia('(prefers-reduced-motion: reduce)').matches

export function fitView(drawing: Size, screen: Size, padding: number): View {
  const k = Math.max(
    0.01,
    Math.min(
      1.08,
      (screen.width - padding) / Math.max(1, drawing.width),
      (screen.height - padding) / Math.max(1, drawing.height)
    )
  )
  return {
    x: (screen.width - k * drawing.width) / 2,
    y: (screen.height - k * drawing.height) / 2,
    k,
    auto: true,
  }
}

function zoomAt(from: View, scale: number, at: Point): View {
  return {
    x: at.x - ((at.x - from.x) * scale) / from.k,
    y: at.y - ((at.y - from.y) * scale) / from.k,
    k: scale,
    auto: false,
  }
}

type Position = { world: Size; screen: Size; view: View }
export class Camera {
  private readonly lifetime = new AbortController()
  private pointers = new Map<number, Point>()
  private moved = false
  private world: Size = { width: 1, height: 1 }
  private screen: Size = { width: 1, height: 1 }
  private view: View = { x: 0, y: 0, k: 1, auto: true }
  private padding = 40
  private frame = 0

  constructor(
    private readonly viewport: HTMLElement,
    private readonly plane: HTMLElement,
    private readonly onChange: (position: Position) => void
  ) {
    const signal = this.lifetime.signal
    const local = (e: MouseEvent) => {
      const r = viewport.getBoundingClientRect()
      return { x: e.clientX - r.left, y: e.clientY - r.top }
    }
    viewport.addEventListener(
      'wheel',
      (e) => {
        if (!e.deltaY) return
        e.preventDefault()
        const pixels = e.deltaY * (e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? this.screen.height : 1)
        this.zoom(Math.exp(-limit(pixels, -220, 220) * 0.0018), local(e), false)
      },
      { signal, passive: false }
    )

    const distance = () => {
      const [a, b = a] = this.pointers.values()
      return { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2, span: Math.hypot(a.x - b.x, a.y - b.y) }
    }
    viewport.addEventListener(
      'pointerdown',
      (e) => {
        if (e.button !== 0 || this.pointers.size >= 2) return
        if (!this.pointers.size) this.moved = false
        this.pointers.set(e.pointerId, local(e))
        if (this.pointers.size > 1) this.moved = true
      },
      { signal }
    )
    viewport.addEventListener(
      'pointermove',
      (e) => {
        const p = this.pointers.get(e.pointerId)
        if (!p) return
        const next = local(e)
        if (!this.moved && Math.hypot(p.x - next.x, p.y - next.y) < 5) return
        this.moved = true
        if (!viewport.hasPointerCapture(e.pointerId)) viewport.setPointerCapture(e.pointerId)
        viewport.classList.add('dragging')
        const start = distance()
        this.pointers.set(e.pointerId, next)
        const to = distance()
        const v = zoomAt(this.view, this.clamp(this.view.k * (start.span ? to.span / start.span : 1)), start)
        this.paint({ ...v, x: v.x + to.x - start.x, y: v.y + to.y - start.y }, false)
      },
      { signal }
    )
    const release = (e: PointerEvent) => {
      if (!this.pointers.delete(e.pointerId)) return
      if (!this.pointers.size) viewport.classList.remove('dragging')
    }
    viewport.addEventListener('pointerup', release, { signal })
    viewport.addEventListener('pointercancel', release, { signal })
    viewport.addEventListener(
      'lostpointercapture',
      (e) => {
        if (e.target === viewport) release(e)
      },
      { signal }
    )
    viewport.addEventListener(
      'pointerleave',
      (e) => {
        if (!viewport.hasPointerCapture(e.pointerId)) release(e)
      },
      { signal }
    )
    viewport.addEventListener(
      'click',
      (e) => {
        if (this.moved && e.detail) {
          e.preventDefault()
          e.stopImmediatePropagation()
          this.moved = false
        }
      },
      { capture: true, signal }
    )
    viewport.addEventListener(
      'keydown',
      (e) => {
        const delta: Record<string, Point> = {
          ArrowLeft: { x: 60, y: 0 },
          ArrowRight: { x: -60, y: 0 },
          ArrowUp: { x: 0, y: 60 },
          ArrowDown: { x: 0, y: -60 },
        }
        const d = Object.hasOwn(delta, e.key) ? delta[e.key] : null
        if (!d) return
        e.preventDefault()
        const { x, y, k } = this.view
        this.paint({ x: x + d.x, y: y + d.y, k, auto: false }, true)
      },
      { signal }
    )
  }

  get state() {
    return this.view
  }
  resize(world: Size, screen: Size, reset = false, restore?: View, padding = 40) {
    const last = this.screen
    this.screen = screen
    this.world = world
    this.padding = padding
    if (restore && !restore.auto) this.paint(restore, false)
    else if (this.view.auto || reset) this.fit(false)
    else
      this.paint(
        {
          ...this.view,
          x: this.view.x + (screen.width - last.width) / 2,
          y: this.view.y + (screen.height - last.height) / 2,
        },
        false
      )
  }
  fit(smooth = true) {
    this.paint(fitView(this.world, this.screen, this.padding), smooth)
  }
  reset() {
    this.zoom(1 / this.view.k)
  }
  zoom(factor: number, at = { x: this.screen.width / 2, y: this.screen.height / 2 }, smooth = true) {
    this.paint(zoomAt(this.view, this.clamp(factor * this.view.k), at), smooth)
  }
  center(point: Point, smooth = true, scale = this.view.k) {
    const k = this.clamp(scale)
    this.paint(
      { k, auto: false, x: this.screen.width / 2 - point.x * k, y: this.screen.height / 2 - point.y * k },
      smooth
    )
  }
  reveal(b: Box) {
    const { x, y, k } = this.view
    if (
      x + k * b.x < 0 ||
      y + k * b.y < 0 ||
      x + k * (b.x + b.w) > this.screen.width ||
      y + k * (b.y + b.h) > this.screen.height
    )
      this.center({ x: b.x + b.w / 2, y: b.y + b.h / 2 })
  }
  destroy() {
    this.lifetime.abort()
    cancelAnimationFrame(this.frame)
    this.pointers.clear()
  }
  private clamp(k: number) {
    return limit(k, Math.min(0.2, fitView(this.world, this.screen, this.padding).k), 3)
  }
  private paint(v: View, smooth: boolean) {
    const w = this.world.width * v.k,
      h = this.world.height * v.k
    const mx = Math.min(60, w / 2, this.screen.width / 2),
      my = Math.min(44, h / 2, this.screen.height / 2)
    this.view = {
      ...v,
      x: limit(v.x, mx - w, this.screen.width - mx),
      y: limit(v.y, my - h, this.screen.height - my),
    }
    const { x, y, k } = this.view
    this.plane.classList.toggle('smooth', smooth && !reduced())
    this.plane.style.transform = 'translate3d(' + x + 'px,' + y + 'px,0) scale(' + k + ')'
    this.viewport.style.setProperty('--grid', limit(19 * k, 11, 38) + 'px')
    this.viewport.style.setProperty('--offset', x + 'px ' + y + 'px')
    const emit = () => this.onChange({ world: this.world, screen: this.screen, view: this.view })
    cancelAnimationFrame(this.frame)
    if (smooth || v.auto) emit()
    else this.frame = requestAnimationFrame(emit)
  }
}
