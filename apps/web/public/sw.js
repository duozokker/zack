// Zack service worker. It exists so the app can be installed and shows an
// offline page when a navigation fails. It caches nothing else: no API
// responses, no app shell, so a deploy is never hidden behind a stale copy.
const CACHE = "zack-offline-v3";
const OFFLINE = "/offline.html";

self.addEventListener("install", (event) => {
  event.waitUntil(
    caches
      .open(CACHE)
      .then((cache) => cache.add(new Request(OFFLINE, { cache: "reload" })))
      .then(() => self.skipWaiting()),
  );
});

self.addEventListener("activate", (event) => {
  event.waitUntil(
    caches
      .keys()
      .then((keys) =>
        Promise.all(
          keys.filter((key) => key !== CACHE).map((key) => caches.delete(key)),
        ),
      )
      .then(() => self.clients.claim()),
  );
});

// Network first for page loads; the cached offline page only when the
// network is unreachable. Every other request goes straight to the network.
self.addEventListener("fetch", (event) => {
  if (event.request.mode !== "navigate") return;
  event.respondWith(
    fetch(event.request).catch(() =>
      caches.match(OFFLINE).then((page) => page ?? Response.error()),
    ),
  );
});

function zackUrl(value) {
  try {
    const url = new URL(value ?? "/inbox", self.location.origin);
    if (url.origin === self.location.origin) return url.href;
  } catch {
    // Invalid payloads still open Zack.
  }
  return new URL("/inbox", self.location.origin).href;
}

self.addEventListener("push", (event) => {
  let notification;
  try {
    notification = event.data?.json()?.notification;
  } catch {
    // A malformed legacy payload falls back to a visible notification.
  }
  if (!notification && event.notification) return; // Let WebKit show its declarative fallback.
  const unread = Number(notification?.app_badge);
  event.waitUntil(
    Promise.all([
      self.registration.showNotification(notification?.title || "Zack", {
        body: notification?.body,
        tag: notification?.tag,
        icon: "/icons/icon-192.png",
        lang: notification?.lang ?? "en",
        data: { url: zackUrl(notification?.navigate) },
      }),
      Number.isSafeInteger(unread) && unread >= 0
        ? self.navigator.setAppBadge?.(unread)?.catch(() => undefined)
        : undefined,
    ]),
  );
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const url = zackUrl(event.notification.data?.url);
  event.waitUntil(
    (async () => {
      const windows = await self.clients.matchAll({
        type: "window",
        includeUncontrolled: true,
      });
      const window =
        windows.find((client) => client.url === url) ??
        windows.find(
          (client) => new URL(client.url).origin === self.location.origin,
        );
      if (window) {
        const updated = await window.navigate(url).catch(() => null);
        if (updated) {
          await updated.focus().catch(() => undefined);
          return;
        }
      }
      await self.clients.openWindow(url);
    })(),
  );
});
