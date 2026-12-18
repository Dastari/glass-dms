# Glass DMS

Glass DMS is the Rust mail server. **Glass Mail** is its web client.

[Linux installer](docs/installation.md) · [External mail checks](docs/connectivity.md) · [Mail clients and app passwords](docs/mail-clients.md) · [Production readiness](docs/production-readiness.md) · [Administration and DNS](docs/administration.md) · [Migration and cutover](docs/migration.md) · [Updates and rollback](docs/releases.md) · [Storage and recovery](STORAGE.md)

Glass DMS runs IMAP and POP3 clients and a mail server in the same Rust process. The native Docker profile serves the Glass UX web app, accepts SMTP mail, signs submissions and stores mail for IMAP and POP3 clients. TanStack Router and Query manage the React client. The password and browser session implementation uses agql-auth. The server is under development. Keep it in a private test environment pending interoperability, security and delivery testing.

## Run the native sandbox

Use Linux, Docker Compose v2, OpenSSL and Python 3.10 or newer. Run these commands from the project root.

```sh
python3 scripts/local.py
python3 scripts/check_local.py
python3 scripts/check_protocols.py
python3 scripts/check_restart.py
python3 scripts/check_admin.py
```

Open [Glass Mail](http://localhost:8890) and sign in as `admin@glass.test` with the generated secret in `.local-mail/admin.json`. The sandbox binds to loopback and disables external delivery. It uses the `glass-native` Compose project with its own mail and credentials volumes. Check for port conflicts before starting. Use a different project name and free ports when staging beside a live system.

The local checks send test mail and manipulate temporary folders. The administrator test uses a separate disposable container. It imports mail, retrieves mail over both IMAPS and POP3S, checks repeat sync, switches linked mailboxes and verifies that ordinary users cannot administer the server.

## Use a mail app

Open **Account menu → Mailbox settings → Connection details**. On a deployment with a reachable hostname and trusted TLS certificate, choose IMAP, use the full hosted email address and its password for both servers, and enable SMTP authentication. A phone cannot reach the loopback sandbox. The values in the last column are the standard ports to publish on a network deployment.

| Service | Sandbox | Standard port |
| --- | ---: | ---: |
| IMAP over TLS | 10993 | 993 |
| IMAP with mandatory STARTTLS | 10143 | 143 |
| POP3 over TLS | 10995 | 995 |
| POP3 with mandatory STLS | 10110 | 110 |
| SMTP submission over TLS | 10465 | 465 |
| SMTP submission with mandatory STARTTLS | 10587 | 587 |
| Incoming SMTP with optional STARTTLS | 10025 | 25 |
| Autoconfig and Autodiscover over HTTPS | 10443 | 443 |

IMAP supports folder management, subscriptions, search, flags, MIME section downloads, APPEND, UIDPLUS, MOVE, UNSELECT and IDLE. POP3 supports SASL PLAIN over TLS, UIDL, TOP, RETR, DELE and RSET. A clean POP3 QUIT commits pending deletions. Session and message limits include 96 concurrent listener connections and a 25 MiB message limit. There is no claim of complete RFC conformance or physical iPhone testing. This is a single-node server. Internationalized headers, complex nested MIME sections and simultaneous mailbox changes need more coverage.

## Retrieve external mail

Sign in with your Glass Mail email address and password. A hosted primary mailbox opens automatically. A sign-in without a primary mailbox opens a chooser with your linked mailboxes and setup options. The gear at the top of the folder drawer opens **User settings**. Administrators can open **Server administration** from the account avatar menu. To add another mailbox, right-click empty space in the folder list or select **User settings → Linked mailboxes → Add mailbox**.

Open a mailbox row or choose **Configure** to edit its sender details and view connection information without switching inboxes. Each row identifies both the email address and the protocol. Hosted mailboxes also offer mail retrieval and import/export. Use **Reconnect** to update a linked mailbox’s credentials. The row menu lets you switch to the mailbox or unlink it. Unlinking keeps mail on the provider’s server. The primary mailbox cannot be unlinked.

- **Gmail or Microsoft 365** opens the configured provider’s consent screen. Choose IMAP or POP3 and enter the mailbox address first. A successful connection opens the mailbox and enables SMTP submission when the provider permits it. Your Glass Mail sign-in remains separate.
- **Existing** connects an address on this server using the mailbox password.
- **External** (or **External with password**) connects a provider by IMAP or POP3. You can use your sign-in email here. Select an approved incoming server, then enter your provider password or app password. The username defaults to your email. Choose **Receive only** or select an approved SMTP server that accepts the same credentials. Connections use implicit TLS with default ports 993 for IMAP, 995 for POP3 and 465 for SMTP. This option appears when an administrator approves servers.
- **Create** sets up a hosted mailbox. Pick an assigned domain, choose a mailbox name and set a password of at least 12 characters. The domain list only includes active domains granted to your sign-in.

### Configure Gmail and Microsoft 365

In **Administration → Mailbox OAuth**, copy the redirect URI for the browser origin where users access Glass Mail. Register it exactly, including `/api/oauth-callback` and any port. Use HTTPS in deployments. The loopback sandbox uses `http://localhost:8890/api/oauth-callback`. Users must open Glass Mail at the same origin.

- **Google**. Register a [web application OAuth client](https://developers.google.com/identity/protocols/oauth2/web-server), configure the consent screen and add test users during testing. [Gmail’s IMAP, POP and SMTP protocols](https://developers.google.com/workspace/gmail/imap/xoauth2-protocol) require the full `https://mail.google.com/` scope. Public applications may need Google verification.
- **Microsoft**. [Register a Microsoft Entra application](https://learn.microsoft.com/en-us/entra/identity-platform/quickstart-register-app) with a web redirect and a multitenant audience compatible with the common endpoint. Create a client secret and copy its value. Use [delegated Exchange permissions](https://learn.microsoft.com/en-us/exchange/client-developer/legacy-protocols/how-to-authenticate-an-imap-pop-smtp-application-by-using-oauth). Glass Mail requests `offline_access`, `SMTP.Send` and either `IMAP.AccessAsUser.All` or `POP.AccessAsUser.All`. Tenant policy must permit the selected protocols and SMTP AUTH for sending.

Save the corresponding client ID and secret in **Mailbox OAuth**. The form stores encrypted credentials and exposes only their configured status after saving. Users can authorize or reconnect a mailbox under **User settings → Linked mailboxes**. Glass Mail uses fixed provider endpoints for OAuth. Scheduled retrieval and the import tool still require password credentials. To revoke consent, remove Glass Mail in the provider’s connected apps settings as well as unlinking the mailbox here.

### Scheduled retrieval into a hosted mailbox

To collect mail in a hosted folder instead of switching to the provider’s mailbox, use scheduled retrieval. Add trusted source hosts in **Server administration → Server settings**. IMAP defaults to port 993 and POP3 to port 995. Both use implicit TLS and require a trusted certificate for the source hostname. A host with a custom port can be listed as `host:port` for scheduled retrieval. Open **Account menu → Mailbox settings → Mail retrieval**. Choose IMAP or POP3, select the source host, supply credentials and choose a local destination. IMAP also requires a source folder. Add another mapping for each additional folder. Use INBOX as the destination to receive mail in the normal inbox on all devices.

The background IMAP client opens the source folder read-only and retrieves full messages with BODY.PEEK. It copies initial flags and dates and keeps local messages after the source goes offline. IMAP tracks UIDVALIDITY and UID. POP3 retrieval requires UIDL and copies the source inbox without deleting the originals. Both clients check every five minutes, work in batches of 100 and retry failures after ten minutes. Upstream flag changes and deletions do not propagate. A UIDVALIDITY change or removing and re-adding a mapping can cause duplicate copies. Re-entering credentials for an existing mapping preserves its history. Source credentials are encrypted with a separate 32-byte key. Protect that key independently of the mail database.

### Importing a mailbox once

In a hosted mailbox, open **Mailbox settings → Mail retrieval → One-time import**. Use an approved server as described above. For IMAP, use **Find folders** to select multiple folders or choose one custom destination. Selecting multiple folders maps recognised special roles to the hosted equivalents. Avoid selecting an aggregate folder such as Gmail All Mail alongside individual labels unless you want copies in each. For POP3, choose a single destination for the source inbox. No source mail is removed.

Each source folder has a persistent job. Progress is recorded in the same transaction as each message. **Pause** stops new writes, **Resume** continues from the saved identifiers and **Retry** retries a failure immediately. Unattended failures retry after ten minutes. Re-enter the same server, username, source folder and destination to replace a password. Completed jobs erase their saved credentials. If the IMAP server changes UIDVALIDITY the job stops for review. Removing a job also removes its checkpoints, so starting over can duplicate mail.

### Special folders

In **Mailbox settings → Special folders** for a linked IMAP account, choose the folders used for Sent, Drafts, Archive, Junk and Trash. Automatic uses the server's advertised roles and recognises common Gmail paths. Select a different folder for each role and choose **Save folders**. Reset with **Use automatic folders** and save again. This leaves existing messages where they are. Providers that file sent copies themselves still control those copies.

### Calendar and contacts

Open **Contacts → My Card → Edit** in the local directory to set the current mailbox’s display name, contact details and cropped photo. Changes to the name also appear in Sender details. My Card is private to that sender profile and stays out of bulk exports and CardDAV. Choose Share on the card to review its contact details in a draft.

Photo sharing is off by default. Turn on **Send my photo** to include a compact 48 × 48 PNG in the [Face header](https://quimby.gnus.org/circus/face/) of messages composed in Glass Mail, including messages from aliases. Recipient apps decide whether to display it. Photo sharing does not change the sender logos you see on incoming mail.

Use the calendar and address book buttons above the mailbox list. Entries belong to your sign-in account and are available from its linked mailboxes. Contacts appear in recipient suggestions. You can also start a message from a contact or share one entry as an attachment. Sharing opens a draft for review.

Switch between Day, Week, Month and Agenda. Choose an empty slot to create an event or open an existing event to edit its details and color. Events use local wall-clock time and can be all-day or timed. Choose **Repeat** and set the interval in **Every**. For a fortnightly meeting, choose **Weekly**, set **Every** to 2 and select Wednesday. For the second Wednesday of each month, choose **Monthly → Second → Wednesday**. Monthly rules also include the last weekday of a given kind and the last calendar day. A month without the selected date is skipped. The optional end date includes that day.

Open the occurrence you want in the calendar. After editing, choose **Only this event** to leave the rest unchanged or **This and future events** to start a new schedule on that occurrence. Delete offers the same choices. To change the whole series, start with its first occurrence. An individually changed event becomes a separate entry and stays independent of later changes to the series. Search covers all dates.

Connect a device to the hosted calendar and address book using your sign-in address and password, or issue a scoped password in **User settings → App passwords**. For an external mailbox, open **Mailbox settings → Calendars and contacts** and use **Find server** to look up the provider’s DAV service.

Check calendars by mailbox in the drawer to see them together. Select **+** beside your own address to create a coloured category. On phones, open **… → Calendars**. Choose the destination when creating an event. Contacts has an address book selector. See [device setup and discovery](docs/mail-clients.md#calendar-and-contacts).

In Contacts, use **Add email**, **Add phone** or **Add address** for each additional value. Choose a label such as Home, Work or Mobile. The first email and number supply the quick actions. Select any other email or phone number on the card to use it directly. Saved Glass Mail contact emails appear in recipient suggestions.

Enter a **Group** on a contact to create a list. Select a list to filter the directory. Open a card to email, call, message, share or edit the contact. Calling and messaging require compatible apps on your device.

Choose **Import ICS** in the desktop Calendar header or use **…** for phone and vCard imports for files up to 4 MB and 2,000 entries. Matching identifiers update existing entries. Export writes the supported fields. Keep original files if they contain additional contact details, custom time zones, alarms or attendees. Imports support the repeat options above and excluded dates. Calendars using other patterns or embedded occurrence overrides may be skipped. For device sync or a remote provider, see [CalDAV and CardDAV setup](docs/mail-clients.md#calendar-and-contacts).

### Switching mailboxes

Expand a mailbox in the sidebar to open one of its folders. The account menu also switches mailboxes. Switching affects all tabs in this browser. Each mailbox has its own folders, cache, attachments and drafts. Your Glass Mail password protects linked credentials. **From** lets you send from a connected mailbox while reading another one. IMAP saves a sent copy in the sender’s mailbox.

## Deploy a private test server

For a fresh Linux installation, use the [guided shell installer](docs/installation.md). The following manual steps are for operators bringing their own certificate and credentials.

Copy `.env.example` to a private `.env`. Set `MAIL_HOST`, `GLASS_BOOTSTRAP_EMAIL` and `GLASS_KEYS` for deployment. Place a PEM certificate chain in `cert.pem`, its unencrypted PKCS#8 key in `key.pem`, a strong initial password in `password`, and 32 random binary bytes in `sync.key` in the private keys directory outside the build context. Keep each file private. The bootstrap password is read only when creating the first account.

```sh
docker compose -p glass-dms -f compose.yaml -f compose.native.yaml build webmail
docker compose -p glass-dms -f compose.yaml -f compose.native.yaml run --rm --no-deps provision
docker compose -p glass-dms -f compose.yaml -f compose.native.yaml up -d --force-recreate webmail
```

Use a separate project name for each installation. For static certificates, reprovision and recreate the service after renewal. For [automatic renewal and hot reload](docs/certificates.md), use GoDaddy or Cloudflare DNS verification. Set the bind address and port variables in `compose.native.yaml` for the intended network. Use a trusted TLS certificate covering the mail hostname and discovery names. Route the discovery hostnames to port 10443 and reverse proxy the browser app on port 8890 through HTTPS. Discovery serves `/mail/config-v1.1.xml`, `/.well-known/autoconfig/mail/config-v1.1.xml` and `/autodiscover/autodiscover.xml`. For webmail against an existing provider, use the same build, provision and start sequence with only `compose.yaml` and a different project name. Set `MAIL_HOST` to that provider and leave `GLASS_ADMINS` empty. Only `sync.key` is needed in `GLASS_KEYS` for that profile.

## Three settings scopes

Open the account menu in the mail header.

| Section | Scope | Controls |
| --- | --- | --- |
| Server administration | All hosted accounts, administrators only | Hosted mailboxes, admin grants, domains, aliases, quotas, DNS, DKIM, delivery, queue, migration, provider credentials and approved hosts |
| User settings | Primary sign-in, across linked mailboxes | Appearance, linked accounts, password changes, import and export shortcut |
| Mailbox settings | Currently selected mailbox | Display name, Reply-To, signature, connection details, scheduled retrieval, EML and mbox import and mbox export |

A primary mailbox appears in both lists because its address also serves as a login. **Users and access** controls sign-in and domain permissions. **Hosted mailboxes** groups stored mail by address domain. Expand a domain to manage delivery, aliases and storage.

To create a login for an existing email address, open **Server administration → Users and access → New sign-in**. Set a separate Glass Mail password and choose the hosted domains the user may create mailboxes under. Removing a domain grant stops sending and receiving for associated hosted mailboxes while preserving access to earlier messages. For a user who needs a hosted primary mailbox at sign-in, use **Hosted mailboxes → New mailbox** instead.

Right-click a sign-in or mailbox row or open its ellipsis menu to **Disable**, **Enable** or **Delete** it. Disable retains stored mail. Delete permanently removes local data and requires typing the complete address. External provider data stays at the provider. Remove owned mailboxes before deleting their owner. You cannot disable or delete your own account or an administrator. Revoke another administrator’s role before managing that account.

Switching the active mailbox preserves the primary user’s appearance. External mailboxes have sender details in mailbox settings. Connection details, scheduled retrieval and transfer tools apply to hosted mailboxes. Both the primary account and active mailbox must have an administrator grant for administration to appear. The last enabled administrator is protected. A self-service password change signs out active sessions and re-encrypts accessible linked credentials. An administrator reset may require reconnecting linked accounts.

**Import and export** operates on one hosted folder at a time. An import accepts up to 100 EML or mbox files, 1,000 messages and 25 MiB including upload overhead. Folder exports stream mboxrd data and preserve message content. IMAP flags and local POP cache folders are separate. Exported files contain readable mail.

## Administration and delivery

Open **Account menu → Server administration** or visit `/admin`. The setup wizard guides administrators through their first domain. On first use the server seeds administrator roles from `GLASS_ADMINS`, falling back to the bootstrap account. Subsequent authorization uses stored grants. Manage accepted domains, create mailboxes, set quotas, configure aliases, reset passwords, import messages, inspect DNS records and retry queued deliveries. The native profile generates a separate 2048-bit RSA DKIM key per domain. Publish the records shown in **DNS & DKIM**, check public DNS independently and configure address and reverse DNS records. The sample DMARC policy starts in monitoring mode. Incoming SMTP evaluates SPF, DKIM and DMARC. A DMARC failure with a reject policy is refused and quarantine routes to Junk.

In **Delivery → Configure relay**, save the SMTP2GO API key, username and password. Open the sender domain row. Verify its DKIM and return path before choosing SMTP2GO under **First choice**. Fallback is optional and off by default. Other domains keep their existing route. Direct MX is the initial route. Enable **External delivery** only when the server is ready. The local sandbox keeps delivery local. Saved changes apply to later attempts without restarting the server. Secret inputs report whether a value exists and accept replacements. Clearing a value overrides a deployment default. Restoring deployment settings removes the override.

Direct delivery checks recipient [MTA-STS policies](https://www.rfc-editor.org/rfc/rfc8461.html) and retains unexpired cached policies when refresh fails. Enforce mode requires an authorized MX and authenticated STARTTLS. Testing mode does not enforce delivery restrictions. TLS reporting is pending. SMTPUTF8 and 8BITMIME are negotiated when required. An ambiguous remote acknowledgement may still cause duplicate delivery on retry.

The queue holds permanent failures immediately, including nonexistent domains and null MX records. Temporary failures get up to twelve attempts over about four and a half days. A held message generates a delivery report in the local sender’s inbox if space permits. Right-click a held message to retry it, or choose **Retry all held**. Scheduled retries keep their existing times. If the remote server accepted mail but the connection failed before confirmation, retrying can deliver a duplicate. Public delivery, SMTP2GO credentials, remote bounce processing, IPv6 MX delivery, public MTA-STS interoperability, spam filtering, production abuse controls and real-device compatibility still need work or validation. Do not rely on this build as a public MX.

SQLCipher protects the hosted mail database, queue, search index, session registry and separate account caches. Sensitive fields also retain their existing encryption. **Keep the original 32-byte `sync.key` backed up separately.** Losing it prevents recovery. See [storage migration, verification and recovery](STORAGE.md) before upgrading an existing installation. The first startup converts plaintext databases before accepting connections.

Browser sessions last 30 days and survive container restarts. Glass Mail renews the session for another 30 days on the next active session check after an hour. Opening the app or returning to it counts as activity. Hidden tabs, unattended polling after five minutes of inactivity and background push checks do not renew the session. Existing 24-hour sessions upgrade on the next active check before expiry. Logout, password changes and disabled domains revoke access. Mailbox credentials in the session store require the browser cookie to decrypt. Use HTTPS and secure cookies outside the private sandbox.

## Appearance and mailbox actions

Right-click a message or an address in the message header to block or unblock a sender. Choose **Block sender** for the current mailbox or **Block across all my mailboxes** for every mailbox under your sign-in. Manage both lists under **Blocked senders** in mailbox settings. Each list matches the exact From address, ignoring case. If both lists contain an address, remove it from both to unblock it. A red ban icon marks blocked senders. Their messages fade and blur in the list and open normally in the reader.

Under **Behaviour**, choose whether to move new blocked mail to Junk or silently delete it. Both actions are off by default. Existing stored messages stay in place. Hosted delivery applies the rule on arrival. Linked IMAP checks up to 50 new messages per Inbox sync and changes the provider mailbox itself. Permanent deletion requires UIDPLUS. POP3 applies rules at first retrieval and leaves the provider copy alone. **Move spam to Junk** applies when you process Inbox messages and the spam score reaches 70%. Enabling it does not send mail for analysis automatically.

### Activity and storage

**Administration → Activity** shows a searchable 30-day event history, totals by event for the last 24 hours, queue depth and storage by hosted mailbox. Use it to check login attempts, message changes, delivery, outgoing retries, administration and rule processing. Successful loopback IMAP and POP3 connections are omitted. The event log groups repeated protocol sign-ins by mailbox and protocol in five-minute windows. Select **Show individual events** to inspect retained rows. The 24-hour totals count individual records. Events begin when the feature is installed. They contain operational metadata such as addresses, event types and sizes. Keep access restricted to administrators. This history is for troubleshooting and does not capture every request or protocol command.

**Settings → Linked mailboxes → Configure → Storage** shows message counts, unread counts and message sizes. Hosted totals count the raw messages against the mailbox quota. Linked IMAP and POP totals cover locally cached data only. Database overhead and free space are excluded.

### Install Glass Mail and reloads

Open Glass Mail over HTTPS or localhost in an installable browser and choose Install or Add to Home Screen. A service worker caches the public application shell and versioned assets. It checks for a release on launch, periodically while visible and when returning to the app. The **Reload** toast activates a waiting version. Close dialogs and finish pending sends first. The app dismisses an open composer through the normal draft save path.

On a warm start, Glass Mail authenticates first, then displays saved folder counts and up to eight recent first pages of 50 newest messages while fetching live data. These AES-GCM encrypted IndexedDB snapshots have a combined 2 MiB budget and a 24-hour freshness limit. The session and active mailbox determine the key. A reload without connectivity shows a reconnect screen. Signing out clears the snapshot. Full message bodies, attachments, composer drafts, searches and credentials are excluded. The browser can evict cached data at any time. The server remains the authoritative store.

### Mail flow and mailbox navigation

Right-click a message and choose **Mail flow** to inspect the sender’s Date and the Received lines in transit order. Select a server to jump to its activity, expand its headers or choose **Copy headers**. Each time is shown in your local zone. The last recorded hop may precede actual delivery. Header position alone cannot establish which server added or authenticated a field. The diagram shows up to 100 hops. For headers larger than 512 KiB use **View source**.

Use the chevron beside a mailbox to show or hide folders. Right-click its address or use **…** for mailbox settings, rules and processing.

### Incoming rules

Open **Settings → Linked mailboxes**, configure a mailbox and choose **Rules**. Enabled rules run from top to bottom on new Inbox deliveries. Blocked-sender routing runs first. Choose **all** or **any** conditions on sender, To, Cc, Reply-To, subject, message text, attachment filename or message size. Enter sizes such as `10 MB` or `1.5 MiB`. Bare numbers are bytes. Leave conditions empty for all senders. Text comparisons ignore case.

Right-click a message, selection or physical folder and choose **Run rules** to apply the enabled rules to existing mail. Review the count and confirm. **Stop** prevents subsequent messages from being processed. The current action may finish. Keep this tab open. Each run uses the original folder and message identifiers and stops on a rule revision change. Running rules again can repeat copies or GlassAI calls. Permanent deletion cannot be reversed. **Process** remains a separate classification action.

Select a step in the decision tree to edit it. The summary at the bottom describes conditions, branches and actions as you edit.

Use **Safe senders** in mailbox settings to list individual addresses or exact domains for this mailbox or all mailboxes under your sign-in. Subdomains need their own entries. VIP and safe senders skip automatic GlassAI questions. Ordinary rules, blocked-sender handling and manual **Process** still apply. The From address alone does not prove identity.

For a yes/no test on a single field, choose **Add condition → Reply-To → GlassAI evaluation**, enter “Is this a sales address?” and set **Yes above**. The default requires more than 80% confidence. An empty field never matches. Text fields support this comparison, while message size uses numeric comparisons. Local comparisons run first. If they already determine the result, the rule skips the AI comparison. Each AI comparison sends its question and only the selected field, up to 12,000 characters for the body or 1,000 for other fields. Attachment names exclude file contents.

Choose **Then → Add action → Ask GlassAI** to choose actions by answer. An administrator must configure the provider first. Only matching mail goes to GlassAI. The request includes the question, answer choices, sender, Reply-To, subject and up to 12,000 body characters. It excludes attachment contents. Choose Yes and No for a binary question or supply named choices. The winning answer must exceed its threshold. Exactly 80% does not pass an 80% threshold. Empty actions continue to the next rule.

- For games mail, ask “Is this related to computer games?” with no conditions. On Yes above 80%, move to the existing Games folder. Leave No empty.
- For a subject containing “Steam Sale”, ask which game the message concerns. Give GlassAI four choices. Move Grand Theft Auto to Trash, flag Star Citizen, leave Skyrim unchanged and move Other to Junk. Place this rule above a general games rule. Add **Stop processing rules** to outcomes that should bypass later rules.

Flag, unflag, mark read or unread and copy can be combined. A move, archive, Junk, Trash, permanent deletion or stop ends the chain. For **Move** or **Copy**, choose a mailbox and then a folder. Re-save rules that use a linked mailbox after reconnecting it. Removing access prevents new transfers. POP actions affect the local copy and leave the upstream message alone. Renaming a destination requires updating its rules. Permanent deletion skips Trash and has no undo. Prefer Trash when using probabilistic decisions.

Hosted SMTP and scheduled imports into Inbox enqueue work in the delivery transaction. Linked IMAP applies rules on Inbox sync to new UIDs, up to 50 messages per scan and 25 MiB per message. POP applies them on first retrieval to the local copy. Edits do not rerun rules against history. GlassAI failure leaves the original in place. Transfers between hosted mailboxes use one transaction. Across stores, a move writes the destination first. If a connection drops, a copy can remain in both places. Check both before retrying. Rule copies do not create new hosted jobs. To prevent routing loops, byte-identical deliveries into a linked IMAP Inbox can skip rules for 30 days after a rule transfer.

### Keyboard

Press **?** or open **Keyboard shortcuts** in the account menu for the full list. F6 cycles panes. Use arrows to navigate, Shift with arrows to select a range, Ctrl/Command+Space to toggle and Ctrl/Command+A to select the page. Delete moves messages to Trash. Shift+Delete asks before permanently deleting the selection. Press / to search and Ctrl/Command+Z to undo a reversible action.

### Aliases and forwarding

Open **Mailbox settings → Aliases and forwarding** on a hosted mailbox you own. An alias shares the mailbox’s inbox and Sent folder. Choose it from **From** when composing. For SMTP submission, authenticate with the mailbox credentials and set both the envelope sender and From header to the same active alias. An alias has no separate login. Enter a name and choose a domain, or paste a full authorised address. Choose **All authorised domains** to add the same name on every currently enabled domain assigned to you. Review the addresses before adding them. If any address is unavailable, none are added. Future domain grants do not automatically create aliases. Removing a domain grant stops sending and delivery through aliases on that domain.

Forwarding redirects new messages and mail to your aliases to one other active hosted mailbox you own. Only the destination receives a copy. Existing messages stay where they are. Choose **This mailbox (forwarding off)** and save to restore local delivery. Loops, chains and external destinations are blocked. Administrators can set a local redirect between different owners in **Hosted mailboxes**. If a destination is disabled, incoming delivery is rejected until the redirect is changed or the destination reactivated.

To resolve an explicit address or alias without sending mail, run `/app/glass-dms --check-recipient user@example.com` inside the webmail container. This checks the local routing database only. Upstream providers may have separate forwarding settings.

### Browser notifications and mobile refresh

In **Settings → Account**, turn on **Browser notifications** and allow notifications on this device. Alerts can display the sender and subject on your lock screen. With only this switch enabled, the open app checks the latest 50 messages in the active Inbox about every 30 seconds.

The tab icon and installed app badge show unread Inbox messages across enabled mailboxes. The tab caps the displayed number at 99+. Linked accounts use the last synced count. On iPhone, add Glass Mail to the Home Screen and allow notifications and badges. When closed, the app refreshes the count on a push notification. Reading messages elsewhere or filtering an alert can leave the icon unchanged until the next push or app refresh.

Turn on **Background notifications** for alerts from **all connected mailboxes**, even with the tab or installed app closed. On iPhone or iPad, [add Glass Mail to the Home Screen](https://webkit.org/blog/13878/web-push-for-web-apps-on-ios-and-ipados/) and open it from there first. Use HTTPS or localhost. Click an alert to open the corresponding Inbox. Your browser and operating system control notification delivery and may delay or silence it.

- Hosted Inboxes are checked about every 10 seconds. Linked IMAP and POP accounts are checked about once a minute. Provider latency can extend this interval. Each account starts with a baseline so existing unread messages stay quiet.
- Alerts skip read mail and messages matching that mailbox’s Cleanup categories at check time, including spam and phishing score thresholds. Unclassified mail is eligible. Push does not request extra AI analysis. Normal incoming rules and retrieval still run.
- The preference is per browser and sign-in account. Signing out, revocation or expiry of the rolling 30-day session stops background checks for that session. Signing in again restores the preference if the browser still has a subscription. Previously queued alerts may arrive for up to five minutes.
- Glass DMS generates its own VAPID key and encrypts it in the SQLCipher registry. Back up the registry and sync key. No separate notification server or provider API key is required. Allow outbound HTTPS to the browser’s push service (Google, Mozilla, Microsoft or Apple). The push service receives an encrypted payload with notification details, excluding message bodies and attachments.
- Background checks require a separate encrypted grant for linked providers. This grant contains the linked credential or OAuth reference and is bound to the session and current mailbox link. It does not contain the Glass Mail sign-in password. Disable background notifications to remove the grant.

### Phone controls and gestures

On phones, the back arrow opens Mailboxes. Search, filtering and compose are at the bottom. Tap your avatar for settings, undo and sign-out. The installed app extends the background behind the status bar and uses device safe areas for the controls.

- In **Settings → Swipe actions**, choose up to two actions per direction or select None. Turn off Full swipe to always reveal buttons. These preferences follow the signed-in user across native mailboxes.
- By default, swipe a message right to reveal Read or Unread. Swipe left for Flag and Trash. Swipe most of the way across to toggle read status or move directly to Trash. In Trash, permanent deletion still asks for confirmation. Swipe actions are off in Drafts and during selection.
- Swipe right from the left edge to return to the message list or open Mailboxes. In the reader, the arrows step through messages. The reply button opens a sheet with Reply, Reply all, Forward and more actions.
- In the composer, tap **Aa** for formatting. Swipe down on the title bar to dismiss and save a draft. Use the up arrow to send.

On a touch device, scroll to the top of the message list and pull down until **Release to refresh** appears. Release to refresh the messages and folder counts. A shorter pull cancels.

### Cleanup and appearance

**Settings → Appearance → Dark mode for email** adapts HTML mail to the dark theme by default. Use the sun or moon beside Details to switch colours for a single message. The style is confined to the reading pane. It never changes the stored message or quoted content in a reply or forward.


**Cleanup** at the bottom of the folder drawer moves classified Inbox messages to Junk. Spam and Phishing are selected by default. Use the chevron to choose categories for this mailbox in this browser. Right-click a custom folder and choose **Cleanup** to apply the same rules there. Cleanup checks all pages, ignores search filters and leaves unclassified messages alone. It uses saved results without contacting an AI provider. Use **Process** first to classify new messages.

Open **Appearance** from the palette button on the sign-in page or in the mail header, or from the account menu. Native accounts sync appearance across sessions. Background images remain on the device, scoped to the primary account. Choose Flat or Glass, light, dark or device mode, palette, custom colours, background, material, density, motion, size, shape and fonts. The default uses the Apple system font when available and an optically sized, locally served Inter fallback. The isolated HTML message frame preserves sender formatting on a light canvas.

Compose and reply in the reading pane. Switch between Visual and HTML to edit the same draft. Existing Markdown drafts open as HTML. Replies and forwards preserve sanitized HTML quotes and tables. Use the editor image picker, paste or drop a PNG, JPEG, GIF or WebP into the editor to embed it. Glass Mail sends embedded images as related MIME parts. Removing an image excludes it from delivery. Remote images, scripts and reader theme styles are excluded. Forward includes regular attachments, while replies only carry referenced images. Send with Ctrl+Enter or Command+Enter. Recipients get plain-text and HTML alternatives. Bcc stays out of the transmitted headers.

To, Cc and Bcc accept recipient chips. Type a name or address to find previous recipients for the selected From mailbox. Enter, Tab, comma and semicolon commit an address. Bcc expands from the Cc row. Attach files with the paperclip or drop them outside the editing area. Select a draft thumbnail or filename to preview the file. Use the chip’s remove button or context menu to detach a file.

The paperclip on a message row opens the attachment gallery without marking the message read. From an open message or a draft, select a specific attachment to start there. Use the thumbnail strip to switch between images, PDFs, text, audio and video. Images support zoom, rotation and full screen. PDFs have page and zoom controls. Details shows the filename, type and available size. Unsupported formats can be downloaded.

The menu beside each received filename offers Preview, Download and Print. Printing supports text, images and PDFs up to 100 pages within a 48-megapixel rendering budget. Download larger files and other formats to print in a local application.

**Drafts** combines encrypted autosaves with mailbox drafts. Search checks both. Changes save locally after a short pause. Choose **Dismiss** or open another message, folder or mailbox to save pending edits and close the composer. If the local save fails, the composer stays open. If IMAP sync fails, reopen the local copy in Drafts. **Discard** asks for confirmation before deleting the draft. Saving to IMAP appends the replacement before removing the earlier UID. If the server cannot safely remove that UID, Glass Mail keeps the earlier copy and shows a warning. POP drafts remain in the encrypted account cache. Sidebar counts show unread mail, except Drafts which shows the draft count. Counts refresh on mail actions, window focus and every 30 seconds while active.

The browser tab follows the open folder, message, composer or dialog. Message subjects and account addresses can be visible in the tab.

Large folders load in batches of 50. Scrolling fetches nearby rows and releases distant rows. Drag the scrollbar or use Home and End to jump without loading every intervening page. Ctrl/⌘ + A selects up to 50 messages at a time. Drafts retains explicit pages to merge local autosaves. Ordinary IMAP date order uses sequence ranges after the first page. Initial reconciliation, search, smart folders and text sorting can still examine a whole folder.

Use **Sort messages** to order a folder by arrival (newest or oldest first), sender or subject. Sent and Drafts offer recipient in place of sender. Local draft edits stay grouped above synced drafts. Each folder remembers its own sort order until reload.

**Settings** at the bottom of the sidebar opens your personal settings. Administrators can open server administration with the gear at the top. Sign out from the account menu.

The composer heading and browser tab follow the subject as you type. Replies open above the quote with space for your response.

**Settings → Account → Undo Send** holds composed mail for 10 seconds by default. Choose Off, 5, 10, 20 or 30 seconds. Choose **Unsend** in the toast or press Ctrl/Command+Z outside an editor to cancel the latest pending message. The server saves the draft first. During the delay, open **Outbox** in the composing mailbox to see the recipient, subject and scheduled time. Use **Send now** to skip the remaining delay. The server holds an encrypted job linked to your session and continues when the tab closes. Signing out cancels waiting jobs and leaves their drafts. A restart resumes waiting jobs. If the server cannot confirm a submission, check Sent before trying again. Dismiss the warning in Outbox to clear it. After submission, the sending mailbox’s **Outbox** tracks messages still in the Glass DMS delivery queue, including submissions from other mail clients and aliases. Select a message to read it and check each remaining recipient. An administrator can review held deliveries under **Queue**. A message disappears after the last pending delivery clears. Linked providers control their own queue after accepting the message. Glass Mail does not expose their private retry state. Once submission begins, Unsend cannot recall the message. Reactions have their own confirmation setting.

**Settings → Account → Confirm before sending reactions** defaults to on across your mailboxes. Review the emoji, recipient and subject before choosing **Send reaction**. Turn it off for immediate sending.

Quick reactions send a real email to the single From address, excluding Reply-To, To and Cc. Choose a common emoji in the message menu or reader, or use the picker. This browser remembers the most frequently sent reactions for each account. Messages need a valid Message-ID. Glass Mail uses [RFC 9078](https://www.rfc-editor.org/rfc/rfc9078.html) and displays received reactions in their own message. Other clients may show a plain emoji reply.

Hover over a message to flag it in place of the timestamp. The paperclip above the ellipsis lists attachments without opening the message. Hover over an address in the reader and use the star to add or remove a VIP. **VIP** finds mail from those senders across folders in the active mailbox. The VIP badge counts unread messages. **Flagged** counts every flagged message across folders, including read mail. Searches leave these counts unchanged.

Press Ctrl+Z or Command+Z outside an editor, or choose **Undo** in the account menu, to step back through flag, read status, move and copy actions. Moves and copies need reliable destination identifiers. Transfers between hosted mailboxes support undo. Permanent deletions and external transfers without an undo receipt cannot be reversed. History has no fixed entry limit. It stays in memory for the active workspace and clears on reload or mailbox switch.

Use the ellipsis at the bottom right of a message or the context menu. Ctrl/Command-click toggles selection, Shift-click selects a range and Ctrl/Command+A selects the current page of up to 50 messages. Drag a selection to a visible destination folder or use the toolbar on touch screens.

Expand another mailbox and drag messages onto one of its folders to move them. To keep the originals, choose **Copy to**. Transfers between two hosted IMAP mailboxes commit in one transaction. Other transfers copy the selection before deleting originals. Moving from an IMAP source on this path requires UIDPLUS. If a transfer stops partway through, check the destination for copies before retrying. POP3 transfers operate on the local cache.

Right-click a folder, message or saved draft, long-press it on touch devices, or focus it and press Shift+F10. Message actions target the row you chose. Use **Copy to**, **Move to**, **Sender**, **View source** or **Download original** without first opening the message. The reader’s **More actions** menu offers the same management commands.

Folder menus show information, bulk read status, subfolder creation where supported, and IMAP subscriptions. All selectable folders remain visible regardless of subscription. Renaming a custom folder also renames its descendants. **Empty** on Junk moves its messages to Trash. **Empty bypass Trash** on Junk and **Empty** on Trash permanently delete the folder’s messages after confirmation. Emptying a custom folder also permanently deletes its messages after confirmation. Subfolders are unaffected. **Delete folder** moves a custom folder and its children under Trash by renaming them. A flat server uses a **[Deleted]** prefix. Ctrl/⌘ + Z restores the folder in the current workspace. After reloading, right-click it and choose **Restore folder**. Name conflicts require a rename first. Emptying Trash only removes messages directly in Trash. Use **Delete folder permanently** on a deleted folder to remove it and its contents after confirmation. Remove child folders first. Other mail clients and direct IMAP DELETE operations can still permanently delete folders. Glass Mail protects system folders and asks for confirmation before emptying or deleting a folder.

IMAP changes go through the Rust gateway. Moving uses UID MOVE when advertised, otherwise UID COPY and selective UID EXPUNGE. Emptying a folder and permanent message deletion require UIDPLUS. POP3 folder operations affect the local cache. The client exposes mailbox operations through typed controls and does not accept arbitrary protocol commands.

### Sender logos and BIMI

Under **Mailbox settings → Sender logos**, approve the exact domain and a locally verified PNG rendering of its logo (square, static, 16–128 pixels, up to 64 KiB). For mail from hello@example.org, enter example.org. Select an image and check the unsaved preview, then choose **Save logo** or **Replace logo**. Check the domain owner and artwork independently. Glass Mail decodes and re-encodes pixels, stores them locally, and never contacts a sender to display a logo. Removing a logo also removes it from historical messages in that mailbox. To manage a different mailbox, open **Settings → Linked mailboxes**, choose a hosted IMAP mailbox and select **Sender logos**. Existing server-wide approvals are copied to each hosted mailbox during upgrade. New mailboxes start with no approved logos.

For new hosted deliveries, Glass Mail records the authenticated author separately from message headers. External SMTP requires one author, an exact passing DKIM signing domain, aligned DKIM under DMARC, and an enforced quarantine or reject policy. Authenticated local submission requires a matching author and Glass Mail signing. Native moves and copies preserve this metadata. Earlier messages, imports, remote provider accounts and IMAP uploads use the normal avatar fallback. A logo identifies a mailbox-approved domain and cannot establish whether a message is safe.

For outbound branding, **Administration → Domains → select a domain → Sender logo** generates an optional default BIMI TXT record from a hosted HTTPS SVG Tiny PS URL and optional mark certificate URL. Check [the BIMI implementation guide](https://bimigroup.org/implementation-guide/) before publishing. Enforce DMARC across the organization and subdomains, including all mail. The helper does not publish DNS, verify artwork or validate certificates. Automatic BIMI discovery and certificate validation from the [receiving draft](https://datatracker.ietf.org/doc/html/draft-brand-indicators-for-message-identification-15#section-7) remain outside local pinning.

## Import existing messages

Install the pinned IMAP client with `python3 -m pip install -r scripts/requirements.txt` in a virtual environment. Create the destination account first. Without `--target-host` imports go to the local sandbox. Passwords are prompted or read from `SOURCE_PASSWORD` and `TARGET_PASSWORD`.

```sh
python3 scripts/import_mail.py user@example.org --target-host mail.example.org --source-host old.example.org --source-user user@example.org
python3 scripts/import_mail.py user@example.org --target-host mail.example.org --path /backup/Maildir --prefix Imported
```

The importer reads IMAPS, Maildir++, mbox and individual EML files. It copies messages into matching folders, preserves supported flags and dates, and skips messages marked deleted. Each copy gets an X-Glass-Import-ID header. A repeat run counts matching fingerprints per destination folder, including repeated identical source messages. Run one importer per destination at a time. The source is read-only. Existing unmarked messages cannot be matched by the importer. Account passwords, rules, calendars, contacts and aliases need separate migration.

## Cache and analysis

IMAP headers are cached per account, mailbox, UIDVALIDITY and UID. Opening a message downloads its body and attachments. During a connection interruption an active session can read downloaded messages through the gateway. POP3 keeps a local mailbox keyed by UIDL and leaves messages on the server. POP moves, read status, flags and deletion are local. Back up the cache volume for POP mail and drafts, plus the hosted mail database and keys. Protect volume storage and backups as private mail.

Hosted IMAP search uses an encrypted FTS5 trigram index with a final MIME-aware match. The full matcher covers pending messages, messages over 256 KiB and short queries. Upstream IMAP searches still go to the provider. Offline and POP cache searches cover stored summaries.

Save the Jev API key in **Server administration → Message analysis** to enable manual checks. Choose **Process** in the reader toolbar or right-click a message, selection, folder or mailbox. Processing starts immediately with GlassAI. If the provider is unavailable, processing stops without sending data to another provider. Folder and mailbox runs skip messages already checked with that provider and exclude unsynced drafts. Choose **Stop** in the progress notification to stop after the current message. Run Process again to continue a folder or mailbox.

The provider receives the sender, reply address, subject and first 12,000 body characters. Attachments are excluded. Processing preserves unread status. Results are cached per account and model. Category tags appear beside the sender. Urgency, spam and phishing scores of 70% or higher add separate tags. Urgent rows get a subtle highlight. Check **Details** for scores. Processing is manual and leaves messages in their folders.

## Development

The webmail container runs a Rust binary that serves the Vite build. Python is used only for the sandbox, administration, testing and the optional importer. Glass UX provides the login flow, resizable desktop panes, mobile mailbox sheet, lists, toolbar, message controls, composer, file uploads and feedback. The app isolates HTML mail in a sandboxed iframe.

The authenticated GraphQL endpoint at `/api/graphql` exposes folders, message pages and saved drafts. The Rust `graphql-orm` repositories read saved drafts and analysis results from SQLite under the current account. The generated `graphql-orm-client` operations in `src/api.ts` run through TanStack Query. Session handling, protocol operations, draft writes, uploads, downloads, analysis and SMTP submission use the Rust HTTP routes. The browser never receives operator or provider keys.

Run these checks from the project root with Node 24 and rustup. The Rust toolchain is pinned in `rust-toolchain.toml`. Native builds require OpenSSL development headers and pkg-config.

```sh
npm ci
npm run generate
npm run build
npx glass-ux check-layout src
cargo test --locked --manifest-path server/Cargo.toml
```

Regenerate and commit the schema and client after changing the GraphQL types or query documents. The Rust tests use synthetic mail and offline provider responses. The separate loopback checks require the local Docker sandbox.

For the optional Chromium regression test, run `npm ci --prefix tests`, then `(cd tests && npx playwright install chromium)` and `node tests/mail.mjs`. The test checks the sign-in colour and favicon, sends a message with an attachment to the sandbox administrator, downloads it twice, then switches to a mobile viewport and signs out.

Run `node tests/push.mjs` against the native sandbox to check touch gestures, registration and a simulated push event with the tab closed. This uses a test subscription.

Run `node tests/accounts.mjs` after building to test OAuth redirects and administrative account actions against intercepted browser fixtures. The test uses no live provider credentials.

Run `node tests/bulk.mjs` to exercise unread counts, multi-selection and drag and drop. Run `node tests/drafts.mjs` to check draft search, autosave during navigation, failed saves, replacement and folder protection. Run `node tests/setup.mjs` to check first sign-in and mailbox setup against a simulated account API.

With the native sandbox built, run `GLASS_TEST_BROWSER=1 python3 scripts/check_native_admin.py` to exercise sign-in grants, provider links, password rotation, delivery revocation and sidebar drag and drop against a disposable server. Install the Python dependencies from `scripts/requirements.txt` and the Chromium test dependencies first.

Docker and Cargo use the same bundled SQLite via libsqlite3-sys. Review [the dependency patches](server/vendor/README.md) and prerelease IMAP libraries during upgrades. Run `cargo audit --deny warnings --file server/Cargo.lock`, `npm audit` and `npm audit --prefix tests` to recheck the lockfiles. Audit results cover known dependency advisories. They do not certify the implementation or Docker base image.
