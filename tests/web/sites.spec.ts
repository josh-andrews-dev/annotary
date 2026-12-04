// The site review workbench in a browser (ADR 0003, D5 A): the made-up site in
// `fixtures/sites/fieldnotes/` pushed with the real CLI, shown in its sandboxed frame. Isolation
// (opaque origin, no parent, no network), Interact navigation and blocked links, Comment mode pins
// and selections, the rail's filter and cross-page jumps, Desktop | Phone, the rail toggle, live
// updates, the content session's renewal, Compare's side-by-side pages and the site's Decision
// Cards. The bridge draws its badges in a closed shadow root, so what the page sends it is read
// from a listener the test adds inside the frame. The server side is `crates/annotary/tests/web_sites.rs`.
import { test, expect, type Frame, type Page } from '@playwright/test';
import * as fs from 'node:fs';
import * as net from 'node:net';
import * as os from 'node:os';
import * as path from 'node:path';
import { execFileSync } from 'node:child_process';
import { REPO_ROOT, baseEnv, binary, cli, harness, spawnServer } from './harness';

const FIXTURE = path.join(REPO_ROOT, 'fixtures', 'sites', 'fieldnotes');

/** Copy the fixture site to a temp folder named `name` and push it with `run` (the shared server's
 *  Vault `web`, else the server's first Vault). */
function seedSite(name: string, run?: (args: string[], cwd: string) => string): { id: string; dir: string; root: string } {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'cd-web-site-'));
  const dir = path.join(root, name);
  fs.cpSync(FIXTURE, dir, { recursive: true });
  const out = run ? run(['push', `${name}/`], root) : cli(harness().owner, ['push', `${name}/`, '--vault', 'web'], root);
  const m = new RegExp(`^${name}\\t(\\S+)\\tv1`, 'm').exec(out);
  if (!m) throw new Error('push did not print the id: ' + out);
  return { id: m[1], dir, root };
}

async function openSite(page: Page, url: string, width = 1280, height = 900): Promise<Frame> {
  await page.setViewportSize({ width, height });
  await page.goto(url);
  await page.waitForSelector('.cd-app.cd-sitepage.cd-ready');
  return siteFrame(page, 'index.html');
}

/** The site's frame once it shows `file` and its bridge reported ready. */
async function siteFrame(page: Page, file: string): Promise<Frame> {
  let f: Frame | undefined;
  await expect.poll(() => {
    f = page.frames().find((x) => x !== page.mainFrame() && new URL(x.url(), 'http://x').pathname.endsWith('/' + file));
    return !!f;
  }).toBe(true);
  await expect.poll(() => f!.evaluate(() => !!(window as any).__annotarySite).catch(() => false)).toBe(true);
  await expect(page.locator('#cd-pgname')).toHaveText(file);
  return f!;
}

/** Record what the page sends the bridge (`cd-site-*` messages) inside the frame. */
async function spy(f: Frame) {
  await f.evaluate(() => {
    const w = window as any;
    w.__got = [];
    window.addEventListener('message', (e) => { if (e.source === window.parent) w.__got.push(e.data); });
  });
}
const got = (f: Frame, type: string) => f.evaluate((t) => ((window as any).__got || []).filter((m: any) => m.type === t), type);

// spec: S53-02
test('the site runs isolated on a sandbox origin: opaque, no parent, no network', async ({ page }) => {
  const port = await new Promise<number>((resolve) => {
    const s = net.createServer().listen(0, '127.0.0.1', () => { const p = (s.address() as net.AddressInfo).port; s.close(() => resolve(p)); });
  });
  const srv = await spawnServer(undefined, ['--sandbox-port', String(port)]);
  try {
    const run = (args: string[], cwd: string) => execFileSync(binary(), args, {
      env: { ...baseEnv(srv.home), ANNOTARY_TOKEN: srv.ownerToken, ANNOTARY_SERVER: srv.url }, cwd, stdio: ['ignore', 'pipe', 'pipe'],
    }).toString();
    const site = seedSite('iso-site', run);
    const f = await openSite(page, `${srv.url}/d/${site.id}`);
    expect(new URL(f.url()).port).toBe(String(port));
    expect(await f.evaluate(() => window.origin)).toBe('null');
    expect(await f.evaluate(() => { try { return String((window.parent as any).document.title); } catch { return 'blocked'; } })).toBe('blocked');
    expect(await f.evaluate(() => { try { return String(document.cookie); } catch { return 'no cookie'; } })).not.toContain('cd_session');
    const out = await f.evaluate(() => fetch('https://example.com/x.json').then(() => 'fetched', () => 'refused'));
    expect(out).toBe('refused');
    expect(await page.locator('iframe.cd-site-frame').getAttribute('sandbox')).toBe('allow-scripts allow-forms');
  } finally {
    await srv.stop();
  }
});

