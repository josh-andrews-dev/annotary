/* annotary site shim. Runs first in a reviewed site's page, which is served into
   <iframe sandbox="allow-scripts allow-forms"> with an opaque origin: there localStorage,
   sessionStorage and document.cookie throw SecurityError, and pushState/replaceState to another
   path throw. Each is replaced only when it throws, so a page that works unsandboxed keeps the
   real API. The approach follows the bridge/sandbox-shim idea of the Apache-2.0
   backnotprop/plannotator; this code is original. It defines no globals: after any history
   change it dispatches `cd-site-navigate` ({detail: {href}}) on window for the bridge. */
(function () {
  'use strict';

  // An in-memory Storage: same methods, values coerced to strings, lost on navigation.
  function memoryStorage() {
    const data = new Map();
    const store = {};
    const methods = {
      getItem: (k) => (data.has(String(k)) ? data.get(String(k)) : null),
      setItem: (k, v) => { data.set(String(k), String(v)); },
      removeItem: (k) => { data.delete(String(k)); },
      clear: () => { data.clear(); },
      key: (i) => { const keys = Array.from(data.keys()); return i >= 0 && i < keys.length ? keys[i] : null; },
    };
    for (const name of Object.keys(methods)) {
      Object.defineProperty(store, name, { value: methods[name] });
    }
    Object.defineProperty(store, 'length', { get: () => data.size });
    return store;
  }

  for (const name of ['localStorage', 'sessionStorage']) {
    try {
      void window[name].length;
    } catch (_) {
      try {
        const store = memoryStorage();
        Object.defineProperty(window, name, { configurable: true, get: () => store });
      } catch (_e) { /* a page that cannot have storage keeps throwing */ }
    }
  }

  // document.cookie: name=value pairs kept in memory; Max-Age<=0 or a past Expires deletes.
  try {
    void document.cookie;
  } catch (_) {
    const jar = new Map();
    try {
      Object.defineProperty(document, 'cookie', {
        configurable: true,
        get: () => Array.from(jar, ([k, v]) => (k ? k + '=' + v : v)).join('; '),
        set: (raw) => {
          const parts = String(raw).split(';');
          const first = parts.shift();
          const eq = first.indexOf('=');
          const key = (eq < 0 ? '' : first.slice(0, eq)).trim();
          const value = (eq < 0 ? first : first.slice(eq + 1)).trim();
          let expired = false;
          for (const attr of parts) {
            const [n, ...rest] = attr.split('=');
            const name = n.trim().toLowerCase();
            const val = rest.join('=').trim();
            if (name === 'max-age' && Number(val) <= 0) expired = true;
            if (name === 'expires' && Date.parse(val) <= Date.now()) expired = true;
          }
          if (expired) jar.delete(key); else jar.set(key, value);
        },
      });
    } catch (_e) { /* leave the throwing getter */ }
  }

  // History: the real call when it works; otherwise remember the state and URL in memory.
  const notify = (href) => {
    try {
      window.dispatchEvent(new CustomEvent('cd-site-navigate', { detail: { href: String(href) } }));
    } catch (_) { /* nothing listens yet */ }
  };
  let virtualHref = null;
  let memState = null;
  let useMemState = false;
  const stateDesc = Object.getOwnPropertyDescriptor(History.prototype, 'state');
  if (stateDesc && stateDesc.get) try {
    Object.defineProperty(history, 'state', {
      configurable: true,
      get() { return useMemState ? memState : stateDesc.get.call(history); },
    });
  } catch (_) { /* history.state stays the real one */ }

  function wrap(method) {
    const real = History.prototype[method];
    history[method] = function (state, title, url) {
      try {
        real.call(history, state, title, url);
        useMemState = false;
        virtualHref = null;
        notify(location.href);
        return;
      } catch (_) { /* fall back below */ }
      try {
        memState = state;
        useMemState = true;
        if (url === undefined || url === null) { notify(virtualHref || location.href); return; }
        const target = new URL(String(url), virtualHref || location.href);
        const here = new URL(location.href);
        if (target.origin === here.origin && target.pathname === here.pathname && target.search === here.search) {
          // Only the fragment differs: a real fragment change still works in the sandbox.
          virtualHref = null;
          if (target.hash !== here.hash) {
            if (method === 'replaceState') location.replace(target.href); else location.hash = target.hash;
          }
          notify(target.href);
        } else {
          virtualHref = target.href;
          notify(target.href);
        }
      } catch (_) { /* never throw into page code */ }
    };
  }
  wrap('pushState');
  wrap('replaceState');
  window.addEventListener('popstate', () => { useMemState = false; virtualHref = null; }, true);
})();
