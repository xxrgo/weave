import { load } from './data'
import { mountReport } from './report'
import { $, h } from './dom'

const data = load()
if (data.reports) mountReport(data)
else
  $('app').replaceChildren(
    h(
      'section',
      { class: 'quiet', role: 'alert' },
      h('h1', null, 'Weave'),
      h('p', null, 'The embedded report could not be read. Generate a fresh copy with the Weave CLI.')
    )
  )
