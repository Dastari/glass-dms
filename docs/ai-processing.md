# AI processing

**Upgrades pause AI processing.** Existing keys, mail and rules are retained. The default provider is Off, including on servers with a saved key. Ordinary local rules continue running.

## Enable a mailbox

1. In **Server administration → Message analysis → API keys**, configure the chosen cloud provider. For a local model, see below.
2. In **Processing**, choose one provider, review the region, set a monthly request limit and save. Bulk processing and automatic AI rules start disabled. Start with manual checks and a small limit.
3. The owner opens **Mailbox settings → AI processing** for the intended mailbox, reviews what may be shared and confirms **Allow AI processing**. Repeat for each mailbox. Hosted IMAP, local POP copies and linked providers have separate permissions.
4. Choose **Process** on a non-sensitive message. Check the result and **Message analysis → Usage**. A configured key or model name alone does not establish connectivity.

Turning off mailbox access prevents new requests. In-flight requests can finish. Changing provider, region, automatic or bulk permissions, privacy filters or the body limit requires new consent. Changing the price or quota preserves consent. Replacing, clearing or resetting a key through the console revokes that provider's grants. A Jev key change also clears its retention confirmation. When rotating deployment environment credentials, turn processing off and clear the confirmation before changing accounts.

In provider-only installations without native administration, set `GLASS_AI_PROVIDER` to `Jev`, `OpenAI Decisions` or `Ollama` and supply the corresponding key or model. Leave it blank to disable analysis. Only manual individual checks are enabled. Opt in under **Mailbox settings → AI processing**.

## What leaves the mailbox

- **Process** supplies sender and Reply-To details, subject and plain body text. The default body limit is 4,000 characters per request. Set it to zero for headers only. Other evidence fields are limited to 1,000 characters each.
- **GlassAI evaluation** sends a question and the field under consideration. This can include recipient addresses or attachment filenames. A body-only test cannot run with body sharing disabled. **Ask GlassAI** sends the question, choices and message evidence. Keep private data out of questions and choices. Attachment contents are excluded.
- Sensitive message filtering and masking of likely codes, web links and financial identifiers start enabled. These pattern checks can miss secrets or skip ordinary mail. Addresses, names and other identifying details may remain. Leave processing off for mailboxes that cannot share this data.
- The owner confirms the count before a selection, folder or mailbox run. A message can trigger multiple rule requests. **Stop** prevents further messages after the current one. Local comparisons run first. VIP and safe senders skip AI rules. When automatic AI evaluation is unavailable, blocked or fails, delivery proceeds with local rules only. There is no fallback to another provider.
- Results remain in the mailbox cache. Existing classifications remain visible after opt-out. A high spam score can trigger **Move spam to Junk** if enabled.

## Jev region, retention and billing

Review [regional processing](https://docs.typesafe.ai/api/regional-endpoints) before enabling Jev. Automatic uses `api.typesafe.ai` and may process requests in the US, EU or Asia Pacific. US only uses `api.us.typesafe.ai` at 1.1 times the model rate. The region applies to API inputs and outputs. Account, billing and security data can be handled elsewhere.

Check [TypeSafe’s privacy policy](https://typesafe.ai/legal/privacy-policy) and your agreement. **Request confirmation from TypeSafe** opens an email draft. Record zero data retention only after confirming eligibility, scope and exceptions with the provider. This indicator is an administrative record and cannot change the provider’s retention policy.

**Usage** refreshes every 30 seconds. It shows the current UTC month and earlier months with activity, starting at installation of this update. Expand a row for failures, cache hits, sensitive skips and missing counts. Daily aggregates contain no addresses, prompts or message bodies. They cover this server and are grouped by source, provider and region. The current month and 12 preceding months are shown. Older rows are pruned on the next recorded activity.

The limit counts outbound attempts, including failures, across providers and mailboxes. Zero means unlimited. Cache hits and filtered messages consume no quota. An interrupted request can remain unfinished. The quota resets at the start of each UTC month.

Jev estimates use reported input tokens and the configured USD rate at request time. The [published base rate](https://typesafe.ai/pricing) is $0.042 per million input tokens with free output. The default rate applies a 50% discount when the response identifies jev-1.16.0 through 31 December 2026 UTC. Adjust the rate for contracted prices. Missing counts, credits, taxes, other applications, OpenAI charges and local infrastructure are outside the estimate. Check the [TypeSafe console](https://console.typesafe.ai) for actual billing and balance.

## Local Ollama

Provide a trusted Ollama service named `ollama` on the webmail container’s private network, listening on port 11434. Install a local model that supports [structured outputs](https://docs.ollama.com/capabilities/structured-outputs). Disable cloud functionality, restrict outbound network access and keep the port private. Only use a network you control because the internal HTTP connection carries message data.

Set `GLASS_OLLAMA_MODEL` to the installed model name and recreate the webmail container. Older deployments need to pass this variable through the Compose environment. Select **Ollama · Local** and test with a harmless message. The adapter uses `/api/chat` with a JSON schema and sends no cloud key. Model installation and service management remain with the operator. Slow models may exceed the 10-second rule evaluation or 40-second manual classification timeout.
