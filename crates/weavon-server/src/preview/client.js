(() => {
  const frame = document.getElementById('preview-frame');
  const url = F === 'pdf' ? '/document.pdf' : '/content';
  const toggle = document.getElementById('wv-sync-toggle');
  const status = document.getElementById('wv-line-status');
  const LINES = ['data-source-line', 'data-source-line-end', 'data-wv-line'];
  let syncOn = true, suppressUntil = 0, scrollTimer = null, lastSent = '';
  let view = null;

  if (toggle) toggle.addEventListener('click', () => {
    syncOn = !syncOn;
    toggle.textContent = syncOn ? 'Sync: ON' : 'Sync: OFF';
    toggle.setAttribute('aria-pressed', String(syncOn));
  });
  const setLine = text => { if (status) status.textContent = 'Line ' + text; };
  const linesOf = el => {
    const start = parseInt(el.getAttribute(LINES[0]), 10);
    return [start, parseInt(el.getAttribute(LINES[1]) || start, 10)];
  };
  const sendCursor = (line, endLine, jump) => {
    if (!jump && (!syncOn || Date.now() < suppressUntil)) return;
    const key = line + ':' + endLine + ':' + jump;
    if (!jump && key === lastSent) return;
    lastSent = key;
    setLine(line);
    fetch('/cursor', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ line, endLine, source: 'preview', jump })
    }).catch(() => {});
  };

  const scrollToLine = line => {
    if (!syncOn || !line) return;
    suppressUntil = Date.now() + 400;
    setLine(line);
    try {
      const win = frame.contentWindow;
      let best = null;
      for (const el of frame.contentDocument.querySelectorAll('[data-source-line]')) {
        const [start, end] = linesOf(el);
        if (start <= line) best = { el, start, end };
        if (start <= line && line <= end) break;
      }
      if (best) {
        const span = Math.max(1, best.end - best.start);
        const ratio = Math.max(0, Math.min(1, (line - best.start) / span));
        const rect = best.el.getBoundingClientRect();
        const top = rect.top + win.scrollY + ratio * rect.height;
        win.scrollTo({ top: Math.max(0, top), behavior: 'smooth' });
        return;
      }
    } catch (_) {}
    fetch('/sourcemap').then(r => r.ok ? r.json() : null).then(map => {
      let block = null;
      for (const b of (map && map.blocks) || []) {
        if (b.startLine <= line) block = b;
        if (b.startLine <= line && line <= b.endLine) break;
      }
      if (block && block.id && !block.id.startsWith('wv-block-')) setLine(line + ' (#' + block.id + ')');
    }).catch(() => {});
  };

  // Follows the elements of one document in the frame.
  const watch = (doc, win) => {
    const visible = new Set();
    const report = () => {
      if (Date.now() < suppressUntil) return;
      let first = Infinity, last = 0;
      for (const el of visible.size ? visible : doc.querySelectorAll('[data-source-line]')) {
        const rect = el.getBoundingClientRect();
        if (rect.bottom <= 0 || rect.top >= win.innerHeight) continue;
        const [start, end] = linesOf(el);
        first = Math.min(first, start);
        last = Math.max(last, end);
      }
      if (first !== Infinity) sendCursor(first, Math.max(first, last), false);
    };
    const observer = typeof IntersectionObserver === 'undefined' ? null : new IntersectionObserver(entries => {
      for (const entry of entries) {
        if (entry.isIntersecting) visible.add(entry.target); else visible.delete(entry.target);
      }
      report();
    }, { root: null, threshold: 0.05 });
    const each = (nodes, act) => {
      for (const node of nodes) {
        if (node.nodeType !== 1) continue;
        if (node.hasAttribute(LINES[0])) act(node);
        node.querySelectorAll('[data-source-line]').forEach(act);
      }
    };
    const add = nodes => each(nodes, el => { if (observer) observer.observe(el); });
    const drop = nodes => each(nodes, el => {
      visible.delete(el);
      if (observer) observer.unobserve(el);
    });
    win.addEventListener('scroll', () => {
      if (Date.now() < suppressUntil) return;
      clearTimeout(scrollTimer);
      scrollTimer = setTimeout(report, 80);
    }, { passive: true });
    doc.addEventListener('click', event => {
      if (!event.altKey && !event.metaKey) return;
      const el = event.target && event.target.closest ? event.target.closest('[data-source-line]') : null;
      if (!el) return;
      event.preventDefault();
      const [start, end] = linesOf(el);
      if (start >= 1) sendCursor(start, Math.max(start, end), true);
    });
    add(doc.body.children);
    return { doc, each, add, drop };
  };

  // Replaces the elements from the line `from` to the line `until`. Returns
  // false when the document does not have them side by side in its body.
  const patch = change => {
    if (!view) return false;
    const { doc, each, add, drop } = view;
    const at = line => doc.body.querySelector(':scope > [data-source-line="' + line + '"]');
    const start = at(change.from), end = change.until ? at(change.until) : null;
    if (!start || (change.until && !end)) return false;
    const parsed = new DOMParser().parseFromString(change.html, 'text/html');
    if (parsed.head.childNodes.length) return false;
    const old = [];
    for (let node = start; node !== end; node = node.nextSibling) {
      if (!node) return false;
      old.push(node);
    }
    suppressUntil = Date.now() + 400;
    if (change.delta) {
      const later = [];
      for (let el = end; el; el = el.nextElementSibling) later.push(el);
      each(later, el => {
        for (const name of LINES) {
          if (el.hasAttribute(name)) el.setAttribute(name, parseInt(el.getAttribute(name), 10) + change.delta);
        }
      });
    }
    drop(old);
    for (const node of old) node.remove();
    const fresh = Array.from(parsed.body.childNodes);
    const fragment = doc.createDocumentFragment();
    fragment.append(...fresh);
    doc.body.insertBefore(fragment, end);
    add(fresh);
    return true;
  };

  // `shown` is the version of the document in the frame, `newest` the last
  // version that a message named. Changes wait while the frame loads.
  let shown = -1, newest = 0, loading = true, waiting = [];
  const load = () => {
    loading = true;
    waiting = [];
    view = null;
    frame.src = url + '?v=' + newest;
  };
  const show = change => {
    if (loading && F === 'html') { waiting.push(change); return; }
    if (change.version <= shown) return;
    if (change.type === 'patch' && change.version === shown + 1 && patch(change)) shown = change.version;
    else load();
  };
  const loadedVersion = () => {
    if (F !== 'html') return newest;
    try {
      const timing = frame.contentWindow.performance.getEntriesByType('navigation')[0].serverTiming;
      return timing.find(entry => entry.name === 'v').duration;
    } catch (_) {
      return -1;
    }
  };
  const loaded = () => {
    loading = false;
    shown = loadedVersion();
    if (F !== 'pdf') try { view = watch(frame.contentDocument, frame.contentWindow); } catch (_) {}
    const changes = waiting;
    waiting = [];
    changes.forEach(show);
  };
  frame.addEventListener('load', loaded);
  if (loadedVersion() >= 0 && F === 'html' && frame.contentDocument.readyState === 'complete') loaded();

  const receive = event => {
    try {
      const message = JSON.parse(event.data);
      if (message.type === 'scroll') return scrollToLine(message.line);
      if (message.type !== 'reload' && message.type !== 'patch') return;
      if (message.version <= newest) return;
      newest = message.version;
      show(message);
    } catch (_) {}
  };
  let opened = false;
  const connect = () => {
    const socket = new WebSocket('ws://' + location.host + '/ws?patch');
    socket.onopen = () => {
      // A server that starts again counts its versions from 0.
      if (opened) { newest = 0; load(); }
      opened = true;
    };
    socket.onmessage = receive;
    socket.onclose = () => setTimeout(connect, 500);
  };
  connect();
  if (typeof EventSource !== 'undefined') {
    const events = new EventSource('/events?patch');
    for (const name of ['reload', 'patch', 'scroll']) events.addEventListener(name, receive);
    // The page can change before the first connection.
    events.addEventListener('connected', event => {
      receive({ data: JSON.stringify({ type: 'reload', version: JSON.parse(event.data).version }) });
    });
  }
})();
