import { chromium } from "playwright";
import fs from "node:fs";
import assert from "node:assert/strict";

const { username, secret } = JSON.parse(
  fs.readFileSync(new URL("../.local-mail/admin.json", import.meta.url)),
);
assert.equal(username, "admin@glass.test");
const browser = await chromium.launch({ channel: "chromium" });
const page = await browser.newPage({
  serviceWorkers: "block",
  viewport: { width: 1440, height: 900 },
});
page.setDefaultTimeout(10000);
const button = (name) => page.getByRole("button", { name, exact: true });

async function slowSwitch(chunk, open, current, target) {
  const asset = "**/assets/" + chunk + "-*.js";
  let release;
  const paused = new Promise((resolve) => (release = resolve));
  await page.route(
    asset,
    async (route) => {
      await paused;
      await route.continue();
    },
    { times: 1 },
  );
  try {
    await Promise.all([page.waitForRequest(asset), open()]);
    // Hold the actual bundle beyond React's normal fallback delay.
    await page.waitForTimeout(500);
    assert.equal(await page.locator(".splash").count(), 0);
    assert.ok(await page.locator(current).isVisible());
  } finally {
    release();
  }
  await page.locator(target).waitFor();
}

async function checkButtons() {
  const header = page.locator(".person-card > header");
  await header.getByRole("button", { name: "Edit", exact: true }).waitFor();
  const buttons = await header.locator("button.icon").evaluateAll((nodes) =>
    nodes.map((node) => {
      const svg = getComputedStyle(node.querySelector("svg"));
      return {
        label: node.getAttribute("aria-label"),
        text: node.textContent.trim(),
        size: [
          node.offsetWidth,
          node.offsetHeight,
          svg.width,
          svg.height,
          svg.color,
          svg.strokeWidth,
        ],
      };
    }),
  );
  assert.equal(buttons.length, 3);
  assert.match(buttons[0].label, /^Share /);
  assert.equal(buttons[1].label, "Edit");
  assert.equal(buttons[2].label, "New contact");
  for (const action of buttons) {
    assert.equal(action.text, "");
    assert.deepEqual(action.size, buttons[2].size);
  }
}

async function checkCalendar() {
  const header = page.locator(".fa-sch-head");
  const title = header.locator(".fa-sch-title");
  const current = await title.innerText();
  await button("Previous month").click();
  assert.notEqual(await title.innerText(), current);
  await button("Today").click();
  assert.equal(await title.innerText(), current);
  const [file] = await Promise.all([
    page.waitForEvent("filechooser"),
    button("Import ICS").click(),
  ]);
  assert.equal(await file.element().getAttribute("accept"), ".ics");
  await file.setFiles([]);
  for (const width of [1440, 1024, 901, 701, 390, 320]) {
    await page.setViewportSize({ width, height: 844 });
    const phone = width <= 700;
    await page
      .locator(".calendar-actions")
      .waitFor({ state: phone ? "detached" : "visible" });
    if (width > 900) await page.locator(".book-nav").waitFor();
    else if (!phone) await button("Upcoming").waitFor();
    await page.evaluate(
      () =>
        new Promise((resolve) =>
          requestAnimationFrame(() => requestAnimationFrame(resolve)),
        ),
    );
    const actions = await header
      .locator(".fa-sch-nav button, .calendar-actions button")
      .evaluateAll((nodes) =>
        nodes
          .map((node) => {
            const rect = node.getBoundingClientRect();
            return {
              name: node.getAttribute("aria-label") || node.textContent,
              x: rect.x,
              end: rect.right,
              color: getComputedStyle(node.querySelector("svg") || node).color,
            };
          })
          .sort((a, b) => a.x - b.x),
      );
    assert.deepEqual(
      actions.map((action) => action.name),
      [
        "Previous month",
        "Today",
        "Next month",
        ...(phone ? [] : ["Calendar options", "Import ICS", "New event"]),
      ],
    );
    assert.ok(
      await header.evaluate((node) => node.scrollWidth <= node.clientWidth),
    );
    actions.forEach((action, i) => {
      assert.equal(action.color, actions[0].color);
      assert.ok(action.x >= (actions[i - 1]?.end ?? 0) && action.end <= width);
    });
  }
  await page.setViewportSize({ width: 1440, height: 900 });
}

try {
  await page.goto("http://localhost:8890/");
  await page.getByLabel("Email address").fill(username);
  await page.getByLabel("Password", { exact: true }).fill(secret);
  await button("Sign in").click();
  await button("Calendar").waitFor();
  await slowSwitch(
    "Organizer",
    () => button("Calendar").click(),
    ".mail-window",
    "main.organizer",
  );
  await checkCalendar();
  await button("Contacts").click();
  await checkButtons();
  await page.setViewportSize({ width: 390, height: 844 });
  await page.locator(".directory .my-card").click();
  await checkButtons();
  await page.setViewportSize({ width: 1440, height: 900 });
  await button("Account menu").click();
  await slowSwitch(
    "Admin",
    () => page.getByRole("menuitem", { name: "Server administration" }).click(),
    "main.organizer",
    ".admin-panel",
  );
  await button("Back to Mail").click();
  await page.locator(".mail-window").waitFor();
  console.log(
    "Slow app changes retain the previous page and Contacts toolbar icons match on desktop and phone",
  );
} finally {
  await browser.close();
}
