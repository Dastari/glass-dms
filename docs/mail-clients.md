# Connect a mail app

For a mailbox hosted by Glass DMS, open **User settings → App passwords → New password** in Glass Mail over HTTPS. Choose your mailbox, give the device a recognizable name and enable only the services it uses. Enter your current Glass Mail password. Copy the generated password directly to your mail client and close the dialog. It cannot be shown again.

Use the full mailbox address for the username, even if your Glass Mail sign-in address is different. Ask your administrator for the public client hostname and enabled ports. Check the certificate name before entering credentials.

| Purpose | Service | Security |
| --- | --- | --- |
| Synchronize mail, flags and folders | IMAP on 993 | SSL/TLS |
| Download Inbox mail | POP3 on 995 | SSL/TLS |
| Send from a mail app | SMTP on 465 or 587 | SSL/TLS on 465, required STARTTLS on 587 |

Usually choose IMAP and SMTP for a phone. Choose IMAP alone for a device that never sends. IMAP still permits deletion. POP clients can remove messages after downloading them, so check the client's retention settings first. Only use a service your administrator has enabled. See [RFC 8314](https://www.rfc-editor.org/rfc/rfc8314.html) for TLS recommendations. Linked external accounts remain subject to their provider's authentication settings.

## Lost device or password

Use the device row menu or right-click and choose **Revoke password**. Review the mailbox, services and last use before confirming. Last use records authentication, rounded by limiting updates to once per minute per active protocol. A revoked device loses access at the next server authorization check. Local copies remain on the device. Create a replacement if needed. You can have 20 active app passwords per sign-in account.

A device password is a reusable secret. Anyone who copies it can use the selected protocols. It cannot open the web app, administer the server or create other passwords. It does not provide two-factor authentication. Use one per device and keep it in the device's secure credential storage. Glass DMS stores a digest and shows the generated value only on creation. Changing or resetting the sign-in password revokes all associated device passwords. Resetting an individual hosted mailbox password revokes its devices too. The main password still works for existing mail clients.

After restoring an older backup, review and revoke restored devices before reconnecting the server. A backup can contain credentials revoked after the snapshot.

## Calendar and contacts

### Connect a device to Glass Mail

1. Open **User settings → App passwords → New password**. Choose an active hosted mailbox you own and name the device. Turn off IMAP if you only want calendar or contact access. Enable **CalDAV**, **CardDAV** or both. Existing device passwords keep their original permissions.
2. In the device's calendar or contacts app, add a CalDAV or CardDAV account. Enter the public **webmail** hostname, enable HTTPS and use the full selected mailbox address with the generated app password. Alternatively, use your primary Glass Mail sign-in address and regular password for access to both services. With an app password, use the address you selected when issuing it. Revoking that device leaves other devices connected.
3. If automatic discovery fails, enter `https://mail.example.org/dav/` with your actual webmail hostname. Clients that ask for the collection itself can use `/dav/calendars/default/` or `/dav/addressbooks/default/`.

Each sign-in account shares a single local calendar and address book across its mailboxes. A device with a DAV permission can read, change and delete entries in that entire local collection. External collections stay with their provider. Connect your device directly to the provider for those.

### Calendar and Contacts navigation

Mail opens by default at `/` and is also available at `/mail`. Open Calendar or Contacts from the sidebar, or bookmark `/calendar` and `/contacts`. Back and Forward switch between visited apps.

The gear opens **User settings** on the current app’s tab. The Calendar and Contacts tabs show hosted connection details and existing links. To add a provider, open the settings for its external mailbox.

Drag the divider to resize the drawer. Mail, Contacts and Calendar share its preferred width in this browser, subject to the space each view needs. Check calendars grouped by mailbox to include them in the grid, Upcoming and search. On a phone open **… → Calendars**. Filters carry over during navigation and reset on reload.

Use **+** beside your account to create a named category and pick a colour. Choose a calendar when adding an event. Existing hosted events can change category. Categories use iCalendar `CATEGORIES` in the shared hosted collection. The first category on an imported event controls its grouping. External calendars remain separate. Editing an existing event always uses its original collection.

The desktop sidebar lets you switch apps, open the current app’s settings, and browse contact lists or the next 30 days of events. Choose an event to edit that occurrence. The Upcoming list follows today even when you browse another month.

Search Contacts from the contact list. The **New contact** icon opens an editor beside the list on desktop. On phones the editor fills the screen. Use the checkmark to save or **×** to cancel.

On a phone, use the bottom bar to search, create an entry, or open **…** for settings and app shortcuts. Choose **Agenda** in Calendar to see events for the selected month. In Contacts, go back from a card to the directory, then open **Lists** to filter by group.

