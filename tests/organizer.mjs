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
const base = "http://localhost:8890/api/";
const button = (name) => page.getByRole("button", { name, exact: true });

const errors = [];
page.on("pageerror", (e) => errors.push(e.message));
const desktop = { width: 1480, height: 980 };
async function checkLayout(kind, mobile = false) {
  await page.setViewportSize(mobile ? { width: 375, height: 812 } : desktop);
  await page.waitForTimeout(400);
  if (process.env.SHOTS)
    await page.screenshot({
      path: "/tmp/book-" + kind + (mobile ? "-mobile" : "") + ".png",
    });
  const box = await page.locator(".organizer").boundingBox();
  assert.equal(box.width, mobile ? 375 : desktop.width);
  assert.ok(
    await page
      .locator(".book-tools")
      .evaluate((el) => el.scrollWidth <= el.clientWidth),
  );
}
try {
  await page.addInitScript(() => {
    Object.defineProperties(navigator, {
      setAppBadge: { value: async (n) => (window.badge = n) },
      clearAppBadge: { value: async () => (window.badge = 0) },
    });
  });
  await page.goto("http://localhost:8890/");
  await page.getByLabel("Email address").fill(username);
  await page.getByLabel("Password", { exact: true }).fill(secret);
  await button("Sign in").click();
  await button("Compose").waitFor();
  const session = await (await page.request.get(base + "session")).json();

  const headers = { "X-Glass-Mail": "1", "X-Glass-Identity": session.identity };
  const count = (
    await (await page.request.get(base + "badge", { headers })).json()
  ).unread;
  assert.ok(Number.isInteger(count));
  await page.waitForFunction((n) => window.badge === n, count);
  assert.equal(
    await page
      .locator("link[rel=icon]")
      .evaluate((el) => el.href.startsWith("data:")),
    count > 0,
  );
  for (const kind of ["event", "contact"]) {
    const name = "Sandbox " + kind + Date.now();
    await button(kind === "event" ? "Calendar" : "Contacts").click();
    await button("New " + kind).click();
    const dlg = page.getByRole("dialog").last();
    await dlg
      .getByLabel(kind === "event" ? "Title" : "Name", { exact: true })
      .fill(name);
    if (kind === "contact") {
      await dlg.getByLabel("Email", { exact: true }).fill("friend@glass.test");
      await button("Add email").click();
      await dlg.getByLabel("Email 2", { exact: true }).fill("work@glass.test");
      await dlg.getByLabel("Group", { exact: true }).fill("Family");
      await dlg.getByLabel("Phone", { exact: true }).fill("+610001");
    }
    await button("Save").click();
    const entry = page
      .locator(kind === "contact" ? ".directory-rows" : ".fa-sch-month")
      .getByText(name, { exact: true })
      .first();
    await entry.waitFor();
    await checkLayout(kind);
    if (kind === "event") {
      for (const view of ["Day", "Week", "Agenda", "Month"]) {
        await page
          .locator(".fa-sch-views")
          .getByText(view, { exact: true })
          .first()
          .click();
        await page
          .locator('.fa-scheduler[data-view="' + view.toLowerCase() + '"]')
          .getByText(name, { exact: true })
          .first()
          .waitFor();
      }
    }
    await checkLayout(kind, true);
    if (kind === "contact") {
      await button("Contacts").click();
      await button("Lists").click();
      await page.locator("aside .person").filter({ hasText: "Family" }).click();
      await entry.click();
      await button("Email " + name).waitFor();
      await button("work@glass.test").waitFor();
      const people = await (
        await page.request.get(
          base +
            "recipients?From=" +
            encodeURIComponent(username) +
            "&fromProtocol=imap",
          { headers },
        )
      ).json();
      assert.ok(people.some((p) => p.value === "work@glass.test"));
    }
    await page.setViewportSize(desktop);
    await button("Done").click();
    await page.reload();
    await button(kind === "event" ? "Calendar" : "Contacts").click();
    await entry.click();
    if (kind === "contact") await button("Edit").click();
    await button("Delete").click();
    await page
      .getByRole("alertdialog")
      .getByRole("button", { name: "Delete" })
      .click();
    await entry.waitFor({ state: "hidden" });
    await button("Done").click();
  }
  const title = "Weekly " + Date.now();
  await button("Calendar").click();
  await button("New event").click();
  const editor = page.getByRole("dialog").last();
  await editor.getByLabel("Title", { exact: true }).fill(title);
  await editor.getByText("Never", { exact: true }).click();
  await page.getByRole("option", { name: "Weekly", exact: true }).click();
  await editor.getByLabel("Starts", { exact: true }).fill("2026-01-07T09:00");
  await editor.getByLabel("Ends", { exact: true }).fill("2026-01-07T10:00");
  await button("Save").click();
  const series = page
    .locator(".fa-sch-month")
    .getByText(title, { exact: true });
  await series.nth(2).click();
  assert.equal(
    await editor.getByLabel("Starts", { exact: true }).inputValue(),
    "2026-01-21T09:00",
  );
  await editor
    .getByLabel("Title", { exact: true })
    .fill(title + " replacement");
  await button("Save").click();
  await button("Only this event").click();
  await page
    .locator(".fa-sch-month")
    .getByText(title + " replacement", { exact: true })
    .first()
    .waitFor();
  await series.nth(1).click();
  await editor.getByLabel("Title", { exact: true }).fill(title + " future");
  await button("Save").click();
  await button("This and future events").click();
  await page
    .locator(".fa-sch-month")
    .getByText(title + " future", { exact: true })
    .first()
    .waitFor();
  const op = async (data) =>
    (
      await page.request.post(base + "organizer", {
        headers,
        data: { kind: "event", ...data },
      })
    ).json();
  const events = (await op({ action: "list" })).filter((i) =>
    i.name.startsWith(title),
  );
  assert.equal(events.length, 3);
  assert.equal(events.find((i) => i.name === title).until, "2026-01-13");
  assert.equal(
    events.find((i) => i.name === title + " future").exceptions,
    "2026-01-21",
  );
  for (const event of events)
    await op({ action: "delete", id: event.id, tag: event.davTag });
  assert.deepEqual(errors, []);
  console.log("Inbox badges, calendar and contacts passed");
} finally {
  await browser.close();
}
