// Exercises the native IMAP server with disposable copies, including reissued UIDs.
import { chromium } from "playwright";
import fs from "node:fs";
import assert from "node:assert/strict";

const { username, secret } = JSON.parse(
  fs.readFileSync(new URL("../.local-mail/admin.json", import.meta.url)),
);
assert.equal(username, "admin@glass.test");
const browser = await chromium.launch({ channel: "chromium" });
const page = await browser.newPage({ viewport: { width: 1500, height: 1000 } });
page.setDefaultTimeout(12000);
const base = "http://localhost:8890/";
const source = "Undo " + Date.now(),
  dest = source + " target";
const owned = [];
const button = (name) => page.getByRole("button", { name, exact: true });
const item = (name) => page.getByRole("menuitem", { name, exact: true });
const folder = (name) =>
  page
    .locator(".mail-nav .fa-list-row")
    .filter({ has: page.getByText(name, { exact: true }) });
const rows = page.locator(".mail-row");
const messages = async (name) =>
  (
    await page.request.get(
      base + "api/messages?folder=" + encodeURIComponent(name),
    )
  ).json();
const post = async (path, data) => {
  const response = await page.request.post(base + "api/" + path, {
    headers: { "X-Glass-Mail": "1" },
    data,
  });
  assert.ok(response.ok(), path + " " + response.status());
};
async function perform(action, click) {
  const response = page.waitForResponse(
    (r) =>
      r.url() === base + "api/action" &&
      r.request().postDataJSON().action === action,
  );
  await click();
  const result = await response;
  assert.ok(result.ok(), action + " " + result.status());
  await button("Refresh").waitFor();
  return result.json();
}
const undo = (action) =>
  perform(action, () => page.keyboard.press("Control+z"));