// spec: S53-02
test('Interact: a link inside the site opens that page with review kept; a link out is blocked', async ({ page }) => {
  const site = seedSite('nav-site');
  const f0 = await openSite(page, `${harness().url}/d/${site.id}`);
  await expect(page.locator('[data-mode="interact"]')).toHaveAttribute('aria-pressed', 'true');
  await f0.locator('nav a', { hasText: 'Pricing' }).click();
  const f = await siteFrame(page, 'pricing.html');
  expect(new URL(f.url()).searchParams.get('review')).toBe('1');
  await expect(page.locator('#cd-pgpos')).toHaveText('4 of 4');
  await page.locator('#cd-pgbtn').click();
  await expect(page.locator('.cd-pgitem[data-page="pricing.html"]')).toHaveAttribute('aria-checked', 'true');
  await page.keyboard.press('Escape');
  // The page's own script still works in Interact mode.
  await f.locator('#billing button', { hasText: 'Monthly' }).click();
  await expect(f.locator('#billing button', { hasText: 'Monthly' })).toHaveAttribute('aria-pressed', 'true');
  await f.locator('footer a', { hasText: 'Blog' }).click();
  await expect(page.locator('#cd-toast')).toContainText('External links are disabled during review.');
  expect(new URL(f.url()).pathname.endsWith('/pricing.html')).toBe(true);
  // The Page Switcher opens any page.
  await page.locator('#cd-pgbtn').click();
  await page.locator('.cd-pgitem[data-page="faq.html"]').click();
  await siteFrame(page, 'faq.html');
});

// spec: S53-03
test('Comment mode: a click pins an element, a selection pins text, the rail adds page and site Threads', async ({ page }) => {
  const site = seedSite('pin-site');
  await openSite(page, `${harness().url}/d/${site.id}`);
  await page.locator('#cd-pgbtn').click();
  await page.locator('.cd-pgitem[data-page="pricing.html"]').click();
  const f = await siteFrame(page, 'pricing.html');
  await spy(f);
  await page.locator('body').press('c');
  await expect(page.locator('[data-mode="comment"]')).toHaveAttribute('aria-pressed', 'true');
  await expect.poll(async () => (await got(f, 'cd-site-set-mode')).map((m: any) => m.mode)).toContain('comment');
  // A click on an element: a composer with its page, tag and words.
  await f.locator('#pro h3').click();
  const composer = page.locator('#cd-doc .cd-composer');
  await expect(composer).toBeVisible();
  await expect(composer.locator('.cd-quote')).toContainText('pricing.html');
  await expect(composer.locator('.cd-quote')).toContainText('<h3>');
  await expect(composer.locator('.cd-quote q')).toHaveText('Pro');
  await composer.locator('textarea').fill('Say per seat.');
  await page.keyboard.press('Control+Enter');
  await expect(page.locator('.cd-thread[data-t="t1"]:not(.cd-pending)')).toHaveAttribute('data-page', 'pricing.html');
  const t1 = JSON.parse(cli(harness().owner, ['thread', 'show', site.id, 't1', '--json']))[0];
  expect(t1.subject).toBe('html_pin');
  expect(t1.anchor.original.path).toBe('pricing.html');
  expect(t1.anchor.original.tag_name).toBe('h3');
  expect(t1.anchor.original.selector).toContain('#pro');
  // Its badge is drawn in the frame.
  await expect.poll(async () => (await got(f, 'cd-site-show-pins')).at(-1)?.pins?.map((p: any) => p.label)).toEqual(['1']);
  // A selection of text: a pin on its quote.
  await f.evaluate(() => {
    const p = document.querySelector('#team p')!;
    const r = document.createRange();
    r.setStart(p.firstChild!, 0);
    r.setEnd(p.firstChild!, 'Shared vaults'.length);
    const s = window.getSelection()!;
    s.removeAllRanges();
    s.addRange(r);
    const b = p.getBoundingClientRect();
    p.dispatchEvent(new MouseEvent('mouseup', { bubbles: true, clientX: b.left + 4, clientY: b.top + 4 }));
  });
  await expect(composer.locator('.cd-quote q')).toHaveText('Shared vaults');
  await composer.locator('textarea').fill('Plural?');
  await page.keyboard.press('Control+Enter');
  await expect(page.locator('.cd-thread[data-t="t2"]:not(.cd-pending)')).toBeVisible();
  const t2 = JSON.parse(cli(harness().owner, ['thread', 'show', site.id, 't2', '--json']))[0];
  expect(t2.anchor.original.quote.exact).toBe('Shared vaults');
  await expect.poll(async () => (await got(f, 'cd-site-show-pins')).at(-1)?.pins?.length).toBe(2);
  // The rail's buttons: the page, and the whole site.
  await page.locator('body').press('i');
  await expect(page.locator('[data-mode="interact"]')).toHaveAttribute('aria-pressed', 'true');
  await page.locator('#cd-addpage').click();
  await composer.locator('textarea').fill('The page reads long.');
  await page.keyboard.press('Control+Enter');
  await expect(page.locator('.cd-thread[data-t="t3"]:not(.cd-pending)')).toHaveAttribute('data-page', 'pricing.html');
  await page.locator('#cd-addsite').click();
  await composer.locator('textarea').fill('Ship after the pricing fixes.');
  await page.keyboard.press('Control+Enter');
  await expect(page.locator('.cd-thread.cd-doclevel[data-t="t4"]:not(.cd-pending)')).toBeVisible();
  const subject = (t: string) => JSON.parse(cli(harness().owner, ['thread', 'show', site.id, t, '--json']))[0].subject;
  expect([subject('t2'), subject('t3'), subject('t4')]).toEqual(['html_pin', 'html_page', 'document']);
});

