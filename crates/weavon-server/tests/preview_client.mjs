import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const SCRIPT = readFileSync(new URL('../src/preview/client.js', import.meta.url), 'utf8');
const VOID = new Set(['BR', 'COL', 'HR', 'IMG', 'INPUT', 'LINK', 'META']);
const HEAD = new Set(['LINK', 'META', 'SCRIPT', 'STYLE', 'TITLE']);

class Target {
  listeners = [];
  addEventListener(name, listener, { signal } = {}) {
    const entry = [name, listener];
    this.listeners.push(entry);
    signal?.addEventListener('abort', () => this.listeners.splice(this.listeners.indexOf(entry), 1));
  }
  emit(name, event = {}) {
    for (const [wanted, listener] of [...this.listeners]) if (wanted === name) listener(event);
  }
}

class Text {
  nodeType = 3;
  constructor(text) { this.text = text; this.nodeValue = text; }
  get html() { return this.text; }
}

class Element extends Target {
  nodeType = 1;
  childNodes = [];
  attributes = new Map();
  constructor(tagName) { super(); this.tagName = tagName; }
  get id() { return this.getAttribute('id') ?? ''; }
  get children() { return this.childNodes.filter(node => node.nodeType === 1); }
  get content() { return this.getAttribute('content'); }
  get html() {
    const attributes = [...this.attributes].map(([name, value]) => ` ${name}="${value}"`).join('');
    return `<${this.tagName}${attributes}>${this.childNodes.map(node => node.html).join('')}`;
  }
  hasAttribute(name) { return this.attributes.has(name); }
  getAttribute(name) { return this.attributes.get(name) ?? null; }
  getAttributeNames() { return [...this.attributes.keys()]; }
  setAttribute(name, value) { this.attributes.set(name, String(value)); }
  contains(node) {
    for (let cur = node; cur; cur = cur.parentNode) if (cur === this) return true;
    return false;
  }
  focus(opts) {
    let root = this;
    while (root.parentNode) root = root.parentNode;
    root.activeElement = this;
    this.lastFocusOpts = opts;
  }
  append(...nodes) { for (const node of nodes) this.insertBefore(node, null); }
  insertBefore(node, before) {
    const nodes = node.tagName === '#FRAGMENT' ? [...node.childNodes] : [node];
    for (const child of nodes) {
      if (child.parentNode) child.parentNode.removeChild(child);
      child.parentNode = this;
      define(child);
    }
    this.childNodes.splice(before ? this.childNodes.indexOf(before) : this.childNodes.length, 0, ...nodes);
  }
  removeChild(node) { this.childNodes.splice(this.childNodes.indexOf(node), 1); node.parentNode = null; }
  matches(selector) {
    const [, tag, name, value] = /^(\w*)\[([\w-]+)(?:="([^"]*)")?\]$/.exec(selector);
    return (!tag || this.tagName === tag.toUpperCase())
      && this.hasAttribute(name) && (value === undefined || this.getAttribute(name) === value);
  }
  querySelector(selector) {
    const scoped = selector.startsWith(':scope > ');
    if (scoped) return this.children.find(child => child.matches(selector.slice(9))) ?? null;
    return this.querySelectorAll(selector)[0] ?? null;
  }
  querySelectorAll(selector) {
    return this.children.flatMap(child => [
      ...(child.matches(selector) ? [child] : []),
      ...child.querySelectorAll(selector),
    ]);
  }
  getBoundingClientRect() {
    if (this._rect) return this._rect();
    const siblings = this.parentNode ? this.parentNode.children : [];
    const idx = siblings.indexOf(this);
    const height = Number(this.getAttribute('data-h') || 50);
    let top = 0;
    for (let i = 0; i < idx; i++) top += Number(siblings[i].getAttribute('data-h') || 50);
    let root = this;
    while (root.parentNode) root = root.parentNode;
    top -= root._scrollY || 0;
    return { top, bottom: top + height, height };
  }
}

