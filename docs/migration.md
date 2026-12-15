# Migrate a mail server

Treat migration as a copy until both servers have been reconciled. The source remains authoritative during testing. Keep real addresses, private keys, message samples and deployment files outside the checkout.

## Rehearse privately

1. Export the source account list, domains, quotas, aliases, forwarding rules, active clients, folder subscriptions, DNS, certificates and outstanding queues. Include empty accounts, catch-all addresses and disabled accounts. Check the actual certificates presented on each port.
2. Back up mail, account configuration, credentials and signing keys. Test a restore before changing routing. Schedule a maintenance window, record the original DNS and proxy configuration and lower DNS TTLs in advance.
3. Create an isolated native deployment with a unique Compose project, separate data and credential volumes, loopback-only ports and external delivery off. Use `GLASS_SANDBOX=1` for rehearsal. A separate test hostname changes account cache identities. Use the intended stable hostname when preparing the final installation.
4. Create each accepted domain and mailbox. Issue independent passwords and hand them over securely. Existing password hashes are not migrated by the importer. Recreate aliases and local redirects separately. Check them against the source. Mirror domain grants, quota and administrator roles deliberately.
5. Copy mail read-only. For ordinary imports, use **Administration → Import** or install the CLI dependencies and run the importer. The example prompts for passwords.

```sh
python3 -m venv .venv
.venv/bin/pip install -r scripts/requirements.txt
.venv/bin/python scripts/import_mail.py user@example.org \
  --target-host new.example.org --source-host old.example.org \
  --source-user user@example.org
```

The CLI also accepts `--path` for Maildir++, mbox or EML. Use a consistent source and prefix on repeat runs. It adds an import header for deduplication. A repeat copy is not bidirectional synchronization. It does not reconcile moves, deletions or flag changes. For a byte-preserving transfer, use a separate IMAP APPEND process with explicit flags and internal dates and compare raw mail after normalizing line endings. Never mix import methods on the same target without checking for duplicates.

## Evidence required before switching

- Compare the complete folder set, counts, total bytes, content digests including duplicate multiplicity, internal dates, read flags, keywords and attachments. Document any expected header or line ending differences. Validate empty mailboxes too. IMAP UIDs and UIDVALIDITY may change, requiring client resynchronization.
- Sign in as each account. Test webmail, IMAPS, authenticated submission and POP3 where used. Deliver a unique message to every alias and redirect and confirm its final mailbox. Test a disabled address and verify an unauthenticated external relay attempt is rejected.
- Confirm disk headroom, backup recovery, monitoring, abuse controls and appropriate rate limits. Verify TLS chains and names, discovery URLs, inbound port reachability, outbound routes and public DNS including SPF, DKIM, DMARC and PTR. Keep relay verification separate from changing MX.
- Only perform external end-to-end delivery tests with authorized recipients. Verify inbound mail from an independent system, outbound mail and an actual reply. Check authentication results at the receiving end. Local SMTP success alone is insufficient.

## Cutover and rollback

1. Keep the existing server available through the rehearsal. Freeze configuration and mailbox changes during the final sync. Arrange upstream queuing or temporary SMTP deferral and drain the source outbound queue.
2. Capture the final source snapshot. Reconcile deltas, moves and deletions and repeat validation. Back up the target and its original encryption key separately.
3. With a trusted certificate deployed and only one writer per volume, change listener bindings or proxy destinations during the approved window. If changing hosts, update DNS and account for cached records. Disable sandbox mode only on the intended deployment. Review all routes before enabling external delivery.
4. Monitor logs, queues and actual receipt on both sides through at least the old DNS TTL. Keep the prior service, configuration and data available. Do not remove volumes.
5. On failed validation, stop new writes to the target, capture mail accepted since cutover, restore former bindings, DNS and proxy configuration, then reconcile that mail and queued deliveries into the restored server. Avoid replaying accepted submissions. Record the failure and repeat the rehearsal before rescheduling.
