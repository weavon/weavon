(() => {
  const frame = document.getElementById('preview-frame');
  const url = F === 'pdf' ? '/document.pdf' : '/content';
  const toggle = document.getElementById('wv-sync-toggle');
  const status = document.getElementById('wv-line-status');
  const LINES = ['data-source-line', 'data-source-line-end', 'data-wv-line'];
  let syncOn = true, suppressUntil = 0, lastSent = '';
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

  const watch = (doc, win) => {
    const visible = new Set();
    const listeners = new AbortController();
    const { signal } = listeners;
    let scrollTimer = null;
    const report = () => {
      if (signal.aborted || Date.now() < suppressUntil) return;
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
    }, { passive: true, signal });
    doc.addEventListener('click', event => {
      if (!event.altKey && !event.metaKey) return;
      const el = event.target && event.target.closest ? event.target.closest('[data-source-line]') : null;
      if (!el) return;
      event.preventDefault();
      const [start, end] = linesOf(el);
      if (start >= 1) sendCursor(start, Math.max(start, end), true);
    }, { signal });
    add(doc.body.children);
    const stop = () => {
      listeners.abort();
      clearTimeout(scrollTimer);
      if (observer) observer.disconnect();
    };
    return { doc, each, add, drop, stop };
  };

  const patch = change => {
    if (!view) return false;
    const { doc, each, add, drop } = view;
    const at = line => doc.body.querySelector(':scope > [data-source-line="' + line + '"]');
    const start = at(change.from), end = change.until ? at(change.until) : null;
    if (!start || (change.until && !end)) return false;
    const parsed = new DOMParser().parseFromString(change.html, 'text/html');
    if (parsed.head.childNodes.length || /<(link|style)/i.test(change.html)) return false;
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

  let shown = -1, newest = __VERSION__, loading = true, waiting = [];
  const leave = () => {
    if (view) view.stop();
    view = null;
  };
  const load = () => {
    loading = true;
    waiting = [];
    leave();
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
    } catch (_) {}
    try {
      return parseInt(frame.contentDocument.querySelector('meta[name="weavon-version"]').content, 10);
    } catch (_) {
      return -1;
    }
  };
  const loaded = () => {
    loading = false;
    leave();
    shown = loadedVersion();
    if (F !== 'pdf') try { view = watch(frame.contentDocument, frame.contentWindow); } catch (_) {}
    const changes = waiting;
    waiting = [];
    changes.forEach(show);
  };
  frame.addEventListener('load', loaded);
  if (loadedVersion() >= 0 && F === 'html' && frame.contentDocument.readyState === 'complete') loaded();

  let server = null;
  const connected = message => {
    const restarted = message.version < newest || (server !== null && message.server !== server);
    server = message.server;
    if (restarted) {
      newest = message.version;
      load();
    } else if (message.version > newest) {
      newest = message.version;
      show({ type: 'reload', version: newest });
    }
  };
  const receive = event => {
    try {
      const message = JSON.parse(event.data);
      if (message.type === 'connected') return connected(message);
      if (message.type === 'scroll') return scrollToLine(message.line);
      if (message.type !== 'reload' && message.type !== 'patch') return;
      if (message.version <= newest) return;
      newest = message.version;
      show(message);
    } catch (_) {}
  };
  const listen = () => {
    if (typeof EventSource === 'undefined') return void setTimeout(connect, 500);
    const events = new EventSource('/events?patch');
    for (const name of ['connected', 'reload', 'patch', 'scroll']) events.addEventListener(name, receive);
    // The browser connects again, but not after the server refuses the stream.
    let refused = false;
    events.onerror = () => {
      if (refused || events.readyState !== 2) return;
      refused = true;
      setTimeout(connect, 500);
    };
  };
  let retries = 0;
  const connect = () => {
    let socket;
    try {
      const scheme = location.protocol === 'https:' ? 'wss:' : 'ws:';
      socket = new WebSocket(scheme + '//' + location.host + '/ws?patch');
    } catch (_) {
      return listen();
    }
    socket.onmessage = event => {
      retries = 3;
      receive(event);
    };
    socket.onclose = () => retries-- > 0 ? setTimeout(connect, 500) : listen();
  };
  connect();
})();