const define = node => {
  node.remove = () => node.parentNode?.removeChild(node);
  if (Object.hasOwn(node, 'nextSibling')) return;
  const after = (nodes, self) => nodes[nodes.indexOf(self) + 1] ?? null;
  Object.defineProperty(node, 'nextSibling', { get: () => node.parentNode && after(node.parentNode.childNodes, node) });
  Object.defineProperty(node, 'nextElementSibling', { get: () => node.parentNode && after(node.parentNode.children, node) });
};

const parse = html => {
  const [doc, head, body] = [new Element('#DOCUMENT'), new Element('HEAD'), new Element('BODY')];
  Object.assign(doc, {
    head,
    body,
    readyState: 'complete',
    activeElement: null,
    _scrollY: 0,
    createDocumentFragment: () => new Element('#FRAGMENT'),
    createRange: () => ({
      startContainer: null,
      startOffset: 0,
      endContainer: null,
      endOffset: 0,
      setStart(node, offset) { this.startContainer = node; this.startOffset = offset; },
      setEnd(node, offset) { this.endContainer = node; this.endOffset = offset; },
    }),
  });
  doc.append(head, body);
  const open = [body];
  for (const [token, end, name, attributes] of html.matchAll(/<(\/?)([a-zA-Z][\w-]*)((?:"[^"]*"|[^">])*)>|[^<]+/g)) {
    const parent = open.at(-1);
    if (!name) {
      if (parent !== body || body.childNodes.length || token.trim()) parent.append(new Text(token));
    } else if (end) {
      open.length = Math.max(1, open.findLastIndex(element => element.tagName === name.toUpperCase()));
    } else {
      const element = new Element(name.toUpperCase());
      for (const [, key, value = ''] of attributes.matchAll(/([\w:-]+)(?:="([^"]*)")?/g)) {
        if (!element.hasAttribute(key.toLowerCase())) element.setAttribute(key.toLowerCase(), value);
      }
      const isHead = !body.childNodes.length && HEAD.has(element.tagName);
      (isHead ? head : parent).append(element);
      if (!VOID.has(element.tagName)) open.push(element);
    }
  }
  return doc;
};

const PAGE = '<p data-source-line="1" data-source-line-end="1">one</p>\n'
  + '<p data-source-line="3" data-source-line-end="3">three</p>\n'
  + '<p data-source-line="5" data-source-line-end="5">five</p>';