### Connect Glass Mail to a remote provider

1. An administrator adds the provider’s DAV hostname under **Server settings → Approved import and sync hosts**. For example, enter `dav.example.org:443` to allow just this TLS port. A bare hostname allows the default ports for the supported services. Check that the hostname is trusted before approving it.
2. Open **Mailbox settings → Calendars and contacts** for a linked external IMAP or POP account. Choose CalDAV or CardDAV. **Find server** looks up secure SRV and optional TXT path records for the email domain, falling back to the HTTPS well-known path. Review the proposed host or enter a provider URL manually. Enter the DAV username and provider app password. Glass Mail uses HTTP Basic authentication over TLS. The mail connection’s password and OAuth grants are separate. Providers requiring OAuth for DAV are currently unsupported.
3. Choose **Find collections**, select a calendar or address book and choose **Connect collection**. Repeat for other collections. If the provider redirects to a different host, approve that host and enter the final HTTPS collection URL directly. Discovery never forwards credentials to a different origin.
4. In Calendar check the connected collections and choose a destination in the event editor. In Contacts choose an address book from the list selector. Creating, editing and deleting affect only that provider collection. The open view refreshes every minute while idle. Use **… → Refresh** to check immediately. Changes require connectivity. Glass Mail keeps the connection credentials encrypted and reads the remote entries on demand. File imports and recipient suggestions use the local collection.
5. Use **Disconnect** to remove the saved link and credentials. Provider entries remain intact. To rotate a password, connect the same collection again with the replacement password.

When an entry changes elsewhere, cancel the edit, refresh and review the latest version before retrying. Glass Mail requires a strong ETag for remote edits and deletions. A provider that omits it may still allow browsing. Remote collection responses are limited to 16 MiB. Single writes and hosted device requests are limited to 1 MiB. Use the provider’s own tools for complex recurrence exceptions, meeting scheduling, tasks or unsupported fields. The web editor skips entries it cannot interpret and reports the count.

### Reverse proxy and diagnostics

