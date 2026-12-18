import { chromium } from "playwright";
import fs from "node:fs";
import assert from "node:assert/strict";
const browser = await chromium.launch({ channel: "chromium" });
const page = await browser.newPage({ viewport: { width: 1500, height: 1100 } });
const { username, secret } = JSON.parse(
  fs.readFileSync(new URL("../.local-mail/admin.json", import.meta.url)),
);
page.setDefaultTimeout(9000);
const button = (name) => page.getByRole("button", { name, exact: true });
try {
  await page.goto("http://localhost:8890/");
  await page.getByLabel("Email address", { exact: true }).fill(username);
  await page.getByLabel("Password", { exact: true }).fill(secret);
  await button("Sign in").click();
  const row = page.locator(".mail-row").first();
  await row.waitFor();
  await page.waitForFunction(() => navigator.serviceWorker.controller);
  const shell = await page.evaluate(async () => {
    const cache = await caches.open(
      (await caches.keys()).find((k) => k.startsWith("glass-mail-shell-")),
    );
    return (await cache.keys()).map((k) => new URL(k.url).pathname);
  });
  assert.ok(
    shell.includes("/") &&
      shell.includes("/manifest.webmanifest") &&
      !shell.some((p) => p.startsWith("/api")),
  );
  const snapshot = async () =>
    page.evaluate(
      async () =>
        new Promise((resolve, reject) => {
          const req = indexedDB.open("glass-mail");
          req.onerror = () => reject(req.error);
          req.onsuccess = () => {
            const get = req.result
              .transaction("snapshots")
              .objectStore("snapshots")
              .get("recent");
            get.onsuccess = () => resolve(get.result?.bytes?.byteLength ?? 0);
          };
        }),
    );
  await page.waitForTimeout(500);
  assert.ok((await snapshot()) > 500);
  let release;
  const blocked = new Promise((r) => (release = r));
  let fetching = false;
  await page.route("**/api/graphql", async (route) => {
    fetching = true;
    await blocked;
    await route.continue();
  });
  await page.reload();
  await row.waitFor();
  assert.ok(fetching);
  release();
  await page.unrouteAll({ behavior: "wait" });
  await page.context().setOffline(true);
  await page.reload();
  await page.getByText(/Offline. Reconnect/).waitFor();
  assert.equal(await row.count(), 0);
  for (const path of ["calendar", "contacts", "mail"]) {
    await page.goto("http://localhost:8890/" + path);
    await page.getByText(/Offline. Reconnect/).waitFor();
    assert.equal(await page.locator(".organizer, .mail-window").count(), 0);
  }
  await page.context().setOffline(false);
  await row.waitFor();
  await page.evaluate(() =>
    navigator.serviceWorker
      .register("/sw.js?new-build", { updateViaCache: "none" })
      .then(() => true),
  );
  await page.getByText("A new version of Glass Mail is available.").waitFor();
  await Promise.all([page.waitForEvent("load"), button("Reload").click()]);
  await row.waitFor();
  await page.context().clearCookies();
  await page.reload();
  await button("Sign in").waitFor();
  assert.equal(await row.count(), 0);
  assert.equal(await snapshot(), 0);
  console.log(
    "App shell, encrypted warm start during blocked refresh, offline lock, reconnect and expired session passed",
  );
} finally {
  await browser.close();
}