// spec: S53-04
test('the rail filters by page; a Thread on another page opens it and scrolls to its pin', async ({ page }) => {
  const site = seedSite('jump-site');
  cli(harness().owner, ['thread', 'new', site.id, '--page', 'faq.html', '--selector', '#seats', '--quote', 'Is there a seat minimum?', '-m', 'Say three.']);
  cli(harness().owner, ['thread', 'new', site.id, '--page', 'index.html', '-m', 'Hero reads well.']);
  await openSite(page, `${harness().url}/d/${site.id}`, 1280, 420);
  // This page: the index's Thread only; All pages: both.
  await expect(page.locator('.cd-thread[data-t="t2"]')).toBeVisible();
  await expect(page.locator('.cd-thread[data-t="t1"]')).toBeHidden();
  await expect(page.locator('#cd-alln')).toHaveText('2');
  await page.locator('[data-scope="all"]').click();
  await page.locator('.cd-thread[data-t="t1"] .cd-row').click();
  const f = await siteFrame(page, 'faq.html');
  await expect.poll(() => f.evaluate(() => window.scrollY)).toBeGreaterThan(0);
  await expect(page.locator('.cd-pgitem[data-page="faq.html"] .cd-pgc')).toHaveText('1 open');
  // On the same page, a click scrolls at once.
  await spy(f);
  await f.evaluate(() => window.scrollTo(0, 0));
  await page.locator('.cd-thread[data-t="t1"] .cd-row').click();
  await expect.poll(async () => (await got(f, 'cd-site-scroll-to')).at(-1)?.selector).toBe('#seats');
  // Desktop | Phone.
  await page.locator('[data-width="phone"]').click();
  await expect.poll(async () => Math.round((await page.locator('iframe.cd-site-frame').boundingBox())!.width)).toBe(388);
  await page.locator('[data-width="desktop"]').click();
  await expect.poll(async () => (await page.locator('iframe.cd-site-frame').boundingBox())!.width).toBeGreaterThan(800);
  // ] hides and shows the rail; the frame takes the room.
  await page.locator('body').press(']');
  await expect(page.locator('#cd-wbrail')).toBeHidden();
  await expect(page.locator('#cd-railbtn')).toHaveAttribute('aria-expanded', 'false');
  await page.locator('#cd-railbtn').click();
  await expect(page.locator('#cd-wbrail')).toBeVisible();
});