const menu = async (name) => {
  // Context menus are disabled while a previous mutation refreshes the rows.
  await page
    .locator(".mail-list-entry")
    .first()
    .locator(".mail-row-flag:enabled")
    .waitFor({ state: "attached" });
  await rows.first().click({ button: "right" });
  await item(name).click();
};
const transfer = async (action) => {
  await menu(action === "copy" ? "Copy to" : "Move to");
  const response = await perform(action, () =>
    page.getByRole("dialog").getByText(dest, { exact: true }).click(),
  );
  await page.getByRole("dialog").waitFor({ state: "detached" });
  return response;
};
try {
  await page.goto(base);
  await page.getByLabel("Email address").fill(username);
  await page.getByLabel("Password", { exact: true }).fill(secret);
  await button("Sign in").click();
  await button("Create mailbox").waitFor();
  for (const name of [source, dest]) {
    await post("folders", { action: "create", name });
    owned.push(name);
  }
  const inbox = await messages("INBOX");
  assert.ok(inbox.items.length);
  for (let i = 0; i < 2; i++) {
    await post("action", {
      action: "copy",
      folder: "INBOX",
      generation: inbox.generation,
      id: inbox.items[0].id,
      dest: source,
    });
  }
  const { items, generation } = await messages(source);
  const target = { folder: source, generation };
  await post("action", { ...target, action: "unflag", id: items[0].id });
  await post("action", { ...target, action: "flag", id: items[1].id });
  await post("action", {
    ...target,
    action: "unread",
    ids: items.map((i) => i.id),
  });
  await page.reload();
  await folder(source).click();
  await rows.nth(1).waitFor();
  const entry = page.locator(".mail-list-entry").first();
  const quickFlag = entry.locator(".mail-row-flag");
  const time = rows.first().locator("time");
  const opacity = (node) => node.evaluate((el) => getComputedStyle(el).opacity);
  const before = await rows.first().locator(".row-head strong").boundingBox();
  assert.equal(await opacity(time), "1");
  assert.equal(await opacity(quickFlag), "0");
  await rows.first().hover();
  assert.equal(await opacity(time), "0");
  await page.waitForFunction(() => {
    const flag = document.querySelector(".mail-row-flag");
    return flag && getComputedStyle(flag).opacity === "1";
  });
  assert.deepEqual(
    await rows.first().locator(".row-head strong").boundingBox(),
    before,
  );
  await perform("flag", () => quickFlag.click());
  await entry.locator('.mail-row-flag[aria-pressed="true"]').waitFor();
  assert.equal(await page.locator(".reader article").count(), 0);
  assert.equal((await messages(source)).items[0].seen, false);
  await undo("unflag");
  await entry.locator('.mail-row-flag[aria-pressed="false"]').waitFor();
  await perform("flag", () => quickFlag.click());
  await entry.locator('.mail-row-flag[aria-pressed="true"]').waitFor();
  await perform("unflag", () => quickFlag.click());
  await entry.locator('.mail-row-flag[aria-pressed="false"]').waitFor();
  await folder(source).hover();
  assert.equal(await opacity(time), "1");
  await rows.first().click({ modifiers: ["Control"] });
  await rows.nth(1).click({ modifiers: ["Control"] });
  await page.getByText("2 selected", { exact: true }).waitFor();
  const result = await perform("flag", () => menu("Flag message"));
  assert.deepEqual(result.changed, [items[0].id]);
  assert.ok((await messages(source)).items.every((m) => m.flagged));
  await transfer("move");
  await rows.nth(1).waitFor({ state: "detached" });
  assert.equal((await messages(dest)).total, 1);
  await undo("move");
  await rows.nth(1).waitFor();
  assert.equal((await messages(dest)).total, 0);
  const search = page.getByLabel("Search mailbox");
  await search.focus();
  await page.keyboard.press("Control+z");
  assert.ok((await messages(source)).items.every((m) => m.flagged));
  await search.blur();
  await undo("unflag");
  const reverted = await messages(source);
  assert.ok(reverted.items[0].id !== items[0].id);
  assert.deepEqual(
    reverted.items.map((m) => m.flagged),
    [false, true],
  );
  await transfer("copy");
  assert.equal((await messages(dest)).total, 1);
  await undo("delete");
  assert.equal((await messages(dest)).total, 0);
  assert.equal((await messages(source)).total, 2);
  await folder(source).click({ button: "right" });
  await item("Mark all as read").click();
  await folder(source)
    .locator(".fa-list-row-trailing")
    .waitFor({ state: "detached" });
  await undo("unread");
  assert.ok((await messages(source)).items.every((m) => !m.seen));
  await folder(source).click({ button: "right" });
  await item("Delete folder").click();
  await button("Delete").click();
  await page
    .locator(".trash-children")
    .getByText(source, { exact: true })
    .waitFor();
  assert.equal((await messages("Trash/" + source)).total, 2);
  await page.getByRole("alertdialog").waitFor({ state: "detached" });
  await page.keyboard.press("Control+z");
  await page
    .locator(".trash-children")
    .getByText(source, { exact: true })
    .waitFor({ state: "detached" });
  await folder(source).waitFor();
  assert.equal((await messages(source)).total, 2);
  await folder(source).click({ button: "right" });
  await item("Delete folder").click();
  await button("Delete").click();
  await page
    .locator(".trash-children")
    .getByText(source, { exact: true })
    .waitFor();
  await page.reload();
  await page
    .locator(".trash-children")
    .getByText(source, { exact: true })
    .click({ button: "right" });
  await item("Restore folder").click();
  await page
    .locator(".trash-children")
    .getByText(source, { exact: true })
    .waitFor({ state: "detached" });
  await folder(source).waitFor();
  assert.equal((await messages(source)).total, 2);
  console.log(
    "Undo across mixed flags, reissued UIDs, copy, folder read and input focus passed",
  );
} finally {
  const names = await (await page.request.get(base + "api/folders")).json();
  for (const { name } of names)
    if (owned.includes(name) || name === "Trash/" + source)
      await post("folders", { action: "delete", folder: name });
  await browser.close();
}
