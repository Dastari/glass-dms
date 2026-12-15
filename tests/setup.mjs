import { chromium } from "playwright";
import assert from "node:assert/strict";

const browser = await chromium.launch({ channel: "chromium" });
const page = await browser.newPage();
page.setDefaultTimeout(8000);
const address = "person@example.test";
const pass = "test-setup-only";
const account = {
  protocol: "account",
  native: true,
  remote: false,
  email: address,
  primaryEmail: address,
  identity: "setup",
  host: "mail.glass.test",
  mailboxes: [],
  domains: ["glass.test"],
  servers: ["imap.example.test", "smtp.example.test"],
};
const changes = [];
await page.route("**/api/**", async (route) => {
  const request = route.request();
  switch (new URL(request.url()).pathname) {
    case "/api/session":
      return route.fulfill({ json: account });
    case "/api/preferences":
      return route.fulfill({ json: { email: address, appearance: null } });
    case "/api/mailboxes":
      const change = request.postDataJSON();
      changes.push(change);
      return route.fulfill({
        json: { email: change.email.toLowerCase(), protocol: change.protocol },
      });
    default:
      return route.abort();
  }
});
const password = page.getByLabel("Mailbox password", { exact: true });
const submit = async (name) => {
  await password.fill(pass);
  await Promise.all([
    page.waitForEvent("load"),
    page.getByRole("button", { name, exact: true }).click(),
  ]);
  await page
    .getByRole("heading", { name: "Set up your first mailbox" })
    .waitFor();
};
try {
  await page.goto("http://localhost:8890/");
  assert.equal(await page.getByLabel("Mailbox address").inputValue(), address);
  await page.getByLabel("Incoming server", { exact: true }).click();
  await page.getByRole("option", { name: "imap.example.test" }).click();
  await page.getByLabel("Incoming protocol").getByText("POP3").click();
  await submit("Connect mailbox");
  assert.deepEqual(changes.splice(0), [
    {
      action: "external",
      email: address,
      protocol: "pop",
      username: "",
      server: "imap.example.test",
      smtp: "",
      password: pass,
    },
    { action: "switch", email: address, protocol: "pop" },
  ]);
  await page
    .getByLabel("Mailbox type")
    .getByText("Create", { exact: true })
    .click();
  await page.getByLabel("Mailbox name").fill("Tester");
  await submit("Create mailbox");
  assert.deepEqual(changes.splice(0), [
    {
      action: "create",
      email: "Tester@glass.test",
      protocol: "imap",
      password: pass,
    },
    { action: "switch", email: "tester@glass.test", protocol: "imap" },
  ]);
  assert.deepEqual(
    await page.evaluate(() =>
      JSON.parse(sessionStorage.getItem("glass-open-folder")),
    ),
    ["tester@glass.test", "imap", "INBOX"],
  );
  account.domains = [];
  account.servers = [];
  await page.reload();
  await page.getByLabel("Mailbox address").waitFor();
  assert.equal(await page.getByLabel("Mailbox type").count(), 0);
  console.log(
    "Account setup, allowed domains, external providers and opening a mailbox passed",
  );
} finally {
  await browser.close();
}