for (const scheme of ['light', 'dark'] as const) {
  // spec: S53-04
  test(`390 px and ${scheme}: the rail is a sheet under the frame; nothing scrolls sideways`, async ({ page }) => {
    const site = seedSite(`narrow-site-${scheme}`);
    cli(harness().owner, ['thread', 'new', site.id, '--page', 'index.html', '-m', 'Hero reads well.']);
    await page.emulateMedia({ colorScheme: scheme });
    await openSite(page, `${harness().url}/d/${site.id}`, 390, 844);
    await expect(page.locator('#cd-wbrail')).toBeHidden();
    await page.locator('#cd-railbtn').click();
    await expect(page.locator('#cd-wbrail')).toBeVisible();
    await expect(page.locator('.cd-thread[data-t="t1"]')).toBeVisible();
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth + 1)).toBe(true);
  });
}

// spec: S53-05
test('another Member\'s pin arrives live in the rail and the frame', async ({ page }) => {
  const site = seedSite('live-site');
  const f = await openSite(page, `${harness().url}/d/${site.id}`);
  await page.waitForSelector('.cd-app.cd-live', { timeout: 10_000 });
  await spy(f);
  cli(harness().agent, ['thread', 'new', site.id, '--page', 'index.html', '--selector', '#hero', '--quote', 'Notes that stay on your own devices', '-m', 'Shorter?']);
  await expect(page.locator('.cd-thread[data-t="t1"]')).toBeVisible();
  await expect(page.locator('#cd-tabn-t')).toHaveText('1');
  await expect.poll(async () => (await got(f, 'cd-site-show-pins')).at(-1)?.pins?.map((p: any) => p.selector)).toEqual(['#hero']);
  cli(harness().owner, ['thread', 'reply', site.id, 't1', '--resolve', '-m', 'Done.']);
  await expect(page.locator('#cd-tabn-t')).toHaveText('0');
  await expect.poll(async () => (await got(f, 'cd-site-show-pins')).at(-1)?.pins?.length).toBe(0);
});

// spec: S53-05
test('a frame that is ready before the page\'s script starts still gets the live pins', async ({ page }) => {
  // The page's scripts start on their first animation frame; hold that until the frame's bridge has
  // announced itself, which is the order a slow parent and a fast frame load in.
  await page.addInitScript(() => {
    if (window !== window.top) return;
    let seen = false;
    const held: FrameRequestCallback[] = [];
    const raf = window.requestAnimationFrame.bind(window);
    window.addEventListener('message', (e) => {
      if (seen || !e.data || e.data.type !== 'cd-site-ready') return;
      seen = true;
      setTimeout(() => held.splice(0).forEach((cb) => raf(cb)), 50);
    }, true);
    window.requestAnimationFrame = (cb) => { if (seen) return raf(cb); held.push(cb); return 0; };
  });
  const site = seedSite('late-site');
  const f = await openSite(page, `${harness().url}/d/${site.id}`);
  await page.waitForSelector('.cd-app.cd-live', { timeout: 10_000 });
  await spy(f);
  cli(harness().agent, ['thread', 'new', site.id, '--page', 'index.html', '--selector', '#hero', '--quote', 'Notes that stay on your own devices', '-m', 'Shorter?']);
  await expect(page.locator('.cd-thread[data-t="t1"]')).toBeVisible();
  await expect.poll(async () => (await got(f, 'cd-site-show-pins')).at(-1)?.pins?.map((p: any) => p.selector)).toEqual(['#hero']);
});

// spec: S53-06
test('the content session is renewed before it expires and the page reopens on the new one', async ({ page }) => {
  const site = seedSite('renew-site');
  await page.clock.install();
  await openSite(page, `${harness().url}/d/${site.id}`);
  const before = await page.locator('iframe.cd-site-frame').getAttribute('src');
  const renewed = page.waitForRequest((r) => r.method() === 'POST' && r.url().endsWith(`/api/v1/docs/${site.id}/content-session`));
  await page.clock.fastForward('14:00');
  expect((await renewed).postDataJSON()).toEqual({ version: 1 });
  await expect.poll(() => page.locator('iframe.cd-site-frame').getAttribute('src')).not.toBe(before);
  const after = (await page.locator('iframe.cd-site-frame').getAttribute('src'))!;
  expect(after).toMatch(/\/index\.html\?review=1$/);
  await siteFrame(page, 'index.html');
});