For [RFC 6764](https://www.rfc-editor.org/rfc/rfc6764.html) discovery, publish `_caldavs._tcp` and `_carddavs._tcp` as SRV records with priority 0, weight 1 and port 443. Point both at the HTTPS hostname serving DAV. Glass DMS proposes these records in domain setup for GoDaddy and Cloudflare. If this hostname differs from `MAIL_HOST`, set `GLASS_DAV_HOST` on the native webmail container and recreate it before previewing DNS. Older installations may need to add this variable to their Compose environment. Review the preview before applying. No change to MX is necessary.

Publish the webmail service over HTTPS. Forward `/dav/`, `/.well-known/caldav` and `/.well-known/carddav` to the same Glass DMS service. Preserve the Authorization, Depth, If-Match and If-None-Match headers. Allow OPTIONS, PROPFIND, REPORT, GET, HEAD, PUT and DELETE. Keep these requests out of shared caches and disable request-body logging.

The discovery paths redirect to `/dav/`. Hosted collections implement query, multiget and incremental sync. The encrypted account store keeps the last 10,000 change records per collection, including deleted resource names. Clients must do an initial sync again if a token expires. For the protocol details see [DAV service discovery](https://www.rfc-editor.org/rfc/rfc6764.html), [CalDAV](https://www.rfc-editor.org/rfc/rfc4791.html), [CardDAV](https://www.rfc-editor.org/rfc/rfc6352.html) and [collection synchronization](https://www.rfc-editor.org/rfc/rfc6578.html).

Run `python3 scripts/check_dav.py` against the local native sandbox to exercise permission boundaries, discovery, conditional writes, sync tokens, deletion and revocation. The script uses only the loopback sandbox at port 8890 and its test account.


### Outbox and delivery status

Glass Mail presents Outbox as a virtual folder. It combines the composing mailbox’s pending Undo Send jobs with the authenticated mailbox’s server delivery queue. It does not create or rename IMAP folders. A copy in Sent confirms submission and can coexist with a pending external delivery. Glass DMS tracks retries per envelope recipient. A held delivery remains visible until the administrator resolves it. Queue entries created before the upgrade can appear as separate rows per recipient.

### Recurrence and contact sync

Hosted and connected calendars support daily, weekly, monthly and yearly intervals, weekly day sets, ordinal monthly weekdays and the last day of the month. A single edit excludes the old occurrence with `EXDATE` and creates an independent event. Future edits end the original schedule before the selected date and create a new series. Hosted updates use a single transaction. Remote providers require separate writes. Glass Mail creates the replacement first and checks the original ETag before changing the series. If the provider cannot confirm both changes, refresh and inspect both events before retrying.

Contacts support repeated `EMAIL`, `TEL` and `ADR` properties. Labels include home and work, plus mobile and fax for phone numbers. The editor preserves existing structured addresses that you leave unchanged. New or replaced postal addresses use the street field. Connected address books are accessed in place. Import a vCard into Glass Mail to include its addresses in local recipient suggestions.

## Automatic setup for hosted mailboxes

Open **Mailbox settings → Connection details → Download Apple Mail profile** in Safari, or open `https://autoconfig.example.org/email.mobileconfig` and enter your mailbox address. Review the profile in Settings on iPhone or iPad, or System Settings on Mac. The profile is unsigned. Download it only from your trusted HTTPS site and check the server names before installing it. It contains a single Mail account and no password, root certificate or device management enrolment. Use a device password with both IMAP and SMTP when prompted. [Apple's profile installation guide](https://support.apple.com/en-gb/102400) covers the download time limit and installation steps.

On iPhone, **New Account → IMAP** with editable Incoming and Outgoing Mail Server sections is [manual setup](https://support.apple.com/en-us/102619). The Apple profile is a separate installation flow. It supplies both server names, ports, SSL settings, authentication methods, and full mailbox usernames. The email address becomes the account description. It does not set a personal display name.

If using manual setup, use the exact mail certificate hostname for both servers, the full address in both username fields and the same password in both password fields. Choose IMAP on 993 and authenticated SMTP on 465 with SSL, or 587 with STARTTLS. Decline any offer to connect without SSL. A DNS alias pointing to the right machine still needs its own certificate coverage. Some clients use proprietary discovery or require manual setup even with correct DNS. The XML service offers Internet mail, without Exchange ActiveSync or Microsoft 365.

### Administrator checklist

For example, with mailbox domain `example.org` and `MAIL_HOST=dms.example.org`, publish these records only for reachable services. Keep the mail hostname on direct A/AAAA records, with a complete trusted TLS chain. Publish AAAA only if IPv6 works. To add only the service records, choose **Domains → DNS & DKIM → Set up my domain → Mail services only** and preview the [provider changes](administration.md#dns-setup-with-godaddy-and-cloudflare).

```dns
_imaps._tcp.example.org.       IN SRV 0 1 993 dms.example.org.
_submissions._tcp.example.org. IN SRV 0 1 465 dms.example.org.
_submission._tcp.example.org.  IN SRV 0 1 587 dms.example.org.
```

POP3 advertising is off by default. Set `GLASS_ADVERTISE_POP3=1` on the native webmail service only if 995 is reachable with trusted TLS. Then publish `_pop3s._tcp` on port 995. This setting affects setup suggestions and leaves the listener bindings unchanged. See [RFC 6186](https://www.rfc-editor.org/rfc/rfc6186.html) and [RFC 8314](https://www.rfc-editor.org/rfc/rfc8314.html).

Point `autoconfig.example.org` and `autodiscover.example.org` to the HTTPS reverse proxy. The suggested CNAME to the mail host works only when the same address serves HTTPS. Install valid certificates for **each web name** at that proxy. Keep the existing MX. Forward requests without login redirects, retaining the method, query, body and content type. Avoid logging query strings and bodies because clients may include addresses.

* Thunderbird clients use GET `https://autoconfig.example.org/mail/config-v1.1.xml`. Also proxy `/.well-known/autoconfig/mail/config-v1.1.xml` on the bare domain when possible.
* Outlook clients supporting POX use POST `https://autodiscover.example.org/autodiscover/autodiscover.xml`. Proxy this path on the bare domain too if available. An optional `_autodiscover._tcp` SRV record must target a canonical hostname that actually serves the POST endpoint with trusted HTTPS on 443.
* Apple profiles use `/email.mobileconfig`. POST a form field named `email` or visit the URL in Safari. The legacy GET query parameter `email` also works.

Glass DMS serves these paths on native TLS port 10443 and the webmail HTTP backend on 8080. Route only these paths if sharing the webmail backend. For dedicated discovery subdomains, merge the following Compose override into the native installation and forward HTTPS to the discovery-only backend. Use a private binding reachable only by your trusted TLS proxy. The example assumes the proxy runs on the same host. The root page on this listener offers the Apple setup form.

```yaml
services:
  webmail:
    environment:
      GLASS_DISCOVERY_PROXY: "1"
    ports:
      - "127.0.0.1:8000:8081"
```

Verify from an outside network using an enabled domain. The discovery check uses a fictitious mailbox and validates the XML and Apple property list. Neither command logs in or sends a message.

```sh
python3 scripts/check_public_mail.py --domain example.org --host dms.example.org
python3 scripts/check_discovery.py --domain example.org --host dms.example.org
```