const open = ({ version = 1, page = PAGE, hasServerTiming = true, protocol = 'http:', without = [] } = {}) => {
  const tab = { loads: [], fetches: [], timers: new Map(), sockets: [], streams: [], observers: [] };
  const frame = new Element('IFRAME');
  Object.defineProperty(frame, 'src', { set: url => tab.loads.push(url) });
  const ids = { 'preview-frame': frame, 'wv-sync-toggle': new Element('BUTTON'), 'wv-line-status': new Element('SPAN') };
  let timers = 0;
  tab.finish = (served, html) => {
    const entries = hasServerTiming ? [{ name: 'v', duration: served }] : [];
    const doc = parse(html);
    frame.contentDocument = doc;
    let ranges = [];
    const selection = {
      get rangeCount() { return ranges.length; },
      getRangeAt(i) { return ranges[i]; },
      removeAllRanges() { ranges = []; },
      addRange(r) { ranges = [r]; },
    };
    const win = Object.assign(new Target(), {
      innerHeight: 800,
      scrollX: 0,
      scrollY: 0,
      scrollCalls: [],
      scrollTo(a, b) {
        if (typeof a === 'object' && a) {
          if (a.left != null) this.scrollX = a.left;
          if (a.top != null) this.scrollY = a.top;
        } else {
          this.scrollX = a;
          this.scrollY = b;
        }
        doc._scrollY = this.scrollY;
        this.scrollCalls.push([this.scrollX, this.scrollY]);
      },
      getSelection: () => selection,
      performance: { getEntriesByType: () => [{ serverTiming: entries }] },
    });
    frame.contentWindow = win;
    frame.emit('load');
  };
  const globals = {
    F: 'html',
    AbortController,
    location: { host: '127.0.0.1:1', protocol },
    document: { getElementById: id => ids[id] },
    DOMParser: class { parseFromString(html) { return parse(html); } },
    WebSocket: class { constructor(url) { this.url = url; tab.sockets.push(this); } },
    EventSource: class extends Target { constructor(url) { super(); this.url = url; tab.streams.push(this); } },
    IntersectionObserver: class {
      seen = new Set();
      constructor(report) { this.report = report; tab.observers.push(this); }
      observe(element) { this.seen.add(element); }
      unobserve(element) { this.seen.delete(element); }
      disconnect() { this.seen.clear(); }
    },
    setTimeout: act => { tab.timers.set(++timers, act); return timers; },
    clearTimeout: id => { tab.timers.delete(id); },
    fetch: url => { tab.fetches.push(url); return new Promise(() => {}); },
  };
  for (const name of without) delete globals[name];
  frame.contentDocument = Object.assign(parse(''), { readyState: 'loading' });
  frame.contentWindow = { performance: { getEntriesByType: () => [] } };
  tab.frame = frame;
  tab.run = () => {
    const due = [...tab.timers.values()];
    tab.timers.clear();
    due.forEach(act => act());
  };
  tab.receive = message => tab.sockets.at(-1).onmessage({ data: JSON.stringify(message) });
  tab.connect = message => {
    tab.sockets.at(-1).onopen?.();
    tab.receive({ type: 'connected', ...message });
  };
  tab.lines = () => frame.contentDocument.body.children.map(child => child.getAttribute('data-source-line'));
  vm.runInNewContext(SCRIPT.replace('__VERSION__', String(version)), globals);
  tab.finish(version, page);
  return tab;
};

const patch = version => ({
  type: 'patch', version, from: 1, until: 3, delta: 1,
  html: '<p data-source-line="1" data-source-line-end="2">new</p>\n',
});

const STEPS = process.env.WEAVON_PREVIEW_STEPS;
const skip = STEPS ? false : 'WEAVON_PREVIEW_STEPS names no file with messages of a server';
test('each message of a server gives the page of a full render', { skip }, () => {
  for (const { before, message, after } of JSON.parse(readFileSync(STEPS, 'utf8'))) {
    const tab = open({ version: message.version - 1, page: before });
    tab.receive(message);
    if (tab.loads.length) tab.finish(message.version, after);
    assert.equal(tab.loads.length, message.type === 'patch' ? 0 : 1);
    assert.equal(tab.frame.contentDocument.body.html, parse(after).body.html);
  }
});

test('a tab uses one connection', () => {
  const tab = open();
  tab.connect({ version: 1, server: 7 });
  assert.deepEqual([tab.sockets.length, tab.streams.length], [1, 0]);
  assert.equal(tab.sockets[0].url, 'ws://127.0.0.1:1/ws?patch');
  assert.equal(open({ protocol: 'https:' }).sockets[0].url, 'wss://127.0.0.1:1/ws?patch');
});

test('a tab without a WebSocket uses the event stream', () => {
  const none = open({ without: ['WebSocket'] });
  assert.equal(none.streams[0].url, '/events?patch');

  const refused = open();
  refused.sockets[0].onclose();
  refused.run();
  assert.deepEqual([refused.sockets.length, refused.streams.length], [1, 1]);
  refused.streams[0].emit('connected', { data: '{"type":"connected","version":1,"server":7}' });
  refused.streams[0].emit('patch', { data: JSON.stringify(patch(2)) });
  assert.deepEqual(refused.lines(), ['1', '4', '6']);
  assert.deepEqual(refused.loads, []);
});

test('a tab that the event stream refuses connects again', () => {
  const tab = open();
  tab.sockets[0].onclose();
  tab.streams[0].readyState = 0;
  tab.streams[0].onerror();
  tab.run();
  assert.equal(tab.sockets.length, 1);
  tab.streams[0].readyState = 2;
  tab.streams[0].onerror();
  tab.streams[0].onerror();
  tab.run();
  assert.equal(tab.sockets.length, 2);
  tab.streams[0].onerror();
  tab.run();
  assert.equal(tab.sockets.length, 2);
});

