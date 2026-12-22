// Only used while compiling the CLI. Neither the browser nor Rust resolves
// asset paths at runtime. Build output belongs in Cargo's target directory.
import { build } from 'esbuild'
import { readFile, writeFile, mkdir } from 'node:fs/promises'
import { join } from 'node:path'

const destination = process.argv[2]
if (!destination) throw Error('Pass an output directory for the Workbench')

const text = (path) => readFile(path, 'utf8')
const { outputFiles } = await build({
  entryPoints: ['ui/main.ts', 'ui/project.tsx', 'ui/workbench.css'],
  bundle: true,
  target: 'es2022',
  format: 'iife',
  minify: true,
  write: false,
  outdir: destination,
  loader: { '.woff2': 'dataurl' },
  legalComments: 'none', // Full notices travel inside the page.
  charset: 'utf8',
})
const template = await text('src/workbench.html')
const asset = (suffix) => outputFiles.find((file) => file.path.endsWith(suffix)).text
await mkdir(destination, { recursive: true })
for (const [file, entry] of [
  ['workbench', 'main'],
  ['project', 'project'],
]) {
  const map = file === 'project'
  const assets = {
    STYLE: asset('.css'),
    SCRIPT: asset(entry + '.js'),
    NOTICES: (await text('LICENSE')) + '\n' + (await text('docs/third-party.md')),
    WORKER: map ? await text('node_modules/elkjs/lib/elk-worker.min.js') : '',
  }
  for (const value of Object.values(assets)) {
    if (/<\/(?:script|style)\b|__WEAVE_DATA__/i.test(value))
      throw Error('Unexpected delimiter in a Workbench asset')
  }
  // Only the map may start the bundled worker. No script or worker URLs
  // come from evidence. Keep finding reports small on disk and at startup.
  const shell = map
    ? template
        .replace("worker-src 'none'", 'worker-src blob:')
        .replace(
          '<script>__SCRIPT__',
          '<script type="text/plain" id="layout-worker">__WORKER__</script>\n<script>__SCRIPT__'
        )
    : template
  const page = shell.replace(/__(STYLE|SCRIPT|NOTICES|WORKER)__/g, (_, key) => assets[key])
  if (page.split('__WEAVE_DATA__').length !== 2) throw Error('Expected one inert report')
  await writeFile(join(destination, file + '.html'), page)
}
