# Rust dependency patches

Glass Mail uses the published library sources from six crates with local Cargo manifest changes. Run `python3 scripts/vendor_mail.py` from the repository root to reproduce them. The script checks SHA-256 digests before extracting the library source, metadata and available license files. It skips development targets. The two IMAP codec packages omit license files in their archives, so the copies here come from the [upstream repository](https://github.com/duesee/imap-codec/tree/a09fd5e4b2b79d29ccfbbe8ca66c85c0f538fff7).

- SQLx 0.8.6 remains compatible with the pinned GraphQL ORM. This build uses only SQLite and removes optional SQL macros, MySQL and PostgreSQL dependencies from the SQLx manifest. The unused MySQL stack pulled RSA into the lockfile. The SQLite driver shares libsqlite3-sys 0.41 with rusqlite.
- async-graphql 7.2.1 uses lru 0.18.2 or a compatible patch release.
- imap, imap-codec and imap-types use sad-chrono 0.5.2 under the chrono import name, matching the application.

Review these packages separately when checking upstream releases. Path overrides require manual updates. Refresh the pins, compare sources with upstream, rebuild both the Cargo and Docker profiles, and rerun the audits and protocol tests after changes. Remove each override when the published dependencies permit it. The local SQLx package is for this SQLite build only.