test('a tab that cannot open its socket again uses the event stream', () => {
  const tab = open();
  tab.connect({ version: 1, server: 'a' });
  const refuse = () => { tab.sockets.at(-1).onclose(); tab.run(); };
  refuse();
  assert.deepEqual([tab.sockets.length, tab.streams.length], [2, 0]);
  tab.connect({ version: 1, server: 'a' });
  for (let count = 0; count < 5 && !tab.streams.length; count++) refuse();
  assert.equal(tab.streams.length, 1);
  tab.streams[0].emit('connected', { data: '{"type":"connected","version":1,"server":"a"}' });
  tab.streams[0].emit('patch', { data: JSON.stringify(patch(2)) });
  assert.deepEqual(tab.lines(), ['1', '4', '6']);
  assert.deepEqual(tab.loads, []);
});

test('a tab uses the event stream when each socket closes before a message', () => {
  const tab = open();
  for (let count = 0; count < 5 && !tab.streams.length; count++) {
    tab.sockets.at(-1).onopen?.();
    tab.sockets.at(-1).onclose();
    tab.run();
  }
  assert.equal(tab.streams.length, 1);
});

test('a new connection to the same server keeps the page', () => {
  const tab = open({ version: 5 });
  tab.connect({ version: 5, server: 7 });
  tab.sockets[0].onclose();
  tab.run();
  tab.connect({ version: 5, server: 7 });
  assert.deepEqual([tab.sockets.length, tab.streams.length], [2, 0]);
  assert.deepEqual(tab.loads, []);
  tab.receive(patch(6));
  assert.deepEqual(tab.lines(), ['1', '4', '6']);
  assert.deepEqual(tab.loads, []);
});

test('a new connection loads the edits that the tab missed', () => {
  const tab = open({ version: 5 });
  tab.connect({ version: 5, server: 7 });
  tab.sockets[0].onclose();
  tab.run();
  tab.connect({ version: 8, server: 7 });
  assert.deepEqual(tab.loads, ['/content?v=8']);
});

test('a server that starts again gives its page', () => {
  const restart = (tab, connect) => {
    connect({ version: 1, server: 8 });
    assert.deepEqual(tab.loads, ['/content?v=1']);
    tab.finish(1, PAGE);
    return tab;
  };
  const socket = open({ version: 10 });
  socket.connect({ version: 10, server: 7 });
  socket.sockets[0].onclose();
  socket.run();
  restart(socket, message => socket.connect(message)).receive(patch(2));
  assert.deepEqual(socket.lines(), ['1', '4', '6']);
  assert.equal(socket.loads.length, 1);

  const stream = open({ version: 10, without: ['WebSocket'] });
  const emit = (name, message) => stream.streams[0].emit(name, { data: JSON.stringify(message) });
  restart(stream, message => emit('connected', { type: 'connected', ...message }));
  emit('patch', patch(2));
  assert.deepEqual(stream.lines(), ['1', '4', '6']);

  const same = open({ version: 1 });
  same.connect({ version: 1, server: 7 });
  same.sockets[0].onclose();
  same.run();
  restart(same, message => same.connect(message));
});

test('a patch with a style or link element loads the page', () => {
  const text = '<p data-source-line="1">a</p>';
  for (const style of ['<style>p{}</style>', '<link rel="stylesheet" href="a.css">', '<LINK rel="stylesheet" href="a.css">']) {
    for (const html of [style + text, text + style]) {
      const tab = open();
      tab.receive({ ...patch(2), html });
      assert.deepEqual(tab.loads, ['/content?v=2'], html);
    }
  }
  const tab = open();
  tab.receive({ ...patch(2), html: '<p data-source-line="1">&lt;link&gt; and &lt;style&gt;</p>' });
  assert.deepEqual(tab.loads, []);
});

