# Releases and rollback

The browser update toast refreshes the Glass Mail app shell. Server updates are a separate, opt-in host operation. The updater leaves the Docker socket outside the mail container.

## Release contract

Publish an annotated **SSH-signed** Git tag such as `v1.2.3` as a stable GitHub Release on `Dastari/glass-dms`. Release tags must be immutable. The updater reads GitHub's latest published release, ignores drafts and prereleases, and compares numeric versions. It fetches that tag from the fixed repository, verifies its signature against the local allowlist, builds an image and uses its content ID. A branch push alone does not deploy. An unavailable release, invalid signature or failed build stops before replacing the running service.

Only use this channel for upgrades compatible with the existing Compose configuration and data format in both directions. The updater keeps the host Compose files, provisioning, secrets and updater script unchanged. Review incompatible migrations manually. No database downgrade or unattended data restore is attempted.

## Enabling updates

Use a Linux host with Python 3, Git with SSH signature support, OpenSSH, Docker BuildKit and Compose v2. Run as a trusted deployment user. The supplied systemd example runs as root, so the checkout, environment, signers and scripts must be protected against untrusted writes. Use one project per installation and no shared mail volume. Back up the data and separate encryption key using [the recovery guide](../STORAGE.md).

The example assumes a native installation in `/opt/glass-dms` with project name `glass-dms` and a private `.env`. Confirm the deployment's actual project with `docker compose ls`. Adjust both the unit and commands if different.

1. Obtain the maintainer's public SSH release key independently and verify its fingerprint. Do not trust a key downloaded from the release being checked.
2. Create `.releases/glass-dms/allowed_signers` with restricted permissions. Each line uses the OpenSSH allowed signers format, for example `release@example.org namespaces="git" ssh-ed25519 PUBLIC_KEY_DATA`. Replace the example principal and key.
3. Test the check and the first upgrade during a maintenance window. A fresh installation has no recorded release, so confirm the latest version is suitable before running update.

```sh
cd /opt/glass-dms
python3 scripts/release.py check --project glass-dms
python3 scripts/release.py update --project glass-dms
sudo install -m 0644 deploy/glass-dms-update.{service,timer} /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable --now glass-dms-update.timer
sudo journalctl -u glass-dms-update.service
```

The timer checks daily with up to one hour of jitter. A restart interrupts active connections. The service must become healthy within 120 seconds. The check covers the HTTP health endpoint. Monitor mail listeners and external delivery separately. Use `-f .releases/glass-dms/release.json` **after** both normal Compose files for manual service recreation once updates are active. Omitting it can restart the original local build.

## Recovery

A failed service start pauses automated updates and tries the prior image. To revert a successful deployment, use the following command.

```sh
python3 scripts/release.py rollback --project glass-dms
```

This also pauses updates. Retain the previous local image and `.releases` directory. Check the running image, logs, data compatibility and mail flow before removing the project's `paused` file. If the old binary cannot read the store, stop the service and follow [storage recovery](../STORAGE.md). Preserve any newly received mail before restoring a backup. For a disposable local smoke test, build `glass-dms:local` and run `python3 tests/release.py`.

## Managed TLS

After enabling [automatic certificates](certificates.md), create an empty file at `.releases/<project>/acme` in the deployment checkout. The release helper then includes compose.acme.yaml for updates and rollback. Preserve that marker and the host timer configuration across releases. Remove the marker before reverting to static certificates.
