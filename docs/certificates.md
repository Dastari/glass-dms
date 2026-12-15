# Automatic mail certificates

Glass DMS can renew one mail hostname with Let's Encrypt DNS-01. A Linux host timer runs Certbot in Docker twice daily with a randomized delay. It only issues when due. Port 80 can stay closed. Renewal leaves MX, mail routing and the web proxy alone. Cover separate browser and discovery names at your HTTPS proxy.

## Choose the DNS host

Start the [native service](../README.md) with its initial certificate. Sign in as an administrator over HTTPS or a private tunnel. Open **Administration → Domain services** to check the most specific hosted zone matching the certificate hostname. For other zones, open **Domains** and choose the domain. Glass DMS asks Google Public DNS for its public nameservers. It suggests GoDaddy or Cloudflare when all returned names match that provider. Custom nameservers, mixed results or a subdomain without its own delegation may require manual selection. The registrar may differ from the DNS host.

Choose the renewal provider for the TLS hostname and save the corresponding credential once.

* **GoDaddy** uses a single [personal access token](https://developer.godaddy.com/getstarted) with permission to read, write and delete DNS records for the zone. Leave the challenge TXT name exclusively for this timer. The hook checks for conflicting values before writing and only deletes a matching, unshared challenge. Avoid concurrent DNS writers at that name. The hook waits for propagation and checks the TXT value through both Google and Cloudflare public DNS.
* **Cloudflare** uses a [scoped API token](https://dash.cloudflare.com/profile/api-tokens) with Zone Read and DNS Edit for the required zones. The DNS publication tools share this credential.

The provider choice applies to the server certificate. Checking a different domain leaves the saved choice intact. Saving validates the presence of a credential. Run the staging test below to verify access. Select **Off** before clearing an active token, or do both in one save. Off stops future automated issuance and leaves the published certificate in place. Revoke old tokens at the provider after rotation.

## Install on the Docker host

Use a root-managed Linux host with systemd, Docker, OpenSSL, flock, a trusted CA bundle and a memory-backed /run. The example assumes a single installation. Keep the configuration root-owned because the renewal script sources it as shell code.

```sh
sudo install -d -m 0700 /etc/glass-dms-acme /usr/local/lib/glass-dms-acme
sudo install -m 0700 deploy/acme/renew.sh deploy/acme/godaddy.py /usr/local/lib/glass-dms-acme/
sudo install -m 0644 deploy/acme/glass-dms-acme.* /etc/systemd/system/
sudo install -m 0600 deploy/acme/config.example /etc/glass-dms-acme/config
sudoedit /etc/glass-dms-acme/config
sudo systemctl daemon-reload
```

Set MAIL_NAME to the exact public hostname, DNS_ZONE to its authoritative zone, ACME_EMAIL to an operational contact and GLASS_CONTAINER to the running webmail container name from docker ps. Use a dedicated persistent CERTBOT_DIR. With GLASS_CONTAINER set, Domain services supplies the provider and credential. Keep the container running at renewal time. The host reads the encrypted setting through a private Docker exec pipe and mounts a temporary root-only file into Certbot. Never run the export command into a log. Protect Docker access, database backups, the sync key and the Certbot directory.

For bootstrap without a running container, leave GLASS_CONTAINER empty, set DNS_PROVIDER to godaddy or cloudflare and create /etc/glass-dms-acme/provider as root with mode 0600. Use one line containing the GoDaddy PAT or the Cloudflare plugin format `dns_cloudflare_api_token = TOKEN`. Switch to the saved settings and remove the bootstrap file after verifying the handoff.

If migrating an existing Certbot lineage, back it up first. Ensure there is only one renewal scheduler. LEGACY_CONTAINER optionally reloads Postfix and Dovecot in a running docker-mailserver container sharing the same lineage. Clear it after cutover.

## Verify and enable

The staging test temporarily publishes a real challenge record. DNS propagation can take several minutes. The service issues the production certificate and publishes a validated pair under /var/lib/glass-dms-acme/published/current.

```sh
sudo /usr/local/lib/glass-dms-acme/renew.sh test
sudo systemctl start glass-dms-acme.service
sudo systemctl enable --now glass-dms-acme.timer
sudo systemctl list-timers glass-dms-acme.timer
```

Set TLS_HOSTNAME in .env to MAIL_NAME if it differs from MAIL_HOST. Keep your existing project name. Include the final override on every subsequent deployment.

```sh
docker compose -p glass-dms -f compose.yaml -f compose.native.yaml -f compose.acme.yaml up -d --wait webmail
openssl s_client -connect 127.0.0.1:10993 -servername mail.example.org -verify_hostname mail.example.org -verify_return_error </dev/null
```

Replace the example name and port with the deployed values. The override clears the static certificate pin. Glass DMS checks the chain, hostname and key at startup and checks for changes every 30 seconds. Existing sessions continue. Invalid replacements leave the previous certificate active in memory. Monitor expiry independently and inspect `sudo journalctl -u glass-dms-acme.service` and the container logs on failure. Fix the issue and rerun the service. To republish an existing valid Certbot lineage without issuing, run `sudo /usr/local/lib/glass-dms-acme/renew.sh publish`. Keep a valid static pair available for recovery if the container cannot start. Restore that pair and the corresponding pin, then recreate without the ACME override.