test('a page without Server-Timing loads one time and then gets patches', () => {
  const tab = open({ hasServerTiming: false });
  tab.receive(patch(2));
  assert.deepEqual(tab.loads, ['/content?v=2']);
  tab.finish(2, '<meta name="weavon-version" content="2">' + PAGE);
  tab.receive(patch(3));
  tab.receive({ ...patch(4), until: 4 });
  assert.deepEqual(tab.lines(), ['1', '5', '7']);
  assert.equal(tab.loads.length, 1);
});

test('a page that the tab replaces sends no cursor', () => {
  const tab = open();
  const old = tab.frame.contentWindow;
  const [observer] = tab.observers;
  old.emit('scroll');
  const [[, scrolled]] = tab.timers;
  tab.receive({ type: 'reload', version: 2 });
  assert.equal(tab.timers.size, 0);
  assert.equal(observer.seen.size, 0);
  scrolled();
  old.emit('scroll');
  tab.run();
  assert.deepEqual(tab.fetches, []);

  tab.finish(2, PAGE);
  tab.frame.contentWindow.emit('scroll');
  tab.run();
  assert.deepEqual(tab.fetches, ['/cursor']);
});

test('the events of an old page do not move the editor', () => {
  const click = tab => {
    const target = tab.frame.contentDocument.body.children[2];
    return { altKey: true, target: { closest: () => target }, preventDefault() {} };
  };
  for (const replace of [
    tab => { tab.receive({ type: 'reload', version: 2 }); tab.finish(2, PAGE); },
    tab => tab.finish(1, PAGE),
  ]) {
    const tab = open();
    const { contentDocument: doc, contentWindow: win } = tab.frame;
    const event = click(tab);
    replace(tab);
    win.emit('scroll');
    doc.emit('click', event);
    tab.run();
    assert.deepEqual(tab.fetches, []);
    assert.deepEqual([win.listeners, doc.listeners], [[], []]);

    tab.frame.contentDocument.emit('click', click(tab));
    assert.deepEqual(tab.fetches, ['/cursor']);
  }
});

test('the events of an old page do not stop the report of the new page', () => {
  const tab = open();
  const old = tab.frame.contentWindow;
  tab.receive({ type: 'reload', version: 2 });
  tab.finish(2, PAGE);
  tab.frame.contentWindow.emit('scroll');
  const waiting = [...tab.timers.keys()];
  old.emit('scroll');
  assert.deepEqual([...tab.timers.keys()], waiting);
});

test('in-place patches handle replace, insert, remove, and line shifts without full reload', () => {
  const tab = open();
  tab.receive({
    type: 'patch',
    version: 2,
    from: 1,
    until: 3,
    delta: 2,
    html: '<p data-source-line="1" data-source-line-end="1">one</p>\n<p data-source-line="3" data-source-line-end="3">inserted</p>\n',
  });
  assert.deepEqual(tab.loads, []);
  assert.deepEqual(tab.lines(), ['1', '3', '5', '7']);
  assert.equal(tab.frame.contentDocument.body.children[1].childNodes[0].text, 'inserted');

  tab.receive({
    type: 'patch',
    version: 3,
    from: 3,
    until: 5,
    delta: -2,
    html: '',
  });
  assert.deepEqual(tab.loads, []);
  assert.deepEqual(tab.lines(), ['1', '3', '5']);

  tab.receive({
    type: 'patch',
    version: 4,
    from: 5,
    delta: 0,
    html: '<p data-source-line="5" data-source-line-end="6">five updated</p>\n',
  });
  assert.deepEqual(tab.loads, []);
  assert.deepEqual(tab.lines(), ['1', '3', '5']);
  assert.equal(tab.frame.contentDocument.body.children[2].childNodes[0].text, 'five updated');
});

