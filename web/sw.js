// Price Match Scanner's service worker: caching only (docs/PLAN.md 2.5).
// `cargo xtask dist` fills in the constants. VERSION is the hash of the
// precache list, so every new build installs a new worker with a new cache.
const VERSION = "{{VERSION}}";
const CACHE = `pms-${VERSION}`;
// The app shell, relative to this script.
const PRECACHE = {{PRECACHE}};
// The API origins and the relay: never cached, and routed past this worker
// where the browser has static routing.
const NETWORK_ORIGINS = {{NETWORK_ORIGINS}};

const SHELL = new Set(PRECACHE.map((path) => new URL(path, self.location.href).href));
const INDEX = new URL("./index.html", self.location.href).href;

async function routeApisToNetwork(event) {
  if (typeof event.addRoutes !== "function" || NETWORK_ORIGINS.length === 0) return;
  try {
    await event.addRoutes(
      NETWORK_ORIGINS.map((origin) => ({ condition: { urlPattern: `${origin}/*` }, source: "network" })),
    );
  } catch (error) {
    // An optimisation only: the fetch handler leaves these requests alone anyway.
    console.warn("service worker: addRoutes failed", error);
  }
}

self.addEventListener("install", (event) => {
  event.waitUntil(
    Promise.all([
      routeApisToNetwork(event),
      // "reload" skips the HTTP cache, so a new version never stores stale files.
      caches.open(CACHE).then((cache) =>
        cache.addAll(PRECACHE.map((path) => new Request(path, { cache: "reload" }))),
      ),
    ]),
  );
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    (async () => {
      const old = (await caches.keys()).filter((name) => name.startsWith("pms-") && name !== CACHE);
      await Promise.all(old.map((name) => caches.delete(name)));
      await self.clients.claim();
    })(),
  );
});

// Same-origin GETs only: navigations get the cached index.html and the shell
// is served cache-first. Nothing else is intercepted, so API responses and
// keys never reach a cache.
self.addEventListener("fetch", (event) => {
  const request = event.request;
  if (request.method !== "GET" || new URL(request.url).origin !== self.location.origin) return;
  if (request.mode === "navigate") {
    event.respondWith(cacheFirst(INDEX, request));
  } else if (SHELL.has(request.url)) {
    event.respondWith(cacheFirst(request.url, request));
  }
});

function cacheFirst(key, request) {
  return caches.match(key, { cacheName: CACHE }).then((hit) => hit || fetch(request));
}

// The page shows "Update ready — Reload" and sends this when the user taps it.
self.addEventListener("message", (event) => {
  if (event.data && event.data.type === "SKIP_WAITING") self.skipWaiting();
});
