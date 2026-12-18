import { chromium } from "playwright";
import fs from "node:fs";
import assert from "node:assert/strict";
const { username, secret } = JSON.parse(
  fs.readFileSync(new URL("../.local-mail/admin.json", import.meta.url)),
);
assert.equal(username, "admin@glass.test");
const browser = await chromium.launch({ channel: "chromium" });
const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
const errors = [];
page.on("pageerror", (e) => errors.push(e.message));
page.setDefaultTimeout(10000);
const button = (name) => page.getByRole("button", { name, exact: true });
const tab = (name) => page.getByRole("tab", { name, exact: true });
const title = (prefix) =>
  page.waitForFunction(
    (p) =>
      document.title.startsWith(p) && document.title.endsWith("Glass Mail"),
    prefix,
  );
try {
  await page.goto("http://localhost:8890/");
  await page.getByLabel("Email address").fill(username);
  await title("Sign in");
  await page.getByLabel("Password", { exact: true }).fill(secret);
  await button("Sign in").click();
  await button("User settings").waitFor();
  await title("Inbox");
  const footer = page.locator(".mail-nav footer");
  assert.equal((await footer.innerText()).trim(), "Cleanup");
  await page.getByRole("button", { name: "User settings", exact: true }).click();
  await page.getByText("Primary account", { exact: true }).waitFor();
  await title("Account");
  await tab("App passwords").click();
  await button("New password").click();
  const deviceName = "Test phone " + Date.now();
  await page.getByLabel("Device name").fill(deviceName);
  assert.equal(
    await page
      .getByRole("switch", { name: "IMAP" })
      .getAttribute("aria-checked"),
    "true",
  );
  assert.equal(await button("Generate password").isDisabled(), true);
  await page.getByLabel("Current Glass Mail password").fill(secret);
  await button("Generate password").click();
  await button("Copy password").waitFor();
  await page
    .getByRole("dialog", { name: deviceName })
    .getByRole("button", { name: "Done" })
    .click();
  const deviceRow = page.getByText(deviceName, { exact: true }).first();
  await deviceRow.click({ button: "right" });
  await page.getByText("Revoke password", { exact: true }).first().click();
  await button("Revoke").click();
  await deviceRow.waitFor({ state: "hidden" });
  await button("Done").click();
  await title("Inbox");
  const panes = await page
    .locator(".mail-nav,.list,.reader")
    .evaluateAll((nodes) => nodes.map((el) => el.getBoundingClientRect()));
  assert.equal(panes.length, 3);
  for (let i = 1; i < 3; i++)
    assert.ok(Math.abs(panes[i].left - panes[i - 1].right) <= 1.1);
  const handle = await page.locator(".fa-split-handle").first().boundingBox();
  assert.ok(handle.width >= 9);
  await page.mouse.move(handle.x + handle.width / 2, handle.y + 80);
  await page.mouse.down();
  await page.mouse.move(handle.x + 50, handle.y + 80, { steps: 10 });
  await page.mouse.up();
  assert.ok(
    (await page.locator(".mail-nav").boundingBox()).width > panes[0].width + 20,
  );
  await button("Account menu").click();
  await page.getByRole("menuitem", { name: "Server administration" }).click();
  await page.waitForURL("**/admin");
  await page.reload();
  await tab("Domains").click();
  await button("New domain").click();
  await title("New domain");
  await page.getByLabel("Domain name", { exact: true }).fill("example.test");
  await button("Cancel").click();
  await title("Domains");
  await tab("Hosted mailboxes").click();
  await button("New mailbox").click();
  await page.getByLabel("Mailbox name", { exact: true }).fill("test");
  await button("Cancel").click();
  await tab("Import").click();
  await title("Import");
  await page.getByLabel("Destination folder", { exact: true }).waitFor();
  await tab("Domains").click();
  await button("glass.test").click();
  await page.locator(".admin-zone").filter({ hasText: "v=DMARC1" }).waitFor();
  await tab("External mail check").click();
  await page.getByRole("switch", { name: "Include POP3" }).click();
  await page
    .locator("code")
    .filter({ hasText: "--services 25,465,587,993,995" })
    .waitFor();
  await button("Done").click();
  await tab("Message analysis").click();
  await page.getByText("OpenAI Decisions API key", { exact: true }).waitFor();
  await tab("Delivery").click();
  await page.waitForURL("**/admin#delivery");
  await page.reload();
  await button("glass.test").click();
  const domain = page.getByRole("dialog", { name: "glass.test" });
  await domain.getByText("Direct MX", { exact: true }).first().waitFor();
  await domain.getByRole("button", { name: "Done" }).click();
  await button("Configure relay").click();
  await page.getByText("SMTP2GO API key", { exact: true }).first().waitFor();
  await button("Done").click();
  {
    const snapshot = page.waitForResponse(
      (r) =>
        r.url().endsWith("/api/admin") &&
        r.request().postDataJSON().action === "activity",
    );
    await tab("Activity").click();
    const data = await (await snapshot).json();
    assert.ok(data.mailboxes.some((m) => m.email === username));
    assert.ok(data.events.length <= 50 && data.total >= data.events.length);
    const report = page.locator(".mail-activity");
    await report.getByRole("button", { name: "Last 24 hours" }).click();
    await report.getByRole("button", { name: "Storage" }).click();
    await report.getByText(username, { exact: true }).first().waitFor();
  }
  await tab("Queue").click();
  await button("Refresh queue").click();
  {
    await tab("Server settings").click();
    await page
      .getByText("Approved import and sync hosts", { exact: true })
      .waitFor();
    await page
      .getByText("Mail authentication", { exact: true })
      .first()
      .waitFor();
    await button("Save settings").waitFor();
  }
  await button("Back to Mail").click();
  await page.setViewportSize({ width: 390, height: 844 });
  await button("Account menu").click();
  await page.getByRole("menuitem", { name: "Server administration" }).click();
  await button("Back to Mail").click();
  await button("Mailboxes").click();
  await button("User settings").click();
  await page.getByText("Primary account", { exact: true }).waitFor();
  await button("Done").click();
  await button("Account menu").click();
  await page.getByRole("menuitem", { name: "Sign out" }).click();
  await page.getByLabel("Email address").waitFor();
  assert.deepEqual(errors, []);
  console.log("Administration, desktop dividers, resize and mobile passed");
} finally {
  await browser.close();
}
