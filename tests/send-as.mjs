import { chromium } from "playwright";
import fs from "node:fs";
import assert from "node:assert/strict";
const { username, secret } = JSON.parse(
  fs.readFileSync(new URL("../.local-mail/admin.json", import.meta.url)),
);
assert.equal(username, "admin@glass.test");
const browser = await chromium.launch({ channel: "chromium" });
const page = await browser.newPage({ viewport: { width: 1480, height: 980 } });
page.setDefaultTimeout(12000);
const alias = "alias-" + Date.now() + "@glass.test";
const base = "http://localhost:8890/api/";
const button = (name) => page.getByRole("button", { name, exact: true });
let headers;
const change = (action) =>
  page.request.post(base + "mailbox-settings", {
    headers,
    data: {
      action,
      address: alias,
      mailboxEmail: username,
      mailboxProtocol: "imap",
    },
  });
try {
  await page.goto("http://localhost:8890/");
  await page.getByLabel("Email address").fill(username);
  await page.getByLabel("Password", { exact: true }).fill(secret);
  await button("Sign in").click();
  await button("Compose").waitFor();
  const session = await (await page.request.get(base + "session")).json();
  headers = { "X-Glass-Mail": "1", "X-Glass-Identity": session.identity };
  const created = await change("alias-add");
  assert.ok(created.ok(), await created.text());
  await page.reload();
  await button("Compose").click();
  await page.getByRole("combobox", { name: "From", exact: true }).click();
  await page.getByRole("option").filter({ hasText: alias }).click();
  await page.getByLabel("To", { exact: true }).fill(username);
  await page.getByLabel("Subject", { exact: true }).fill(alias);
  await page.locator(".fa-rich-text-editable").fill("Local alias check");
  await page
    .locator(".compose")
    .getByRole("button", { name: "Dismiss", exact: true })
    .click();
  await page
    .locator(".compose")
    .getByRole("button", { name: "Dismiss", exact: true })
    .waitFor({ state: "hidden" });
  const folder = (name) =>
    page.locator(".mail-nav .fa-list-row").filter({ hasText: name }).first();
  await folder("Drafts").click();
  const row = page.locator(".mail-row").filter({ hasText: alias }).first();
  await row.click();
  await page
    .getByRole("combobox", { name: "From", exact: true })
    .filter({ hasText: alias })
    .waitFor();
  const response = page.waitForResponse(
    (r) =>
      r.url().endsWith("/api/outbox") &&
      r.request().postDataJSON().action === "schedule",
  );
  await button("Send").click();
  const sent = await response;
  assert.ok(sent.ok(), await sent.text());
  const job = (await sent.json()).find((j) => j.subject === alias);
  assert.equal(job.state, "waiting");
  await folder("Outbox").click();
  await row.click();
  await page
    .locator(".outbox-message")
    .getByText("From " + alias)
    .waitFor();
  await button("Send now").waitFor();
  await page
    .locator(".outbox-message")
    .getByRole("button", { name: "Unsend", exact: true })
    .click();
  await page.locator(".compose").waitFor();
  assert.equal(
    await page.getByLabel("Subject", { exact: true }).inputValue(),
    alias,
  );
  await row.waitFor({ state: "hidden" });
  const requeued = page.waitForResponse(
    (r) =>
      r.url().endsWith("/api/outbox") &&
      r.request().postDataJSON().action === "schedule",
  );
  await button("Send").click();
  assert.ok((await requeued).ok());
  await row.waitFor();
  await page.goto("about:blank");
  for (let i = 0; i < 40; i++) {
    const result = await page.request.post(base + "outbox", {
      headers,
      data: { action: "list" },
    });
    const row = (await result.json()).find((j) => j.id === job.id);
    if (!row) break;
    assert.notEqual(row.state, "attention", row.note);
    await new Promise((r) => setTimeout(r, 500));
  }
  await page.goto("http://localhost:8890/");
  await folder("Inbox").click();
  const loaded = page.waitForResponse("**/api/message?*");
  await row.click();
  const message = await (await loaded).json();
  assert.ok(message.sender.includes(alias), message.sender);
  assert.ok((await change("alias-remove")).ok());
  const refused = await page.request.post(base + "send", {
    headers,
    data: {
      id: crypto.randomUUID(),
      From: username,
      To: username,
      sendAs: alias,
      body: "removed alias",
    },
  });
  assert.equal(refused.status(), 403);
  console.log(
    "Alias From, IMAP draft, local SMTP delivery and revocation passed",
  );
} finally {
  if (headers) await change("alias-remove").catch(() => {});
  await browser.close();
}
