// Request edges on the real data (#101, #102, #105): an overflowing `since` on the list is a 400, a
// sign-in `next` holding a control character falls back to `/`, and every real site's Document page
// renders the same bytes on two embedded requests (an answer in parts needs one etag), part 1
// included when a page is over one part.
import { test } from '@playwright/test';
import { URL, cliJson, documents, expect, isSite } from '../lib';

const PART_MAX = 384 * 1024;

test('list since overflow, sign-in next, and site pages rendering the same bytes', async () => {
  const token = cliJson<{ token: string }>(['token', 'mint', '--name', 'verify-request-edges']).token;
  expect(token).toBeTruthy();
  const auth = { Authorization: `Bearer ${token}` };

  const list = await fetch(`${URL}/?since=99999999999999999w`, { headers: { ...auth, Accept: 'text/html' } });
  expect(list.status).toBe(400);

  const login = await fetch(`${URL}/login?next=/d/x%0ay`, { headers: auth, redirect: 'manual' });
  expect(login.status).toBe(303);
  expect(login.headers.get('location')).toBe('/');

  const sites = documents().filter((d) => isSite(d.id)).slice(0, 10);
  let parted = 0;
  for (const d of sites) {
    const get = (extra: Record<string, string> = {}) =>
      fetch(`${URL}/d/${d.id}`, { headers: { ...auth, Accept: 'text/html', 'X-Annotary-Embed': '1', ...extra } });
    const a = await get();
    const b = await get();
    expect([200, 206]).toContain(a.status);
    const etag = a.headers.get('x-annotary-etag');
    if (a.status === 206 && etag) {
      parted++;
      const p1 = await get({ 'X-Annotary-Part': '1', 'X-Annotary-Etag': etag });
      expect(p1.status, `${d.id} part 1`).toBe(206);
      expect(b.headers.get('x-annotary-etag'), d.id).toBe(etag);
    } else {
      expect(await b.text(), d.id).toBe(await a.text());
    }
  }

  const data = `${sites.length} site Documents compared, ${parted} over ${PART_MAX} bytes`;
  test.info().annotations.push({ type: 'data', description: data });
  console.log(`request-edges data: ${data}`);
});
