// Width changes live for this page only. ResizeObserver on the diagram
// handles fitting the result, including during keyboard resize.
export function attachPanes(host: HTMLElement) {
  const lifetime = new AbortController()
  const signal = lifetime.signal
  const observer = new ResizeObserver((entries) => {
    for (const { target } of entries) {
      const handle = target.matches('nav') ? target.nextElementSibling : target.previousElementSibling
      handle?.setAttribute('aria-valuenow', String(target.clientWidth))
    }
  })
  for (const knob of host.querySelectorAll<HTMLElement>('.pane-grip')) {
    const left = knob.dataset.side === 'left'
    const property = left ? '--nav-width' : '--detail-width'
    const pane = (left ? knob.previousElementSibling : knob.nextElementSibling) as HTMLElement
    const sign = left ? 1 : -1
    const min = left ? 194 : 274
    const max = left ? 460 : 620
    const adjust = (width: number) =>
      host.style.setProperty(property, Math.min(max, Math.max(min, width)) + 'px')
    const reset = () => host.style.removeProperty(property)
    knob.setAttribute('aria-valuemin', String(min))
    knob.setAttribute('aria-valuemax', String(max))
    knob.setAttribute('title', 'Drag to resize · Double-click to reset')
    observer.observe(pane)
    let start = 0,
      width = 0
    knob.addEventListener(
      'pointerdown',
      (event) => {
        if (event.button !== 0) return
        start = event.clientX
        width = pane.getBoundingClientRect().width
        knob.setPointerCapture(event.pointerId)
        host.classList.add('resizing')
      },
      { signal }
    )
    knob.addEventListener(
      'pointermove',
      (event) => {
        if (!knob.hasPointerCapture(event.pointerId)) return
        adjust(width + sign * (event.clientX - start))
      },
      { signal }
    )
    knob.addEventListener('lostpointercapture', () => host.classList.remove('resizing'), { signal })
    knob.addEventListener('dblclick', reset, { signal })
    knob.addEventListener(
      'keydown',
      (e) => {
        if (e.key === 'Enter') {
          reset()
          return
        }
        if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return
        e.preventDefault()
        adjust(pane.getBoundingClientRect().width + (e.key === 'ArrowLeft' ? -16 : 16) * sign)
      },
      { signal }
    )
  }
  return () => {
    observer.disconnect()
    lifetime.abort()
  }
}
