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
2. In the device's calendar or contacts app, add a CalDAV or CardDAV account. Enter the public **webmail** hostname, enable HTTPS and use the full selected mailbox address with the generated app password. The regular web password is rejected on DAV endpoints.
3. If automatic discovery fails, enter `https://mail.example.org/dav/` with your actual webmail hostname. Clients that ask for the collection itself can use `/dav/calendars/default/` or `/dav/addressbooks/default/`.

Each sign-in account shares a single local calendar and address book across its mailboxes. A device with a DAV permission can read, change and delete entries in that entire local collection. External collections stay with their provider. Connect your device directly to the provider for those.

### Connect Glass Mail to a remote provider

1. An administrator adds the provider’s DAV hostname under **Server settings → Approved import and sync hosts**. For example, enter `dav.example.org:443` to allow just this TLS port. A bare hostname allows the default ports for the supported services. Check that the hostname is trusted before approving it.
2. Open **Mailbox settings → Calendars and contacts** for the desired mailbox, including linked IMAP and POP accounts. Choose the service and enter the HTTPS server or exact collection URL, DAV username and provider app password. Glass Mail uses HTTP Basic authentication over TLS. The mail connection’s password and OAuth grants are separate. Providers requiring OAuth for DAV are currently unsupported.
3. Choose **Find collections**, select a calendar or address book and choose **Connect collection**. Repeat for other collections. If the provider redirects to a different host, approve that host and enter the final HTTPS collection URL directly. Discovery never forwards credentials to a different origin.
4. In Calendar or Contacts, choose the collection in the toolbar. Creating, editing and deleting affect only that provider collection. The open view refreshes every minute while idle. Use **… → Refresh** to check immediately. Changes require connectivity. Glass Mail keeps the connection credentials encrypted and reads the remote entries on demand. File imports and recipient suggestions use the local collection.
5. Use **Disconnect** to remove the saved link and credentials. Provider entries remain intact. To rotate a password, connect the same collection again with the replacement password.

When an entry changes elsewhere, cancel the edit, refresh and review the latest version before retrying. Glass Mail requires a strong ETag for remote edits and deletions. A provider that omits it may still allow browsing. Remote collection responses are limited to 16 MiB. Single writes and hosted device requests are limited to 1 MiB. Use the provider’s own tools for complex recurrence exceptions, meeting scheduling, tasks or unsupported fields. The web editor skips entries it cannot interpret and reports the count.

### Reverse proxy and diagnostics

Publish the webmail service over HTTPS. Forward `/dav/`, `/.well-known/caldav` and `/.well-known/carddav` to the same Glass DMS service. Preserve the Authorization, Depth, If-Match and If-None-Match headers. Allow OPTIONS, PROPFIND, REPORT, GET, HEAD, PUT and DELETE. Keep these requests out of shared caches and disable request-body logging.

The discovery paths redirect to `/dav/`. Hosted collections implement query, multiget and incremental sync. The encrypted account store keeps the last 10,000 change records per collection, including deleted resource names. Clients must do an initial sync again if a token expires. For the protocol details see [DAV service discovery](https://www.rfc-editor.org/rfc/rfc6764.html), [CalDAV](https://www.rfc-editor.org/rfc/rfc4791.html), [CardDAV](https://www.rfc-editor.org/rfc/rfc6352.html) and [collection synchronization](https://www.rfc-editor.org/rfc/rfc6578.html).

Run `python3 scripts/check_dav.py` against the local native sandbox to exercise permission boundaries, discovery, conditional writes, sync tokens, deletion and revocation. The script uses only the loopback sandbox at port 8890 and its test account.


### Outbox and delivery status

Glass Mail presents Outbox as a virtual folder. It combines the composing mailbox’s pending Undo Send jobs with the authenticated mailbox’s server delivery queue. It does not create or rename IMAP folders. A copy in Sent confirms submission and can coexist with a pending external delivery. Glass DMS tracks retries per envelope recipient. A held delivery remains visible until the administrator resolves it. Queue entries created before the upgrade can appear as separate rows per recipient.

### Recurrence and contact sync

Hosted and connected calendars support daily, weekly, monthly and yearly intervals, weekly day sets, ordinal monthly weekdays and the last day of the month. A single edit excludes the old occurrence with `EXDATE` and creates an independent event. Future edits end the original schedule before the selected date and create a new series. Hosted updates use a single transaction. Remote providers require separate writes. Glass Mail creates the replacement first and checks the original ETag before changing the series. If the provider cannot confirm both changes, refresh and inspect both events before retrying.

Contacts support repeated `EMAIL`, `TEL` and `ADR` properties. Labels include home and work, plus mobile and fax for phone numbers. The editor preserves existing structured addresses that you leave unchanged. New or replaced postal addresses use the street field. Connected address books are accessed in place. Import a vCard into Glass Mail to include its addresses in local recipient suggestions.