test('in-place patch preserves scroll anchor when content above viewport changes height', () => {
  const tallPage = '<p data-source-line="1" data-source-line-end="1" data-h="100">one</p>\n'
    + '<p data-source-line="3" data-source-line-end="3" data-h="100">three</p>\n'
    + '<p data-source-line="5" data-source-line-end="5" data-h="100">five</p>';
  const tab = open({ page: tallPage });
  const win = tab.frame.contentWindow;
  win.scrollTo(0, 100);
  const anchor = tab.frame.contentDocument.body.children[1];
  assert.equal(anchor.getBoundingClientRect().top, 0);

  tab.receive({
    type: 'patch',
    version: 2,
    from: 1,
    until: 3,
    delta: 0,
    html: '<p data-source-line="1" data-source-line-end="1" data-h="180">one taller</p>\n',
  });
  assert.deepEqual(tab.loads, []);
  assert.equal(win.scrollY, 180);
  assert.equal(anchor.getBoundingClientRect().top, 0);
});

test('in-place patch preserves focus inside and outside the replaced range', () => {
  const page = '<p id="p1" data-source-line="1" data-source-line-end="1">first</p>\n'
    + '<p id="p2" data-source-line="3" data-source-line-end="3">second</p>\n'
    + '<p id="p3" data-source-line="5" data-source-line-end="5">third</p>';
  const tab = open({ page });
  const doc = tab.frame.contentDocument;
  doc.body.children[0].focus();
  assert.equal(doc.activeElement.id, 'p1');
  tab.receive({
    type: 'patch',
    version: 2,
    from: 1,
    until: 3,
    delta: 0,
    html: '<p id="p1" data-source-line="1" data-source-line-end="1">first edited</p>\n',
  });
  assert.deepEqual(tab.loads, []);
  assert.equal(doc.activeElement, doc.body.children[0]);
  assert.equal(doc.activeElement.childNodes[0].text, 'first edited');
  assert.equal(doc.activeElement.lastFocusOpts?.preventScroll, true);

  const third = doc.body.children[2];
  third.focus();
  tab.receive({
    type: 'patch',
    version: 3,
    from: 1,
    until: 3,
    delta: 0,
    html: '<p id="p1" data-source-line="1" data-source-line-end="1">first again</p>\n',
  });
  assert.deepEqual(tab.loads, []);
  assert.equal(doc.activeElement, third);
});

test('in-place patch preserves text selection inside and outside the replaced range', () => {
  const tab = open();
  const doc = tab.frame.contentDocument;
  const win = tab.frame.contentWindow;
  const sel = win.getSelection();

  const firstText = doc.body.children[0].childNodes[0];
  const r1 = doc.createRange();
  r1.setStart(firstText, 1);
  r1.setEnd(firstText, 3);
  sel.addRange(r1);
  tab.receive({
    type: 'patch',
    version: 2,
    from: 1,
    until: 3,
    delta: 0,
    html: '<p data-source-line="1" data-source-line-end="1">one more</p>\n',
  });
  assert.deepEqual(tab.loads, []);
  assert.equal(sel.rangeCount, 1);
  const restored = sel.getRangeAt(0);
  assert.equal(restored.startContainer, doc.body.children[0].childNodes[0]);
  assert.equal(restored.startOffset, 1);
  assert.equal(restored.endOffset, 3);

  const lastText = doc.body.children[2].childNodes[0];
  const r2 = doc.createRange();
  r2.setStart(lastText, 0);
  r2.setEnd(lastText, 4);
  sel.addRange(r2);
  tab.receive({
    type: 'patch',
    version: 3,
    from: 1,
    until: 3,
    delta: 0,
    html: '<p data-source-line="1" data-source-line-end="1">one final</p>\n',
  });
  assert.deepEqual(tab.loads, []);
  assert.equal(sel.getRangeAt(0).startContainer, lastText);
  assert.equal(sel.getRangeAt(0).endOffset, 4);
});

