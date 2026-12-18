// Native sandbox only. Use a simulated browser subscription, never contact a push provider.
import { chromium } from "playwright";
import fs from "node:fs";
import assert from "node:assert/strict";
import { createECDH, randomBytes } from "node:crypto";
const browser = await chromium.launch({ channel: "chromium" });
const base = "http://localhost:8890";
const { username, secret } = JSON.parse(
  fs.readFileSync(new URL("../.local-mail/admin.json", import.meta.url)),
);
assert.equal(username, "admin@glass.test");
const context = await browser.newContext({
  viewport: { width: 390, height: 840 },
  hasTouch: true,
  isMobile: true,
  permissions: ["notifications"],
});
const page = await context.newPage();
page.setDefaultTimeout(8000);
const errors = [];
page.on("pageerror", (e) => errors.push(e.message));
try {
  const ecdh = createECDH("prime256v1");
  const subscription = {
    endpoint:
      "https://web.push.apple.com/test-" + randomBytes(16).toString("hex"),
    keys: {
      auth: randomBytes(16).toString("base64url"),
      p256dh: ecdh.generateKeys().toString("base64url"),
    },
  };
  await page.addInitScript((sub) => {
    let current;
    let attempts = 0;
    PushManager.prototype.subscribe = async (options) => {
      if (
        !options.userVisibleOnly ||
        options.applicationServerKey.length !== 65
      )
        throw Error("Invalid options");
      attempts++;
      if (attempts === 1) {
        throw new DOMException(
          "Registration failed - push service error",
          "AbortError",
        );
      }
      if (attempts === 4) {
        current = {
          options: { applicationServerKey: new ArrayBuffer(65) },
          unsubscribe: async () => {
            window.staleRemoved = true;
            current = null;
            return true;
          },
        };
        throw new DOMException("Previous key", "InvalidStateError");
      }
      current = {
        options: { applicationServerKey: options.applicationServerKey.buffer },
        toJSON: () => sub,
        unsubscribe: async () => {
          current = null;
          return true;
        },
      };
      if (attempts === 3)
        throw new DOMException(
          "Registration failed - push service error",
          "AbortError",
        );
      return current;
    };
    PushManager.prototype.getSubscription = async () => current;
  }, subscription);
  await page.goto(base);
  await page.getByLabel("Email address", { exact: true }).fill(username);
  await page.getByLabel("Password", { exact: true }).fill(secret);
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  const rows = page.locator(".rows");
  await rows.waitFor();
  await page.waitForFunction(() => navigator.serviceWorker.controller);
  const cdp = await context.newCDPSession(page);
  const touch = (type, x, y) =>
    cdp.send("Input.dispatchTouchEvent", {
      type,
      touchPoints: type === "touchEnd" ? [] : [{ x, y }],
    });
  async function swipe(distance) {
    const box = await rows.boundingBox();
    const x = box.x + box.width / 2,
      y = box.y + 45;
    await touch("touchStart", x, y);
    for (let i = 1; i <= 5; i++)
      await touch("touchMove", x, y + (i * distance) / 5);
  }
  await swipe(35);
  await page.getByText("Pull to refresh").waitFor();
  await touch("touchEnd");
  await page.locator(".pull-refresh").waitFor({ state: "detached" });
  await swipe(125);
  await page.getByText("Release to refresh").waitFor();
  await Promise.all([
    page.waitForResponse((r) => r.url().endsWith("/api/graphql")),
    touch("touchEnd"),
  ]);
  await page.locator(".pull-refresh").waitFor({ state: "detached" });
  await rows.evaluate((el) => {
    const spacer = document.createElement("div");
    spacer.id = "scroll-fixture";
    spacer.style.height = "1800px";
    el.append(spacer);
    el.scrollTop = 450;
  });
  await swipe(125);
  assert.equal(await page.locator(".pull-refresh").count(), 0);
  await touch("touchEnd");
  await rows.evaluate((el) => {
    el.querySelector("#scroll-fixture").remove();
    el.scrollTop = 0;
  });
  console.log("Mobile short pull and release to refresh passed");
  await page.getByRole("button", { name: "Mailboxes", exact: true }).click();
  await page
    .getByRole("button", { name: "User settings", exact: true })
    .click();
  const switchFor = (name) => page.getByRole("switch", { name, exact: true });
  await switchFor("Browser notifications").click();
  const push = (action) =>
    page.waitForResponse(
      (r) =>
        r.url().endsWith("/api/push") &&
        r.request().postDataJSON().action === action,
    );
  await switchFor("Background notifications").click();
  await page.getByText(/Alerts still work while Glass Mail is open/).waitFor();
  assert.equal(
    await switchFor("Background notifications").getAttribute("aria-checked"),
    "false",
  );
  assert.equal(
    await switchFor("Browser notifications").getAttribute("aria-checked"),
    "true",
  );
  await page.getByText("Registration details").click();
  await page.getByText(/PushManager.subscribe.*AbortError/).waitFor();
  const [response] = await Promise.all([
    push("subscribe"),
    page
      .getByRole("button", { name: "Retry background notifications" })
      .click(),
  ]);
  assert.equal(response.status(), 200);
  assert.ok((await response.json()).count > 0);
  await Promise.all([
    push("unsubscribe"),
    switchFor("Background notifications").click(),
  ]);
  const [recovered] = await Promise.all([
    push("subscribe"),
    switchFor("Background notifications").click(),
  ]);
  assert.equal(recovered.status(), 200);
  await Promise.all([
    push("unsubscribe"),
    switchFor("Background notifications").click(),
  ]);
  await Promise.all([
    push("subscribe"),
    switchFor("Background notifications").click(),
  ]);
  assert.equal(await page.evaluate(() => window.staleRemoved), true);
  await Promise.all([
    push("unsubscribe"),
    switchFor("Background notifications").click(),
  ]);
  console.log(
    "Push retry, existing subscription recovery and unsubscribe passed",
  );
  const count = await page.evaluate(
    async () =>
      (
        await (
          await fetch("/api/badge", { headers: { "X-Glass-Mail": "1" } })
        ).json()
      ).unread,
  );
  assert.ok(Number.isInteger(count));
  const worker = context.serviceWorkers()[0];
  await page.close();
  const delivered = await worker.evaluate(async () => {
    let completion;
    let badge;
    Object.defineProperties(self.navigator, {
      setAppBadge: { value: async (n) => (badge = n), configurable: true },
      clearAppBadge: { value: async () => (badge = 0), configurable: true },
    });
    const event = new PushEvent("push", {
      data: JSON.stringify({
        title: "Background test",
        body: "Mail received",
        tag: "test",
      }),
    });
    Object.defineProperty(event, "waitUntil", {
      value: (p) => {
        completion = p;
      },
    });
    self.dispatchEvent(event);
    await completion;
    const displayed = await self.registration.getNotifications({ tag: "test" });
    const titles = displayed.map((n) => n.title);
    displayed.forEach((n) => n.close());
    return { titles, badge };
  });
  assert.deepEqual(delivered, { titles: ["Background test"], badge: count });
  console.log(
    "Service worker displayed a simulated push after closing the tab",
  );
  assert.deepEqual(errors, []);
} finally {
  await browser.close();
}
