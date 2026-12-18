# Encrypted storage and recovery

Glass Mail uses SQLCipher 4 in both Rust database clients. Every database requires the original random 32-byte `sync.key`. Keep a separately protected copy of this key. The provisioner refuses to overwrite an existing key with a different one. Restoring an older key after replacing the credentials volume cannot recover databases created under another key.

## Data layout

| File in the data volume | Contents |
| --- | --- |
| `mail.sqlite` | Hosted mail, IMAP UID and folder state, POP snapshots, account directory, queue, DKIM, retrieval jobs and FTS5 search |
| `cache.sqlite` | Account-to-store registry, signed session records and revocation state |
| `accounts/<uuid>.sqlite` | One per account identity. Drafts, attachments, cached mail, POP downloads, analysis, preferences, linked credentials, local calendar and contacts, the DAV change journal and encrypted remote DAV credentials |
| `sqlcipher-v1` | Initialization marker. Existing installations refuse to recreate missing stores |
| `pre-split-v1/` | Encrypted snapshots of converted plaintext files from the first upgrade |

The registry assigns a random UUID after authentication. A linked mailbox uses the cache for its own host, protocol and login. The primary account stores its appearance and mailbox links. Keep the mail hostname stable across upgrades. Server delivery uses one shared encrypted store to preserve atomic local delivery and consistent UID, quota and queue state. Hosted mailbox content does not have an independent per-user encryption boundary.

Each filename has a distinct [SQLCipher raw key](https://www.zetetic.net/sqlcipher/sqlcipher-api/) derived with HMAC-SHA256 from the deployment key and a versioned domain separator. Preserve filenames. Account keys cannot be rotated independently in this version. Changing a user password rewraps linked credentials and revokes sessions. The application can process incoming mail and build indexes while users are signed out. A compromised running server or stolen deployment key can expose all stores.

The [pinned GraphQL ORM](https://github.com/Dastari/graphql-orm/blob/44ac4425eb4b2960c1e0adc01e8ba18d2b5ec70c/crates/graphql-orm/src/db.rs#L2772) accepts an application-configured SQLite pool. Each GraphQL request receives a lazy SQLx pool scoped to the authenticated account with up to two connections. SQLx and rusqlite apply the key before reading database pages. SQL statement logging is disabled on the pool. Run `python3 scripts/storage_probe/run.py` for the isolated two-key interoperability experiment.

## Search

The native server builds a contentless [FTS5 trigram index](https://www.sqlite.org/fts5.html#the_trigram_tokenizer) in encrypted `mail.sqlite`. Pending work survives restarts. Inserts, modifications and deletes update pending or index state in the same transaction as the message. Background indexing includes raw text, decoded subject and decoded plain and HTML bodies. No external search service receives this data.

For positive TEXT, BODY and SUBJECT criteria, the server intersects required trigrams and checks the resulting UIDs against the original IMAP criteria within the same read transaction. It includes pending messages and messages larger than 256 KiB in the candidate set. This bounds indexing work for large attachments. Short terms and queries without a usable positive term use the full matcher. Existing remote IMAP searches still send the query to the account's configured provider. POP and offline searches use summaries in the account database. Exports, browser data, system swap, logs outside the application and old snapshots require their own protection.

## Upgrade

Stop all processes using the volume. Take an independent offline backup of the entire original volume and the key before upgrading. Allow space for the encrypted export, recovery copy, split caches, journals and index. Use one server process per volume. Do not run old and new images against the same data.

The normal first start automatically performs the conversion. For a separate maintenance window after building the new image and provisioning the original key, use the following commands with the installation's Compose project name.

```sh
glass_compose() {
  docker compose -p glass-dms -f compose.yaml -f compose.native.yaml "$@"
}
glass_compose stop webmail
glass_compose run --rm --no-deps webmail /app/glass-dms --migrate-storage
glass_compose run --rm --no-deps webmail /app/glass-dms --verify-storage
glass_compose up -d --wait webmail
```

For each legacy database the converter checkpoints the WAL, exports to a same-filesystem encrypted staging file, compares values including BLOBs, checks integrity and foreign keys, syncs an encrypted recovery copy and atomically replaces the original file. Source cache tables remain in the encrypted registry until all account copies have committed and passed comparison. A restart can repeat incomplete copies. The first normal startup transfers appearance settings and starts indexing. Legacy in-memory browser sessions require a fresh sign-in once.

A failed verification stops startup. Preserve all files and investigate free space, the original key and any other processes accessing the data. Atomic replacement applies per file. A power failure across multiple attached WAL databases can interrupt multi-store changes such as a password update. No power-loss or fleet-scale performance testing has been performed.

## Restore

1. Stop the service. Preserve its current volume separately. Restore a complete offline backup into a fresh volume, including the registry, marker, account directory, hosted database and any associated WAL files. Restore the original deployment key separately.
2. To recover the initial upgrade snapshot instead, copy the contents of `pre-split-v1/` into an empty data volume with the original filenames, then run `--migrate-storage`. The snapshot predates all later mail and changes. For a rollback to the old executable use its matching independent plaintext backup in isolation.
3. Run the verification command above. Before serving a restored backup, replace `--verify-storage` with `--revoke-sessions` once to invalidate restored cookies and rotate the signing key at next startup. Keep the service stopped during this step.
4. Start the restored instance with external delivery disabled. Check mail counts, drafts, retrieval state and the outgoing queue before enabling delivery. Restoring queued items can repeat deliveries.
5. Protect historical plaintext copies, filesystem snapshots and backups under the site's retention policy. Replacing a database file cannot guarantee secure erasure of its previous disk blocks.
