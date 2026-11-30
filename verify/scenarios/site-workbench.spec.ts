// The site review workbench and Decision Cards on the real data: the made-up 4-page site in
// `fixtures/sites/fieldnotes/` is pushed into one of the copy's Vaults and reviewed in the browser:
// the frame is sandboxed and opaque, Interact follows a link with review kept, Comment pins an
// element, a Thread on another page opens it, a Decision is answered with a note, Compare shows
// both Versions side by side, and the list marks the site.
import { test } from '@playwright/test';
import * as fs from 'node:fs';
import * as path from 'node:path';
import { cli, cliJson, documents, expect, shot } from '../lib';

const FIXTURE = path.join(__dirname, '..', '..', 'fixtures', 'sites', 'fieldnotes');

test('a multi-page site is reviewed in the workbench, answered and compared', async ({ page }) => {
  const vault = (JSON.parse(cli(['list', '--json', 'id,vault']) || '[]')[0] ?? { vault: undefined }).vault as string | undefined;
  expect(documents().length).toBeGreaterThan(0);
  const root = fs.mkdtempSync(path.join(process.env.VERIFY_TMP!, 'site-'));
  const dir = path.join(root, 'verify-fieldnotes');
  fs.cpSync(FIXTURE, dir, { recursive: true });
  const pushed = cliJson<{ id: string; version: number }>(['push', dir + '/', ...(vault ? ['--vault', vault] : [])]);
  const id = pushed.id;
  expect(cli(['show', id])).toContain('questions: D1=- D2=- D3=-');

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(`/d/${id}`);
  await page.waitForSelector('.cd-app.cd-sitepage.cd-ready');
  const frameOn = async (file: string) => {
    await expect(page.locator('#cd-pgname')).toHaveText(file);
    const f = page.frames().find((x) => x !== page.mainFrame() && x.url().includes('/' + file));
    expect(f).toBeTruthy();
    await expect.poll(() => f!.evaluate(() => !!(window as any).__annotarySite).catch(() => false)).toBe(true);
    return f!;
  };
  let f = await frameOn('index.html');
  expect(await page.locator('iframe.cd-site-frame').getAttribute('sandbox')).toBe('allow-scripts allow-forms');
  expect(await f.evaluate(() => window.origin)).toBe('null');
  expect(await f.evaluate(() => fetch('https://example.com/').then(() => 'fetched', () => 'refused'))).toBe('refused');

  // Interact: a link opens the page with review kept.
  await f.locator('nav a', { hasText: 'Pricing' }).click();
  f = await frameOn('pricing.html');
  expect(new URL(f.url()).searchParams.get('review')).toBe('1');
  // Comment: a click pins the Pro plan.
  await page.locator('[data-mode="comment"]').click();
  await f.locator('#pro h3').click();
  await page.locator('#cd-doc .cd-composer textarea').fill('Say per seat.');
  await page.keyboard.press('Control+Enter');
  await expect(page.locator('.cd-thread[data-t="t1"]:not(.cd-pending)')).toHaveAttribute('data-page', 'pricing.html');
  await page.locator('[data-mode="interact"]').click();
  await shot(page, 'site-workbench');

  // A Thread on another page opens it.
  cli(['thread', 'new', id, '--page', 'faq.html', '--selector', '#seats', '--quote', 'Is there a seat minimum?', '-m', 'Say three.']);
  await page.locator('[data-scope="all"]').click();
  await page.locator('.cd-thread[data-t="t2"] .cd-row').click();
  await frameOn('faq.html');

  // A Decision answered with a note.
  await page.locator('#cd-qopen').click();
  const d3 = page.locator('.cd-dcard[data-q="D3"]');
  await d3.locator('.cd-dopt[data-o="other"]').click();
  await d3.locator('textarea').fill('Two seats, then per seat.');
  await d3.locator('.cd-dsave').click();
  await expect(d3.locator('.cd-dnotes li')).toContainText('Two seats, then per seat.');
  await page.locator('.cd-dcard[data-q="D2"] .cd-dopt[data-o="A"]').click();
  await expect.poll(() => cli(['show', id])).toContain('questions: D1=- D2=A D3=other');
  await shot(page, 'site-decisions');
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.setViewportSize({ width: 390, height: 844 });
  await shot(page, 'site-phone-dark');
  await page.emulateMedia({ colorScheme: 'light' });
  await page.setViewportSize({ width: 1280, height: 900 });

  // A second Version (pull writes the Answers into annotary.questions.json), then Compare.
  cli(['pull', id, '--out', root, '--force']);
  expect(fs.readFileSync(path.join(dir, 'annotary.questions.json'), 'utf8')).toContain('"decided"');
  fs.writeFileSync(path.join(dir, 'pricing.html'), fs.readFileSync(path.join(dir, 'pricing.html'), 'utf8').replace('$19', '$21'));
  expect(cli(['push', dir + '/', '-m', 'raise Pro'])).toContain('\tv2');
  await page.goto(`/d/${id}/diff?from=1&to=2`);
  await page.waitForSelector('.cd-app.cd-diffpage.cd-ready');
  await expect(page.locator('#cd-dxpage')).toHaveValue('pricing.html');
  await expect(page.frameLocator('.cd-dxside >> nth=0 >> iframe').locator('#pro .price')).toHaveText('$19');
  await expect(page.frameLocator('.cd-dxside >> nth=1 >> iframe').locator('#pro .price')).toHaveText('$21');
  await shot(page, 'site-compare');

  // The list marks it.
  await page.goto('/?name=verify-fieldnotes');
  await expect(page.locator('.cd-docrow', { hasText: 'verify-fieldnotes' })).toContainText('Site · 4 pages');
});
