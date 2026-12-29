// Keeps the newest version of the app for use without a connection. The build
// writes the list. Everything of a version is in a folder named after its
// contents, so a kept page always finds its own files.
const VERSION = "@APP@", FILES = @FILES@;
const PREFIX = `cameo-craft ${new URL("./", location).pathname} `, CACHE = PREFIX + VERSION;

self.addEventListener("install", (e) => e.waitUntil((async () => {
  const cache = await caches.open(CACHE);
  // Named after their contents: the browser's own copy will do.
  await cache.addAll(FILES.map((file) => new Request(file, { cache: file.startsWith(VERSION) ? "default" : "reload" })));
  await self.skipWaiting();
})()));

self.addEventListener("activate", (e) => e.waitUntil((async () => {
  for (const name of await caches.keys()) if (name.startsWith(PREFIX) && name !== CACHE) await caches.delete(name);
  await self.clients.claim();
})()));

const kept = async (request) => (await caches.open(CACHE)).match(request, { ignoreSearch: true });

self.addEventListener("fetch", (e) => {
  const { request } = e, url = new URL(request.url), home = new URL("./", location);
  if (request.method !== "GET" || url.origin !== home.origin) return;
  const file = url.pathname.slice(home.pathname.length);
  if (!url.pathname.startsWith(home.pathname) || !FILES.includes(file || "./")) return;
  if (file.startsWith(VERSION)) return e.respondWith(kept(request).then((copy) => copy ?? fetch(request)));
  // The page itself: the newest one, unless the connection is gone or slow.
  e.respondWith((async () => {
    const copy = await kept(file ? request : "./");
    const fresh = fetch(request);
    if (!copy) return fresh;
    fresh.catch(() => {});
    const late = new Promise((ok) => setTimeout(ok, 3000, copy));
    return Promise.race([fresh.then((r) => r.ok ? r : copy).catch(() => copy), late]);
  })());
});
