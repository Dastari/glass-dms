# Verify public mail connectivity

The installer starts with loopback bindings. Before publishing DNS, verify local delivery, configure a trusted certificate, and map just the intended TCP services through Docker, the host firewall, cloud firewall and router. Check the actual host ports in the installation's private `.env`. Keep administration and unrelated services private. Do not publish the development sandbox.

| Public TCP | Installer variable | Purpose |
| --- | --- | --- |
| 25 | MX_PORT | Inbound Internet SMTP with STARTTLS |
| 465 | SUBMISSIONS_PORT | Authenticated submission with implicit TLS |
| 587 | SUBMISSION_PORT | Authenticated submission with STARTTLS |
| 993 | IMAPS_PORT | IMAP with implicit TLS |
| 995 | POP3S_PORT | Optional POP3 with implicit TLS |
| 143 | IMAP_STARTTLS_PORT | Optional IMAP with STARTTLS |
| 110 | POP_STARTTLS_PORT | Optional POP3 with STLS |

## Check from outside

After DNS has propagated, open **Administration → Domains**, right-click the domain and choose **External mail check**. Copy the command and run it from a trusted checkout on a separate Internet connection using Python 3.10 or later. Alternatively, use **Actions → External mail check → Run workflow** in your own GitHub repository. Only check servers you operate. Workflow inputs, public IPs and results may be visible to others. No password is needed.

```sh
python3 scripts/check_public_mail.py --domain example.org --host mail.example.org --services 25,465,587,993,995
```

Omit ports you intentionally keep closed. The default is 25,465,587,993. The command asks Google Public DNS for the domain's explicit MX and the expected exchange's A and AAAA records. It refuses missing, [null](https://www.rfc-editor.org/rfc/rfc7505.html) or mismatched MX and nonpublic targets. Repeat for each exchange you operate. Lower MX numbers have higher priority. MX describes incoming delivery. Client apps may use separate hostnames advertised via [SRV records](https://www.rfc-editor.org/rfc/rfc6186.html). This check covers clients on the named exchange only.

A pass requires every selected port on every published address to accept TCP, speak the expected protocol and negotiate trusted TLS for the hostname. SMTP on 25 must offer STARTTLS to pass this readiness check. A return code of 1 means DNS or at least one service failed. Running on your LAN can give misleading results through split DNS or NAT loopback.

| Result | Next check |
| --- | --- |
| DNS failure | Check delegation, record names, propagation and public A/AAAA records. |
| TCP refused | Check listener bindings, Docker host port, forwarding destination and firewall rejection. |
| Timeout or network unreachable | Check routing, IPv6 and filtering at both ends. Some networks block outbound 25. Repeat from another network with that service allowed. |
| Greeting or upgrade failure | Confirm the forwarded port leads to the correct mail protocol and TLS mode. |
| TLS failure | Check expiry, hostname, issuer chain and which certificate the listener has loaded. |

The check sends no credentials or mail. It cannot prove the connection reached the intended backend behind a proxy. Confirm with server logs, a test message from an independent provider, [a mail client](mail-clients.md) and a reply to a controlled recipient. Check queue status, authentication results and message placement. Verify HTTPS webmail and discovery hostnames separately. Repeat after router, DNS or [certificate](certificates.md) changes.
