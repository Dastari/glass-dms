// Run after npm run build. Serve the production files and all API fixtures
// through Playwright interception, with no provider credentials or mail server.
import { chromium } from "playwright";
import { resolve } from "node:path";
import { fileURLToPath } from "node:url";
import assert from "node:assert/strict";
const dist =
  process.env.GLASS_TEST_DIST ||
  fileURLToPath(new URL("../dist", import.meta.url));
const browser = await chromium.launch({ channel: "chromium" });
const page = await browser.newPage({ viewport: { width: 1440, height: 950 } });
page.setDefaultTimeout(5000);
const errors = [];
let servicesPublished = false;
let consent = false;
let policy = {
  provider: "Jev",
  bodyLimit: 4000,
  excludeSensitive: true,
  redactCodes: true,
  redactLinks: true,
  redactFinance: true,
  usOnly: false,
  automatic: false,
  bulk: false,
  monthlyLimit: 100,
  jevRate: 0.042,
  zdr: false,
};
page.on("pageerror", (e) => errors.push(e.message));
const base = "https://mail.example.test/";
const address = "account@example.test";
const session = {
  identity: "fake-id",
  email: address,
  primaryEmail: address,
  protocol: "account",
  mailboxes: [],
  domains: [],
  native: true,
  admin: false,
  servers: [],
  providers: [],
  oauth: ["google", "microsoft"],
  host: "mail.example.test",
  settings: { displayName: "", signature: "", replyTo: "" },
};
const person = "independent@example.test",
  box = "child@hosted.test";
const user = {
  address: person,
  id: person,
  role: "User",
  hosted: false,
  disabled: false,
  domains: ["hosted.test"],
};
const child = {
  address: box,
  id: box,
  role: "User",
  owner: person,
  active: true,
  login: false,
  disabled: false,
  aliases: [],
  used: 0,
};
const summary = {
  setupComplete: false,
  smtpApi: true,
  smtpUser: true,
  acme: { hostname: "mail.hosted.test", managed: true, provider: "off" },
  domains: [
    {
      id: "hosted.test",
      name: "hosted.test",
      enabled: true,
      delivery: "direct",
      dkim: "RSA",
      zone: "mail",
    },
    {
      id: "second.test",
      name: "second.test",
      enabled: true,
      delivery: "direct",
      dkim: "RSA",
      zone: "second mail",
    },
  ],
  accounts: [
    child,
    { ...child, address: "info@second.test", id: "info@second.test" },
  ],
  users: [user],
  credentials: { CLOUDFLARE_API_TOKEN: true, GODADDY_PAT: true },
  providers: [],
  keys: [],
  auth: {},
  sources: [],
  host: session.host,
  importHosts: [],
  overrides: [],
};
const operations = [];
let unavailable = false;
let inbox = [];
const routes = {
  domains: ["example.test", "second.test"],
  aliases: [],
  targets: ["other@example.test"],
  forward: null,
  managed: false,
};
await page.addInitScript(() => {
  window.alerts = [];
  Object.defineProperty(window, "Notification", {
    value: class {
      static permission = "granted";
      static async requestPermission() {
        return "granted";
      }
      constructor(title, options) {
        window.alerts.push({ title, ...options });
      }
    },
  });
  Object.defineProperty(navigator, "serviceWorker", {
    value: {
      addEventListener() {},
      removeEventListener() {},
      register: async () => {
        throw Error("offline");
      },
      getRegistration: async () => undefined,
    },
  });
});
const rules = {
  imap: { moveBlocked: false, moveSpam: false, deleteBlocked: false },
  pop: { moveBlocked: true, moveSpam: false, deleteBlocked: false },
};
const incoming = {
  pop: { rules: [], revision: 0 },
  imap: { rules: [], revision: 0 },
};
const blocks = [];
const changes = [];
const reports = [];