test('mismatch, version skew, invalid selector, or unsafe markup falls back cleanly to full reload', () => {
  const cases = [
    ['version skew', { type: 'patch', version: 3, from: 1, until: 3, delta: 0, html: '<p data-source-line="1">x</p>' }, '/content?v=3'],
    ['missing from node', { type: 'patch', version: 2, from: 99, until: 3, delta: 0, html: '<p data-source-line="99">x</p>' }, '/content?v=2'],
    ['missing until node', { type: 'patch', version: 2, from: 1, until: 99, delta: 0, html: '<p data-source-line="1">x</p>' }, '/content?v=2'],
    ['reversed from/until', { type: 'patch', version: 2, from: 5, until: 1, delta: 0, html: '<p data-source-line="5">x</p>' }, '/content?v=2'],
    ['non-integer from', { type: 'patch', version: 2, from: '1"]', until: 3, delta: 0, html: '<p data-source-line="1">x</p>' }, '/content?v=2'],
    ['script tag in html', { type: 'patch', version: 2, from: 1, until: 3, delta: 0, html: '<p data-source-line="1">ok</p><script>alert(1)</script>' }, '/content?v=2'],
    ['iframe tag in html', { type: 'patch', version: 2, from: 1, until: 3, delta: 0, html: '<p data-source-line="1"><iframe src="x"></iframe></p>' }, '/content?v=2'],
    ['inline event handler attr', { type: 'patch', version: 2, from: 1, until: 3, delta: 0, html: '<p data-source-line="1"><img src="x" onerror="alert(1)"></p>' }, '/content?v=2'],
  ];
  for (const [label, msg, expectedLoad] of cases) {
    const tab = open();
    tab.receive(msg);
    assert.deepEqual(tab.loads, [expectedLoad], label);
  }

  const safe = open();
  safe.receive({
    type: 'patch',
    version: 2,
    from: 1,
    until: 3,
    delta: 0,
    html: '<p data-source-line="1" data-source-line-end="1">Use &lt;script&gt; or onclick= in prose.</p>\n',
  });
  assert.deepEqual(safe.loads, []);
});

test('in-place patch does not jump scroll when content below or inside viewport changes height', () => {
  const tallPage = '<p data-source-line="1" data-source-line-end="1" data-h="100">one</p>\n'
    + '<p data-source-line="3" data-source-line-end="3" data-h="900">three</p>\n'
    + '<p data-source-line="5" data-source-line-end="5" data-h="100">five</p>\n'
    + '<p data-source-line="7" data-source-line-end="7" data-h="100">seven</p>';
  const tab = open({ page: tallPage });
  const win = tab.frame.contentWindow;
  win.scrollTo(0, 100);
  win.scrollCalls.length = 0;

  tab.receive({
    type: 'patch',
    version: 2,
    from: 5,
    until: 7,
    delta: 0,
    html: '<p data-source-line="5" data-source-line-end="5" data-h="260">five taller below viewport</p>\n',
  });
  assert.deepEqual(tab.loads, []);
  assert.equal(win.scrollY, 100);
  assert.deepEqual(win.scrollCalls, []);
});

test('in-place patch preserves untouched math and svg nodes and patches math/svg blocks safely', () => {
  const richPage = '<p data-source-line="1" data-source-line-end="1">intro</p>\n'
    + '<div data-source-line="3" data-source-line-end="3"><math><mi>x</mi><mo>=</mo><mn>1</mn></math></div>\n'
    + '<div data-source-line="5" data-source-line-end="5"><svg viewBox="0 0 10 10"><circle cx="5" cy="5" r="4"></circle></svg></div>';
  const tab = open({ page: richPage });
  const doc = tab.frame.contentDocument;
  const mathBlock = doc.body.children[1];
  const svgBlock = doc.body.children[2];

  tab.receive({
    type: 'patch',
    version: 2,
    from: 1,
    until: 3,
    delta: 0,
    html: '<p data-source-line="1" data-source-line-end="1">intro edited</p>\n',
  });
  assert.deepEqual(tab.loads, []);
  assert.equal(doc.body.children[1], mathBlock);
  assert.equal(doc.body.children[2], svgBlock);

  tab.receive({
    type: 'patch',
    version: 3,
    from: 3,
    until: 5,
    delta: 0,
    html: '<div data-source-line="3" data-source-line-end="3"><math><mi>y</mi><mo>=</mo><mn>2</mn></math></div>\n',
  });
  assert.deepEqual(tab.loads, []);
  assert.equal(doc.body.children[2], svgBlock);
  assert.match(doc.body.children[1].html, /<MATH>/);

  tab.receive({
    type: 'patch',
    version: 4,
    from: 5,
    delta: 0,
    html: '<div data-source-line="5" data-source-line-end="5"><svg viewBox="0 0 10 10"><style>circle{fill:red}</style></svg></div>',
  });
  assert.deepEqual(tab.loads, ['/content?v=4']);
});

