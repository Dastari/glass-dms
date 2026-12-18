import { chromium } from "playwright";
import fs from "node:fs";
import { execFileSync } from "node:child_process";
import assert from "node:assert/strict";
const browser = await chromium.launch({ channel: "chromium" });
const page = await browser.newPage();
const { username, secret } = JSON.parse(
  fs.readFileSync(new URL("../.local-mail/admin.json", import.meta.url)),
);
assert.equal(username, "admin@glass.test");
const errors = [];
page.on("pageerror", (e) => errors.push(e.message));
page.setDefaultTimeout(15000);
try {
  await page.route("**/api/preferences", (route) =>
    route.request().postDataJSON().action === "get"
      ? route.fulfill({
          json: {
            email: username,
            appearance: { mode: "dark", darkMail: true },
          },
        })
      : route.continue(),
  );
  await page.route("**/api/message?*", async (route) => {
    const response = await route.fetch();
    if (!response.ok()) return route.fulfill({ response });
    const data = await response.json();
    if (data.html)
      data.body =
        '<div style="background-color:white;color:black">' +
        data.body +
        "</div>";
    return route.fulfill({ response, json: data });
  });
  await page.goto("http://localhost:8890/");
  await page.getByText("Sign in to your account.").waitFor();
  assert.equal(await page.getByText(/^(IMAP|POP3)$/).count(), 0);
  const submit = page.locator("button[type=submit]");
  assert.equal(
    await submit.evaluate((b) => getComputedStyle(b).color),
    "rgb(255, 255, 255)",
  );
  await page
    .locator('link[rel="icon"][href^="data:image/svg"]')
    .waitFor({ state: "attached" });
  const icon = await page.request.get("http://localhost:8890/favicon.svg");
  assert.equal(
    await icon.text(),
    fs.readFileSync(new URL("../public/favicon.svg", import.meta.url), "utf8"),
  );
  const address = page.getByLabel("Email address");
  await page.route(
    "**/api/login",
    (route) => {
      assert.equal(route.request().postDataJSON().email, "testé@glass.test");
      return route.fulfill({
        status: 401,
        json: { error: "International address received" },
      });
    },
    { times: 1 },
  );
  await address.fill("testé@glass.test");
  await page.getByLabel("Password", { exact: true }).fill("test only");
  await submit.click();
  await page.getByText("International address received").waitFor();
  const loginRequest = page.waitForRequest((r) =>
    r.url().endsWith("/api/login"),
  );
  await address.fill(username);
  await page.getByLabel("Password", { exact: true }).fill(secret);
  await page.getByRole("button", { name: "Sign in" }).click();
  assert.deepEqual(Object.keys((await loginRequest).postDataJSON()).sort(), [
    "email",
    "password",
  ]);
  const compose = page.getByRole("button", { name: "Compose" });
  await compose.waitFor();
  const cookie = (await page.context().cookies()).find(
    (c) => c.name === "glass",
  );
  assert.ok(cookie?.httpOnly);
  assert.equal(cookie.sameSite, "Strict");
  assert.ok(Math.abs(cookie.expires - Date.now() / 1000 - 30 * 86400) < 60);
  const stale = await page.request.get("http://localhost:8890/api/session", {
    headers: { "X-Glass-Identity": "stale" },
  });
  assert.equal(stale.status(), 409);
  await page.route(
    "**/api/session",
    (route) =>
      route.fulfill({ status: 502, json: { error: "Temporary failure" } }),
    { times: 3 },
  );
  await page.reload();
  await page.getByText("Couldn’t connect to Glass Mail.").waitFor();
  assert.equal(await page.getByLabel("Email address").count(), 0);
  await page.getByRole("button", { name: "Retry", exact: true }).click();
  await compose.click();
  assert.equal(await page.getByRole("dialog").count(), 0);
  await page.getByLabel("From", { exact: true }).waitFor();
  await page.waitForFunction(() => document.title.startsWith("New message"));
  let subject = "Local check " + Date.now();
  await page.getByLabel("To", { exact: true }).fill(username);
  await page.getByLabel("Subject").fill(subject);
  await page.waitForFunction((s) => document.title.startsWith(s), subject);
  assert.equal(await page.locator("[data-compose-title]").innerText(), subject);
  const body = page.getByLabel("Message body", { exact: true });
  await body.click();
  await page.keyboard.press("Control+b");
  await page.keyboard.type("Hello from Glass Mail");
  await page.keyboard.press("Control+b");
  await page.keyboard.insertText(" Long message body.".repeat(160));
  const pdfPage = await browser.newPage();
  await pdfPage.setContent(
    '<p>Attachment preview</p><p style="break-before: page">Second page</p>',
  );
  const pdf = await pdfPage.pdf();
  await pdfPage.close();
  const media = process.env.TEST_MEDIA
    ? [
        {
          name: "sound.wav",
          mimeType: "audio/wav",
          buffer: execFileSync("ffmpeg", [
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=8000:cl=mono",
            "-t",
            "1",
            "-f",
            "wav",
            "pipe:1",
          ]),
        },
        {
          name: "clip.webm",
          mimeType: "video/webm",
          buffer: execFileSync("ffmpeg", [
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=blue:s=128x72",
            "-t",
            "1",
            "-c:v",
            "libvpx",
            "-f",
            "webm",
            "pipe:1",
          ]),
        },
      ]
    : [];
  await page
    .locator(".compose footer input[type=file]")
    .last()
    .setInputFiles([
      ...media,
      {
        name: "notes.txt",
        mimeType: "text/plain",
        buffer: Buffer.from("Test file"),
      },
      { name: "example.pdf", mimeType: "application/pdf", buffer: pdf },
      {
        name: "sample.png",
        mimeType: "image/png",
        buffer: Buffer.from(
          "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8DwHwAFgAI/ScL6WQAAAABJRU5ErkJggg==",
          "base64",
        ),
      },
    ]);
  await page.locator(".compose footer .lucide-paperclip").waitFor();
  await page.getByText("notes.txt", { exact: true }).waitFor();
  await page.getByRole("button", { name: "Send", exact: true }).click();
  const unsend = page.getByRole("button", { name: "Unsend", exact: true });
  await unsend.click();
  await page.locator(".compose").waitFor();
  await page.getByText("notes.txt", { exact: true }).waitFor();
  assert.equal(
    await page.getByLabel("Subject", { exact: true }).inputValue(),
    subject,
  );
  const startDelay = Date.now();
  await page.getByRole("button", { name: "Send", exact: true }).click();
  await page.getByText("Message sent").waitFor({ timeout: 25000 });
  assert.ok(Date.now() - startDelay >= 9900);
  await page.getByRole("button", { name: "Refresh" }).click();
  const row = page.locator(".mail-row").filter({ hasText: subject }).first();
  const entry = page
    .locator(".mail-list-entry")
    .filter({ hasText: subject })
    .first();
  const clip = entry.getByRole("button", {
    name: "Attachments for " + subject,
  });
  await clip.locator(".lucide-paperclip").waitFor();
  assert.equal(await clip.evaluate((el) => getComputedStyle(el).opacity), "1");
  await entry.locator(".mail-row-avatar > :first-child").waitFor();
  const paperclipBox = await clip.boundingBox();
  const moreBox = await entry.locator(".mail-row-more").boundingBox();
  assert.ok(paperclipBox.y + paperclipBox.height <= moreBox.y + 1);
  assert.ok(Math.abs(paperclipBox.x - moreBox.x) < 1);
  const unreadBefore = await row.evaluate((el) =>
    el.classList.contains("unseen"),
  );
  await clip.click();
  const fileList = page
    .getByRole("dialog")
    .filter({ has: page.locator(".fa-lightbox-viewer") });
  await fileList
    .getByRole("button", { name: "notes.txt", exact: true })
    .click();
  await fileList.getByText("Test file", { exact: true }).waitFor();
  await page.waitForFunction(() => document.title.startsWith("notes.txt"));
  await fileList
    .getByRole("button", { name: "example.pdf", exact: true })
    .click();
  await fileList.locator(".pdf-pages canvas").waitFor();
  await fileList.getByRole("button", { name: "Next page" }).click();
  await fileList.getByLabel("PDF page 2").waitFor();
  await page.setViewportSize({ width: 390, height: 844 });
  await fileList.getByRole("button", { name: "Zoom in PDF" }).click();
  await fileList.getByText("150%", { exact: true }).waitFor();
  assert.ok(
    await fileList
      .locator(".pdf-sheet")
      .evaluate((el) => el.scrollWidth > el.clientWidth),
  );
  await page.setViewportSize({ width: 1280, height: 720 });
  await fileList
    .getByRole("button", { name: "sample.png", exact: true })
    .click();
  await page.waitForFunction(
    () => document.querySelector(".fa-lightbox-image")?.naturalWidth > 0,
  );
  const tile = fileList.locator(".fa-lightbox-thumbnail[aria-current=true]");
  assert.equal(
    await tile.evaluate((el) => getComputedStyle(el, "::after").content),
    '"sample.png"',
  );
  await tile.locator("img").evaluate((img) => img.decode());
  await fileList.getByRole("button", { name: "Previous attachment" }).click();
  await fileList.locator(".pdf-pages canvas").waitFor();
  await page.waitForFunction(
    () => document.querySelector(".pdf-pages canvas")?.width > 300,
  );
  const pageOffset = await fileList
    .locator(".fa-lightbox-stage")
    .evaluate((stage) => {
      const frame = stage.getBoundingClientRect();
      const sheet = stage.querySelector(".pdf-sheet").getBoundingClientRect();
      const canvas = stage.querySelector("canvas").getBoundingClientRect();
      return [
        Math.abs(canvas.x + canvas.width / 2 - frame.x - frame.width / 2),
        Math.abs(sheet.bottom - frame.bottom),
        Math.abs(canvas.y + canvas.height / 2 - sheet.y - sheet.height / 2),
      ];
    });
  assert.ok(
    pageOffset[0] < 2 && pageOffset[1] < 25 && pageOffset[2] < 2,
    JSON.stringify(pageOffset),
  );
  await page.keyboard.press("Escape");
  await fileList.waitFor({ state: "detached" });
  assert.equal(
    await row.evaluate((el) => el.classList.contains("unseen")),
    unreadBefore,
  );
  await row.click();
  await page.waitForFunction((s) => document.title.startsWith(s), subject);
  // HtmlMessage samples the active palette on the next animation frame.
  // Wait for the themed srcdoc before resolving the sandboxed frame.
  await page
    .locator('iframe[title="Email content"]')
    .evaluate(
      () =>
        new Promise((resolve) =>
          requestAnimationFrame(() => requestAnimationFrame(() => resolve())),
        ),
    );
  await page
    .frameLocator('iframe[title="Email content"]')
    .locator("body strong")
    .filter({ hasText: "Hello from Glass Mail" })
    .waitFor();

  const frame = page.frameLocator('iframe[title="Email content"]');
  for (const [background, button] of [
    ["rgba(0, 0, 0, 0)", "Show original colours"],
    ["rgb(255, 255, 255)", "Use dark colours"],
  ]) {
    await frame.locator("body > div[style]").first().waitFor();
    assert.equal(
      await frame
        .locator("body > div[style]")
        .first()
        .evaluate((el) => getComputedStyle(el).backgroundColor),
      background,
    );
    await page.getByRole("button", { name: button }).click();
    await page.waitForFunction(
      (dark) =>
        document
          .querySelector('iframe[title="Email content"]')
          .srcdoc.includes("color-scheme:dark") === dark,
      button === "Use dark colours",
    );
    await frame.locator("body strong").first().waitFor();
  }
  const originalSize = page.viewportSize();
  for (const height of [480, 900]) {
    await page.setViewportSize({ width: 1270, height });
    const geometry = await page.locator(".reader article").evaluate((el) => {
      const frame = el.querySelector("iframe");
      return [
        el.scrollHeight - el.clientHeight,
        frame.clientHeight,
        el.getBoundingClientRect().bottom -
          frame.getBoundingClientRect().bottom,
      ];
    });
    assert.ok(
      geometry[0] <= 1 && geometry[1] > 50 && geometry[2] >= 0,
      JSON.stringify(geometry),
    );
  }
  await page.setViewportSize(originalSize);
  const attachment = page.getByRole("link", { name: "notes.txt", exact: true });
  await attachment.locator('[data-file-kind="text"]').waitFor();
  for (const [name, kind] of [["example.pdf", "pdf"]]) {
    await page
      .getByRole("link", { name, exact: true })
      .locator('[data-file-kind="' + kind + '"]')
      .waitFor();
  }
  await page.waitForFunction(
    () =>
      document.querySelector(".reader-attachments .attachment-thumb")
        ?.naturalWidth > 0,
  );
  const options = (name) =>
    page.getByRole("button", { name: "More options for " + name, exact: true });
  const action = (name) => page.getByRole("menuitem", { name, exact: true });
  const mainBox = await attachment.boundingBox();
  const optionBox = await options("notes.txt").boundingBox();
  assert.ok(
    Math.abs(mainBox.x + mainBox.width - optionBox.x) <= 2,
    JSON.stringify({ mainBox, optionBox }),
  );
  await options("notes.txt").click();
  const downloadEvent = page.waitForEvent("download");
  await action("Download").click();
  const saved = await downloadEvent;
  assert.equal(saved.suggestedFilename(), "notes.txt");
  assert.equal(fs.readFileSync(await saved.path(), "utf8"), "Test file");
  await options("notes.txt").click();
  await action("Preview").click();
  await page
    .getByRole("dialog")
    .getByText("Test file", { exact: true })
    .waitFor();
  await page.keyboard.press("Escape");
  await page.getByRole("dialog").waitFor({ state: "detached" });
  // Inspect the isolated document at the point the native print dialog opens.
  await page.evaluate(() => {
    window.printed = [];
    new MutationObserver(() => {
      const frame = document.querySelector(
        'iframe[title="Attachment print view"]',
      );
      if (!frame) return;
      const view = frame.contentWindow;
      view.print = () => {
        const body = view.document.body;
        window.printed.push([
          body.textContent,
          body.querySelectorAll("canvas").length,
          body.querySelector("img")?.naturalWidth || 0,
        ]);
        view.dispatchEvent(new Event("afterprint"));
      };
    }).observe(document.body, { childList: true });
  });
  for (const [i, name] of [
    "notes.txt",
    "example.pdf",
    "sample.png",
  ].entries()) {
    await options(name).click();
    await action("Print").click();
    await page.waitForFunction((n) => window.printed.length === n, i + 1);
  }
  assert.deepEqual(await page.evaluate(() => window.printed), [
    ["Test file", 0, 0],
    ["", 2, 0],
    ["", 0, 1],
  ]);
  const href = await attachment.getAttribute("href");
  for (let i = 0; i < 2; i++) {
    const file = await page.request.get(new URL(href, page.url()).toString());
    assert.equal(await file.text(), "Test file");
  }
  await attachment.click();
  await page
    .getByRole("dialog")
    .getByText("Test file", { exact: true })
    .waitFor();
  await page.keyboard.press("Escape");
  await page.getByRole("dialog").waitFor({ state: "detached" });
  for (const name of [
    "example.pdf",
    "sample.png",
    ...media.map((f) => f.name),
  ]) {
    await page.getByRole("link", { name, exact: true }).click();
    const viewer = page.getByRole("dialog");
    if (name.endsWith(".wav") || name.endsWith(".webm")) {
      const player = viewer
        .locator(name.endsWith(".wav") ? "audio" : "video")
        .first();
      await player.evaluate(async (el) => {
        el.muted = true;
        await el.play();
        el.pause();
      });
    } else if (name.endsWith(".pdf"))
      await page.waitForFunction(
        () => document.querySelector(".pdf-pages canvas")?.width > 300,
      );
    else
      await page.waitForFunction(
        () => document.querySelector(".fa-lightbox-image")?.naturalWidth > 0,
      );
    const stage = viewer.locator(".fa-lightbox-stage");
    await page.waitForFunction(
      () =>
        !document
          .querySelector(".fa-lightbox-stage")
          ?.getAnimations({ subtree: true })
          .some(
            (a) =>
              a.playState === "running" &&
              a.effect.getTiming().iterations === 1,
          ),
    );
    const offset = await stage.evaluate((el) => {
      const outer = el.getBoundingClientRect();
      const inner = el
        .querySelector("video, .audio-preview, .pdf-pages, .fa-lightbox-image")
        .getBoundingClientRect();
      return [
        inner.x + inner.width / 2 - outer.x - outer.width / 2,
        inner.y + inner.height / 2 - outer.y - outer.height / 2,
      ];
    });
    assert.ok(
      offset.every((v) => Math.abs(v) < 2),
      name + " offset " + JSON.stringify(offset),
    );
    await viewer.getByRole("link", { name: "Download" }).waitFor();
    await page.keyboard.press("Escape");
    await viewer.waitFor({ state: "detached" });
  }
  const alternate = page
    .locator(".mail-row")
    .filter({ hasNotText: subject })
    .first();
  if (await alternate.count()) {
    for (let i = 0; i < 2; i++) {
      await alternate.click();
      await page
        .locator(".reader article h1")
        .filter({ hasNotText: subject })
        .waitFor();
      await row.click();
      await page
        .locator(".reader article h1")
        .filter({ hasText: subject })
        .waitFor();
      assert.equal(await page.locator(".reader article").count(), 1);
      assert.equal(await page.locator(".reader-attachments").count(), 1);
    }
  }
  const toolbar = page.getByRole("toolbar", { name: "Message actions" });
  assert.equal(await toolbar.locator(".fa-toolbar-more:visible").count(), 0);
  assert.equal(
    await page
      .locator(".sender")
      .getByRole("button", { name: "Details" })
      .count(),
    0,
  );
  await toolbar.getByRole("button", { name: "More actions" }).click();
  await page.getByRole("menuitem", { name: "Message details" }).click();
  const details = page.getByRole("dialog", { name: "Message details" });
  await details.getByText(subject, { exact: true }).waitFor();
  await details.getByRole("button", { name: "Done" }).click();
  await row.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Mail flow" }).click();
  const flow = page.getByRole("dialog", { name: "Mail flow" });
  await flow.locator(".fa-topology[data-ready]").waitFor();
  await flow.getByText("Last recorded arrival").waitFor();
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await flow.getByRole("button", { name: "Copy headers" }).click();
  await page.getByText("Headers copied").waitFor();
  await page.mouse.move(1, 1);
  await page.getByText("Headers copied").waitFor({ state: "detached" });
  const headers = await page.evaluate(() => navigator.clipboard.readText());
  assert.match(headers, /^Received:/im);
  assert.ok(headers.includes(subject));
  assert.ok(!headers.includes("Hello from Glass Mail"));
  await flow.getByRole("button", { name: "Done" }).click();
  await flow.waitFor({ state: "detached" });
  await row.click({ button: "right" });
  const quick = page.getByRole("menuitem", { name: "Send 👍 to author" });
  assert.equal(await quick.getAttribute("title"), null);
  await quick.hover();
  await page.getByRole("tooltip").filter({ hasText: "to author" }).waitFor();
  let sentReactions = 0;
  page.on("request", (r) => {
    if (r.url().endsWith("/api/react")) sentReactions++;
  });
  await page.getByRole("menuitem", { name: "Choose reaction" }).click();
  await page
    .getByRole("dialog", { name: "React to message" })
    .locator(".fa-emoji-option")
    .first()
    .click();
  await page
    .locator(".reaction-confirm")
    .filter({ hasText: username })
    .waitFor();
  await page.locator(".fa-alert-icon .lucide-send").waitFor();
  await page.keyboard.press("Escape");
  await page.getByRole("dialog").waitFor({ state: "detached" });
  await page.setViewportSize({ width: 1800, height: 900 });
  assert.equal(sentReactions, 0);
  const reaction = page.waitForResponse((r) => r.url().endsWith("/api/react"));
  await page.getByRole("button", { name: "Send 👍 to author" }).click();
  await page
    .getByRole("button", { name: "Send reaction", exact: true })
    .click();
  const response = await reaction;
  assert.ok(response.ok(), await response.text());
  await page.getByText("Reaction sent 👍").waitFor();
  await page.setViewportSize(originalSize);
  await page.getByRole("button", { name: "Reply", exact: true }).click();
  const composer = page.locator(".reader.compose");
  await composer
    .locator(".fa-chip")
    .filter({ hasText: username })
    .first()
    .waitFor();
  await page.waitForFunction(() =>
    document.activeElement?.matches(".fa-rich-text-editable"),
  );
  assert.doesNotMatch(
    await composer
      .frameLocator(".compose-editor iframe")
      .locator("body")
      .innerHTML(),
    /color-scheme|color-mix|prefers-color-scheme/,
  );
  await page.keyboard.insertText("Top reply");
  const paras = await composer
    .locator(".fa-rich-text-editable > p")
    .allTextContents();
  assert.equal(
    paras[0].replaceAll("\u200b", "").trim(),
    "Top reply",
    JSON.stringify(paras.slice(0, 3)),
  );
  assert.ok(paras.findIndex((p) => p.includes("wrote:")) >= 2);
  await composer
    .frameLocator(".compose-editor iframe")
    .locator("blockquote")
    .filter({ hasText: "Hello from Glass Mail" })
    .waitFor();
  const cc = page.getByLabel("Cc", { exact: true });
  const bcc = page.getByLabel("Bcc", { exact: true });
  assert.equal(await bcc.count(), 0);
  await cc.fill("adm");
  await page.getByRole("option").filter({ hasText: username }).first().click();
  await cc.fill("second@glass.test");
  await cc.press(";");
  await composer
    .getByText("second@glass.test", { exact: true })
    .first()
    .waitFor();
  await cc.press("Escape");
  await composer.getByLabel("Subject", { exact: true }).click();
  await composer.getByRole("button", { name: "Toggle Bcc" }).click();
  await bcc.fill(username);
  await bcc.press("Tab");
  await composer.getByLabel("Subject", { exact: true }).click();
  const dropped = await page.evaluateHandle(() => {
    const data = new DataTransfer();
    data.items.add(new File(["a"], "remove-me.txt", { type: "text/plain" }));
    return data;
  });
  await composer
    .locator("header")
    .dispatchEvent("dragover", { dataTransfer: dropped });
  await composer.getByText("Drop to attach").waitFor();
  await composer
    .getByLabel("Message body", { exact: true })
    .dispatchEvent("drop", { dataTransfer: dropped });
  const chip = composer.getByText("remove-me.txt", { exact: true }).first();
  await chip.waitFor();
  const geometry = () =>
    composer.evaluate((el) => {
      const area = el.querySelector(".fa-rich-text-editable");
      const chip = el.querySelector(".compose-attachments");
      const nav = document.querySelector(".mail-nav .fa-list-row");
      return {
        top: chip.getBoundingClientRect().top,
        bottom: chip.getBoundingClientRect().bottom,
        editor: area.getBoundingClientRect().bottom,
        size: getComputedStyle(area).fontSize,
        folder: getComputedStyle(nav).fontSize,
      };
    });
  const before = await geometry();
  assert.equal(before.size, before.folder);
  assert.ok(Math.abs(before.top - before.editor) < 30);
  await composer
    .locator(".fa-rich-text-editable")
    .evaluate((el) => (el.scrollTop = el.scrollHeight));
  assert.deepEqual(await geometry(), before);
  await chip.click();
  const draftPreview = page.getByRole("dialog", { name: "remove-me.txt" });
  await draftPreview.getByText("a", { exact: true }).waitFor();
  const draftHref = await draftPreview
    .getByRole("link", { name: "Download" })
    .getAttribute("href");
  const draftUrl = new URL(draftHref, page.url());
  const downloaded = await page.request.get(draftUrl.href);
  assert.equal(await downloaded.text(), "a");
  assert.match(downloaded.headers()["content-disposition"], /^attachment;/);
  const invalidUrl = new URL(draftUrl);
  invalidUrl.searchParams.set("draft", "wrong");
  assert.equal((await page.request.get(invalidUrl.href)).status(), 404);
  invalidUrl.searchParams.delete("identity");
  assert.equal((await page.request.get(invalidUrl.href)).status(), 403);
  await page.keyboard.press("Escape");
  await draftPreview.waitFor({ state: "detached" });
  await chip.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Preview", exact: true }).click();
  await draftPreview.getByText("a", { exact: true }).waitFor();
  await page.keyboard.press("Escape");
  await draftPreview.waitFor({ state: "detached" });
  await chip.click({ button: "right" });
  await page.getByRole("menuitem", { name: "Remove attachment" }).click();
  await chip.waitFor({ state: "detached" });
  assert.equal((await page.request.get(draftUrl.href)).status(), 404);
  await page.getByRole("button", { name: "Discard", exact: true }).click();
  await page
    .getByRole("alertdialog")
    .getByRole("button", { name: "Discard" })
    .click();
  const account = page.getByRole("button", { name: "Account menu" });
  const tab = (name) => page.getByRole("tab", { name, exact: true });
  const item = (name) => page.getByRole("menuitem", { name, exact: true });
  const dialog = page.getByRole("dialog");
  const done = async () => {
    await dialog.getByRole("button", { name: "Done" }).click();
    await dialog.waitFor({ state: "detached" });
  };
  await account.click();
  await item("Server administration").waitFor();
  await item("User settings").click();
  await dialog.getByText("Primary account", { exact: true }).waitFor();
  await tab("Linked mailboxes").click();
  await dialog
    .getByRole("button", { name: "Add mailbox", exact: true })
    .waitFor();
  await tab("Password").click();
  await dialog.getByLabel("Current password", { exact: true }).waitFor();
  await dialog.getByLabel("New password", { exact: true }).waitFor();
  await tab("Import and export").click();
  await dialog.getByRole("button", { name: "Export folder as mbox" }).waitFor();
  await done();
  await account.click();
  await item("Mailbox settings").click();
  await dialog.getByLabel("Display name", { exact: true }).waitFor();
  await dialog.getByLabel("Signature", { exact: true }).waitFor();
  await tab("Connection details").click();
  await page.getByText("Mail apps and iPhone").waitFor();
  await tab("Mail retrieval").click();
  await page.getByText("Copy mail from another server").waitFor();
  await tab("Import and export").click();
  await dialog.getByRole("button", { name: "Import into folder" }).waitFor();
  await done();
  await page.setViewportSize({ width: 390, height: 844 });
  await page.getByRole("button", { name: "Back to messages" }).click();
  await page.getByRole("button", { name: "Mailboxes", exact: true }).click();
  await page
    .getByRole("button", { name: "User settings", exact: true })
    .click();
  await dialog.getByText("Primary account", { exact: true }).waitFor();
  await done();
  await account.click();
  await item("Sign out").click();
  await page.getByLabel("Email address").waitFor();
  assert.deepEqual(errors, []);
  console.log("desktop and mobile mail checks passed");
} finally {
  await browser.close();
}
