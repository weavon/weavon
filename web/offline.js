"use strict";

const scope = "weavon-editor-" + self.registration.scope + ":";
const cacheName = scope + BUILD;
const assets = ["./", "index.html", "weavon-mark.svg", "weave-field-light.svg", "instrument-sans-latin.woff2",
  "styles.css", "editor.css", "editor.js", "frame.js", "worker.js", "weavon.local.js"];
const urls = new Set(assets.map(asset => new URL(asset, self.location).href));

self.oninstall = event => event.waitUntil((async () => {
  const cache = await caches.open(cacheName);
  await cache.addAll(assets.map(asset => new Request(asset, { cache: "reload" })));
  await self.skipWaiting();
})());

self.onactivate = event => event.waitUntil((async () => {
  for (const key of await caches.keys()) {
    if (key.startsWith(scope) && key !== cacheName) await caches.delete(key);
  }
  await self.clients.claim();
})());

self.onfetch = event => {
  if (event.request.method === "GET" && urls.has(event.request.url)) {
    event.respondWith(caches.open(cacheName).then(cache => cache.match(event.request)));
  }
};
