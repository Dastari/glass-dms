// No provider calls. The fixtures exercise the production browser bundle.
import { chromium } from "playwright";
import assert from "node:assert/strict";
import { resolve } from "node:path";
const browser = await chromium.launch({ channel: "chromium" });
const page = await browser.newPage({ viewport: { width: 1560, height: 900 } });
page.setDefaultTimeout(5000);
const email = "mailbox@example.test",
  sender = "Sender <vip@example.test>";
const rows = ["1", "2", "3"].map((id) => ({
  id,
  sender,
  to: email,
  subject: "Message " + id,
  date: Date.now() / 1000,
  seen: false,
  flagged: false,
  hasAttachments: id === "1",
  brand: null,
  __typename: "Summary",
  preview: "Example preview",
  decisions: [],
}));
const session = {
  email,
  primaryEmail: email,
  identity: "sample",
  protocol: "imap",
  mailboxes: [{ email, protocol: "imap", primary: true, canSend: true }],
  native: true,
  admin: false,
  providers: ["OpenAI Decisions", "Jev"],
  settings: {},
  servers: [],
  domains: [],
  host: "example.test",
};
let paused,
  fail = false;
let large = false;
const batches = new Set();
const ruleCalls = [];
const calls = [],
  blocked = [],
  vips = [],
  plans = [],
  errors = [];
