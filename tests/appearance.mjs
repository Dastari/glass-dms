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
const item = (name) => page.getByRole("menuitem", { name, exact: true });
const right = async (row) => row.click({ button: "right" });
const root = page.locator("html");
const name = "Menu test " + Date.now();
const renamed = name + " Café";
const preferenceLoad = (response) =>
  response.url().endsWith("/api/preferences") &&
  response.request().postDataJSON().action === "get";
let original;

try {
  await page.goto("http://localhost:8890/");
  await page.getByLabel("Email address").fill(username);
  await page.getByLabel("Password", { exact: true }).fill(secret);
  const [first] = await Promise.all([
    page.waitForResponse(preferenceLoad),
    button("Sign in").click(),
  ]);
  original = {
    headers: first.request().headers()["x-glass-identity"],
    appearance: (await first.json()).appearance ?? {},
  };
  await button("Create mailbox").waitFor();
  const icon = page.locator('link[rel="icon"]');
  await icon.waitFor({ state: "attached" });
  await button("Appearance").click();
  const dialog = page.getByRole("dialog");
  await dialog.getByText("Interface font", { exact: true }).waitFor();
  await button("Reset to defaults").click();
  assert.equal(await root.getAttribute("data-style"), "flat");
  await page.waitForFunction(
    () => document.documentElement.getAttribute("data-palette") === "ocean",
  );
  const initialLogo = await icon.getAttribute("href");
  await button("Dark").click();
  const darkMail = page.getByRole("switch", { name: "Dark mode for email" });
  if (await darkMail.isChecked()) await darkMail.click();
  await button("Glass").first().click();
  const emerald = button("Emerald");
  if (await emerald.isVisible()) await emerald.click();
  else {
    await dialog.locator(".fa-swatch-picker-trigger").first().click();
    await page.getByRole("menuitemradio", { name: "Emerald" }).click();
  }
  await dialog.getByRole("combobox", { name: "Interface font" }).click();
  await page.getByRole("option", { name: "Geist", exact: true }).click();
  await button("Done").click();
  await dialog.waitFor({ state: "detached" });
  assert.notEqual(await icon.getAttribute("href"), initialLogo);
  await page.evaluate(
    (email) => localStorage.removeItem("glass-mail.appearance.v1." + email),
    username,
  );
  const [synced] = await Promise.all([
    page.waitForResponse(preferenceLoad),
    page.reload(),
  ]);
  assert.ok(synced.ok());
  const preferences = await synced.json();
  assert.equal(preferences.email, username);
  assert.equal(preferences.appearance.mode, "dark");
  assert.equal(preferences.appearance.darkMail, false);
  assert.equal(preferences.appearance.palette, "emerald");
  assert.equal("backgroundImage" in preferences.appearance, false);

  await button("Create mailbox").waitFor();
  assert.equal(await root.getAttribute("data-style"), "glass");
  assert.equal(await root.getAttribute("data-mode"), "dark");
  assert.equal(await root.getAttribute("data-palette"), "emerald");
  assert.equal(await root.getAttribute("data-font-sans"), "geist");
  assert.match(
    await page
      .locator(".mail-nav")
      .evaluate((n) => getComputedStyle(n).fontFamily),
    /Geist/,
  );
  await right(button("Inbox"));
  await item("Mark all as read").waitFor();
  assert.equal(await item("Rename").count(), 0);
  assert.equal(await item("Empty").count(), 0);
  await page.keyboard.press("Escape");
  await button("Create mailbox").click();
  await dialog.getByLabel("New mailbox name").fill(name);
  assert.match(
    await button("Create").evaluate((n) => getComputedStyle(n).fontFamily),
    /Geist/,
  );
  await button("Create").click();
  await button(name).waitFor();
  await button(name).focus();
  await page.keyboard.press("Shift+F10");
  await item("Rename").click();
  await dialog.getByLabel("Folder name").fill(renamed);
  await button("Rename").click();
  await button(renamed).waitFor();
  await button("Inbox").click();
  const row = page
    .locator(".mail-row")
    .filter({ hasText: /Local (delivery )?check / })
    .first();
  await row.waitFor();
  const subject = await row.locator(".subject").textContent();
  const source = page.locator(".mail-row").filter({ hasText: subject }).first();

  // A context action must apply to its own row, even with another message open.
  const other = page
    .locator(".mail-row")
    .filter({ hasNotText: subject })
    .first();
  if (await other.count()) await other.click();
  await right(row);
  await item("Copy to").click();
  await dialog.getByLabel("Find a folder").fill(renamed);
  const [copied] = await Promise.all([
    page.waitForResponse((res) => res.url().endsWith("/api/action")),
    dialog.getByRole("button", { name: renamed, exact: true }).click(),
  ]);
  assert.equal(copied.request().postDataJSON().action, "copy");
  assert.ok(copied.ok());
  await dialog.waitFor({ state: "detached" });
  await source.waitFor();
  await button(renamed).click();
  await source.waitFor();
  await right(source);
  await item("Reply all").waitFor();
  await item("Forward").waitFor();
  await item("Move to Junk").waitFor();
  await page.keyboard.press("Escape");
  await right(button(renamed));
  await item("Folder information").click();
  await dialog.getByText("IMAP server", { exact: true }).waitFor();
  await page.keyboard.press("Escape");
  await right(button(renamed));
  await item("Empty").click();
  await button("Empty").click();
  await row.waitFor({ state: "detached" });
  await right(button(renamed));
  await item("Delete folder").click();
  await button("Delete").click();
  await page
    .locator(".trash-children")
    .getByText(renamed, { exact: true })
    .waitFor();
  await right(button(renamed));
  await item("Delete folder permanently").click();
  await button("Delete permanently").click();
  await button(renamed).waitFor({ state: "detached" });
  await source.waitFor();
  await page.setViewportSize({ width: 390, height: 844 });
  await button("Mailboxes").click();
  await button("User settings").click();
  await dialog.getByRole("button", { name: /More tabs/ }).click();
  await page
    .getByText("Appearance", { exact: true })
    .filter({ visible: true })
    .click();
  await dialog.getByRole("button", { name: "Flat", exact: true }).click();
  await dialog.getByRole("button", { name: "Light", exact: true }).click();
  await button("Done").click();
  await dialog.waitFor({ state: "detached" });
  assert.equal(await root.getAttribute("data-style"), "flat");
  assert.equal(await root.getAttribute("data-mode"), "light");
  assert.deepEqual(errors, []);
  console.log(
    "Appearance persistence, folder protection, keyboard menu, rename, copy, empty and delete passed",
  );
} finally {
  try {
    if (original) {
      const restored = await page.request.post(
        "http://localhost:8890/api/preferences",
        {
          headers: {
            "X-Glass-Mail": "1",
            "X-Glass-Identity": original.headers,
          },
          data: { action: "save", appearance: original.appearance },
        },
      );
      assert.ok(restored.ok());
    }
  } finally {
    await browser.close();
  }
}