// spec: S53-07
test('Compare shows one page of both Versions side by side', async ({ page }) => {
  const site = seedSite('cmp-site');
  fs.writeFileSync(path.join(site.dir, 'pricing.html'), fs.readFileSync(path.join(site.dir, 'pricing.html'), 'utf8').replace('$19', '$21'));
  fs.writeFileSync(path.join(site.dir, 'changelog.html'), '<!doctype html><title>Changelog</title><h1>Changelog</h1>');
  cli(harness().owner, ['push', 'cmp-site/'], site.root);
  await page.goto(`${harness().url}/d/${site.id}/diff?from=1&to=2`);
  await page.waitForSelector('.cd-app.cd-diffpage.cd-ready');
  await expect(page.locator('#cd-dxfiles')).toContainText('changelog.html');
  const sides = page.locator('.cd-dxside');
  await expect(sides).toHaveCount(2);
  // It opens on the first page that changed: v1 has none.
  await expect(page.locator('#cd-dxpage')).toHaveValue('changelog.html');
  await expect(sides.nth(0).locator('.cd-dxgone')).toHaveText("This page isn't in v1.");
  await page.locator('#cd-dxpage').selectOption('pricing.html');
  await expect(sides.nth(0).locator('.cd-dxgone')).toBeHidden();
  const price = (n: number) => page.frameLocator(`.cd-dxside >> nth=${n} >> iframe`).locator('#pro .price');
  await expect(price(0)).toHaveText('$19');
  await expect(price(1)).toHaveText('$21');
  expect(await sides.nth(0).locator('iframe').getAttribute('sandbox')).toBe('allow-scripts allow-forms');
});

// spec: S54-04
test('a site\'s Decisions tab: the same cards, a page chip that opens the page, a page Thread to discuss', async ({ page }) => {
  const site = seedSite('dec-site');
  await openSite(page, `${harness().url}/d/${site.id}`);
  await expect(page.locator('#cd-qopen')).toHaveText('Decisions 0/3');
  await page.locator('#cd-qopen').click();
  await expect(page.locator('#cd-tab-dec')).toHaveAttribute('aria-selected', 'true');
  await expect(page.locator('#cd-wbthreads')).toBeHidden();
  const d2 = page.locator('.cd-dcard[data-q="D2"]');
  await expect(d2.locator('.cd-dtitle')).toHaveText('Default billing toggle');
  await expect(d2.locator('.cd-dopt[data-o="B"] .cd-ddesc')).toHaveText('Shows $24/mo first; lower sticker shock');
  await d2.locator('.cd-dpage').click();
  await siteFrame(page, 'pricing.html');
  await expect(page.locator('#cd-route')).toHaveText('#billing');
  await d2.locator('.cd-dopt[data-o="B"]').click();
  await expect(d2.locator('.cd-dstate')).toHaveText('Answered: B');
  await expect(page.locator('#cd-tabn-d')).toHaveText('1/3');
  await expect(page.locator('#cd-qopen')).toHaveText('Decisions 1/3');
  await expect.poll(() => cli(harness().owner, ['show', site.id]).split('\n').find((l) => l.startsWith('questions:'))).toBe('questions: D1=- D2=B D3=-');
  // Discuss in Thread: a page Thread on the Question's page, carrying its key.
  await d2.locator('.cd-ddiscuss').click();
  await expect(page.locator('#cd-tab-threads')).toHaveAttribute('aria-selected', 'true');
  const composer = page.locator('#cd-doc .cd-composer');
  await composer.locator('textarea').fill('Why monthly?');
  await page.keyboard.press('Control+Enter');
  await expect(page.locator('.cd-thread[data-t="t1"]:not(.cd-pending)')).toHaveAttribute('data-page', 'pricing.html');
  const t1 = JSON.parse(cli(harness().owner, ['thread', 'show', site.id, 't1', '--json']))[0];
  expect([t1.subject, t1.question, t1.anchor.original.path]).toEqual(['html_page', 'D2', 'pricing.html']);
});

