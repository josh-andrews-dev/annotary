// Renderer 1.1.1 on the real data: no link in a real Document (re-rendered on read, since the copy's
// renders are older) or in a Comment posted now resolves, as the browser parses it, to a script or
// `data:` URL. Reads each link's parsed `protocol`, so the check is the browser's, not ours.
import { test, type Page } from '@playwright/test';
import { cli, documents, expect, isSite, openDoc, shot } from '../lib';

const BAD = ['javascript:', 'vbscript:', 'data:'];

async function badLinks(page: Page, scope: string): Promise<string[]> {
  return page.evaluate(
    ([scope, bad]) =>
      Array.from(document.querySelectorAll<HTMLAnchorElement>(`${scope} a[href], ${scope} area[href]`))
        .filter((a) => (bad as string[]).includes(a.protocol))
        .map((a) => a.getAttribute('href') || ''),
    [scope, BAD] as const,
  );
}

const BODY = [
  'Links a browser would read as script: [one](java&#9;script:alert(1)) and [two](&#1;javascript:alert(1)).',
  '',
  // A literal tab: raw HTML keeps `&#10;` as text, so only a real control character tests the check.
  '<a href="java\tscript:alert(1)">three</a>',
  '',
  '![logo](data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=)',
].join('\n');

test('no link in real Documents or a new Comment resolves to a script or data URL', async ({ page }) => {
  const real = documents().filter((d) => !d.name.startsWith('verify-live') && !isSite(d.id));
  expect(real.length).toBeGreaterThan(0);

  let links = 0;
  for (const d of real.slice(0, 30)) {
    await openDoc(page, d.id);
    expect(await badLinks(page, '.cd-doc'), d.id).toEqual([]);
    links += await page.locator('.cd-doc a[href]').count();
  }

  const d = real[0];
  const posted = JSON.parse(cli(['thread', 'new', d.id, '--document', '-m', BODY, '--json', 'id'])).id;
  await openDoc(page, d.id);
  const card = page.locator(`.cd-thread[data-t="${posted}"]`).first();
  await expect(card).toContainText('three');
  await expect(card).toContainText('logo');
  expect(await badLinks(page, `.cd-thread[data-t="${posted}"]`)).toEqual([]);
  // Every link in the body is refused, so the posted Comment has none at all.
  await expect(card.locator('.cd-cbody a[href]')).toHaveCount(0);
  await card.scrollIntoViewIfNeeded();
  await shot(page, 'url-schemes-comment');

  const data = `${Math.min(real.length, 30)} Documents, ${links} links checked; posted ${posted} on ${d.id}`;
  test.info().annotations.push({ type: 'data', description: data });
  console.log(`url-schemes data: ${data}`);
});
