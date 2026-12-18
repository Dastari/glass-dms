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
async function surfaces(inOrganizer) {
  const results = {};
  const pairs = [
    [".mail-canvas", ".mail-canvas"],
    [".mail-window > .mail-top", ".organizer .mail-top"],
    [".workspace .mail-nav", ".organizer .book-nav"],
    [".workspace .fa-pane-surface", ".organizer-panel"],
  ];
  const original = await page.evaluate(() => {
    const { style, mode } = document.documentElement.dataset;
    return { style, mode };
  });
  const setTheme = (theme) =>
    page.evaluate((values) => {
      const { dataset } = document.documentElement;
      for (const key of ["mode", "style"]) {
        if (values[key]) dataset[key] = values[key];
        else delete dataset[key];
      }
    }, theme);
  try {
    for (const style of ["glass", "flat"]) {
      for (const mode of ["dark", "light"]) {
        await setTheme({ style, mode });
        results[style + "-" + mode] = await page.evaluate(
          (selectors) => {
            const surface = (selector) => {
              const css = getComputedStyle(document.querySelector(selector));
              return [
                css.backgroundColor,
                css.backgroundImage,
                css.backdropFilter,
              ].join("|");
            };
            return selectors.map(surface);
          },
          pairs.map((pair) => pair[inOrganizer ? 1 : 0]),
        );
      }
    }
  } finally {
    await setTheme(original);
  }
  return results;
}
async function checkLayout(kind, mobile = false) {
  await page.setViewportSize(mobile ? { width: 375, height: 812 } : desktop);
  await page.waitForTimeout(400);
  if (process.env.SHOTS)
    await page.screenshot({
      path: "/tmp/book-" + kind + (mobile ? "-mobile" : "") + ".png",
    });
  if (mobile) {
    if (kind === "contact") await button("Contacts").click();
    const bar = await page.locator(".organizer .search-line").boundingBox();
    assert.ok(bar.y + bar.height >= 810);
    assert.equal(await page.locator(".book-nav").count(), 0);
  }
  if (kind === "event") {
    assert.ok(
      await page.locator(".fa-sch-month-grid").evaluate((el) => {
        const frame = el.getBoundingClientRect();
        const main = el.closest(".book-main").getBoundingClientRect();
        return (
          getComputedStyle(el).borderWidth === "0px" &&
          frame.left === main.left &&
          frame.right === main.right
        );
      }),
    );
  }
  const box = await page.locator(".organizer").boundingBox();
  assert.equal(box.width, mobile ? 375 : desktop.width);
  assert.ok(
    await page
      .locator(
        mobile || kind === "contact"
          ? ".organizer .search-line"
          : ".fa-sch-head",
      )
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
  for (const path of ["mail", "calendar", "contacts"]) {
    const result = await page.request.get("http://localhost:8890/" + path);
    assert.equal(result.status(), 200);
    assert.match(result.headers()["content-type"], /text\/html/);
  }
  const mailSurfaces = await surfaces(false);
  for (const kind of ["event", "contact"]) {
    const name = "Sandbox " + kind + Date.now();
    await button(kind === "event" ? "Calendar" : "Contacts").click();
    const title = kind === "event" ? "Calendar" : "Contacts";
    assert.equal(
      await page.locator(".organizer .brand").innerText(),
      "Glass " + title,
    );
    const path = "/" + title.toLowerCase();
    assert.equal(new URL(page.url()).pathname, path);
    assert.equal(await page.locator("main.organizer").count(), 1);
    assert.equal(await page.locator(".mail-window").count(), 0);
    await page.goBack();
    await page.locator(".mail-window").waitFor();
    await page.goForward();
    await page.locator("main.organizer").waitFor();
    assert.equal(new URL(page.url()).pathname, path);
    await button("Hide sidebar").click();
    await page.locator(".book-nav").waitFor({ state: "hidden" });
    await button("Show sidebar").click();
    await button(title + " settings").click();
    await page
      .getByText(
        kind === "event" ? "CalDAV calendars" : "CardDAV address books",
      )
      .waitFor();
    const settings = page.getByRole("dialog", { name: "User settings" });
    await settings.waitFor();
    await page.waitForTimeout(350);
    assert.deepEqual(await page.locator("main.organizer").boundingBox(), {
      x: 0,
      y: 0,
      ...desktop,
    });
    await settings
      .getByText(kind === "event" ? "Contacts" : "Calendar", { exact: true })
      .click();
    await settings
      .getByText(
        kind === "event" ? "CardDAV address books" : "CalDAV calendars",
      )
      .waitFor();
    await settings.getByText("Account", { exact: true }).click();
    await settings.getByText("Primary account").waitFor();
    await button("Done").click();
    await button("New " + kind).click();
    const dlg =
      kind === "contact"
        ? page.getByRole("region", { name: "New contact" })
        : page.getByRole("dialog").last();
    if (kind === "contact") {
      await dlg.waitFor();
      assert.equal(await page.getByRole("dialog").count(), 0);
      assert.ok((await dlg.boundingBox()).x > 0);
    }
    await dlg
      .getByLabel(kind === "event" ? "Title" : "Name", { exact: true })
      .fill(name);
    await page.evaluate(() => history.back());
    await page
      .getByRole("alertdialog")
      .getByRole("button", { name: "Cancel" })
      .click();
    await page.waitForURL("**" + path);
    assert.equal(
      await dlg
        .getByLabel(kind === "event" ? "Title" : "Name", { exact: true })
        .inputValue(),
      name,
    );
    if (kind === "event") {
      await dlg.getByRole("checkbox", { name: "All day" }).click();
    }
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
    assert.deepEqual(await surfaces(true), mailSurfaces, kind);
    if (kind === "event") {
      const search = page.getByLabel("Search Calendar", { exact: true });
      const tools = await page.locator(".book-nav .nav-tools").boundingBox();
      const field = await search.boundingBox();
      const calendars = await page
        .locator(".book-nav .calendar-list")
        .boundingBox();
      const upcomingTitle = await page.locator(".upcoming h3").boundingBox();
      assert.ok(tools.y + tools.height <= field.y);
      assert.ok(field.y + field.height <= calendars.y);
      assert.ok(calendars.y + calendars.height <= upcomingTitle.y);
      await search.fill(name);
      await page
        .locator(".book-nav .book-results button")
        .filter({ hasText: name })
        .click();
      assert.equal(
        await dlg.getByLabel("Title", { exact: true }).inputValue(),
        name,
      );
      await button("Cancel").click();
      await search.fill("");
      await button("Next 30 days").click();
      await button("Back to today").click();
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
      const upcoming = page
        .locator(".upcoming button")
        .filter({ hasText: name });
      await upcoming.getByText("All-day").waitFor();
      await upcoming.click();
      assert.equal(
        await dlg.getByLabel("Title", { exact: true }).inputValue(),
        name,
      );
      await button("Cancel").click();
    }
    await checkLayout(kind, true);
    if (kind === "event") {
      assert.equal(await button("Upcoming").count(), 0);
      await button("Calendar options").click();
      await page.getByRole("menuitem", { name: "Calendar settings" }).click();
      await button("Done").click();
    }
    if (kind === "contact") {
      await button("New contact").click();
      await dlg.waitFor();
      assert.equal((await dlg.boundingBox()).width, 375);
      await dlg.getByLabel("Name", { exact: true }).fill("Unsaved");
      await dlg.getByRole("button", { name: "Cancel" }).click();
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
    await page.reload();
    await page.locator("main.organizer").waitFor();
    assert.equal(new URL(page.url()).pathname, path);
    await entry.click();
    if (kind === "contact") await button("Edit").click();
    await button("Delete").click();
    await page
      .getByRole("alertdialog")
      .getByRole("button", { name: "Delete" })
      .click();
    await entry.waitFor({ state: "hidden" });
    await button("Mail").click();
    await page.waitForURL("**/mail");
    await page.locator(".mail-window").waitFor();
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