// spec: S53-02
test('the frame cannot steer the page: an unknown path or route is ignored, and it cannot turn Comment mode on', async ({ page }) => {
  const site = seedSite('steer-site');
  const f = await openSite(page, `${harness().url}/d/${site.id}`);
  const post = (m: object) => f.evaluate((m) => window.parent.postMessage(Object.assign({ v: 1 }, m), '*'), m);
  // A path outside the Version's pages keeps the last page, and a route is only a #fragment.
  await post({ type: 'cd-site-page-change', path: '../../settings', route: '?review=0', title: '' });
  await post({ type: 'cd-site-page-change', path: 'not-a-page.html', route: 'javascript:x', title: '' });
  await page.locator('#cd-pgbtn').click();
  await page.locator('.cd-pgitem[data-page="faq.html"]').click();
  const faq = await siteFrame(page, 'faq.html');
  await faq.evaluate(() => window.parent.postMessage({ type: 'cd-site-page-change', v: 1, path: null, route: '' }, '*'));
  await page.waitForTimeout(200);
  await expect(page.locator('#cd-pgname')).toHaveText('faq.html');
  await page.locator('#cd-pgbtn').click();
  await page.locator('.cd-pgitem[data-page="index.html"]').click();
  await siteFrame(page, 'index.html');
  await page.waitForTimeout(200);
  await expect(page.locator('#cd-pgname')).toHaveText('index.html');
  await expect(page.locator('#cd-route')).toBeHidden();
  await page.locator('#cd-addpage').click();
  await page.locator('#cd-doc .cd-composer textarea').fill('Still the index.');
  await page.keyboard.press('Control+Enter');
  await expect(page.locator('.cd-thread[data-t="t1"]:not(.cd-pending)')).toHaveAttribute('data-page', 'index.html');
  // Entering Comment mode is the page's, so a pin from Interact mode opens nothing.
  await post({ type: 'cd-site-mode', mode: 'comment' });
  await post({ type: 'cd-site-pin', pin: { path: 'index.html', selector: '#hero', tag_name: 'h1', text: 'x', point: { x: 1, y: 1 }, quote: { exact: 'x' } } });
  await page.waitForTimeout(200);
  await expect(page.locator('[data-mode="comment"]')).toHaveAttribute('aria-pressed', 'false');
  await expect(page.locator('#cd-doc .cd-composer')).toHaveCount(0);
  // In Comment mode a pin still names only a page of the Version and a #fragment route.
  await page.locator('[data-mode="comment"]').click();
  await post({ type: 'cd-site-pin', pin: { path: '../../settings', route: '?review=0', selector: '#hero', tag_name: 'h1', text: 'Notes', point: { x: 1, y: 1 }, quote: { exact: 'Notes' } } });
  const composer = page.locator('#cd-doc .cd-composer');
  await expect(composer.locator('.cd-quote .cd-kind')).toHaveText('index.html');
  await composer.locator('textarea').fill('Pinned from a spoofed path.');
  await page.keyboard.press('Control+Enter');
  await expect(page.locator('.cd-thread[data-t="t2"]:not(.cd-pending)')).toHaveAttribute('data-page', 'index.html');
  const t2 = JSON.parse(cli(harness().owner, ['thread', 'show', site.id, 't2', '--json']))[0];
  expect([t2.anchor.original.path, t2.anchor.original.route ?? null]).toEqual(['index.html', null]);
  // Escape in the frame still leaves Comment mode.
  await f.locator('body').press('Escape');
  await expect(page.locator('[data-mode="interact"]')).toHaveAttribute('aria-pressed', 'true');
});

// spec: S54-04
test('Discuss in Thread on a Question of another page opens that page, and its Thread stays in view', async ({ page }) => {
  const site = seedSite('disc-site');
  await openSite(page, `${harness().url}/d/${site.id}`);
  await page.locator('#cd-qopen').click();
  await page.locator('.cd-dcard[data-q="D3"] .cd-ddiscuss').click();
  await siteFrame(page, 'pricing.html');
  await page.locator('#cd-doc .cd-composer textarea').fill('Why three seats?');
  await page.keyboard.press('Control+Enter');
  await expect(page.locator('.cd-thread[data-t="t1"]:not(.cd-pending)')).toBeVisible();
  // Back on the index, a second Discuss goes to pricing.html again and opens the reply there.
  await page.locator('#cd-pgbtn').click();
  await page.locator('.cd-pgitem[data-page="index.html"]').click();
  await siteFrame(page, 'index.html');
  await page.locator('#cd-qopen').click();
  await page.locator('.cd-dcard[data-q="D3"] .cd-ddiscuss').click();
  await siteFrame(page, 'pricing.html');
  await expect(page.locator('.cd-thread[data-t="t1"] .cd-editor-reply')).toBeVisible();
});

