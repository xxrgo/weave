// The text inspector creates DOM nodes, never markup from the report.
export type Child = Node | string | number | boolean | null | undefined | Child[]
type Handlers = { [K in keyof HTMLElementEventMap]?: (event: HTMLElementEventMap[K]) => void }
type Props = Record<string, unknown> & { on?: Handlers }
export const $ = (id: string) => document.getElementById(id)!
const NS = 'http://www.w3.org/2000/svg'
const BLOCKED = /^(on|href$|src$|xlink:href$|srcdoc$|action$|formaction$|style$)/i

function build<T extends Element>(el: T, props: Props | null | undefined, kids: Child[]): T {
  for (const [key, value] of Object.entries(props ?? {})) {
    if (value == null || value === false) continue
    if (key === 'text') el.textContent = String(value)
    else if (key === 'on') {
      for (const [name, handler] of Object.entries(props?.on ?? {}))
        el.addEventListener(name, handler as EventListener)
    } else {
      if (BLOCKED.test(key)) throw Error('blocked attribute ' + key)
      el.setAttribute(key, value === true ? '' : String(value))
    }
  }
  const add = (child: Child): void => {
    if (child == null || child === false) return
    if (Array.isArray(child)) child.forEach(add)
    else el.appendChild(child instanceof Node ? child : document.createTextNode(String(child)))
  }
  kids.forEach(add)
  return el
}
export function h<K extends keyof HTMLElementTagNameMap>(tag: K, props?: Props | null, ...kids: Child[]) {
  return build(document.createElement(tag), props, kids)
}
export function s<K extends keyof SVGElementTagNameMap>(tag: K, props?: Props | null, ...kids: Child[]) {
  return build(document.createElementNS(NS, tag), props, kids)
}
export const icons: Record<string, string> = {
  box: 'M12 2 2 7v10l10 5 10-5V7L12 2ZM2 7l10 5 10-5M12 12v10',
  folder: 'M2 6V4h7l3 3h10v13H2V6Z',
  stack: 'm2 8 10-5 10 5-10 5L2 8Zm0 4 10 5 10-5M2 16l10 5 10-5',
  dots: 'M5 2h4v4H5zM15 2h4v4h-4zM5 12h4v4H5zM15 12h4v4h-4z',
  home: 'M3 12 12 3l9 9M5 10v11h5v-7h4v7h5V10',
  expand: 'M9 4H4v5m11-5h5v5M4 15v5h5m11-5v5h-5',
  reset: 'M4 10a8 8 0 1 1 1 7M3 4v7h7',
  arrow: 'M6 18 18 6M6 6h12v12',
  pulse: 'M2 12h6l3-8 4 16 3-8h4',
  layers: 'M3 5h18v14H3zM3 10h18M10 10v9',
  search: 'M16 16l5 5 M18 10.5A7.5 7.5 0 1 1 3 10.5a7.5 7.5 0 1 1 15 0',
  left: 'M3 4H21V20H3Z M9 4V20',
  right: 'M3 4H21V20H3Z M15 4V20',
  sun: 'M17 12a5 5 0 1 1-10 0 5 5 0 1 1 10 0M12 1v3m0 16v3M1 12h3m16 0h3M4.3 4.3l2.1 2.1m11.2 11.2 2.1 2.1M4.3 19.7l2.1-2.1M17.6 6.4l2.1-2.1',
  moon: 'M20.8 14A9 9 0 0 1 10 3.2 9 9 0 1 0 20.8 14Z',
  tree: 'M10 2h5v5h-5zM3 16h5v5H3zM16 16h5v5h-5zM12.5 7v4.5m-7 4V12h13v3.5',
  list: 'M3 5h2m4 0h12M3 12h2m4 0h12M3 19h2m4 0h12',
  branch: 'M5 4v12m3 3a3 3 0 1 1-6 0 3 3 0 1 1 6 0M21 5a3 3 0 1 1-6 0 3 3 0 1 1 6 0M18 8c0 8-13 2-13 8',
  next: 'M9 5l7 7-7 7',
  prev: 'M15 5l-7 7 7 7',
  down: 'M5 9l7 7 7-7',
  up: 'M5 15l7-7 7 7',
  more: 'M5 12h.5m6 0h.5m6 0h.5',
  plus: 'M5 12h14M12 5v14',
  minus: 'M5 12h14',
  fit: 'M9 4H4v5m11-5h5v5M4 15v5h5m11-5v5h-5',
  trace: 'M6 12h12m-6-6v12M15 3h6v6m-18 0V3h6m-6 12v6h6m6 0h6v-6',
  file: 'M5 2h9l5 5v15H5zM14 2v6h5',
  call: 'M4 5v5a4 4 0 0 0 4 4h12m-6-6 6 6-6 6',
  guard: 'M12 2l10 10-10 10L2 12zM12 8v5m0 3v.01',
  test: 'M8 3h8m-6 0v7l-6 9q-1 2 1.5 2h13q2.5 0 1.5-2l-6-9V3M8 14h8',
  code: 'M8 6l-6 6 6 6M16 6l6 6-6 6M14 3l-4 18',
  repeat: 'M3 11V8q0-3 3-3h14l-3-3m3 3-3 3M21 13v3q0 3-3 3H4l3 3m-3-3 3-3',
  pin: 'M9 3h6v6l4 6H5l4-6zM12 15v7',
  link: 'M10 6l2-2a5.66 5.66 0 1 1 8 8l-3 3m-3 3-2 2a5.66 5.66 0 1 1-8-8l3-3m1 7L16 8',
  copy: 'M9 8h11v13H9zM5 16H3V3h11v2',
  cross: 'M6 6l12 12M6 18 18 6',
  ok: 'M4 12l5 5L20 6',
  lock: 'M5 10h14v11H5zM8 10V7a4 4 0 1 1 8 0v3M12 15v2',
  collapse: 'M6 9l6-5 6 5M6 15l6 5 6-5',
  compare: 'M8 2v16M3 13l5 5 5-5M16 22V6M11 11l5-5 5 5',
  aim: 'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M16 12a4 4 0 1 1-8 0 4 4 0 1 1 8 0',
  info: 'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0M12 11v5m0-9v.01',
  keyboard: 'M2 5h20v14H2zM5 9h1m3 0h1m3 0h1m3 0h1M5 12h1m3 0h1m3 0h1m3 0h1M8 15h8',
  record: 'M5 3h14v18l-7-4-7 4z',
  route: 'M3 20h4l13-13-4-4L3 16zM13 6l4 4M13 20h8',
}
export function icon(name: string, size = 15, cls = '') {
  return s(
    'svg',
    {
      class: 'ico ' + cls,
      width: size,
      height: size,
      viewBox: '0 0 24 24',
      fill: 'none',
      stroke: 'currentColor',
      'stroke-width': 1.65,
      'stroke-linejoin': 'round',
      'stroke-linecap': 'round',
      'aria-hidden': 'true',
    },
    s('path', { d: icons[name] || icons.info })
  )
}
export function btn(
  key: string | null,
  label: string,
  click: (event: MouseEvent) => void,
  children: Child,
  cls = 'icon',
  props: Props = {}
) {
  return h(
    'button',
    {
      type: 'button',
      class: cls,
      'data-key': key,
      title: label,
      'aria-label': label,
      on: { click },
      ...props,
    },
    children
  )
}
export function keyButton(
  key: string,
  label: string,
  action: (e: MouseEvent) => void,
  glyph: string,
  extra: Props = {}
) {
  return btn(key, label, action, icon(glyph, 16), 'icon', extra)
}
export function field(name: string, value: Child, mono = false) {
  return value === null || value === undefined || value === ''
    ? null
    : [h('dt', null, name), h('dd', { class: mono ? 'mono' : '' }, value)]
}
export function byKey(key: string) {
  return document.querySelector<HTMLElement>('[data-key="' + CSS.escape(key) + '"]')
}
export function focusKey(key: string) {
  const el = byKey(key)
  if (el) el.focus({ preventScroll: true })
}
export function disclose(label: Child, content: Child, open = false, cls = '') {
  return h('details', { open }, h('summary', { class: cls }, icon('next', 12, 'chevron'), label), content)
}
export const flag = (value: unknown) => String(!!value)
export const count = (n: Child) => h('span', { class: 'count' }, n)
export const spacer = () => h('span', { class: 'spacer' })
export const sep = () => h('span', { class: 'sep' })

