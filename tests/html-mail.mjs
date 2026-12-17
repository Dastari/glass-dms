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
const subject = "Inline test " + Date.now();
const button = (name) => page.getByRole("button", { name, exact: true });
const editor = page.locator(".fa-rich-text-editable");
const row = page.locator(".mail-row").filter({ hasText: subject }).first();
const loaded = async (image) => {
  await image.waitFor();
  assert.ok(
    await image.evaluate(async (img) => {
      await img.decode();
      return img.naturalWidth > 0;
    }),
  );
};
try {
  await page.route("**/api/session", async (route) => {
    const response = await route.fetch();
    if (!response.ok()) return route.fulfill({ response });
    return route.fulfill({
      response,
      json: { ...(await response.json()), sendDelay: 0 },
    });
  });
  let originalUrl;
  const remoteRequests = [];
  await page.route("https://images.example.test/**", (route) => {
    remoteRequests.push(route.request().url());
    return route.abort();
  });
  await page.route("**/api/message?*", async (route) => {
    const response = await route.fetch();
    const data = await response.json();
    if (
      data.subject === subject &&
      new URL(response.url()).searchParams.get("folder")?.toLowerCase() ===
        "inbox"
    )
      originalUrl = response.url();
    if (
      data.subject === subject &&
      new URL(response.url()).searchParams.get("folder")?.toLowerCase() ===
        "inbox"
    )
      data.body +=
        '<table><tr><td style="color: red"><a href="https://example.test/">Order</a></td></tr></table><img src="https://images.example.test/tracking.png" onerror="alert(1)"><script>alert(2)</script>';
    return route.fulfill({ response, json: data });
  });
  await page.goto("http://localhost:8890/");
  await page.getByLabel("Email address").fill(username);
  await page.getByLabel("Password", { exact: true }).fill(secret);
  await button("Sign in").click();
  await button("Compose").click();
  await page.getByLabel("To", { exact: true }).fill(username);
  await page.getByLabel("Subject", { exact: true }).fill(subject);
  await editor.click();
  await page.keyboard.press("Control+b");
  await page.keyboard.insertText("Inline example");
  await page.keyboard.press("Control+b");
  const autosave = page.waitForRequest(
    (r) =>
      r.url().endsWith("/api/drafts") &&
      r.method() === "POST" &&
      r.postDataJSON().html?.includes("cid:"),
  );
  await page.locator(".compose-editor input[type=file]").setInputFiles({
    name: "sample.png",
    mimeType: "image/png",
    buffer: await page.locator(".compose-editor").screenshot(),
  });
  await loaded(editor.locator("img"));
  const request = await autosave;
  assert.ok((await request.response()).ok());
  const local = request.postDataJSON();
  assert.match(local.html, /<(strong|b)[^>]*>Inline example/);
  assert.match(local.body, /Inline example/);
  assert.doesNotMatch(local.html, /data:image|draft-download/);
  await page.reload();
  await page
    .locator(".mail-nav .fa-list-row")
    .filter({ hasText: "Drafts" })
    .first()
    .click();
  await row.click();
  await loaded(editor.locator("img"));
  await editor
    .locator("strong,b")
    .filter({ hasText: "Inline example" })
    .first()
    .waitFor();
  await page.locator(".compose footer input[type=file]").setInputFiles({
    name: "regular.txt",
    mimeType: "text/plain",
    buffer: Buffer.from("Ordinary attachment"),
  });
  await page
    .locator(".compose-attachments")
    .getByText("regular.txt")
    .first()
    .waitFor();
  const saving = page.waitForRequest("**/api/save-to-mailbox");
  await button("Dismiss").click();
  const saved = (await saving).postDataJSON();
  assert.match(saved.html, /src="cid:/);
  assert.doesNotMatch(saved.html, /identity=|draft-download|glass-inline/);
  await button("Dismiss").waitFor({ state: "hidden" });
  await page
    .locator(".mail-nav .fa-list-row")
    .filter({ hasText: "Drafts" })
    .first()
    .click();
  await row.click();
  await loaded(editor.locator("img"));
  assert.match(await editor.innerText(), /Inline example/);
  await button("Send").click();
  await page.getByText("Message sent").waitFor({ timeout: 25000 });
  await page
    .locator(".mail-nav .fa-list-row")
    .filter({ hasText: "Inbox" })
    .first()
    .click();
  await row.click();
  await loaded(
    page
      .frameLocator('iframe[title="Email content"]')
      .locator("img[src^=data]"),
  );
  const raw = await page.request.get(
    originalUrl.replace("/message?", "/download?"),
  );
  assert.ok(raw.ok());
  const mime = (await raw.body()).toString();
  for (const type of [
    "multipart/alternative",
    "multipart/related",
    "text/plain",
    "text/html",
    "image/png",
  ])
    assert.ok(mime.includes(type), type);
  assert.match(mime, /regular.txt/);
  assert.match(mime, /Content-ID: <[^>]+@glass-mail>/i);
  assert.doesNotMatch(mime, /draft-download|color-scheme/);
  for (const action of ["Reply", "Reply all", "Forward"]) {
    await button(action).click();

    await loaded(
      page
        .frameLocator(".compose-editor iframe")
        .locator("blockquote img[src^=data]"),
    );
    assert.equal(
      await page
        .locator(".compose-attachments")
        .getByText("regular.txt")
        .first()
        .isVisible(),
      action === "Forward",
    );
    await editor.focus();
    await page.keyboard.press("Control+Home");
    await page.keyboard.insertText("New text");
    const save = page.waitForRequest("**/api/save-to-mailbox");
    await button("Dismiss").click();
    const payload = (await save).postDataJSON();
    assert.match(
      payload.html,
      /New text[\s\S]*<blockquote[^>]*>[\s\S]*Inline example[\s\S]*src="cid:/,
    );
    assert.doesNotMatch(
      payload.html,
      /identity=|draft-download|glass-inline|color-scheme/,
    );
    assert.match(payload.body, /> Inline example/);
    assert.match(
      payload.html,
      /<table>[\s\S]*<td style="color: red;">[\s\S]*href="https:\/\/example.test\/"/,
    );
    assert.doesNotMatch(payload.html, /tracking.png|onerror|<script/);
    assert.deepEqual(remoteRequests, []);
    await button("Dismiss").waitFor({ state: "hidden" });
    await row.click();
  }
  await button("Reply").click();
  await editor.focus();
  await page.keyboard.press("Control+a");
  await page.keyboard.press("Backspace");
  await page.keyboard.insertText("No attachments");
  const delivered = page.waitForResponse("**/api/send");
  await button("Send").click();
  const result = await delivered;
  assert.ok(result.ok(), await result.text());
  assert.doesNotMatch(result.request().postData(), /src="cid:/);
  await button("Dismiss").waitFor({ state: "hidden" });
  await button("Refresh").click();
  const reply = page
    .locator(".mail-row")
    .filter({ hasText: "Re: " + subject })
    .first();
  const received = page.waitForResponse(
    async (r) =>
      r.url().includes("/api/message?") &&
      (await r.json()).subject === "Re: " + subject,
  );
  await reply.click();
  assert.deepEqual((await (await received).json()).attachments, []);
  console.log(
    "HTML compose, IMAP draft, inline delivery, reply and forward passed",
  );
} finally {
  await page.unrouteAll({ behavior: "wait" });
  await browser.close();
}