// #103: a Decision chip for a #fragment of the page already shown keeps the frame ready, so pin
// jumps and pins keep working on that page.
test('same-page hash Decision chip keeps ready=true and pin jumps working', async ({ page }) => {
  const site = seedSite('samepage-hash-site');
  cli(harness().owner, [
    'thread', 'new', site.id,
    '--page', 'pricing.html',
    '--selector', '#pro h3',
    '--quote', 'Pro',
    '-m', 'Check pro tier',
  ]);

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`${harness().url}/d/${site.id}`);
  await page.waitForSelector('.cd-app.cd-sitepage.cd-ready');
  await siteFrame(page, 'index.html');

  // Navigate to pricing.html so cd-site-ready fires after site.js boots
  await page.locator('#cd-pgbtn').click();
  await page.locator('.cd-pgitem[data-page="pricing.html"]').click();
  const f = await siteFrame(page, 'pricing.html');
  await spy(f);

  // Baseline: clicking the pin card sends cd-site-scroll-to (count = 1)
  await page.locator('.cd-thread[data-t="t1"] .cd-row').click();
  await expect.poll(async () => (await got(f, 'cd-site-scroll-to')).length).toBe(1);

  // Open Decisions tab and click D2's same-page hash chip ("pricing.html#billing")
  await page.locator('#cd-tab-dec').click();
  await page.locator('.cd-dpage[data-page="pricing.html#billing"]').click();
  await expect(page.locator('#cd-route')).toHaveText('#billing');

  // Confirm iframe did not reload
  expect((await got(f, 'cd-site-scroll-to')).length).toBe(1);

  // Switch back to Threads tab and click the pin card again: should send a 2nd scroll-to
  await page.locator('#cd-tab-threads').click();
  await page.locator('.cd-thread[data-t="t1"] .cd-row').click();
  await expect.poll(async () => (await got(f, 'cd-site-scroll-to')).length, { timeout: 1500 }).toBe(2);
});

// #103: the same chip in the minutes before a renewal, when the renewal fails: the frame is not
// reloaded, so it stays ready.
test('same-page hash Decision chip keeps pin jumps working when the renewal before it fails', async ({ page }) => {
  const site = seedSite('samepage-renew-site');
  cli(harness().owner, ['thread', 'new', site.id, '--page', 'pricing.html', '--selector', '#pro h3', '--quote', 'Pro', '-m', 'Check pro tier']);
  await page.clock.install();
  await openSite(page, `${harness().url}/d/${site.id}`);
  await page.locator('#cd-pgbtn').click();
  await page.locator('.cd-pgitem[data-page="pricing.html"]').click();
  const f = await siteFrame(page, 'pricing.html');
  await spy(f);
  await page.locator('.cd-thread[data-t="t1"] .cd-row').click();
  await expect.poll(async () => (await got(f, 'cd-site-scroll-to')).length).toBe(1);

  // Inside the two minutes before the scheduled renewal, with the renewal refused.
  await page.route(`**/api/v1/docs/${site.id}/content-session`, (r) => r.fulfill({ status: 500, body: '{}' }));
  await page.clock.fastForward('12:00');
  const refused = page.waitForResponse((r) => r.request().method() === 'POST' && r.url().endsWith(`/api/v1/docs/${site.id}/content-session`));
  await page.locator('#cd-tab-dec').click();
  await page.locator('.cd-dpage[data-page="pricing.html#billing"]').click();
  expect((await refused).status()).toBe(500);
  await expect(page.locator('#cd-route')).toHaveText('#billing');
  // The failed renewal has settled: the frame moved to the fragment on the same session.
  await expect.poll(() => f.url()).toContain('#billing');

  await page.locator('#cd-tab-threads').click();
  await page.locator('.cd-thread[data-t="t1"] .cd-row').click();
  await expect.poll(async () => (await got(f, 'cd-site-scroll-to')).length, { timeout: 1500 }).toBe(2);
});
