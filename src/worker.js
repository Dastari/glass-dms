// Only public build assets enter Cache Storage. Never intercept API traffic.
const cacheName = "glass-mail-shell-__VERSION__";
const shell = [
  "/",
  "/manifest.webmanifest",
  "/favicon.svg",
  "/mail-180.png",
  "/mail-192.png",
  "/mail-512.png",
  "/mail-maskable.png",
  ...__ENTRY__,
];
self.addEventListener("install", (event) =>
  event.waitUntil(caches.open(cacheName).then((cache) => cache.addAll(shell))),
);
self.addEventListener("activate", (event) =>
  event.waitUntil(
    (async () => {
      for (const name of await caches.keys())
        if (name.startsWith("glass-mail-shell-") && name !== cacheName)
          await caches.delete(name);
      await clients.claim();
    })(),
  ),
);
self.addEventListener("fetch", (event) => {
  const req = event.request,
    url = new URL(req.url);
  if (
    req.method !== "GET" ||
    url.origin !== location.origin ||
    url.search ||
    req.headers.has("range")
  )
    return;
  const appPage =
    req.mode === "navigate" &&
    ["/mail", "/calendar", "/contacts"].includes(url.pathname);
  if (
    !appPage &&
    !shell.includes(url.pathname) &&
    !/^\/assets\/[\w.-]+\.(js|css|woff2|svg|png)$/.test(url.pathname)
  )
    return;
  event.respondWith(
    (async () => {
      const cache = await caches.open(cacheName);
      const cached = await cache.match(appPage ? "/" : req);
      if (cached) return cached;
      const res = await fetch(req);
      if (res.ok && !res.redirected)
        await cache.put(req, res.clone()).catch(() => {});
      return res;
    })(),
  );
});
self.addEventListener("message", (event) => {
  if (event.data === "activate-update") event.waitUntil(self.skipWaiting());
});
self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  event.waitUntil(
    (async () => {
      const windows = await clients.matchAll({ type: "window" });
      const mail = windows.find((client) =>
        ["/", "/mail"].includes(new URL(client.url).pathname),
      );
      const inbox = event.notification.data?.inbox;
      if (mail) {
        await mail.focus();
        if (inbox) mail.postMessage({ type: "open-inbox", inbox });
      } else
        await clients.openWindow(
          inbox ? "/#inbox=" + encodeURIComponent(inbox) : "/",
        );
    })(),
  );
});

self.addEventListener("push", (event) => {
  const mail = event.data?.json() ?? {};
  event.waitUntil(
    Promise.all([
      refreshBadge(),
      self.registration.showNotification(mail.title || "Glass Mail", {
        body: [mail.body, mail.mailbox].filter(Boolean).join("\n"),
        icon: "/mail-192.png",
        tag: mail.tag,
        data: { inbox: mail.inbox },
      }),
    ]),
  );
});

async function refreshBadge() {
  if (!navigator.setAppBadge) return;
  try {
    const r = await fetch("/api/badge", {
      cache: "no-store",
      headers: { "X-Glass-Mail": "1" },
    });
    if (r.status === 401) return await navigator.clearAppBadge();
    if (!r.ok) return;
    const { unread } = await r.json();
    if (unread) await navigator.setAppBadge(unread);
    else await navigator.clearAppBadge();
  } catch {
    /* Leave the last known count intact while offline. */
  }
}
