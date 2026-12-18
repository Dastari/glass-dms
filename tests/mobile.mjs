import { chromium } from "playwright";
import fs from "node:fs";
import assert from "node:assert/strict";
const browser = await chromium.launch({ channel: "chromium" });
const page = await browser.newPage({
  viewport: { width: 390, height: 844 },
  isMobile: true,
  hasTouch: true,
});
const { username, secret } = JSON.parse(
  fs.readFileSync(".local-mail/admin.json"),
);
assert.equal(username, "admin@glass.test");
const errors = [];
page.on("pageerror", (e) => errors.push(e.message));
page.setDefaultTimeout(6000);
const button = (name) => page.getByRole("button", { name, exact: true });
const snap = async (name) => {
  await page.waitForTimeout(380);
  if (process.env.SHOTS)
    await page.screenshot({ path: "/tmp/m-" + name + ".png" });
};
const cdp = await page.context().newCDPSession(page);
async function swipe(x, y, dx, dy = 0) {
  for (let i = 0; i <= 9; i++) {
    await cdp.send("Input.dispatchTouchEvent", {
      type: i ? "touchMove" : "touchStart",
      touchPoints: [{ x: x + (i * dx) / 9, y: y + (i * dy) / 9 }],
    });
  }
  // Let the simulated finger settle before lifting to avoid a Chromium fling.
  await page.waitForTimeout(120);
  await cdp.send("Input.dispatchTouchEvent", {
    type: "touchEnd",
    touchPoints: [],
  });
}
try {
  await page.goto("http://localhost:8890");
  await page.getByLabel("Email address", { exact: true }).fill(username);
  await page.getByLabel("Password", { exact: true }).fill(secret);
  await button("Sign in").click();
  const row = page.locator(".swipe-row .mail-row").first();
  await row.waitFor();
  await snap("inbox");
  const searchBox = () => page.locator(".list .search").boundingBox();
  const mailSearch = await searchBox();
  await button("Mailboxes").tap();
  await button("Calendar").tap();
  await snap("calendar");
  assert.equal(await button("Upcoming").count(), 0);
  await page.getByLabel("Search Calendar", { exact: true }).fill("search test");
  await page.locator(".book-results").waitFor();
  await button("Calendar options").tap();
  await page.getByRole("menuitem", { name: "Contacts", exact: true }).tap();
  await snap("contacts");
  assert.deepEqual(await searchBox(), mailSearch);
  await button("New contact").tap();
  const editor = page.getByRole("region", { name: "New contact" });
  await editor.getByLabel("Name", { exact: true }).fill("Phone test");
  assert.equal(await editor.locator("header strong").innerText(), "Phone test");
  await swipe(180, 30, 0, 155);
  await page
    .getByRole("alertdialog")
    .getByRole("button", { name: "Discard" })
    .tap();
  await page.locator('[role="alertdialog"]').waitFor({ state: "detached" });
  await editor.waitFor({ state: "hidden" });
  await page.getByLabel("Search Contacts", { exact: true }).fill("search test");
  await swipe(5, 250, 115);
  await button("Calendar").tap();
  await snap("calendar-return");
  await swipe(5, 250, 115);
  await page.locator(".organizer").waitFor({ state: "hidden" });
  const y = (await row.boundingBox()).y + 45;
  await swipe(290, y, -110);
  await snap("swipe");
  await page.locator(".swipe-trash").waitFor();
  await swipe(140, y, 90);
  await page.locator(".swipe-trash").waitFor({ state: "hidden" });
  await swipe(85, y, 95);
  await page.locator(".swipe-options").waitFor();
  await swipe(240, y, -110);
  await page.locator(".swipe-options").waitFor({ state: "hidden" });
  await snap("closed");
  // Verify the command without moving sandbox mail.
  const actions = [];
  await page.route("**/api/action", async (route) => {
    actions.push(route.request().postDataJSON());
    await route.fulfill({ json: { changed: [], generation: "test" } });
  });
  for (const [start, distance] of [
    [46, 280],
    [335, -280],
  ]) {
    await Promise.all([
      page.waitForResponse((r) => r.url().endsWith("/api/action")),
      swipe(start, y, distance),
    ]);
    await row.waitFor();
    await page.locator(".mail-row-flag:enabled").first().waitFor();
  }
  assert.ok(["read", "unread"].includes(actions[0].action));
  assert.equal(actions[1].action, "move");
  assert.equal(actions[1].dest, "Trash");

  await snap("reset");
  await button("Mailboxes").tap();
  await button("User settings").click();
  await button("Customize swipes").click();
  const full = page.getByRole("switch", { name: "Full swipe" });
  const saved = () =>
    page.waitForResponse(
      (r) =>
        r.url().endsWith("/api/preferences") &&
        r.request().postDataJSON()?.action === "swipes" &&
        r.ok(),
    );
  await Promise.all([saved(), full.click()]);
  try {
    await page.reload();
    await row.waitFor();
    await swipe(335, (await row.boundingBox()).y + 45, -280);
    await page.locator(".swipe-trash").waitFor();
    await swipe(140, (await row.boundingBox()).y + 45, 90);
  } finally {
    await button("Mailboxes").tap();
    await button("User settings").click();
    await button("Customize swipes").click();
    await Promise.all([saved(), button("Restore default swipes").click()]);
    await page.reload();
    await row.waitFor();
  }

  assert.equal(actions.length, 2);
  await page.unroute("**/api/action");
  await row.tap();
  await button("Reply and actions").waitFor();
  await snap("reader");
  await button("Reply and actions").tap();
  await button("Reply all").waitFor();
  await snap("actions");
  await button("More actions").tap();
  await page.getByRole("menuitem", { name: "Message details" }).tap();
  await page
    .getByRole("dialog", { name: "Message details" })
    .getByRole("button", { name: "Done" })
    .tap();
  await button("Reply and actions").tap();
  await button("Reply").tap();
  await button("Dismiss").waitFor();
  await snap("compose");
  await button("Formatting").tap();
  await page.locator(".compose-editor .fa-rich-text-toolbar").waitFor();
  await button("Formatting").tap();
  await page
    .locator(".compose-editor .fa-rich-text-toolbar")
    .waitFor({ state: "hidden" });
  await swipe(175, 38, 0, 105);
  await button("Back to messages").waitFor();
  await swipe(8, 310, 122);
  await row.waitFor();
  await swipe(8, 310, 122);
  await button("Close mailboxes").waitFor();
  await snap("boxes");
  await button("Close mailboxes").tap();
  await button("Close mailboxes").waitFor({ state: "hidden" });
  await page.addStyleTag({
    content: ":root{--mail-top:54px;--mail-bottom:34px}",
  });
  assert.ok((await button("Mailboxes").boundingBox()).y >= 54);
  const compose = await button("Compose").boundingBox();
  assert.ok(compose.y + compose.height <= 844 - 34);
  await page.addStyleTag({
    content: ":root{--mail-top:0px;--mail-bottom:0px}",
  });
  await page.setViewportSize({ width: 320, height: 568 });
  await snap("small");
  assert.equal(
    await page.evaluate(() => document.documentElement.scrollWidth),
    320,
  );
  await page.setViewportSize({ width: 844, height: 390 });
  await snap("wide");
  assert.ok(await row.isVisible());
  assert.equal(
    await page.evaluate(() => document.documentElement.scrollWidth),
    844,
  );
  assert.deepEqual(errors, []);
  console.log(
    "Phone swipes, action sheet, reply, dismiss and navigation passed",
  );
} finally {
  await browser.close();
}
