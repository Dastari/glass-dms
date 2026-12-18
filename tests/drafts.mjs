import { chromium } from "playwright";
import fs from "node:fs";
import assert from "node:assert/strict";
const { username, secret } = JSON.parse(
  fs.readFileSync(new URL("../.local-mail/admin.json", import.meta.url)),
);
assert.equal(username, "admin@glass.test");
const browser = await chromium.launch({ channel: "chromium" });
const page = await browser.newPage({ viewport: { width: 1480, height: 980 } });
page.setDefaultTimeout(10000);
const token = "Unified" + Date.now();
const base = "http://localhost:8890/api/";
const headers = { "X-Glass-Mail": "1" };
const draft = {
  id: crypto.randomUUID(),
  To: username,
  Cc: "",
  Bcc: "",
  Subject: token + " recovery",
  body: "Unsynced " + token,
};
const request = async (path, data) => {
  const response = await page.request.post(base + path, { headers, data });
  assert.ok(response.ok(), path + " " + response.status());
};
const fetchDrafts = async () =>
  (await page.request.get(base + "messages?folder=Drafts&q=" + token)).json();
const row = (name) =>
  page.locator(".mail-nav .fa-list-row").filter({ hasText: name }).first();
const search = async (text) => {
  const field = page.getByLabel("Search mailbox");
  await field.fill(text);
  await field.press("Enter");
};
const subject = page.getByLabel("Subject", { exact: true });
const dismiss = page.getByRole("button", { name: "Dismiss", exact: true });
const list = page.locator(".rows .mail-row");
try {
  await page.goto("http://localhost:8890/");
  await page.getByLabel("Email address").fill(username);
  await page.getByLabel("Password", { exact: true }).fill(secret);
  await page.getByRole("button", { name: "Sign in" }).click();
  await row("Inbox").waitFor();
  await request("drafts", draft);
  await request("save-to-mailbox", {
    ...draft,
    id: crypto.randomUUID(),
    Subject: token + " mailbox",
    body: "Cloud message",
  });
  await page.reload();
  await row("Drafts").waitFor();
  assert.equal(
    await page.getByText("Saved drafts", { exact: true }).count(),
    0,
  );
  await row("Drafts").click();
  await search(token);
  await list.filter({ hasText: token + " recovery" }).waitFor();
  await list.filter({ hasText: token + " mailbox" }).waitFor();
  await search("Unsynced " + token);
  await list
    .filter({ hasText: token + " mailbox" })
    .waitFor({ state: "detached" });
  await list.filter({ hasText: token + " recovery" }).click();
  assert.equal(await subject.inputValue(), draft.Subject);
  await dismiss.click();
  await dismiss.waitFor({ state: "hidden" });
  await search(token);
  await list.filter({ hasText: token + " mailbox" }).click();
  await subject.fill(token + " revised");
  await page.getByText("Draft saved", { exact: true }).first().waitFor();
  await dismiss.click();
  await dismiss.waitFor({ state: "hidden" });
  const revised = list.filter({ hasText: token + " revised" });
  const recovery = list.filter({ hasText: token + " recovery" });
  await revised.waitFor();
  await recovery.click();
  await subject.fill(token + " pending");
  await revised.click();
  await page.waitForFunction(
    (expected) =>
      document.querySelector('input[aria-label="Subject"]')?.value === expected,
    token + " revised",
  );
  await list.filter({ hasText: token + " pending" }).waitFor();
  const failSave = (route) =>
    route.fulfill({ status: 500, json: { error: "Draft test error" } });
  await page.route("**/api/drafts", failSave);
  await subject.fill(token + " updated");
  await row("Inbox").click();
  await page.getByText("Draft test error").waitFor();
  assert.equal(await subject.inputValue(), token + " updated");
  const calendar = page.getByRole("button", { name: "Calendar", exact: true });
  const failed = page.waitForResponse(
    (r) => r.url().endsWith("/api/drafts") && r.status() === 500,
  );
  await calendar.click();
  await failed;
  assert.equal(new URL(page.url()).pathname, "/");
  assert.equal(await subject.inputValue(), token + " updated");
  await page.unroute("**/api/drafts", failSave);
  await subject.fill(token + " final");
  await calendar.click();
  await page.waitForURL("**/calendar");
  await page.locator("main.organizer").waitFor();
  await page.goBack();
  await row("Inbox").waitFor();
  assert.equal(await subject.count(), 0);
  await row("Inbox").click();
  await dismiss.waitFor({ state: "hidden" });
  await page.getByRole("heading", { name: "Inbox", exact: true }).waitFor();
  const result = await fetchDrafts();
  assert.deepEqual(result.items.map((i) => i.subject).sort(), [
    token + " final",
    token + " pending",
  ]);
  const denied = await page.request.post(base + "folders", {
    headers,
    data: { action: "delete", folder: "Drafts" },
  });
  assert.equal(denied.status(), 403);
  console.log(
    "Draft search, dismissal, navigation, failed saves, replacement and folder protection passed",
  );
} finally {
  try {
    const result = await fetchDrafts();
    for (const item of result.items ?? [])
      if (item.subject.startsWith(token))
        await request("action", {
          folder: "Drafts",
          generation: result.generation,
          id: item.id,
          action: "delete",
        });
    await page.request.delete(base + "drafts", {
      headers,
      data: { id: draft.id },
    });
  } finally {
    await browser.close();
  }
}
