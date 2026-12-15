// Called by check_native_admin.py only on the disposable loopback server.
import { chromium } from "playwright";
import assert from "node:assert/strict";
import fs from "node:fs";
const { url, token, target, subject } = JSON.parse(fs.readFileSync(0, "utf8"));
assert.equal(new URL(url).hostname, "127.0.0.1");
const browser = await chromium.launch({ channel: "chromium" });
try {
  const page = await browser.newPage({
    viewport: { width: 1500, height: 1100 },
  });
  page.setDefaultTimeout(12000);
  await page.context().addCookies([{ name: "glass", value: token, url }]);
  await page.goto(url);
  const linked = page.locator(".linked-tree").filter({ hasText: target });
  await linked.getByRole("button", { name: "Expand " + target }).click();
  const dest = linked.locator(".fa-list-row").filter({ hasText: "Junk" });
  await dest.waitFor();
  const row = page.locator(".mail-row").filter({ hasText: subject });
  await row.waitFor();
  const start = await row.boundingBox();
  const end = await dest.boundingBox();
  await page.mouse.move(start.x + 75, start.y + 30);
  await page.mouse.down();
  await page.mouse.move(end.x + 30, end.y + 14, { steps: 30 });
  await linked.locator("[data-drop-over]").waitFor();
  const response = page.waitForResponse(
    (r) =>
      r.url().endsWith("/api/mailboxes") &&
      r.request().postDataJSON().action === "transfer",
  );
  await page.mouse.up();
  const result = await response;
  assert.equal(result.request().postDataJSON().dest, "Junk");
  assert.ok(result.ok());
  await row.waitFor({ state: "detached" });
  await dest.click();
  await page.locator(".current-mailbox").filter({ hasText: target }).waitFor();
  await page.locator(".list-heading h1").filter({ hasText: "Junk" }).waitFor();
  await row.waitFor();
  console.log(
    "Cross-mailbox sidebar drag and opening the destination folder passed",
  );
} finally {
  await browser.close();
}
