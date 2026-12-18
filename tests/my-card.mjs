import { chromium } from "playwright";
import fs from "node:fs";
import assert from "node:assert/strict";
const { username, secret } = JSON.parse(
  fs.readFileSync(new URL("../.local-mail/admin.json", import.meta.url)),
);
assert.equal(username, "admin@glass.test");
const browser = await chromium.launch({ channel: "chromium" });
const page = await browser.newPage({ viewport: { width: 1440, height: 960 } });
page.setDefaultTimeout(9000);
const button = (name) => page.getByRole("button", { name, exact: true });
const base = "http://localhost:8890/";
try {
  await page.goto(base);
  await page.getByLabel("Email address").fill(username);
  await page.getByLabel("Password", { exact: true }).fill(secret);
  await button("Sign in").click();
  await button("Contacts").click();
  const session = await (await page.request.get(base + "api/session")).json();
  assert.equal(session.sandbox, true);
  assert.ok(!session.settings.myCard?.photo);
  const mine = page.locator(".directory-rows .my-card");
  await mine.click();
  await button("Edit").click();
  const editor = page.getByRole("region", { name: "Edit My Card" });
  const name = editor.getByLabel("Name", { exact: true });
  await name.fill("Personal Profile");
  const opt = editor.getByRole("checkbox", { name: /Send my photo/ });
  assert.equal(await opt.isChecked(), false);
  await editor.getByRole("button", { name: /Change photo/ }).click();
  const crop = page.getByRole("dialog", { name: "Change photo" });
  await crop.locator("input[type=file]").setInputFiles({
    name: "profile.png",
    mimeType: "image/png",
    buffer: await page.locator(".people").screenshot(),
  });
  await crop.getByRole("button", { name: "Save", exact: true }).click();
  await crop.waitFor({ state: "hidden" });
  await opt.click();
  const result = page.waitForResponse("**/api/mailbox-settings");
  await editor.getByRole("button", { name: "Save", exact: true }).click();
  const response = await result;
  assert.ok(response.ok(), String(response.status()));
  const profile = await response.json();
  assert.ok(profile.myCard.sharePhoto);
  assert.ok(Buffer.from(profile.myCard.face, "base64").length <= 725);
  await page.reload();
  assert.equal(new URL(page.url()).pathname, "/contacts");
  await mine.getByText("Personal Profile").waitFor();
  await mine.locator("img").evaluate((el) => el.decode());
  await mine.click();
  await button("Edit").click();
  assert.equal(await opt.isChecked(), true);
  await button("Change photo for Personal Profile").click();
  await crop.getByRole("button", { name: /Remove/ }).click();
  await crop.waitFor({ state: "hidden" });
  await name.fill(session.settings.displayName || username);
  await editor.getByRole("button", { name: "Save", exact: true }).click();
  await editor.waitFor({ state: "hidden" });
  const after = await (await page.request.get(base + "api/session")).json();
  assert.ok(
    !after.settings.myCard.photo &&
      !after.settings.myCard.face &&
      !after.settings.myCard.sharePhoto,
  );
  console.log(
    "Pinned card, photo cropping, sharing preference, reload and removal passed",
  );
} finally {
  await browser.close();
}
