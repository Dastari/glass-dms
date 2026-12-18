import { chromium } from "playwright";
import fs from "node:fs";
import assert from "node:assert/strict";
const browser = await chromium.launch({ channel: "chromium" });
const page = await browser.newPage({ viewport: { width: 1560, height: 900 } });
const { username, secret } = JSON.parse(
  fs.readFileSync(new URL("../.local-mail/admin.json", import.meta.url)),
);
const errors = [];
page.on("pageerror", (e) => errors.push(e.message));
page.setDefaultTimeout(6000);
const button = (name) => page.getByRole("button", { name, exact: true });
try {
  await page.goto("http://localhost:8890/");
  await page.getByLabel("Email address", { exact: true }).fill(username);
  await page.getByLabel("Password", { exact: true }).fill(secret);
  await button("Sign in").click();
  const inbox = page.locator(".mail-nav").getByText("Inbox", { exact: true });
  await inbox.waitFor();
  await button("Collapse " + username).click();
  await inbox.waitFor({ state: "hidden" });
  await page.locator(".nav-empty").click({ button: "right" });
  await page.getByRole("menuitem", { name: "Add mailbox" }).waitFor();
  await page.keyboard.press("Escape");
  const drawer = page.locator(".mail-nav");
  assert.equal(await button("Add mailbox").count(), 0);
  assert.equal(await button("Administration").count(), 0);
  await drawer.locator("footer").getByRole("button", { name: "Cleanup", exact: true }).waitFor();
  await drawer.locator(".nav-tools").getByRole("button", { name: "User settings" }).click();
  await page.getByText("Primary account", { exact: true }).waitFor();
  await button("Done").click();
  await button("Expand " + username).click();
  await inbox.waitFor();
  await page.locator(".current-mailbox").hover();
  const more = button("Mailbox actions for " + username);
  await more.click();
  await page.getByRole("menuitem", { name: "Rules", exact: true }).click();
  await button("New rule").click();
  await page.locator(".rule-map .fa-topology[data-ready]").waitFor();
  await button("Add action").click();
  await page.getByRole("menuitem", { name: "Ask GlassAI" }).click();
  await page.getByLabel("Question", { exact: true }).fill("Is this a receipt?");
  await page
    .locator(".rule-map")
    .getByText("Is this a receipt?", { exact: true })
    .first()
    .waitFor();
  assert.deepEqual(errors, []);
  console.log(
    "Mailbox collapse, actions menu, rules shortcut and live topology passed",
  );
} finally {
  await browser.close();
}
