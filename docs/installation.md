# Install a private Glass DMS pilot

Use a trusted copy of this repository on Linux with Python 3.10+, OpenSSL, local Docker Engine, Buildx and Compose 2.24 or newer. The installer was exercised on Linux x86-64. ARM64 is accepted by preflight but still needs testing. Use the same account and local Docker context throughout. Unset custom Docker host, context and config environment variables first. The installer checks for 1 GiB free at the destination. Allow additional space on the Docker filesystem for the source build, mail and backups.

This procedure creates a new installation. For existing data, use [migration](migration.md) or [recovery](../STORAGE.md). Choose a new project name and a private destination outside the checkout. Its parent must already exist. Do not put this directory in Git.

## Native mail server

Run from the checkout. Substitute the actual mail hostname and administrator address before installing. The first command checks prerequisites, project ownership and port availability without creating keys, images or containers.

```sh
./install.sh "$HOME/glass-pilot" --project glass-pilot --mode native \
  --host mail.example.org --admin admin@example.org --check
./install.sh "$HOME/glass-pilot" --project glass-pilot --mode native \
  --host mail.example.org --admin admin@example.org
```

The installer builds the source, generates a storage key and administrator password, and pins a temporary 30-day mail certificate for internal connections. Both Compose services use the same local image ID. External sending is initially disabled. The installer checks HTTP health, encrypted storage and the administrator's recipient route.

1. **Protect the key immediately.** Back up `$HOME/glass-pilot/keys/sync.key` separately from the data volume and test access to the backup. Losing this key can make mail unrecoverable.
2. Proxy the web port over trusted HTTPS, including `/admin` and `/api/`. Secure cookies are enabled. The generated mail certificate does not configure the browser proxy.
3. Retrieve `keys/password` privately, sign in as the administrator, change the password in personal settings and open `/admin`. The initial file cannot reset an existing account. Finish Setup, create accounts and test local mail.
4. Before exposing mail ports, install a trusted certificate. For a static certificate, replace `keys/cert.pem` and `keys/key.pem` with a matching chain and unencrypted PKCS#8 key, keep them private, clear `MAIL_CERT_SHA256` in the installation's `.env`, then run `./compose run --rm --no-deps provision` and `./compose up -d --no-build --force-recreate --wait webmail` from that directory. Keep the existing storage key. [Managed renewal](certificates.md) requires additional host configuration and a Compose overlay.
5. Review [production readiness](production-readiness.md) and [cutover checks](migration.md) before changing DNS, port bindings or outbound settings.

All ports bind to 127.0.0.1. The web default is 8890. Native mail ports start at 12025 and continue in order through 12032 for MX, implicit TLS submission, STARTTLS submission, IMAPS, IMAP STARTTLS, POP3S, POP3 STLS and HTTPS discovery. Choose another range with `--web-port` and `--mail-port`. The generated `.env` records each assignment. These host ports differ from the development sandbox.

## Webmail for an existing provider

```sh
./install.sh "$HOME/glass-provider" --project glass-provider --mode provider \
  --host mail.provider.example --web-port 8891
```

This mode creates an encrypted cache and exposes only the web port. Proxy it through HTTPS. Users sign in with provider credentials. The installer checks the local service and storage. It cannot confirm upstream authentication without a user account.

## Manage or resume

From the installation directory use `./compose ps`, `./compose logs --tail 50 webmail`, `./compose stop` and `./compose up -d --no-build --wait`. The wrapper selects the project, files, pinned image and private configuration. It ignores unrelated shell overrides. Keep the local image and its tag. Avoid volume deletion and image pruning. The [release updater](releases.md) expects a separate deployment checkout and is not enabled by this installer.

If interrupted before the destination appears, run the original command again. Once the directory exists, run the following from the original checkout.

```sh
./install.sh "$HOME/glass-pilot" --resume
```

Resume requires the same Docker daemon, original image, unchanged private inputs and matching resource labels. Restore missing or modified files from the original backup. Never substitute a newly generated key. A completed installation refuses another bootstrap. Use Compose for subsequent restarts.

## Signed releases and image pulls

No public release or Docker Hub image was published as part of this work. Until the release channel is available, build from a reviewed checkout. A trusted image can be selected with `--image registry.example.org/owner/glass-dms@sha256:…` using the full 64-character digest from a trusted source. A digest pins content and does not establish publisher identity.

For a future signed release, obtain a trusted copy of `install.sh` and verify the maintainer's SSH key independently using the [allowed signers format](releases.md). The example assumes a published tag and a populated allowlist.

```sh
sh ./install.sh --release v1.2.3 /etc/glass-dms/allowed_signers \
  "$HOME/glass-pilot" --project glass-pilot --mode native \
  --host mail.example.org --admin admin@example.org
```

The launcher fetches the requested tag from Dastari/glass-dms, checks its embedded version and SSH signature, then checks out the verified source in a temporary directory. Do not pipe unverified network content into a shell. The launcher itself is part of the trust boundary.

## Reproduce the checks

Run `python3 scripts/check_install.py` in a disposable Docker environment with Git and OpenSSH. It uses a local signed fixture, builds from source and tests both profiles on random loopback ports. It exercises bootstrap login, key preservation, port conflicts, scope isolation and restart after interruption. The native test also writes a message through IMAP, stops the server, archives the encrypted data, restores to new data and credential volumes, revokes sessions, and compares the folder, UID, flags and raw message. It removes its own test volumes. Docker build caches and local image tags may remain.

## Before opening a pilot to users

Follow the [external mail check](connectivity.md) from an independent network. The local installer can detect port conflicts but cannot verify router forwarding. Once TLS and forwarding work, use a [device-specific app password](mail-clients.md) to test a client. The disposable installation test also exercises protocol restrictions, web sign-in isolation and revocation on a live connection.