test('in-place patch above a tall viewport-spanning block preserves browser scroll anchoring', () => {
  const page = '<p data-source-line="1" data-source-line-end="1" data-h="100">intro</p>\n'
    + '<pre data-source-line="3" data-source-line-end="3" data-h="2000">tall code block</pre>\n'
    + '<p data-source-line="5" data-source-line-end="5" data-h="100">after</p>';
  const tab = open({ page });
  const doc = tab.frame.contentDocument;
  const win = tab.frame.contentWindow;
  win.scrollTo(0, 600);
  win.scrollCalls.length = 0;
  const tall = doc.body.children[1];
  const topBefore = tall.getBoundingClientRect().top;
  assert.equal(topBefore, -500);

  const origInsertBefore = doc.body.insertBefore.bind(doc.body);
  doc.body.insertBefore = (node, before) => {
    origInsertBefore(node, before);
    win.scrollY += 272;
    doc._scrollY = win.scrollY;
  };

  tab.receive({
    type: 'patch',
    version: 2,
    from: 1,
    until: 3,
    delta: 0,
    html: '<p data-source-line="1" data-source-line-end="1" data-h="372">intro with added paragraphs</p>\n',
  });
  assert.deepEqual(tab.loads, []);
  assert.equal(win.scrollY, 872);
  assert.equal(tall.getBoundingClientRect().top, topBefore);
  assert.deepEqual(win.scrollCalls, []);
});

test('in-place patch clears selection when text at saved offsets changed and keeps unrelated selection', () => {
  const page = '<p data-source-line="1" data-source-line-end="1">alpha beta gamma target delta</p>\n'
    + '<p data-source-line="3" data-source-line-end="3">unrelated target block</p>';
  const tab = open({ page });
  const doc = tab.frame.contentDocument;
  const win = tab.frame.contentWindow;
  const sel = win.getSelection();

  const firstText = doc.body.children[0].childNodes[0];
  const idx = firstText.text.indexOf('target');
  const r1 = doc.createRange();
  r1.setStart(firstText, idx);
  r1.setEnd(firstText, idx + 'target'.length);
  sel.addRange(r1);

  tab.receive({
    type: 'patch',
    version: 2,
    from: 1,
    until: 3,
    delta: 0,
    html: '<p data-source-line="1" data-source-line-end="1">alpha NEW beta gamma target delta</p>\n',
  });
  assert.deepEqual(tab.loads, []);
  assert.equal(sel.rangeCount, 0);

  const secondText = doc.body.children[1].childNodes[0];
  const idx2 = secondText.text.indexOf('target');
  const r2 = doc.createRange();
  r2.setStart(secondText, idx2);
  r2.setEnd(secondText, idx2 + 'target'.length);
  sel.addRange(r2);

  tab.receive({
    type: 'patch',
    version: 3,
    from: 1,
    until: 3,
    delta: 0,
    html: '<p data-source-line="1" data-source-line-end="1">completely rewritten first block</p>\n',
  });
  assert.deepEqual(tab.loads, []);
  assert.equal(sel.rangeCount, 1);
  const kept = sel.getRangeAt(0);
  assert.equal(kept.startContainer, secondText);
  assert.equal(kept.startContainer.text.slice(kept.startOffset, kept.endOffset), 'target');
});
