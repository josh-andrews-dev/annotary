// A site whose frame is ready before the review page's script starts still gets live pins (#114):
// the page's first animation frame is held until the frame's bridge has announced itself, then a
// pin Thread made with the CLI must reach the frame without a reload.
import { test } from '@playwright/test';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { cli, cliJson, documents, expect } from '../lib';

const FIXTURE = path.join(__dirname, '..', '..', 'fixtures', 'sites', 'fieldnotes');

test('a frame that was ready first still gets the live pins', async ({ page }) => {
  const vault = (JSON.parse(cli(['list', '--json', 'id,vault']) || '[]')[0] ?? { vault: undefined }).vault as string | undefined;
  expect(documents().length).toBeGreaterThan(0);
  const root = fs.mkdtempSync(path.join(process.env.VERIFY_TMP!, 'site-ready-'));
  const dir = path.join(root, 'verify-ready-first');
  fs.cpSync(FIXTURE, dir, { recursive: true });
  const id = cliJson<{ id: string }>(['push', dir + '/', ...(vault ? ['--vault', vault] : [])]).id;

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
  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`/d/${id}`);
  await page.waitForSelector('.cd-app.cd-sitepage.cd-ready.cd-live', { timeout: 15_000 });
  let f = page.frames().find((x) => x !== page.mainFrame() && x.url().includes('/index.html'));
  await expect.poll(() => {
    f = page.frames().find((x) => x !== page.mainFrame() && x.url().includes('/index.html'));
    return f ? f.evaluate(() => !!(window as any).__annotarySite).catch(() => false) : false;
  }).toBe(true);
  await f!.evaluate(() => {
    const w = window as any;
    w.__got = [];
    window.addEventListener('message', (e) => { if (e.source === window.parent) w.__got.push(e.data); });
  });
  cli(['thread', 'new', id, '--page', 'index.html', '--selector', '#hero', '--quote', 'Notes that stay on your own devices', '-m', 'Shorter?']);
  await expect(page.locator('.cd-thread[data-t="t1"]')).toBeVisible();
  await expect.poll(() => f!.evaluate(() => ((window as any).__got || [])
    .filter((m: any) => m.type === 'cd-site-show-pins').at(-1)?.pins?.map((p: any) => p.selector))).toEqual(['#hero']);
});
