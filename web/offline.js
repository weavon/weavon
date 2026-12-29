"use strict";

const scope = "weavon-editor-" + self.registration.scope + ":";
const cacheName = scope + BUILD;
const rootUrl = new URL("./", self.location).href;
const indexUrl = new URL("index.html", self.location).href;
const assets = ["./", "weavon-mark.svg", "weave-field-light.svg", "instrument-sans-latin.woff2",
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
  if (event.request.method !== "GET") return;
  const key = event.request.url === indexUrl ? rootUrl : event.request.url;
  if (urls.has(key)) {
    event.respondWith(caches.open(cacheName).then(cache => cache.match(key)));
  }
};