const urls = {
  google: "https://accounts.google.com/authorize",
  microsoft: "https://login.microsoftonline.com/authorize",
};
await page.route("**/*", async (route) => {
  const req = route.request();
  const url = new URL(req.url());
  const json = (data) => route.fulfill({ json: data });
  if (Object.values(urls).includes(url.href)) {
    const ok = url.href === urls.microsoft;
    if (ok)
      Object.assign(session, {
        protocol: "pop",
        mailboxes: [
          {
            oauth: "microsoft",
            email: address,
            protocol: "pop",
            canSend: true,
          },
        ],
        remote: true,
      });
    return route.fulfill({
      contentType: "text/html",
      body:
        '<script>location.replace("' +
        base +
        "?oauth=" +
        (ok ? "success" : "error") +
        '")</script>',
    });
  }
  if (url.origin !== new URL(base).origin) return route.abort();
  switch (url.pathname) {
    case "/api/ai-mailbox": {
      const op = req.postDataJSON();
      assert.equal(op.mailboxProtocol, "pop");
      assert.equal(op.mailboxEmail, address);
      if ("enabled" in op) {
        assert.equal(op.scope, "fixture");
        consent = op.enabled;
      }
      return json({
        ...policy,
        ready: true,
        model: "jev-latest",
        region: "Automatic",
        enabled: consent,
        scope: "fixture",
      });
    }
    case "/api/smart":
      return json({ vip: 0, flagged: 0 });
    case "/api/vip":
      return json([]);
    case "/api/badge":
      return json({ unread: 0 });
    case "/api/outbox":
      return json([]);
    case "/api/session":
      return json(session);
    case "/api/push":
      return json({ key: "AA" });
    case "/api/preferences":
      return json({ email: address, appearance: null });
    case "/api/behaviour": {
      const op = req.postDataJSON();
      assert.equal(op.mailboxEmail, address);
      const protocol = op.mailboxProtocol;
      assert.ok(rules[protocol]);
      if (op.action === "rule-folders") return json(["INBOX", "Games"]);
      if (op.action !== "get") changes.push(op);
      if (op.action === "rules") {
        assert.equal(op.revision, incoming[protocol].revision);
        incoming[protocol] = { rules: op.rules, revision: op.revision + 1 };
      }
      if (op.action === "save") {
        assert.ok(!(op.moveBlocked && op.deleteBlocked));
        rules[protocol] = {
          moveBlocked: op.moveBlocked,
          moveSpam: op.moveSpam,
          deleteBlocked: op.deleteBlocked,
        };
      }
      if (op.action === "block")
        blocks.push({ protocol, address: op.address, global: op.global });
      if (op.action === "unblock")
        blocks.splice(
          blocks.findIndex(
            (b) =>
              b.address === op.address &&
              b.global === op.global &&
              (b.global || b.protocol === protocol),
          ),
          1,
        );
      return json({
        ...rules[protocol],
        ...incoming[protocol],
        ruleFolders: ["INBOX", "Games"],
        blocked: blocks
          .filter((b) => b.global || b.protocol === protocol)
          .map(({ address, global }) => ({ address, global })),
      });
    }
    case "/api/mailbox-settings": {
      const op = req.postDataJSON();
      assert.equal(op.mailboxEmail, address);
      if (
        op.action === "routing" ||
        op.action === "alias-add" ||
        op.action === "forward"
      ) {
        if (op.action === "alias-add") {
          if (op.allDomains) {
            assert.deepEqual(op.allDomains, routes.domains);
            routes.aliases.push(
              ...op.allDomains.map((d) => op.address + "@" + d),
            );
          } else routes.aliases.push(op.address);
        }
        if (op.action === "forward") routes.forward = op.address || null;
        return json(routes);
      }
      if (op.action.startsWith("brand-")) {
        assert.equal(op.mailboxProtocol, "imap");
        if (op.action === "brand-list") return json(["example.test"]);
        if (op.action === "brand-get")
          return json(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
          );
      }
      assert.equal(op.mailboxProtocol, "pop");
      if (op.action === "profile")
        return json({ ...session.settings, displayName: "POP reader" });
      assert.equal(op.action, "save");
      operations.push(op);
      return json({ ...session.settings, displayName: op.displayName });
    }
    case "/api/mailboxes": {
      const operation = req.postDataJSON();
      operations.push(operation);
      return json({ url: urls[operation.provider] });
    }
    case "/api/graphql":
      if (unavailable)
        return route.fulfill({ status: 502, body: "Bad Gateway" });
      return json({
        data: {
          folders: [
            {
              __typename: "Folder",
              canNest: true,
              role: "inbox",
              name: "INBOX",
              unread: 0,
              total: 0,
            },
          ],
          messages: {
            __typename: "MailboxPage",
            cached: false,
            generation: "1",
            total: inbox.length,
            items: inbox,
          },
          drafts: [],
        },
      });
    case "/api/admin": {
      const op = req.postDataJSON();
      if (op.action === "ai-report")
        return json({
          policy,
          ready: true,
          model: "jev-latest",
          today: "2026-12-19",
          consent: 1,
          usage: [
            {
              day: "2026-12-19",
              provider: "Jev",
              region: "Automatic",
              kind: "Manual",
              requests: 8,
              completed: 7,
              failed: 1,
              cached: 3,
              excluded: 1,
              limited: 0,
              input: 1000000,
              output: 12,
              unknown: 1,
              usd: 0.042,
              failure: "Provider error",
              failedAt: 1797681600,
            },
          ],
        });
      if (op.action === "ai-save") {
        policy = op.policy;
        return json({ ok: true });
      }
      if (op.action === "summary") return json(summary);
      if (op.action === "dns-detect")
        return json({
          provider: "godaddy",
          nameservers: ["ns1.domaincontrol.com"],
        });
      if (op.action === "dns-apply") {
        assert.equal(op.provider, "godaddy");
        assert.equal(op.scope, "services");
        assert.equal(op.autodiscoverSrv, true);
        assert.equal(op.preview.rows.length, 4);
        servicesPublished = true;
        return json({ ok: true });
      }
      if (op.action === "dns-preview" && op.scope === "services")
        return json({
          zone: op.domain,
          provider: op.provider,
          rows: Object.entries({
            imaps: 993,
            submissions: 465,
            submission: 587,
            ...(op.autodiscoverSrv ? { autodiscover: 443 } : {}),
          }).map(([name, port]) => ({
            status: servicesPublished ? "present" : "missing",
            record: {
              type: "SRV",
              name: "_" + name + "._tcp." + op.domain,
              data: { port, priority: 0, weight: 1, target: session.host },
            },
          })),
        });
      if (op.action === "dns-preview")
        return json({
          provider: op.provider,
          zone: "test",
          rows: [
            {
              status: "conflict",
              record: {
                type: "MX",
                name: "hosted.test",
                content: "old.example.org",
                priority: 10,
              },
            },
          ],
        });
      if (op.action === "setup-complete") summary.setupComplete = true;
      if (op.action === "activity") {
        reports.push(op);
        const events = Array.from({ length: 51 }, (_, id) => ({
          id,
          at: 1700000000 - id,
          event: id === 50 ? "Rule applied" : "Message stored",
          mailbox: box,
          bytes: 500,
          detail: "Sample event " + id,
        })).filter((row) =>
          row.event.toLowerCase().includes(op.q.toLowerCase()),
        );
        return json({
          events: events.slice(op.offset, op.offset + 50),
          total: events.length,
          queued: 3,
          counts: [{ event: "Rule applied", count: 72, bytes: 2048 }],
          mailboxes: [
            {
              email: box,
              bytes: 1048576,
              quota: 2097152,
              messages: 93,
              unread: 12,
            },
            {
              email: "other@hosted.test",
              bytes: 301,
              quota: 0,
              messages: 1,
              unread: 0,
            },
          ],
        });
      }
      operations.push(op);
      if (op.action === "account-delete") summary.accounts = [];
      if (op.action === "account-enable") user.disabled = false;
      if (op.action === "account-disable") user.disabled = true;
      return json({});
    }
    default:
      return route.fulfill({
        path: resolve(dist, url.pathname.slice(1) || "index.html"),
      });
  }
});
const button = (name) => page.getByRole("button", { name, exact: true });
const tab = (name) => page.getByRole("tab", { name, exact: true });
const item = (name) => page.getByRole("menuitem", { name, exact: true });
const dialog = page.getByRole("alertdialog");
try {
  await page.goto(base);
  await button("Continue with Gmail").waitFor();
  assert.equal(await page.getByLabel("Mailbox password").count(), 0);
  await button("Continue with Gmail").click();
  await page
    .getByText(/Mailbox connection failed/)
    .first()
    .waitFor();
  assert.equal(page.url(), base);
  assert.deepEqual(operations.pop(), {
    action: "oauth",
    provider: "google",
    email: address,
    protocol: "imap",
  });
  await page.getByLabel("Incoming protocol").getByText("POP3").click();
  await button("Continue with Microsoft 365").click();
  await page
    .getByText("Connected " + address)
    .first()
    .waitFor();
  assert.equal(page.url(), base);
  assert.deepEqual(operations.pop(), {
    action: "oauth",
    provider: "microsoft",
    email: address,
    protocol: "pop",
  });
  Object.assign(session, {
    protocol: "imap",
    providers: ["Jev"],
    mailboxes: [
      { email: address, protocol: "imap", primary: true, canSend: true },
      {
        email: address,
        protocol: "pop",
        primary: false,
        canSend: true,
        server: "outlook.office365.com",
        oauth: "microsoft",
        smtp: "smtp.office365.com",
      },
    ],
    remote: false,
    admin: true,
  });
  unavailable = true;
  await page.reload();
  const outage = page
    .locator('.fa-toast[data-tone="danger"]')
    .filter({ hasText: "temporarily unavailable (502)" });
  await outage.waitFor();
  for (const mode of ["light", "dark"]) {
    const contrast = await outage.evaluate((element, mode) => {
      const root = document.documentElement;
      const previous = root.dataset.mode;
      root.dataset.mode = mode;
      const ctx = document.createElement("canvas").getContext("2d");
      function luminance(color) {
        ctx.clearRect(0, 0, 1, 1);
        ctx.fillStyle = color;
        ctx.fillRect(0, 0, 1, 1);
        const [r, g, b, a] = ctx.getImageData(0, 0, 1, 1).data;
        if (a !== 255) throw Error("Expected opaque toast colors");
        const linear = (n) =>
          n <= 10 ? n / 3294.6 : ((n / 255 + 0.055) / 1.055) ** 2.4;
        return 0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b);
      }
      const bg = luminance(getComputedStyle(element).backgroundColor);
      const fg = luminance(
        getComputedStyle(element.querySelector(".fa-toast-description")).color,
      );
      if (previous) root.dataset.mode = previous;
      else delete root.dataset.mode;
      return (Math.max(bg, fg) + 0.05) / (Math.min(bg, fg) + 0.05);
    }, mode);
    assert.ok(contrast >= 4.5, mode + " toast contrast " + contrast);
  }
  await outage.getByText("Retry", { exact: true }).click();
  await outage.waitFor();
  unavailable = false;
  await outage.getByText("Retry", { exact: true }).click();
  await outage.waitFor({ state: "detached" });
  await button("User settings").click();
  const alerts = page.getByRole("switch", { name: "Browser notifications" });
  await alerts.click();
  await page.keyboard.press("Escape");
  const mail = (id, category, spam = 0, seen = false) => ({
    __typename: "Summary",
    id: String(id),
    subject: "Message " + id,
    sender: "sender@example.test",
    to: address,
    preview: "",
    seen,
    flagged: false,
    hasAttachments: false,
    date: 1700000000,
    brand: null,
    decisions: [
      {
        __typename: "Decision",
        category,
        spam,
        phishing: 0,
        urgent: 0,
        provider: "test",
      },
    ],
  });
  inbox = [
    mail(4, "spam"),
    mail(3, "work", 0.7),
    mail(2, "personal", 0, true),
    mail(1, "work"),
  ];
  await button("Refresh").click();
  await page.waitForFunction(() => window.alerts.length > 0);
  assert.deepEqual(
    await page.evaluate(() => window.alerts.map((a) => a.body)),
    ["Message 1"],
  );
  await button("Refresh").click();
  await button("User settings").click();
  await alerts.click();
  assert.equal(await page.evaluate(() => window.alerts.length), 1);
  inbox = [];
  await tab("Linked mailboxes").click();
  await button("Add mailbox").click();
  await page.getByLabel("Incoming protocol").getByText("POP3").waitFor();
  await page.keyboard.press("Escape");
  await button("Configure " + address + " · POP3").click();
  const displayName = page.getByLabel("Display name", { exact: true });
  await displayName.waitFor();
  assert.equal(await displayName.inputValue(), "POP reader");
  await displayName.fill("POP updated");
  await button("Save changes").click();
  await page.getByText("Mailbox profile saved").first().waitFor();
  assert.equal(operations.pop().displayName, "POP updated");
  await tab("Behaviour").click();
  const setting = (name) => page.getByRole("switch", { name, exact: true });
  const blockRule = setting("Move blocked senders to Junk");
  const silent = setting("Silently delete blocked emails");
  await blockRule.waitFor();
  assert.ok(await blockRule.isChecked());
  await silent.click();
  await dialog.getByText(/only the local POP3 copy/).waitFor();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  assert.equal(changes.length, 0);
  await silent.click();
  await dialog.getByRole("button", { name: "Enable silent deletion" }).click();
  await page
    .locator(
      '[role="switch"][aria-checked="true"][aria-label="Silently delete blocked emails"]',
    )
    .waitFor();
  assert.equal(await blockRule.isChecked(), false);
  assert.equal(changes.at(-1).mailboxProtocol, "pop");
  await blockRule.click();
  await page
    .locator(
      '[role="switch"][aria-checked="false"][aria-label="Silently delete blocked emails"]',
    )
    .waitFor();
  await setting("Move spam to Junk").click();
  await page
    .locator(
      '[role="switch"][aria-checked="true"][aria-label="Move spam to Junk"]',
    )
    .waitFor();
  assert.deepEqual(rules.pop, {
    moveBlocked: true,
    moveSpam: true,
    deleteBlocked: false,
  });
  assert.deepEqual(rules.imap, {
    moveBlocked: false,
    moveSpam: false,
    deleteBlocked: false,
  });
  await tab("AI processing").click();
  const allow = setting("Allow AI processing");
  await allow.click();
  await dialog.getByText(/Allow Jev to analyse/).waitFor();
  assert.equal(consent, false);
  await button("Allow processing").click();
  await page.getByText("AI processing enabled", { exact: true }).waitFor();
  assert.equal(consent, true);
  await allow.click();
  await page.getByText("AI processing disabled", { exact: true }).waitFor();
  assert.equal(consent, false);
  await tab("Rules").click();
  const field = (name) => page.getByLabel(name, { exact: true });
  const check = (name) => page.getByRole("checkbox", { name, exact: true });
  const outcome = (n) =>
    page.locator('section[aria-label="Outcome ' + n + '"]');
  const chooseNode = async (n) => {
    await page.locator(`.rule-map [data-node-id="${n - 1}"]`).click();
    await outcome(n).waitFor();
  };
  const action = async (n, name) => {
    await chooseNode(n);
    const branch = outcome(n);
    await branch.getByRole("button", { name: "Add action" }).click();
    await page.getByRole("menuitem", { name, exact: true }).click();
  };
  await button("New rule").click();
  await field("Rule name").fill("Games");
  await page.locator(".rule-map .fa-topology[data-ready]").waitFor();
  await button("Add action").click();
  await page.getByRole("menuitem", { name: "Ask GlassAI" }).click();
  await field("Question").fill("Is this email about computer games?");
  await action(1, "Move to folder");
  await field("Destination mailbox 1").click();
  await page.getByRole("option", { name: address + " · IMAP" }).click();
  assert.equal(await field("Destination folder 1").inputValue(), "INBOX");
  await field("Destination folder 1").fill("Games");
  const preview = page.getByRole("region", { name: "Rule preview" });
  assert.match(await preview.innerText(), /with confidence above 80%/);
  assert.match(
    await preview.innerText(),
    /account@example.test · IMAP \/ Games/,
  );
  assert.equal(await preview.locator(".fa-badge").count(), 1);
  assert.doesNotMatch(await page.locator(".rule-dialog").innerText(), /jev/i);
  assert.ok((await page.locator(".rule-dialog").boundingBox()).width > 950);
  await button("Save rule").click();
  await button("Edit Games").waitFor();
  assert.equal(incoming.pop.rules[0].conditions.length, 0);
  assert.deepEqual(incoming.pop.rules[0].branches, [
    {
      answer: "Yes",
      threshold: 80,
      actions: [
        { kind: "move", folder: "Games", mailbox: address, protocol: "imap" },
      ],
    },
    { answer: "No", threshold: 0, actions: [] },
  ]);
  await button("New rule").click();
  await field("Rule name").fill("Carbon copy");
  await button("Add condition").click();
  await field("Field 1").click();
  await page.getByRole("option", { name: "Message size" }).click();
  await field("Value 1").fill("1.5 MiB");
  await field("Value 1").blur();
  await button("Add condition").click();
  await field("Field 2").click();
  await page.getByRole("option", { name: "Reply-To", exact: true }).click();
  await field("Comparison 2").click();
  await page.getByRole("option", { name: "GlassAI evaluation" }).click();
  await field("Question about this field").fill("Is this a sales address?");
  assert.match(
    await preview.innerText(),
    /sales address.*Reply-To address.*80%/,
  );
  await button("Add action").click();
  await page.getByRole("menuitem", { name: "Copy to folder" }).click();
  await field("Destination mailbox 1").click();
  await page.getByRole("option", { name: address + " · IMAP" }).click();
  assert.match(
    await preview.innerText(),
    /Copy to account@example.test · IMAP \/ INBOX/,
  );
  await button("Save rule").click();
  await button("Edit Carbon copy").waitFor();
  assert.equal(incoming.pop.rules[1].conditions[0].value, "1572864");
  assert.deepEqual(incoming.pop.rules[1].conditions[1], {
    field: "replyTo",
    op: "ai",
    value: "Is this a sales address?",
    threshold: 80,
  });
  assert.deepEqual(incoming.pop.rules[1].branches[0].actions, [
    { kind: "copy", mailbox: address, protocol: "imap", folder: "INBOX" },
  ]);
  await button("Delete Carbon copy").click();
  await button("Delete rule").click();
  await button("Edit Carbon copy").waitFor({ state: "hidden" });
  await button("New rule").click();
  await field("Rule name").fill("Steam");
  await button("Add condition").click();
  await field("Field 1").click();
  await page.getByRole("option", { name: "Message body" }).click();
  await field("Value 1").fill("Steam Sale");
  await field("Field 1").click();
  await page.getByRole("option", { name: "Subject", exact: true }).click();
  assert.equal(await field("Value 1").inputValue(), "Steam Sale");
  await page.locator(".rule-map .fa-topology[data-ready]").waitFor();
  await button("Add action").click();
  await page.getByRole("menuitem", { name: "Ask GlassAI" }).click();
  await field("Question").fill("Which game is this about?");
  await button("Add answer").click();
  await button("Add answer").click();
  for (const [idx, label] of [
    "Grand Theft Auto",
    "Skyrim",
    "Star Citizen",
    "Other",
  ].entries()) {
    await chooseNode(idx + 1);
    await outcome(idx + 1)
      .getByLabel("If GlassAI answers")
      .fill(label);
  }
  await chooseNode(1);
  await outcome(1).getByLabel("Confidence above").fill("0");
  await action(1, "Delete permanently");
  await action(3, "Flag");
  await action(4, "Move to Junk");
  await button("Save rule").click();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  assert.equal(incoming.pop.rules.length, 1);
  await button("Save rule").click();
  await button("Allow permanent deletion").click();
  await button("Move up Steam").click();
  await page.waitForFunction(() =>
    document
      .querySelector('button[aria-label="Move down Steam"]')
      ?.matches(":enabled"),
  );
  assert.deepEqual(incoming.pop.rules[0].conditions, [
    { field: "subject", op: "contains", value: "Steam Sale" },
  ]);
  assert.deepEqual(
    incoming.pop.rules[0].branches.map((b) => b.actions.map((a) => a.kind)),
    [["delete"], [], ["flag"], ["junk"]],
  );
  await setting("Enable Games").click();
  await page
    .locator('[role="switch"][aria-label="Enable Games"][aria-checked="false"]')
    .waitFor();
  assert.equal(incoming.pop.rules[1].enabled, false);
  assert.equal(incoming.imap.rules.length, 0);
  await button("Edit Games").click();
  await chooseNode(1);
  await outcome(1).getByRole("button", { name: "Add action" }).click();
  await page.getByRole("menuitem", { name: "Flag", exact: true }).click();
  await button("Save rule").click();
  await button("Edit Games").waitFor();
  assert.deepEqual(
    incoming.pop.rules[1].branches[0].actions.map((a) => a.kind),
    ["flag", "move"],
  );
  await tab("Blocked senders").click();
  for (const [sender, global] of [
    ["local@blocked.test", false],
    ["everywhere@blocked.test", true],
  ]) {
    await button("Block sender").click();
    await page.getByLabel("Sender email address", { exact: true }).fill(sender);
    if (global)
      await page
        .getByRole("checkbox", { name: "Block across all my mailboxes" })
        .click();
    await button("Block").click();
    await page.getByText(sender, { exact: true }).first().waitFor();
    assert.deepEqual(changes.at(-1), {
      action: "block",
      address: sender,
      global,
      mailboxEmail: address,
      mailboxProtocol: "pop",
    });
  }
  await page.getByLabel("Search blocked senders").fill("local");
  await page
    .getByText("everywhere@blocked.test", { exact: true })
    .first()
    .waitFor({ state: "hidden" });
  await tab("Connection details").click();
  await page.getByText("smtp.office365.com", { exact: true }).waitFor();
  await tab("Reconnect").click();
  await button("Continue with Microsoft 365").waitFor();
  assert.equal(await button("Continue with Gmail").count(), 0);
  await page.keyboard.press("Escape");
  await button("Add mailbox").waitFor();
  const table = page.getByRole("dialog", { name: "User settings" });
  await table.getByText("POP3", { exact: true }).click({ button: "right" });
  await item("Switch to mailbox").waitFor();
  await item("Unlink").click();
  await dialog.getByText("Mail on the server will be kept.").waitFor();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await dialog.waitFor({ state: "detached" });
  await page.setViewportSize({ width: 390, height: 844 });
  await table.getByText("POP3", { exact: true }).click();
  await displayName.waitFor();
  const mobileSection = async (title) => {
    const section = page.getByRole("dialog", { name: "Mailbox settings" });
    await section.getByRole("button", { name: /More tabs/ }).click();
    await item(title).click();
  };
  await mobileSection("Rules");
  await button("Edit Steam").click();
  await field("Edit step").click();
  await page.getByRole("option", { name: "Answer 4 · Other" }).click();
  assert.ok((await preview.boundingBox()).y < 810);
  assert.ok(
    await preview.evaluate((el) => {
      const active = el
        .querySelector('[aria-current="step"]')
        .getBoundingClientRect();
      const viewport = el.getBoundingClientRect();
      return (
        active.top >= viewport.top - 1 && active.bottom <= viewport.bottom + 1
      );
    }),
  );
  await outcome(4).getByLabel("If GlassAI answers").waitFor();
  assert.equal(
    await outcome(4).getByLabel("If GlassAI answers").inputValue(),
    "Other",
  );
  assert.ok(
    await page
      .locator(".rule-editor")
      .evaluate((el) => el.scrollWidth <= el.clientWidth + 1),
  );
  await button("Cancel").click();
  await button("Delete Steam").click();
  await button("Delete rule").click();
  await button("Edit Steam").waitFor({ state: "hidden" });
  assert.equal(incoming.pop.rules.length, 1);
  await mobileSection("Blocked senders");
  await page.getByText("local@blocked.test", { exact: true }).first().waitFor();
  assert.ok(await button("Block sender").isVisible());
  await mobileSection("Behaviour");
  await blockRule.waitFor();
  assert.ok(await blockRule.isChecked());
  await page.keyboard.press("Escape");
  await button("Add mailbox").waitFor();
  await page.setViewportSize({ width: 1440, height: 950 });
  await button("Done").click();
  await button("Account menu").click();
  await item("Mailbox settings").click();
  await tab("Aliases and forwarding").click();
  const aliasName = page.getByPlaceholder("orders", { exact: true });
  await aliasName.fill("orders@second.test");
  await button("Add alias").click();
  const aliasRows = page.locator(".fa-setting-row");
  await aliasRows.getByText("orders@second.test", { exact: true }).waitFor();
  await aliasName.fill("support");
  await page.getByText("@example.test", { exact: true }).click();
  await page.getByRole("option", { name: "All authorised domains" }).click();
  await button("Add 2 aliases").click();
  await aliasRows.getByText("support@second.test", { exact: true }).waitFor();
  await aliasRows.getByText("support@example.test", { exact: true }).waitFor();
  await aliasName.fill("orders");
  await button("Add alias").click();
  await aliasRows.getByText("orders@example.test", { exact: true }).waitFor();
  await page
    .getByText("This mailbox (forwarding off)", { exact: true })
    .click();
  await page.getByRole("option", { name: "other@example.test" }).click();
  await button("Save forwarding").click();
  await dialog.getByRole("button", { name: "Forward mail" }).click();
  await page
    .getByLabel("Deliver new mail to")
    .filter({ hasText: "other@example.test" })
    .waitFor();
  assert.equal(routes.forward, "other@example.test");
  await tab("Sender logos").click();
  const upload = page.locator('input[type="file"]').last();
  const png = async (size) =>
    Buffer.from(
      await page.evaluate((n) => {
        const canvas = document.createElement("canvas");
        canvas.width = canvas.height = n;
        return canvas.toDataURL().split(",")[1];
      }, size),
      "base64",
    );
  await upload.setInputFiles({
    name: "small.png",
    mimeType: "image/png",
    buffer: await png(8),
  });
  await page.getByText(/This image is 8 × 8/).waitFor();
  await upload.setInputFiles({
    name: "test.png",
    mimeType: "image/png",
    buffer: await png(64),
  });
  await page.getByAltText("Selected sender logo").waitFor();
  await page.getByText(/Enter the sender domain above/).waitFor();
  assert.ok(await button("Save logo").isDisabled());
  await field("Sender domain").fill("sender.test");
  assert.ok(await button("Save logo").isEnabled());
  await button("Clear selection").click();
  await button("example.test").click();
  await page.getByText("Current logo for example.test").waitFor();
  await page
    .locator('img[src^="data:image/png;base64,iVBOR"]')
    .first()
    .waitFor();

  await tab("Blocked senders").click();
  await page
    .getByText("everywhere@blocked.test", { exact: true })
    .first()
    .waitFor();
  assert.equal(
    await page.getByText("local@blocked.test", { exact: true }).count(),
    0,
  );
  await button("Unblock everywhere@blocked.test · All my mailboxes").click();
  await page.getByText("No blocked senders.", { exact: true }).waitFor();
  assert.deepEqual(changes.at(-1), {
    action: "unblock",
    address: "everywhere@blocked.test",
    global: true,
    mailboxEmail: address,
    mailboxProtocol: "imap",
  });
  await button("Done").click();
  await button("Account menu").click();
  await page.getByRole("menuitem", { name: "Server administration" }).click();
  await page.waitForURL("**/admin");
  await page.getByText("Welcome to Glass DMS").waitFor();
  await button("Next").click();
  await button("Preview GoDaddy changes").click();
  await page.getByText("Conflict", { exact: true }).waitFor();
  await page.getByRole("switch", { name: "Mail services only" }).click();
  await button("Preview GoDaddy changes").click();
  await page.getByText("0 1 993 mail.example.test").waitFor();
  await button("Publish 3 missing records").waitFor();
  await page
    .getByRole("switch", { name: "Include Outlook Autodiscover SRV" })
    .click();
  assert.equal(await button("Publish 3 missing records").count(), 0);
  await button("Preview GoDaddy changes").click();
  await button("Publish 4 missing records").click();
  await button("Publish records").click();
  await page.getByText("All records are present.").waitFor();
  assert.equal(servicesPublished, true);
  await page.getByRole("switch", { name: "Mail services only" }).click();
  await page
    .getByRole("combobox", { name: "DNS provider", exact: true })
    .click();
  await page.getByRole("option", { name: "Cloudflare", exact: true }).click();
  await button("Preview Cloudflare changes").click();
  await page.getByText("Conflict", { exact: true }).waitFor();
  assert.equal(
    await page
      .getByRole("button", { name: /Publish .*missing records/ })
      .count(),
    0,
  );
  await button("Next").click();
  await button("Next").click();
  await button("Finish setup").click();
  await button("New mailbox").waitFor();
  const groups = page.locator(".fa-dt-group-row");
  await groups.nth(1).waitFor();
  assert.deepEqual(
    await groups.evaluateAll((rows) => rows.map((row) => row.dataset.groupId)),
    ["hosted.test", "second.test"],
  );
  await groups.first().getByRole("button").click();
  await page.getByText(box, { exact: true }).waitFor({ state: "hidden" });
  await page.getByText("info@second.test", { exact: true }).waitFor();
  await groups.first().getByRole("button").click();
  const searchBoxes = page.getByLabel("Search mailboxes");
  await searchBoxes.fill("info@second.test");
  await groups.nth(1).waitFor({ state: "detached" });
  assert.equal(
    await groups.first().getAttribute("data-group-id"),
    "second.test",
  );
  await searchBoxes.clear();
  assert.equal(summary.setupComplete, true);
  assert.deepEqual(operations.pop(), { action: "setup-complete" });
  await tab("Message analysis").click();
  await page.getByText("92 of 100 requests left").waitFor();
  await page
    .locator(".ai-metrics")
    .getByText("$0.042", { exact: true })
    .waitFor();
  await button("Processing").click();
  await page.getByRole("combobox", { name: "Processing region" }).click();
  await page.getByRole("option", { name: /US only/ }).click();
  await page.getByText("$0.0462 USD").waitFor();
  await button("Save processing settings").click();
  await button("Save and reset").click();
  await page.getByText("AI settings saved", { exact: true }).waitFor();
  assert.equal(policy.usOnly, true);
  await tab("Activity").click();
  const activity = page.locator(".mail-activity");
  await activity.getByText("Message stored", { exact: true }).first().waitFor();
  await activity.getByRole("button", { name: /Next page/i }).click();
  await activity.getByText("Rule applied", { exact: true }).first().waitFor();
  assert.equal(reports.at(-1).offset, 50);
  await activity
    .getByPlaceholder("Search events, mailboxes or details")
    .fill("rule");
  await page.waitForResponse(
    (r) =>
      r.url().endsWith("/api/admin") && r.request().postDataJSON().q === "rule",
  );
  assert.equal(reports.at(-1).offset, 0);
  const refreshed = page.waitForResponse(
    (r) =>
      r.url().endsWith("/api/admin") &&
      r.request().postDataJSON().action === "activity",
  );
  await page
    .getByRole("main", { name: "Administration" })
    .getByRole("button", { name: "Refresh", exact: true })
    .click();
  await refreshed;
  await activity
    .getByRole("button", { name: "Last 24 hours", exact: true })
    .click();
  await activity.getByText("72", { exact: true }).first().waitFor();
  await activity.getByRole("button", { name: "Storage", exact: true }).click();
  await activity.getByText("Unlimited", { exact: true }).first().waitFor();
  await activity.getByPlaceholder("Search hosted mailboxes").fill("child");
  await activity
    .getByText("Unlimited", { exact: true })
    .first()
    .waitFor({ state: "hidden" });
  await activity.getByText(box, { exact: true }).first().waitFor();
  await activity
    .getByRole("button", { name: "Event log", exact: true })
    .click();
  await Promise.all([
    page.waitForResponse(
      (r) =>
        r.url().endsWith("/api/admin") &&
        r.request().postDataJSON().raw === true,
    ),
    activity.getByRole("switch", { name: "Show individual events" }).click(),
  ]);
  await tab("Domain services").click();
  await page.getByRole("button", { name: "Use GoDaddy" }).click();
  await page.getByRole("button", { name: "Save settings" }).waitFor();
  await tab("Domains").click();
  await button("hosted.test").click({ button: "right" });
  await item("Sender logo").click();
  const logo = page.getByLabel("Logo URL", { exact: true });
  await logo.fill("https://user:pass@hosted.test/logo.svg");
  assert.equal(await page.getByText("Suggested TXT record").count(), 0);
  await logo.fill("https://hosted.test/logo.svg");
  await page
    .getByLabel("Certificate URL (optional)", { exact: true })
    .fill("https://hosted.test/mark.pem");
  await page
    .getByText(
      'default._bimi.hosted.test. IN TXT "v=BIMI1; l=https://hosted.test/logo.svg; a=https://hosted.test/mark.pem;"',
      { exact: true },
    )
    .waitFor();
  await button("Done").click();
  await tab("Delivery").click();
  await button("second.test").click();
  await page
    .getByRole("dialog", { name: "second.test" })
    .getByRole("switch")
    .click();
  await button("Change delivery").click();
  await page.getByText("Delivery route updated").first().waitFor();
  assert.deepEqual(operations.pop(), {
    action: "route",
    mode: "direct",
    domain: "second.test",
    fallback: true,
  });
  await button("Done").click();
  await tab("Mailbox OAuth").click();
  assert.equal(
    await page
      .getByLabel("Redirect URI", { exact: true })
      .and(page.locator("input"))
      .inputValue(),
    base + "api/oauth-callback",
  );
  await page
    .getByLabel("Google client ID", { exact: true })
    .and(page.locator("input"))
    .fill("example-client");
  await page
    .getByLabel("Google client secret", { exact: true })
    .and(page.locator("input"))
    .fill("example-secret");
  await button("Save settings").click();
  await page.getByText("Settings saved").first().waitFor();
  assert.deepEqual(operations.pop(), {
    action: "settings-save",
    values: {
      GOOGLE_CLIENT_ID: "example-client",
      GOOGLE_CLIENT_SECRET: "example-secret",
      OAUTH_REDIRECT_URI: base + "api/oauth-callback",
    },
  });
  await tab("Users and access").click();
  await page
    .getByText(person, { exact: true })
    .first()
    .click({ button: "right" });
  await item("Reset password").click();
  const reset = page.getByRole("dialog", { name: "Reset password" });
  const fields = reset.locator("input");
  await fields.nth(0).fill("acting-password");
  await fields.nth(1).fill("new-password-123");
  await fields.nth(2).fill("new-password-124");
  const submit = reset.getByRole("button", { name: "Reset password" });
  await submit.click();
  await reset.getByText(/don’t match/).waitFor();
  await fields.nth(2).fill("new-password-123");
  await submit.click();
  await reset.waitFor({ state: "detached" });
  assert.deepEqual(operations.pop(), {
    action: "password",
    id: person,
    currentPassword: "acting-password",
    password: "new-password-123",
  });
  await page
    .getByText(person, { exact: true })
    .first()
    .click({ button: "right" });
  await item("Disable").click();
  await dialog.getByRole("button", { name: "Disable" }).click();
  await dialog.waitFor({ state: "detached" });
  assert.deepEqual(operations.pop(), { action: "account-disable", id: person });
  await page
    .getByText(person, { exact: true })
    .first()
    .click({ button: "right" });
  await item("Enable").waitFor();
  assert.equal(await item("Delete").getAttribute("aria-disabled"), "true");
  await item("Enable").click();
  await dialog.getByRole("button", { name: "Enable" }).click();
  await dialog.waitFor({ state: "detached" });
  assert.deepEqual(operations.pop(), { action: "account-enable", id: person });
  await tab("Hosted mailboxes").click();
  await page.getByText(box, { exact: true }).first().click({ button: "right" });
  await item("Delete").click();
  const typed = dialog.getByLabel("Confirm email address", { exact: true });
  await typed.fill("incorrect");
  await dialog.getByRole("button", { name: "Delete" }).click();
  await page.getByText("The address must match exactly.").waitFor();
  assert.deepEqual(operations, []);
  await typed.fill(box);
  await dialog.getByRole("button", { name: "Delete" }).click();
  await dialog.waitFor({ state: "detached" });
  assert.deepEqual(operations.pop(), {
    action: "account-delete",
    id: box,
    confirm: box,
  });
  assert.deepEqual(errors, []);
  console.log(
    "OAuth setup, provider redirects, BIMI records, local logo previews, ordered mailbox rules, behaviour, blocked sender scopes and account actions passed",
  );
} catch (e) {
  console.error(
    page.url(),
    errors,
    (await page.locator("body").innerText()).slice(-1100),
  );
  throw e;
} finally {
  await browser.close();
}
