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
  constructor(text) { this.text = text; }
  get html() { return this.text; }
}

class Element extends Target {
  nodeType = 1;
  childNodes = [];
  attributes = new Map();
  constructor(tagName) { super(); this.tagName = tagName; }
  get children() { return this.childNodes.filter(node => node.nodeType === 1); }
  get content() { return this.getAttribute('content'); }
  get html() {
    const attributes = [...this.attributes].map(([name, value]) => ` ${name}="${value}"`).join('');
    return `<${this.tagName}${attributes}>${this.childNodes.map(node => node.html).join('')}`;
  }
  hasAttribute(name) { return this.attributes.has(name); }
  getAttribute(name) { return this.attributes.get(name) ?? null; }
  setAttribute(name, value) { this.attributes.set(name, String(value)); }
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
  getBoundingClientRect() { return { top: 0, bottom: 50, height: 50 }; }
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
  Object.assign(doc, { head, body, readyState: 'complete', createDocumentFragment: () => new Element('#FRAGMENT') });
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
    frame.contentDocument = parse(html);
    frame.contentWindow = Object.assign(new Target(), {
      innerHeight: 800,
      scrollY: 0,
      scrollTo() {},
      performance: { getEntriesByType: () => [{ serverTiming: entries }] },
    });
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
