import { chromium } from "playwright";
import fs from "node:fs";
import assert from "node:assert/strict";
import { day } from "../src/organizerData.ts";
const { username, secret } = JSON.parse(
  fs.readFileSync(new URL("../.local-mail/admin.json", import.meta.url)),
);
assert.equal(username, "admin@glass.test");
const browser = await chromium.launch({ channel: "chromium" });
const page = await browser.newPage({
  serviceWorkers: "block",
  viewport: { width: 1440, height: 840 },
});
page.setDefaultTimeout(7000);
const button = (name) => page.getByRole("button", { name, exact: true });
const tick = (name) => page.getByRole("checkbox", { name, exact: true });
const width = async () => (await page.locator(".mail-nav").boundingBox()).width;
const title = day(new Date());
const sources = ["Home", "Family"].map((label, i) => ({
  label,
  id: "source" + i,
  kind: "event",
  protocol: "imap",
  email: "other@example.org",
  url: "https://dav.example.org/" + i + "/",
}));
const saved = [];
await page.route("**/api/dav", (route) => {
  const d = route.request().postDataJSON();
  if (d.action === "sources") return route.fulfill({ json: sources });
  const source = sources.find((s) => s.id === d.source);
  assert.ok(source);
  if (d.action === "list")
    return route.fulfill({
      json: [
        {
          id: "same",
          name: source.label + " appointment",
          start: title + "T10:00",
          end: title + "T11:00",
          davPath: "same.ics",
          davTag: '"one"',
        },
      ],
    });
  saved.push(d);
  return route.fulfill({ json: true });
});
try {
  await page.goto("http://localhost:8890/");
  await page.getByLabel("Email address").fill(username);
  await page.getByLabel("Password", { exact: true }).fill(secret);
  await button("Sign in").click();
  for (const name of ["Calendar", "Contacts", "Mail"]) {
    const handle = page.locator(".fa-split-handle").first();
    await handle.waitFor();
    await page.waitForTimeout(300);
    const before = await width();
    const box = await handle.boundingBox();
    await page.mouse.move(box.x + 5, box.y + 50);
    await page.mouse.down();
    await page.mouse.move(box.x + 45, box.y + 50, { steps: 8 });
    await page.mouse.up();
    await page.waitForTimeout(180);
    const after = await width();
    assert.ok(after > before + 32);
    await button(name).click();
    await page.waitForURL("**/" + name.toLowerCase());
    await page
      .locator(
        name === "Mail"
          ? ".mail-window"
          : name === "Contacts"
            ? ".people"
            : ".fa-scheduler",
      )
      .waitFor();
    assert.ok(Math.abs((await width()) - after) < 3);
  }
  await button("Calendar").click();
  const event = (name) =>
    page
      .locator(".fa-sch-month")
      .getByText(name + " appointment", { exact: true })
      .first();
  await event("Family").waitFor();
  await tick("Family").click();
  await event("Family").waitFor({ state: "hidden" });
  await event("Home").click();
  await page.getByLabel("Title", { exact: true }).fill("Edited");
  await button("Save").click();
  await page.getByRole("dialog").waitFor({ state: "hidden" });
  assert.equal(saved.length, 1);
  assert.equal(saved[0].source, "source0");
  assert.match(saved[0].raw, /SUMMARY:Edited/);
  if (!(await tick("Household").count())) {
    await button("New category").click();
    await page.getByLabel("Category name").fill("Household");
    await button("Create category").click();
  }
  await tick("Household").waitFor();
  await tick("Calendar").click();
  await tick("Home").click();
  await button("New event").click();
  const dlg = page.getByRole("dialog").last();
  await dlg.getByText("Household", { exact: false }).first().waitFor();
  const name = "Local " + Date.now();
  await dlg.getByLabel("Title", { exact: true }).fill(name);
  await button("Save").click();
  const entry = page
    .locator(".fa-sch-month")
    .getByText(name, { exact: true })
    .first();
  await entry.waitFor();
  await tick("Household").click();
  await entry.waitFor({ state: "hidden" });
  await tick("Household").click();
  await entry.waitFor();
  await page.reload();
  await entry.waitFor();
  await entry.click();
  await button("Delete").click();
  await page
    .getByRole("alertdialog")
    .getByRole("button", { name: "Delete" })
    .click();
  await entry.waitFor({ state: "hidden" });
  await page.setViewportSize({ width: 390, height: 844 });
  await button("Calendar options").click();
  await page.getByRole("menuitem", { name: "Calendars", exact: true }).click();
  await tick("Household").click();
  await button("Done").click();
  console.log(
    "Shared drawer resizing, hosted categories, mobile selection and remote UID isolation passed",
  );
} finally {
  await browser.close();
}
