import { icons } from './dom'

export function Icon({ name, size = 15 }: { name: string; size?: number }) {
  return (
    <svg
      className="ico"
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeLinecap="round"
      strokeLinejoin="round"
      strokeWidth="1.65"
      aria-hidden="true"
    >
      <path d={icons[name] ?? icons.info} />
    </svg>
  )
}

export interface Line {
  d: string
  arrow: string
  label: string
  hot: boolean
  dim?: boolean
  dashed?: boolean
  dotted?: boolean
  arrowhead?: boolean
  restricted?: boolean
  onClick?: () => void
  onHover?: (active: boolean) => void
}

// A single pass down a directed path gives the reader a direction cue.
// No animation runs continuously, including on very dense graphs.
export function Wire({
  d,
  arrow,
  label,
  hot,
  dim,
  dashed,
  dotted,
  arrowhead,
  restricted,
  onClick,
  onHover,
}: Line) {
  const kind = dotted ? 'text' : dashed ? 'subtle' : ''
  return (
    <g
      className={['connection', hot ? 'hot' : '', dim ? 'dim' : '', restricted ? 'restricted' : ''].join(' ')}
    >
      <path className={'wire ' + kind} d={d} />
      {arrowhead && <path className="arrow" d="M-7 -3.3L0 0L-7 3.3L-5.8 0Z" transform={arrow} />}
      {hot && arrowhead && !dotted && <path d={d} className="pulse-path" pathLength="1" />}
      {onClick && (
        <path
          d={d}
          className="hit"
          onClick={onClick}
          onPointerEnter={() => onHover?.(true)}
          onPointerLeave={() => onHover?.(false)}
        >
          <title>{label}</title>
        </path>
      )}
    </g>
  )
}
