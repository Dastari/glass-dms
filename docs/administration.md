# Administer Glass DMS

The native deployment runs a single Rust process serving the Glass Mail web client, mail listeners and administration API. It does not require a second mail server. The optional provider-only profile runs webmail against an existing IMAP or POP service. It has no server administration.

## First start

1. Follow [Deploy a private test server](../README.md#deploy-a-private-test-server). Use a stable mail hostname and a unique Compose project name. The server creates the bootstrap account and its domain before the web wizard runs. Keep the original encryption key and an independent backup of it.
2. Sign into Glass Mail with the bootstrap email and password. Open **Account menu → Server administration** or go directly to `/admin`. Proxy both `/admin` and `/api/` to the web service. Leave the Docker web port on loopback behind HTTPS.
3. In **Setup**, select the hosted domain, review DNS, choose the delivery route and finish. Finishing records setup completion on the server. Return to Setup to review it later. Open **Domains → New domain** for each additional domain. Confirming **Add domain** immediately enables local acceptance and creates a DKIM key. Closing the wizard afterwards keeps it.
4. Add users and aliases, then test delivery on the isolated instance before changing public routing. A hosted domain is considered local even when its public MX still points elsewhere. Messages to missing local recipients may be rejected.
5. **Back to Mail** returns to the mailbox. User preferences and linked IMAP or POP accounts remain under personal Settings.

## Find a setting

Bookmark a section such as `/admin#domains`, `/admin#delivery` or `/admin#activity`. Right-click a table row or use its three-dot menu for actions on that item.

- **Domains** opens one dialog per domain. Choose DNS & DKIM, Delivery or Sender logo. The Delivery table opens the same dialog at its delivery settings.
- **Domain services** manages the single server certificate and shared DNS credentials. **Mailbox OAuth** manages provider registrations. **[Message analysis](ai-processing.md)** manages provider keys, regions, privacy filters and monthly request limits. Review usage and estimated Jev costs there.
- **Server settings** manages approved import and sync hosts and shows the server’s authentication checks. **Import** accepts files and approved remote sources. Start it from a mailbox row to preselect the destination.
- **Queue** can retry one held item or all held items. **Activity** groups repeated protocol successes before pagination. Expand a group for its time range, or use **Show individual events**. Right-click a daily total or mailbox storage row to see matching events in the 30-day log.

## Reset a password

Open **Hosted mailboxes** or **Users and access**. Right-click the account or open its three-dot menu and select **Reset password**. Check the address, enter your own administrator password, then type the new password twice. Use at least 12 characters. This also works for another administrator without revoking their role. The protected badge still prevents disabling or deleting an administrator.

The reset signs the target out of Glass Mail and preserves their messages, permissions and administrator role. Update saved credentials in their mail clients. Linked accounts may need to be reconnected because an administrator cannot rewrap credentials using the previous password. A Glass Mail reset leaves external provider passwords unchanged.

To change your own password, open **Settings → Password**. This verifies your current password and rewraps linked credentials. If you have forgotten it, another administrator can reset it for you. Changing the bootstrap password file after installation does not reset an existing account.

## Addresses and routing

| Need | Where to configure it | Result |
| --- | --- | --- |
| Independent user with a local inbox | Hosted mailboxes → New mailbox | A hosted address, credentials and storage |
| User whose sign-in email is hosted elsewhere | Users and access | A login with explicit domain grants. The user can link the existing external mailbox separately |
| Extra address for an existing inbox | Hosted mailboxes → Edit → Aliases, or Aliases on your own administrator row | Incoming mail goes to the target mailbox. No independent login or storage is created |
| Existing mailbox that must keep its login but send new mail to a different local mailbox | Edit → Local redirect | Future SMTP deliveries, including aliases, go to the target only. Existing mail remains accessible at the source |
| Remote collection | Personal Settings → linked mailboxes or scheduled retrieval | Connect using a separate provider credential or supported OAuth provider |

An alias must be unused and on an enabled domain granted to the recipient's owner. Active aliases are available in the mailbox’s From menu. Authenticate as the mailbox and use the alias for both SMTP MAIL FROM and the message From header. Forwarding does not transfer this permission. A redirect requires active source and destination mailboxes. Chains and loops are rejected. A disabled target blocks delivery. Choose **This mailbox** to cancel a redirect. Recheck redirects before deleting accounts. Administrator accounts have additional protections.

## DNS setup with GoDaddy and Cloudflare

**Domain services** detects the DNS host and manages encrypted GoDaddy and Cloudflare credentials for [automatic mail certificates](certificates.md).

**DNS & DKIM** shows the generated records for manual publication. Make sure the mail host has working address records and trusted TLS. DNS publication does not create a certificate, configure reverse DNS, set up a proxy or open ports.

Save the relevant token under **Domain services**. The browser only receives its configured status after saving. GoDaddy requires a personal access token allowed to [list and create records](https://developer.godaddy.com/en/docs/api-users/domains/manage/dns) for the zone. Cloudflare requires **Zone Read** and **DNS Edit** for the active zone. Use the exact zone name. For a subdomain managed solely in a parent zone, publish records manually.

1. In **Setup** or **Domains → DNS & DKIM**, find **Set up my domain**. Confirm the detected DNS provider. Changing this selection leaves the certificate renewal provider unchanged.
2. For an existing mail service, select **Mail services only** to add just the SRV records. Glass DMS suggests IMAP over TLS on 993 and SMTP submission on 465 and 587. It also includes secure CalDAV and CardDAV on 443. Confirm the HTTPS service at `GLASS_DAV_HOST` (defaults to `MAIL_HOST`) forwards both well-known discovery paths and `/dav/`. POP3 on 995 requires `GLASS_ADVERTISE_POP3=1`. Enable **Include Outlook Autodiscover SRV** only when the mail hostname itself serves the Autodiscover POST endpoint with valid HTTPS on 443. See [mail setup and DNS checks](mail-clients.md#administrator-checklist).
3. For a new domain, leave **Mail services only** off to include MX, SPF, DKIM, monitoring-only DMARC and the discovery CNAMEs. Verify the proxy and mailboxes first. Publishing MX can redirect incoming mail immediately.
4. Choose **Preview GoDaddy changes** or **Preview Cloudflare changes** and review each proposed record. Resolve conflicts before publishing. Glass DMS rechecks the preview and only creates missing records. The sandbox blocks writes. Avoid concurrent DNS changes. If a write fails, preview again to see which records were created.
5. After propagation, check public DNS answers and client connectivity. For SMTP2GO, **Delivery → Check status** offers a separate preview for sender verification CNAMEs only. Use **Verify DNS** after propagation.

## Outbound delivery

External delivery is a server-wide switch. Leave it off through migration. **Direct MX** is the initial route on a fresh deployment. Older installations retain their encrypted server-wide route as the default until a domain has its own override.

In **Delivery → Configure relay**, save the SMTP2GO API key **and** SMTP username and password. Open the sender domain row, check its status and register only if needed. A single verified email address may not establish domain verification. Glass DMS checks both domain DKIM and return-path verification. Set **First choice** to SMTP2GO for that domain. Routing follows the envelope sender on each queue attempt. Changing a route can affect retries. Fallback is off by default. Enabling it adds the other transport as second choice. Either position requires a verified domain for SMTP2GO. Publish the updated SPF record before sending. Only an unavailable connection before submission can trigger fallback. Authentication errors, enforced MTA-STS failures, null MX and ambiguous DATA acknowledgements do not trigger an immediate second submission. Older versions use the primary route alone.

Before enabling external delivery, review **every** domain. Other domains configured for direct delivery will also be able to send when the switch is enabled. Recheck DNS after changing a route. Check the Queue and Activity sections for failures. Avoid retrying messages blindly after an ambiguous SMTP disconnect.
