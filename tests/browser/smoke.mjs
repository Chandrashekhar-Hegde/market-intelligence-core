// The web app is the GPUI app compiled to WebAssembly and painted on a canvas, so this checks
// that it starts in real browsers rather than inspecting the DOM:
//   node smoke.mjs <url> [screenshot-dir]      (GM_ACCESS_TOKEN signs in to a gated server)
// It fails on any page error, on a loader that reports a failed start, on no canvas, or when the
// app never calls the API.
import { chromium, webkit } from 'playwright'

const url = process.argv[2] ?? 'http://127.0.0.1:8000/'
const out = process.argv[3]
const token = process.env.GM_ACCESS_TOKEN
// Headless Chromium has no GPU: WebGL2 through SwiftShader.
const engines = [
  ['chromium', chromium, ['--enable-unsafe-swiftshader', '--use-angle=swiftshader', '--ignore-gpu-blocklist']],
  ['webkit', webkit, []],
].filter(([name]) => !process.env.GM_SMOKE_ENGINES || process.env.GM_SMOKE_ENGINES.split(',').includes(name))

let failed = false
for (const [name, engine, args] of engines) {
  const browser = await engine.launch({ args })
  const context = await browser.newContext({
    viewport: { width: 1360, height: 900 },
    extraHTTPHeaders: token ? { Authorization: `Bearer ${token}` } : {},
  })
  const page = await context.newPage()
  const errors = []
  const api = []
  // WebKit reports a fetch cancelled by a reload or Back as "… due to access control checks".
  // The app polls every few seconds, so one is in flight at each navigation below: those are
  // cancellations, not errors, and only while navigating are they ignored.
  let navigating = false
  page.on('pageerror', (e) => {
    if (navigating && /access control checks/.test(e.message)) return
    errors.push(e.message)
  })
  const navigate = async (go) => {
    navigating = true
    await go()
    await page.waitForTimeout(1_500)
    navigating = false
  }
  page.on('response', (r) => { if (r.url().includes('/api/v1/')) api.push(r.status()) })
  await page.goto(url)
  // The loader removes itself once the app runs, or turns into an error message.
  await page.waitForFunction(() => !document.querySelector('#loading:not(.error)'), null, { timeout: 60_000 })
  const loaderError = await page.locator('#loading.error').textContent().catch(() => null)
  await page.waitForTimeout(8_000)
  const canvases = await page.locator('canvas').count()
  // (70, 383) is How it works, the sidebar's tenth item (rows 36 px apart; 0.39 removed Markets,
  // Your mix, Holdings and Compare above it and added My trades; 0.42 added Live).
  // A plain wheel scrolls the page. How it works is static and always longer than the window, so
  // the check doesn't depend on live data having arrived.
  await page.mouse.click(70, 383)
  await page.waitForTimeout(1500)
  await page.mouse.move(600, 600)
  const before = await page.screenshot()
  await page.mouse.wheel(0, 600)
  await page.waitForTimeout(800)
  let scrolled = !before.equals(await page.screenshot())
  // docs/FAILURES.md 9b: a slow runner can miss the first frame; wait, then try the wheel once more.
  if (!scrolled) {
    await page.waitForTimeout(1500)
    await page.mouse.wheel(0, 600)
    await page.waitForTimeout(1500)
    scrolled = !before.equals(await page.screenshot())
  }
  // A pinch arrives as Ctrl + wheel: the app zooms its chart, the browser must not zoom the page.
  await page.mouse.move(700, 500)
  await page.keyboard.down('Control')
  await page.mouse.wheel(0, -300)
  await page.keyboard.up('Control')
  await page.waitForTimeout(500)
  const scale = await page.evaluate(() => window.visualViewport?.scale ?? 1)
  if (out) await page.screenshot({ path: `${out}/smoke-${name}.png` })
  // Routing: the address names the screen; a reload reopens it; Back returns to the last one.
  // The app syncs the address once a second, so each check waits a little longer than that.
  const hash = () => page.evaluate(() => location.hash)
  const routes = []
  const opened = await hash()
  if (opened !== '#/guide') routes.push(`after opening How it works the address is "${opened}", not #/guide`)
  await navigate(() => page.goto(new URL('#/plan', url).href))
  await navigate(() => page.reload())
  await page.waitForFunction(() => !document.querySelector('#loading:not(.error)'), null, { timeout: 60_000 })
  await page.waitForTimeout(4_000)
  const reloaded = await hash()
  if (reloaded !== '#/plan') routes.push(`a reload on #/plan ended on "${reloaded}"`)
  await page.mouse.click(70, 383)
  await page.waitForTimeout(2_500)
  const moved = await hash()
  if (moved !== '#/guide') routes.push(`the sidebar didn't move the address to #/guide ("${moved}")`)
  await navigate(() => page.goBack())
  await page.waitForTimeout(3_000)
  const back = await hash()
  if (back !== '#/plan') routes.push(`Back ended on "${back}", not #/plan (the app must follow, not rewrite it)`)
  const problems = [
    ...errors.map((e) => `page error: ${e}`),
    ...(loaderError ? [`loader: ${loaderError}`] : []),
    ...(canvases === 0 ? ['no canvas'] : []),
    ...(api.length === 0 ? ['the app made no API calls'] : []),
    ...(scale !== 1 ? [`the browser zoomed the page (scale ${scale})`] : []),
    ...(!scrolled ? ['a plain wheel did not scroll the page'] : []),
    ...routes,
  ]
  console.log(`${name}: ${problems.length ? problems.join('; ') : 'ok'} (canvas ${canvases}, API calls ${api.length})`)
  failed ||= problems.length > 0
  await browser.close()
}
process.exit(failed ? 1 : 0)