// The two headers share the compact version of docs/assets/weave.svg.
// At toolbar size the individual strands merge into two solid ribbons.
const letterE =
  'M215 66 H162 C162 83 172 93 187 93 Q205 93 213 78 L216 80 Q207 101 185 101 C161 101 148 86 148 66 C148 43 162 29 183 29 C203 29 215 42 215 61Z M162 61 H199 C199 41 193 33 182 33 C170 33 163 46 162 61Z'
export const wordmark = {
  viewBox: '-26 -13 468 123',
  paths: [
    {
      d: 'M-19 -3C21.2 -3 13 78 39 78C46 78 51.1 72.2 55.6 63.6L65.9 85.1C59.2 92.8 50.6 98 39 98C-7 98 2.8 17 -19 17ZM73.8 21.6C81 7.9 90.3 -3 105 -3L105 17C95.5 17 90.4 32.5 84 49.9Z',
      fill: '#c6b7ff',
    },
    {
      d: 'M36 -3C79.2 -3 72 78 101 78C130 78 119.8 -3 162 -3L162 17C138.2 17 150 98 101 98C52 98 60.8 17 36 17Z',
      fill: '#a1e5c3',
    },
    { d: letterE, transform: 'translate(5 -2)' },
    {
      d: 'M219 84 C219 70 233 66 262 57 L262 48 Q262 33 249 33 Q234 33 234 41 C244 51 224 58 224 46 Q224 29 252 29 Q277 29 277 49 V85 Q277 96 286 90 L287 93 Q282 100 273 100 Q263 100 262 90 Q250 101 237 101 C225 101 219 94 219 84Z M262 62 C242 68 234 72 234 82 Q234 93 245 93 Q254 93 262 85Z M279 31 H316 V34 Q303 35 306 43 L324 84 L341 45 Q346 35 332 34 V31 H359 V34 Q351 35 347 45 L322 100 H316 L290 43 Q287 35 279 34 Z',
      transform: 'translate(5 -2)',
    },
    { d: letterE, transform: 'translate(211 -2)' },
  ],
}

export function logo() {
  return s(
    'svg',
    { class: 'brand', viewBox: wordmark.viewBox, role: 'img', 'aria-label': 'Weave' },
    ...wordmark.paths.map((path) => s('path', path))
  )
}
