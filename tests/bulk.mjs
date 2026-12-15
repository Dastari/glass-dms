import { chromium } from "playwright";
import fs from "node:fs";
import assert from "node:assert/strict";
const { username, secret } = JSON.parse(
  fs.readFileSync(new URL("../.local-mail/admin.json", import.meta.url)),
);
assert.equal(username, "admin@glass.test");
const browser = await chromium.launch({ channel: "chromium" });
const page = await browser.newPage({ viewport: { width: 1420, height: 930 } });
page.setDefaultTimeout(20000);
const errors = [];
page.on("pageerror", (err) => errors.push(err.message));
const button = (name) => page.getByRole("button", { name, exact: true });
const src = "Bulk " + Date.now(),
  dst = src + " target";
const send = async (op, data) => {
  const response = await page.request.post("http://localhost:8890/api/" + op, {
    headers: { "X-Glass-Mail": "1" },
    data,
  });
  assert.ok(response.ok(), op + " " + response.status());
};
const messages = async (folder) =>
  (
    await page.request.get(
      "http://localhost:8890/api/messages?folder=" + encodeURIComponent(folder),
    )
  ).json();
const owned = [];
try {
  await page.goto("http://localhost:8890/");
  await page.getByLabel("Email address").fill(username);
  await page.getByLabel("Password", { exact: true }).fill(secret);
  await button("Sign in").click();
  await button("Create mailbox").waitFor();
  for (const name of [src, dst]) {
    await send("folders", { action: "create", name, folder: "" });
    owned.push(name);
  }
  const inbox = await messages("INBOX");
  assert.ok(inbox.items.length);
  for (let i = 0; i < 2; i++)
    await send("action", {
      folder: "INBOX",
      generation: inbox.generation,
      id: inbox.items[0].id,
      action: "copy",
      dest: src,
    });
  const copied = await messages(src);
  await send("action", {
    folder: src,
    generation: copied.generation,
    ids: copied.items.map((m) => m.id),
    action: "unread",
  });
  await page.reload();
  const folderRow = (name) =>
    page
      .locator(".mail-nav .fa-list-row")
      .filter({ has: page.getByText(name, { exact: true }) });
  const count = (name, n) =>
    folderRow(name)
      .locator(".fa-list-row-trailing")
      .filter({ hasText: String(n) })
      .waitFor();
  await count(src, 2);
  await folderRow(src).click();
  const rows = page.locator(".mail-row");
  await rows.nth(1).waitFor();
  await button("Sort messages").click();
  await page.getByRole("menuitem", { name: /Oldest first/ }).click();
  await rows.nth(1).waitFor();
  await button("Sort messages").click();
  await page.getByRole("menuitem", { name: /Newest first/ }).click();
  await rows.nth(1).waitFor();
  await rows.first().hover();
  await page.locator(".mail-row-more").first().click();
  await page.getByRole("menuitem", { name: "Reply all" }).waitFor();
  await page.keyboard.press("Escape");
  await rows.first().click();
  await page.locator(".reader article h1").waitFor();
  await count(src, 1);
  const positions = () =>
    page
      .locator(
        ".list-heading h1, .rows .mail-row, .row-head, .mail-row .subject, .mail-row .preview, .reader article h1",
      )
      .evaluateAll((nodes) =>
        nodes.map((node) => {
          const { x, y, height } = node.getBoundingClientRect();
          return [x, y, height];
        }),
      );
  const geometry = await positions();
  await button("Select messages").click();
  await page.getByText("0 selected", { exact: true }).waitFor();
  assert.deepEqual(await positions(), geometry);
  await button("Cancel selection").click();
  assert.deepEqual(await positions(), geometry);
  await rows.nth(1).click({ modifiers: ["Shift"] });
  await page.getByText("2 selected", { exact: true }).waitFor();
  assert.deepEqual(await positions(), geometry);
  await page.keyboard.press("Escape");
  assert.deepEqual(await positions(), geometry);
  await rows.nth(1).click({ modifiers: ["Control"] });
  await page.getByText("2 selected", { exact: true }).waitFor();
  assert.deepEqual(await positions(), geometry);
  const radii = await rows.evaluateAll((nodes) =>
    nodes.map((row) => {
      const css = getComputedStyle(row);
      return [
        parseFloat(css.borderTopLeftRadius),
        parseFloat(css.borderBottomLeftRadius),
      ];
    }),
  );
  assert.ok(radii[0][0] > 0 && radii[1][1] > 0);
  assert.equal(radii[0][1], 0);
  assert.equal(radii[1][0], 0);
  const start = await rows.first().boundingBox();
  const end = await button(dst).boundingBox();
  await page.mouse.move(start.x + start.width - 70, start.y + 48);
  await page.mouse.down();
  await page.mouse.move(end.x + 30, end.y + 12, { steps: 25 });
  await page.locator("[data-drop-over]").first().waitFor({ timeout: 2500 });
  await page.waitForFunction(
    ({ x, y }) => {
      const rect = document
        .querySelector(".mail-drag-preview")
        ?.getBoundingClientRect();
      const lift = document
        .querySelector(".fa-dnd-lift")
        ?.getBoundingClientRect();
      return (
        rect &&
        lift &&
        Math.abs(lift.left - rect.left) < 1 &&
        Math.abs(lift.top - rect.top) < 1 &&
        rect.left > x &&
        rect.left < x + 30 &&
        rect.bottom < y &&
        rect.bottom > y - 30
      );
    },
    { x: end.x + 30, y: end.y + 12 },
    { timeout: 2200 },
  );
  const done = page.waitForResponse((r) => r.url().endsWith("/api/action"));
  await page.mouse.up();
  const response = await done;
  assert.ok(response.ok());
  assert.equal(response.request().postDataJSON().ids.length, 2);
  await page.locator(".reader article").waitFor({ state: "detached" });
  await count(dst, 1);
  assert.equal(
    await folderRow(src).locator(".fa-list-row-trailing").count(),
    0,
  );
  assert.equal((await messages(src)).total, 0);
  assert.equal((await messages(dst)).total, 2);
  await folderRow(dst).click();
  await rows.nth(1).waitFor();
  await folderRow(dst).focus();
  const press = (key) => page.keyboard.press(key);
  await press("ArrowRight");
  assert.ok(await rows.first().evaluate((el) => el === document.activeElement));
  await press("Enter");
  await page.locator(".reader article h1").waitFor();
  await press("ArrowDown");
  await rows.nth(1).evaluate((el) => {
    if (document.activeElement !== el) throw Error("Arrow down");
  });
  await press("Shift+ArrowUp");
  await page.getByText("2 selected", { exact: true }).waitFor();
  await press("Shift+Delete");
  await page.getByText(/This will bypass Trash/).waitFor();
  await button("Cancel").click();
  await page.getByRole("alertdialog").waitFor({ state: "detached" });
  assert.equal((await messages(dst)).total, 2);
  await rows.first().focus();
  await press("Escape");
  await press("/");
  const search = page.getByLabel("Search mailbox", { exact: true });
  await search.fill("rfu");
  await press("Shift+Delete");
  assert.equal(await page.getByRole("alertdialog").count(), 0);
  await search.fill("");
  await rows.first().focus();
  await press("Control+Space");
  await page
    .getByText("1 selected", { exact: true })
    .waitFor({ timeout: 2000 });
  await press("Control+a");
  await page.getByText("2 selected", { exact: true }).waitFor();
  await press("Shift+Delete");
  await page.getByText(/This will bypass Trash/).waitFor();
  const deleted = page.waitForResponse((r) => r.url().endsWith("/api/action"));
  await button("Delete").click();
  assert.equal((await deleted).request().postDataJSON().action, "delete");
  assert.equal((await messages(dst)).total, 0);
  await page.getByRole("alertdialog").waitFor({ state: "detached" });
  await press("?");
  await page.getByRole("dialog", { name: "Keyboard shortcuts" }).waitFor();
  await press("Escape");
  assert.deepEqual(errors, []);
  console.log(
    "Unread badges, row actions, range selection and two-message drag passed",
  );
} finally {
  for (const folder of owned)
    await send("folders", { action: "delete", folder });
  await browser.close();
}