page.on("pageerror", (err) => errors.push(err.message));
await page.route("**/*", async (route) => {
  const r = route.request(),
    url = new URL(r.url()),
    json = (data) => route.fulfill({ json: data });
  assert.equal(url.hostname, "mail.example.test");
  switch (url.pathname) {
    case "/api/headers":
      return json(
        [
          "Return-Path: <sender@example.test>",
          "Received: from relay.example.test by inbound.example.test",
          " with ESMTPS; Tue, 15 Dec 2026 10:01:02 +0000",
          "Authentication-Results: relay.example.test; dkim=pass",
          "Received: from source.example.test by relay.example.test; Tue, 15 Dec 2026 10:01:05 +0000",
          "Date: Tue, 15 Dec 2026 11:01:00 +0100",
          "From: sender@example.test",
        ].join("\r\n"),
      );
    case "/api/badge":
      return json({ unread: 0 });
    case "/api/outbox":
      return json([]);
    case "/api/session":
      return json(session);
    case "/api/preferences":
      if (r.method() === "POST" && r.postDataJSON().action === "send-delay") {
        session.sendDelay = r.postDataJSON().sendDelay;
        return json({ sendDelay: session.sendDelay });
      }
      if (r.method() === "POST" && r.postDataJSON().action === "reactions") {
        session.confirmReactions = r.postDataJSON().confirmReactions;
        return json({ confirmReactions: session.confirmReactions });
      }
      return json({ email, appearance: null });
    case "/api/behaviour": {
      const { action, address, global } = r.postDataJSON();
      if (action === "block") blocked.push({ address, global });
      if (action === "unblock") blocked.pop();
      return json({
        moveBlocked: false,
        deleteBlocked: false,
        moveSpam: false,
        blocked,
      });
    }
    case "/api/vip":
      if (r.method() === "POST") {
        const { address, enabled } = r.postDataJSON();
        if (enabled) vips.push(address);
        else vips.pop();
      }
      return json(vips);
    case "/api/folders":
      return json({
        ok: true,
        moved: 0,
        receipts: [],
        changed: [],
        generation: "33",
      });
    case "/api/graphql": {
      const index = r.postDataJSON().variables?.page ?? 0;
      if (large) batches.add(index);
      return json({
        data: {
          folders: [
            ...["Junk", "Trash"].map((name) => ({
              name,
              __typename: "Folder",
              role: name.toLowerCase(),
              unread: 0,
              total: 2,
              canNest: true,
            })),
            {
              name: "INBOX",
              __typename: "Folder",
              role: "inbox",
              unread: 3,
              total: 3,
              canNest: true,
            },
          ],
          messages: {
            __typename: "MailboxPage",
            cached: false,
            total: large ? 20000 : 3,
            generation: "33",
            items: large
              ? Array.from({ length: 50 }, (_, i) => ({
                  ...rows[0],
                  id: String(50 * index + i + 1),
                  subject: "Large folder " + (50 * index + i + 1),
                }))
              : rows,
          },
          drafts: [],
        },
      });
    }
    case "/api/smart":
      if (url.searchParams.get("view") === "counts")
        return json({ vip: vips.length, flagged: 8 });
      return json({
        generation: "smart",
        total: 1,
        items: [{ ...rows[1], id: JSON.stringify(["Archive", "45", "2"]) }],
      });
    case "/api/message": {
      const id = url.searchParams.get("id");
      if (url.searchParams.get("folder") === "Archive")
        assert.equal(url.searchParams.get("generation"), "45");
      return json({
        ...rows.find((row) => row.id === id),
        body: "Example body",
        html: false,
        cc: "",
        bcc: "",
        attachments: [],
      });
    }
    case "/api/process-plan":
      if (r.postDataJSON().mode === "rules")
        return json({
          count: 1,
          revision: "23",
          groups: [{ folder: "INBOX", generation: "33", ids: ["1", "2", "3"] }],
        });
      plans.push(r.postDataJSON());
      return json({
        groups: [
          {
            folder: "INBOX",
            generation: "33",
            ids: paused ? ["3", "1"] : ["3"],
          },
        ],
        skipped: 2,
      });
    case "/api/process": {
      const body = r.postDataJSON();
      if (body.mode === "rules") {
        ruleCalls.push(body);
        return json({ matched: false });
      }
      calls.push(body);
      if (fail)
        return route.fulfill({
          status: 502,
          json: { error: "Jev unavailable" },
        });
      if (paused) await paused.promise;
      const decision = {
        __typename: "Decision",
        category: body.id === "2" ? "promotional" : "work",
        urgent: body.id === "1" ? 0.91 : 0.01,
        phishing: 0.02,
        spam: 0.04,
        provider: body.provider,
      };
      rows.find((row) => row.id === body.id).decisions = [decision];
      return json(decision);
    }
    default:
      return route.fulfill({
        path: resolve("dist", url.pathname.slice(1) || "index.html"),
      });
  }
});
const button = (name) => page.getByRole("button", { name, exact: true });
const menu = page.getByRole("menuitem", { name: "Process", exact: true });
const process = async (trigger, count = 1, bulk = count > 1) => {
  const expected = calls.length + count;
  const response = page.waitForResponse(
    (r) => r.url().endsWith("/api/process") && calls.length === expected,
  );
  await trigger.click();
  if (bulk) {
    await page
      .getByRole("alertdialog")
      .getByText(new RegExp("Process " + count + " message"))
      .waitFor();
    assert.equal(calls.length, expected - count);
    await button("Process messages").click();
  }
  await response;
  assert.equal(calls.at(-1).bulk, bulk);
  assert.equal(await page.getByRole("dialog").count(), 0);
  assert.ok(calls.every((call) => call.provider === "Jev"));
};
try {
  await page.goto("https://mail.example.test/");
  const footer = page.locator(".mail-nav footer");
  assert.equal((await footer.innerText()).trim(), "Cleanup");
  await page
    .getByRole("button", { name: "User settings", exact: true })
    .click();
  await page.getByText("Primary account", { exact: true }).waitFor();
  const delay = page.getByRole("combobox", { name: "Undo Send", exact: true });
  await delay.click();
  await page.getByRole("option", { name: "Off", exact: true }).click();
  await delay.filter({ hasText: "Off" }).waitFor();
  assert.equal(session.sendDelay, 0);
  const pref = page.getByRole("switch", {
    name: "Confirm before sending reactions",
  });
  assert.equal(await pref.getAttribute("aria-checked"), "true");
  await pref.click();
  await page
    .locator(
      '[role=switch][aria-label="Confirm before sending reactions"][aria-checked=false]',
    )
    .waitFor();
  assert.equal(session.confirmReactions, false);
  await pref.click();
  await page
    .locator(
      '[role=switch][aria-label="Confirm before sending reactions"][aria-checked=true]',
    )
    .waitFor();
  assert.equal(session.confirmReactions, true);
  await button("Done").click();
  await page.evaluate(() =>
    localStorage.setItem(
      "glass-mail.decisions.mailbox@example.test",
      "OpenAI Decisions",
    ),
  );
  for (const control of [".mail-row-flag", ".mail-row-attachments"]) {
    const target = page.locator(control).first();
    const icon = await target.locator("svg").boundingBox();
    assert.ok(
      icon.width <= 17 && icon.width < (await target.boundingBox()).width,
      JSON.stringify(icon),
    );
  }
  const row = page.locator(".rows .mail-row");
  await row.first().click({ button: "right" });
  await page.getByRole("menuitem", { name: "Mail flow" }).click();
  await page.locator(".flow-map .fa-topology[data-ready]").waitFor();
  const events = page.locator(".flow-events li");
  assert.deepEqual(await events.locator("strong").allTextContents(), [
    "Sent",
    "relay.example.test",
    "inbound.example.test",
  ]);
  assert.match(await events.nth(1).innerText(), /\+5 s/);
  assert.match(await events.nth(2).innerText(), /Clock mismatch/);
  await events.nth(1).locator("summary").click();
  assert.match(await events.nth(1).innerText(), /dkim=pass/);
  await button("Done").click();
  await page.locator(".flow-map").waitFor({ state: "detached" });
  await page
    .locator(".mail-nav")
    .getByText("Inbox", { exact: true })
    .click({ button: "right" });
  await page.getByRole("menuitem", { name: "Run rules" }).click();
  await button("Run rules").click();
  await page.getByText(/Rules complete.*3 checked/).waitFor();
  assert.deepEqual(
    ruleCalls.map((c) => c.id),
    ["1", "2", "3"],
  );
  ruleCalls.length = 0;
  await row.first().click({ modifiers: ["Control"] });
  await row.nth(1).click({ modifiers: ["Control"] });
  await row.first().click({ button: "right" });
  await page.getByRole("menuitem", { name: "Run rules" }).click();
  await button("Run rules").click();
  await page.getByText(/Rules complete.*2 checked/).waitFor();
  assert.deepEqual(
    ruleCalls.map((c) => c.id),
    ["1", "2"],
  );
  assert.ok(ruleCalls.every((c) => c.revision === "23"));
  await row.first().click({ button: "right" });
  await menu.click();
  await button("Cancel").click();
  await page.getByRole("alertdialog").waitFor({ state: "detached" });
  assert.equal(calls.length, 0);
  await row.first().click({ button: "right" });
  await process(menu, 2);
  assert.deepEqual(
    calls.map((r) => r.id),
    ["1", "2"],
  );
  await page.getByRole("alertdialog").waitFor({ state: "detached" });
  await page.keyboard.press("Escape");
  await button("Cancel selection").waitFor({ state: "hidden" });
  await row.first().locator(".decision-tags").getByText("Urgent").waitFor();
  await row.nth(1).locator(".decision-tags").getByText("Promotional").waitFor();
  assert.ok(
    await row
      .first()
      .evaluate(
        (e) =>
          e.classList.contains("urgent") && !e.hasAttribute("data-selected"),
      ),
  );
  await row.first().click();
  await page.locator(".sender-line").getByText("Work").waitFor();
  assert.equal(
    await page.locator(".reader article").getByText("Jev").count(),
    0,
  );
  await process(button("Process"));
  const senderAddress = page.locator(".sender-line .vip-address");
  const choose = async (target, name) => {
    await target.click({ button: "right" });
    await page.getByRole("menuitem", { name, exact: true }).click();
  };
  for (const global of [false, true]) {
    const suffix = global ? " across all my mailboxes" : " sender";
    await choose(global ? senderAddress : row.first(), "Block" + suffix);
    await row.first().locator(".blocked-icon").waitFor();
    await senderAddress.locator(".blocked-icon").waitFor();
    assert.deepEqual(blocked, [{ address: "vip@example.test", global }]);
    assert.match(
      await row
        .first()
        .locator(".subject")
        .evaluate((el) => getComputedStyle(el).filter),
      /blur/,
    );
    assert.equal(
      await page
        .locator(".reader article")
        .evaluate((el) =>
          [el, ...el.querySelectorAll("*")].some((e) =>
            getComputedStyle(e).filter.includes("blur("),
          ),
        ),
      false,
    );
    await choose(global ? row.first() : senderAddress, "Unblock" + suffix);
    await row.first().locator(".blocked-icon").waitFor({ state: "detached" });
  }
  await page.locator(".sender-line .vip-address").hover();
  const star = button("Add to VIP · vip@example.test");
  await star.hover();
  assert.equal(await star.getAttribute("title"), null);
  await page.getByRole("tooltip").filter({ hasText: "Add to VIP" }).waitFor();
  const glyph = await star.locator("svg").boundingBox();
  assert.ok(
    glyph.width <= 15 && glyph.width < (await star.boundingBox()).width,
  );
  await star.click();
  await button("Remove from VIP · vip@example.test").waitFor();
  await button("VIP").getByText("1", { exact: true }).waitFor();
  await button("Flagged").getByText("8", { exact: true }).waitFor();
  await button("VIP").click();
  await row.filter({ hasText: "Message 2" }).click();
  await page
    .locator(".reader h1")
    .getByText("Message 2")
    .or(page.locator(".reader h1").filter({ hasText: "Message 2" }))
    .first()
    .waitFor();
  await process(button("Process"));
  assert.equal(calls.at(-1).folder, "Archive");
  await page.locator(".current-mailbox").click({ button: "right" });
  await process(menu, 1, true);
  assert.equal(plans.length, 1);
  assert.equal(plans[0].provider, "Jev");
  assert.equal(plans[0].folder, undefined);
  paused = Promise.withResolvers();
  const beforeStop = calls.length;
  await page.locator(".current-mailbox").click({ button: "right" });
  await menu.click();
  await button("Process messages").click();
  await button("Stop").click();
  paused.resolve();
  await page.getByText("Stopped after 1 of 2 messages").first().waitFor();
  assert.equal(calls.length, beforeStop + 1);
  fail = true;
  await button("Process").click();
  await page.getByText("GlassAI unavailable").first().waitFor();
  assert.equal(calls.length, beforeStop + 2);
  assert.ok(calls.every((call) => call.provider === "Jev"));
  const requestFolder = async (control) => {
    const pending = page.waitForRequest((r) =>
      r.url().endsWith("/api/folders"),
    );
    await control.click();
    return (await pending).postDataJSON();
  };
  assert.deepEqual(await requestFolder(button("Cleanup")), {
    action: "cleanup",
    folder: "INBOX",
    tags: ["spam", "phishing"],
  });
  await button("Cleanup categories").click();
  await page.getByRole("menuitemcheckbox", { name: "Promotional" }).click();
  await page.keyboard.press("Escape");
  assert.deepEqual((await requestFolder(button("Cleanup"))).tags, [
    "spam",
    "phishing",
    "promotional",
  ]);
  await button("Junk").click({ button: "right" });
  const empty = page.getByRole("menuitem", { name: "Empty", exact: true });
  assert.deepEqual(await requestFolder(empty), {
    action: "empty",
    folder: "Junk",
  });
  for (const [name, choice, action] of [
    ["Junk", "Empty bypass Trash", "empty-bypass"],
    ["Trash", "Empty", "empty"],
  ]) {
    await button(name).click({ button: "right" });
    await page.getByRole("menuitem", { name: choice, exact: true }).click();
    const confirm = page
      .getByRole("alertdialog")
      .getByRole("button", { name: "Delete permanently" });
    assert.deepEqual(await requestFolder(confirm), { action, folder: name });
    await page.getByRole("alertdialog").waitFor({ state: "detached" });
  }
  large = true;
  await page.reload();
  const list = page.locator(".rows[data-windowed]");
  const message = (n) => list.getByText("Large folder " + n, { exact: true });
  await message(1).waitFor();
  await message(1).click({ modifiers: ["Control"] });
  await list.evaluate((el) => (el.scrollTop = el.scrollHeight));
  await message(20000).waitFor();
  assert.ok(
    await message(20000).evaluate(
      (el) => el.getBoundingClientRect().bottom <= innerHeight,
    ),
  );
  await message(20000).click({ modifiers: ["Control"] });
  await page.getByText("2 selected", { exact: true }).waitFor();
  await list.evaluate((el) => (el.scrollTop = el.scrollHeight / 2));
  await message(10001).waitFor();
  assert.ok((await list.locator(".mail-row").count()) <= 100);
  await list.evaluate((el) => (el.scrollTop = 0));
  await message(1).waitFor();
  assert.equal(
    await list.locator(".mail-row").first().getAttribute("aria-pressed"),
    "true",
  );
  await list.locator(".mail-row").first().focus();
  await page.keyboard.press("Control+End");
  await list
    .locator(".mail-row:focus")
    .filter({ hasText: "Large folder 20000" })
    .waitFor();
  await page.keyboard.press("Control+Home");
  await list
    .locator(".mail-row:focus")
    .getByText("Large folder 1", { exact: true })
    .waitFor();
  assert.ok(batches.size <= 5, JSON.stringify([...batches]));
  console.log(
    "20,000-message scroll, bounded rendering and cross-window selection passed",
  );
  assert.deepEqual(errors, []);
  console.log(
    "Process selection, toolbar, mailbox, tags, VIP and smart message identity passed",
  );
} finally {
  await browser.close();
}
