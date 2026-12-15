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
