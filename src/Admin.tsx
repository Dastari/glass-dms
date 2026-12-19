import { Analysis } from "./Analysis";
import { UrlInput } from "glass-ux/url-field";
import { useLocation, useNavigate } from "@tanstack/react-router";
import { useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Wizard } from "glass-ux/stepper";
import { useTabTitle } from "./tabTitle";
import {
  SettingsSections,
  SettingsDialog,
  Dialog,
  type SettingsSection,
} from "glass-ux/dialog";
import { DataTable, createDataTableColumns } from "glass-ux/data-table";
import { Badge } from "glass-ux/badge";
import { Button } from "glass-ux/button";
import { CopyButton } from "glass-ux/copy-button";
import { Field } from "glass-ux/field";
import { Input, SearchField } from "glass-ux/input";
import { DomainInput } from "glass-ux/hostname-field";
import { EmailInput } from "glass-ux/email-field";
import {
  SecretInput,
  secretPatch,
  secretValue,
  type SecretValue,
} from "glass-ux/entity-settings";
import { TagInput } from "glass-ux/tag-input";
import { Switch } from "glass-ux/switch";
import { SettingRow } from "glass-ux/setting-row";
import { PasswordInput } from "glass-ux/password-field";
import { ByteSizeInput, formatBytes } from "glass-ux/byte-size-field";
import { Select } from "glass-ux/select";
import { FileDrop, FileList, FileRow } from "glass-ux/file-drop";
import { FactList } from "glass-ux/fact-list";
import { Notice } from "glass-ux/notice";
import { Spinner } from "glass-ux/spinner";
import { AlertDialog, confirm } from "glass-ux/alert-dialog";
import { defineActions } from "glass-ux/actions";
import {
  IconCopy,
  IconImage,
  IconSend,
  IconPower,
  IconTrash,
  IconActivity,
  IconKey,
} from "glass-ux/icons";
import { toast } from "glass-ux/toast";
import {
  Globe,
  Users,
  ShieldCheck,
  Server,
  Send,
  FileDown,
  RefreshCw,
  Plus,
  ListClock,
  KeyRound,
  Shield,
  Settings2,
} from "lucide-react";
import { api, type Session } from "./api";
import { Activity } from "./Activity";

import { BimiRecord } from "./BrandSettings";
import "./admin.css";

interface Domain {
  id: string;
  name: string;
  enabled: boolean;
  delivery: "direct" | "smtp2go";
  fallback?: "direct" | "smtp2go" | null;
  dkim: string;
  zone: string;
}
interface Login {
  disabled: boolean;
  id: string;
  address: string;
  description: string;
  hosted: boolean;
  role: string;
  domains: string[];
}
interface Account {
  disabled?: boolean;
  login?: boolean;
  owner?: string;
  active?: boolean;
  id: string;
  address: string;
  role: string;
  description: string | null;
  used: number;
  quota: number | null;
  redirect?: string | null;
  aliases: { id: string; address: string; enabled: boolean }[];
}
interface Rule {
  match: Record<string, { if: string; then: string }>;
  else: string;
}
interface State {
  acme?: {
    hostname: string;
    managed: boolean;
    expires: string | null;
    provider: string;
  };
  setupComplete?: boolean;
  outbound?: boolean;
  sandbox?: boolean;
  credentials?: Record<string, boolean>;
  oauthRedirect?: string;
  overrides?: string[];
  importHosts?: string[];
  host: string;
  domains: Domain[];
  accounts: Account[];
  users?: Login[];
  keys: { domainId: string; selector: string; stage: string }[];
  auth: Record<string, Rule>;
  signing: Rule;

  smtpApi: boolean;
  smtpUser: boolean;
  providers: string[];
  sources: string[];
}
interface Queued {
  id: string;
  returnPath: string;
  recipient?: string;
  attempts?: number;
  size: number;
  createdAt: string;
  nextRetry: string | null;
}
interface Sender {
  registered: boolean;
  verified: boolean;
  records: string[];
}
const aliasColumns = createDataTableColumns<Account["aliases"][number]>();
const dc = createDataTableColumns<Domain>(),
  ac = createDataTableColumns<Account>(),
  uc = createDataTableColumns<Login>(),
  qc = createDataTableColumns<Queued>();
const options = (names: string[]) =>
  names.map((value) => ({ value, label: value }));
const status = (enabled: boolean, yes = "Enabled", no = "Disabled") => (
  <Badge marker="dot" tone={enabled ? "success" : "neutral"}>
    {enabled ? yes : no}
  </Badge>
);
const routeLabel: Record<string, string> = {
  direct: "Direct MX",
  smtp2go: "SMTP2GO",
};
const ruleText = (r?: Rule) =>
  r
    ? [
        ...Object.values(r.match).map((x) =>
          x.if === "local_port == 25"
            ? "Port 25 · " + x.then
            : x.if + " → " + x.then,
        ),
        ...(Object.keys(r.match).length && r.else === "disable"
          ? []
          : [r.else]),
      ].join(" · ")
    : "Unavailable";
const request = <T,>(action: string, fields: object = {}) =>
  api<T>("admin", { action, ...fields });

function Editor({
  title,
  close,
  children,
  save,
  submit = "Save",
}: {
  title: string;
  close: () => void;
  children: ReactNode;
  save: () => Promise<void>;
  submit?: string;
}) {
  const [busy, setBusy] = useState(false),
    [error, setError] = useState("");
  return (
    <Dialog.Root
      open
      onOpenChange={(v) => {
        if (!v && !busy) close();
      }}
    >
      <Dialog.Popup size="md">
        <form
          className="admin-editor"
          onSubmit={async (e) => {
            e.preventDefault();
            if (busy) return;
            setBusy(true);
            setError("");
            try {
              await save();
              close();
            } catch (e) {
              setError((e as Error).message);
            } finally {
              setBusy(false);
            }
          }}
        >
          <Dialog.Header title={title} close={!busy} />
          <Dialog.Body>
            <div className="admin-stack">
              {children}
              {error && <Notice tone="danger">{error}</Notice>}
            </div>
          </Dialog.Body>
          <Dialog.Footer>
            <Button
              variant="ghost"
              type="button"
              disabled={busy}
              onClick={close}
            >
              Cancel
            </Button>
            <Button
              type="submit"
              variant="primary"
              className="mail-primary"
              disabled={busy}
            >
              {busy ? "Saving…" : submit}
            </Button>
          </Dialog.Footer>
        </form>
      </Dialog.Popup>
    </Dialog.Root>
  );
}

function LoginEditor({
  user,
  state,
  close,
  update,
}: {
  user?: Login;
  state: State;
  close: () => void;
  update: () => Promise<void>;
}) {
  const [address, setAddress] = useState(""),
    [description, setDescription] = useState(""),
    [password, setPassword] = useState(""),
    [grants, setGrants] = useState(user?.domains ?? []);
  const affected = user
    ? state.accounts.filter(
        (a) =>
          a.owner === user.address &&
          a.active &&
          !grants.some((domain) => a.address.endsWith("@" + domain)),
      )
    : [];
  return (
    <Editor
      title={user?.address ?? "New sign-in"}
      close={close}
      submit={!user ? "Create sign-in" : "Save access"}
      save={async () => {
        if (!user) {
          await request("login-add", {
            address: address.trim(),
            description,
            password,
            domains: grants,
          });
        } else {
          await request("user-domains", { id: user.id, domains: grants });
        }
        await update();
        toast.success(!user ? "Sign-in created" : "Domain access updated");
      }}
    >
      {!user ? (
        <>
          <Field
            label="Sign-in email"
            hint="Use an existing email address. The user can connect that mailbox via IMAP or POP3 after signing in."
          >
            <EmailInput required value={address} onValueChange={setAddress} />
          </Field>
          <Field label="Display name">
            <Input
              value={description}
              onChange={(e) => setDescription(e.target.value)}
            />
          </Field>
        </>
      ) : null}
      {!user && (
        <Field
          label="Glass Mail password"
          hint="Use at least 12 characters. Keep this separate from the external mailbox password."
        >
          <PasswordInput
            required
            minLength={12}
            value={password}
            onValueChange={setPassword}
          />
        </Field>
      )}
      <Notice>
        Choose where this user can create hosted mailboxes. Removing access
        stops sending and receiving on that domain. Existing messages remain
        available.
      </Notice>
      {state.domains.map(({ name, enabled }) => {
        const primary =
          user?.role === "Admin" && user.address.endsWith("@" + name);
        const checked = grants.includes(name);
        return (
          <SettingRow
            key={name}
            label={name}
            description={
              primary
                ? "Required for this administrator"
                : !enabled
                  ? "Disabled on the server"
                  : undefined
            }
            control={
              <Switch
                aria-label={name}
                checked={checked}
                disabled={
                  primary || (!enabled && !user?.domains.includes(name))
                }
                onCheckedChange={(value) =>
                  setGrants((prev) =>
                    value ? [...prev, name] : prev.filter((d) => d !== name),
                  )
                }
              />
            }
          />
        );
      })}
      {!state.domains.length && <Notice>No hosted domains configured.</Notice>}
      {affected.length > 0 && (
        <Notice tone="warning">
          These mailboxes will stop sending and receiving mail when you save —{" "}
          {affected.map((a) => a.address).join(", ")}.
        </Notice>
      )}
    </Editor>
  );
}

function MailboxEditor({
  accounts,
  account,
  domains,
  close,
  update,
}: {
  accounts: Account[];
  account?: Account;
  domains: Domain[];
  close: () => void;
  update: () => Promise<void>;
}) {
  const [user, setUser] = useState(""),
    [domain, setDomain] = useState(domains[0]?.name ?? ""),
    [description, setDescription] = useState(account?.description || ""),
    [quota, setQuota] = useState<number | null>(account?.quota ?? null),
    [password, setPassword] = useState(""),
    [redirect, setRedirect] = useState(account?.redirect || "local"),
    [alias, setAlias] = useState("");
  const [mode, setMode] = useState(
    account?.role === "Admin" ? "alias" : "details",
  );
  const change = async (action: string, fields: object) => {
    await request(action, { id: account?.id, ...fields });
    await update();
    toast.success("Mailbox updated");
  };
  return (
    <Editor
      title={account?.address || "New mailbox"}
      close={close}
      submit={
        !account
          ? "Create mailbox"
          : mode === "alias"
            ? "Add alias"
            : "Save changes"
      }
      save={async () => {
        if (mode === "redirect") {
          if (
            !(await confirm({
              title: "Change incoming delivery?",
              description:
                redirect === "local"
                  ? "Deliver new messages to this mailbox again."
                  : "New messages to this mailbox and its aliases will go only to " +
                    redirect +
                    ". Existing messages and sign-in stay here.",
              confirmLabel: "Change delivery",
            }))
          )
            throw Error("Delivery unchanged.");
          await change("redirect", {
            address: redirect === "local" ? "" : redirect,
          });
          return;
        }
        if (mode === "alias") {
          await change("alias-add", { address: alias });
          return;
        }
        if (quota !== null && (!Number.isSafeInteger(quota) || quota <= 0))
          throw Error("Enter a positive storage limit or leave it blank.");
        await change(account ? "account-edit" : "account-add", {
          description,
          quota,
          ...(!account
            ? { address: user.trim() + "@" + domain, password }
            : {}),
        });
      }}
    >
      {!account ? (
        <>
          <Field
            label="Mailbox name"
            hint="This address is the user’s sign-in and primary mailbox."
          >
            <Input
              required
              autoComplete="off"
              value={user}
              onChange={(e) => setUser(e.target.value)}
              placeholder="alex"
            />
          </Field>
          <Field label="Domain">
            <Select
              value={domain}
              options={options(domains.map((d) => d.name))}
              onValueChange={(v) => setDomain(v || "")}
            />
          </Field>
        </>
      ) : (
        account.role !== "Admin" && (
          <Field label="Manage">
            <Select
              value={mode}
              onValueChange={(v) => setMode(v || "details")}
              options={[
                { label: "Storage and description", value: "details" },
                { label: "Aliases", value: "alias" },
                { label: "Local redirect", value: "redirect" },
              ]}
            />
          </Field>
        )
      )}
      {mode === "details" && (
        <>
          <Field label="Display name">
            <Input
              value={description}
              onChange={(e) => setDescription(e.target.value)}
            />
          </Field>
          <Field
            label="Storage limit"
            hint="Leave blank to use the server default."
          >
            <ByteSizeInput
              value={quota}
              onValueChange={setQuota}
              placeholder="10 GB"
            />
          </Field>
        </>
      )}
      {!account && (
        <Field label="New password" hint="At least 12 characters.">
          <PasswordInput
            required
            minLength={12}
            value={password}
            onValueChange={setPassword}
          />
        </Field>
      )}
      {mode === "redirect" && account && (
        <Field
          label="Deliver incoming mail to"
          hint="A redirect keeps the original login and mail history. It does not store a second copy."
        >
          <Select
            value={redirect}
            options={[
              { label: "This mailbox", value: "local" },
              ...options(
                accounts
                  .filter(
                    (a) =>
                      a.address !== account.address && a.active && !a.redirect,
                  )
                  .map((a) => a.address),
              ),
            ]}
            onValueChange={(v) => v && setRedirect(v)}
          />
        </Field>
      )}
      {mode === "alias" && account && (
        <>
          {!!account.aliases.length && (
            <div style={{ height: "14rem" }}>
              <DataTable
                id="admin-aliases"
                label="Mailbox aliases"
                selectable={false}
                rows={account.aliases}
                getRowId={(a) => a.id}
                columns={aliasColumns.columns([
                  aliasColumns.accessor("address", {
                    header: "Alias",
                    priority: 1,
                    cardRole: "title",
                  }),
                  aliasColumns.accessor("enabled", {
                    header: "Status",
                    priority: 1,
                    cell: (c) => status(c.getValue()),
                  }),
                ])}
                actions={defineActions<Account["aliases"][number]>("alias", [
                  {
                    id: "copy",
                    group: "manage",
                    label: "Copy address",
                    icon: IconCopy,
                    run: ([a]) => navigator.clipboard.writeText(a.address),
                  },
                  {
                    id: "remove",
                    group: "danger",
                    icon: IconTrash,
                    label: "Remove alias",
                    run: async ([a]) => {
                      if (
                        await confirm({
                          title: "Remove " + a.address + "?",
                          tone: "danger",
                          confirmLabel: "Remove",
                        })
                      ) {
                        try {
                          await change("alias-remove", { alias: a.id });
                        } catch (e) {
                          toast.danger((e as Error).message);
                        }
                      }
                    },
                  },
                ])}
              />
            </div>
          )}
          <Field label="Alias address">
            <EmailInput required value={alias} onValueChange={setAlias} />
          </Field>
        </>
      )}
    </Editor>
  );
}

function Import({
  state,
  session,
  initial,
}: {
  state: State;
  session: Session;
  initial: string;
}) {
  const [address, setAddress] = useState(
      state.accounts.some((r) => r.address === initial && r.active)
        ? initial
        : session.email,
    ),
    [source, setSource] = useState(""),
    [password, setPassword] = useState(""),
    [folder, setFolder] = useState("Imported"),
    [username, setUsername] = useState(""),
    [secret, setSecret] = useState(""),
    [files, setFiles] = useState<File[]>([]),
    [busy, setBusy] = useState(false),
    [result, setResult] = useState(""),
    [error, setError] = useState("");
  const cache = useQueryClient();
  return (
    <form
      className="admin-stack"
      onSubmit={async (e) => {
        e.preventDefault();
        if (busy) return;
        setBusy(true);
        setResult("");
        setError("");
        try {
          if (
            !source &&
            (!files.length ||
              files.reduce((n, f) => n + f.size, 0) > 24 * 1024 * 1024)
          )
            throw Error("Choose up to 24 MiB of mail per batch.");
          const body = new FormData();
          Object.entries({
            action: "import",
            address,
            folder,
            ...(address !== session.email ? { password } : {}),
            ...(source ? { source, username, secret } : {}),
          }).forEach(([k, v]) => body.append(k, v));
          if (!source) files.forEach((f) => body.append("files", f));
          const r = await api<{ copied: number; skipped: number }>(
            "admin",
            body,
          );
          setResult(r.copied + " imported · " + r.skipped + " already present");
          setPassword("");
          setSecret("");
          setFiles([]);
          await cache.invalidateQueries({ queryKey: ["folders"] });
          await cache.invalidateQueries({ queryKey: ["messages"] });
        } catch (e) {
          setError((e as Error).message);
        } finally {
          setBusy(false);
        }
      }}
    >
      <strong>Destination</strong>
      <Field label="Destination mailbox">
        <Select
          options={options(state.accounts.map((a) => a.address))}
          value={address}
          onValueChange={(v) => {
            if (v) setAddress(v);
            setPassword("");
          }}
        />
      </Field>
      {address !== session.email && (
        <Field label="Destination password">
          <PasswordInput
            required
            purpose="current"
            value={password}
            onValueChange={setPassword}
          />
        </Field>
      )}
      <Field label="Destination folder">
        <Input
          required
          value={folder}
          onChange={(e) => setFolder(e.target.value)}
        />
      </Field>
      <strong>Source</strong>
      <Field label="Import from">
        <Select
          options={[
            { value: "files", label: "EML or mbox files" },
            ...options(state.sources),
          ]}
          value={source || "files"}
          onValueChange={(v) => {
            setSource(v && v !== "files" ? v : "");
            setSecret("");
          }}
        />
      </Field>
      {source ? (
        <>
          <Field label="Source username">
            <Input
              required
              value={username}
              onChange={(e) => setUsername(e.target.value)}
            />
          </Field>
          <Field label="Source password">
            <PasswordInput
              required
              purpose="current"
              value={secret}
              onValueChange={setSecret}
            />
          </Field>
          <Notice>
            IMAP folders are copied under the destination folder. The source is
            read-only.
          </Notice>
        </>
      ) : (
        <>
          <FileDrop
            multiple
            aria-label="Mail files"
            accept=".eml,.mbox"
            hint="EML or mbox · 24 MiB per batch"
            onFiles={(a, r) => {
              setError(r.length ? "Choose EML or mbox files." : "");
              setFiles([...files, ...a]);
            }}
          />
          {!!files.length && (
            <FileList>
              {files.map((f, i) => (
                <FileRow
                  key={i}
                  name={f.name}
                  size={f.size}
                  onRemove={() => setFiles(files.filter((_, j) => i !== j))}
                />
              ))}
            </FileList>
          )}
          {!state.sources.length && (
            <Notice>
              Set IMPORT_HOSTS in Docker to enable transfers from trusted IMAP
              servers.
            </Notice>
          )}
        </>
      )}
      {error && <Notice tone="danger">{error}</Notice>}
      {result && <Notice tone="success">{result}</Notice>}
      <Button
        type="submit"
        variant="primary"
        className="mail-primary"
        disabled={busy || (!source && !files.length)}
        icon={<FileDown />}
      >
        {busy ? "Importing…" : "Import mail"}
      </Button>
    </form>
  );
}
function Queue() {
  const q = useQuery({
    queryKey: ["admin", "queue"],
    queryFn: () => request<Queued[]>("queue"),
  });
  return (
    <DataTable
      selectable={false}
      id="delivery-queue"
      actions={defineActions<Queued>("queue", [
        {
          group: "manage",
          id: "retry",
          label: "Retry held message",
          icon: IconActivity,
          disabledReason: ([r]) =>
            r.nextRetry ? "A retry is already scheduled." : undefined,
          run: async ([r]) => {
            try {
              await request("queue-retry", { id: r.id });
              await q.refetch();
              toast.success("Retry scheduled");
            } catch (e) {
              toast.danger((e as Error).message);
            }
          },
        },
        {
          group: "manage",
          id: "copy",
          label: "Copy recipient",
          icon: IconCopy,
          run: ([r]) => navigator.clipboard.writeText(r.recipient || ""),
        },
      ])}
      label="Delivery queue"
      rows={q.data || []}
      getRowId={(r) => r.id}
      loading={q.isPending}
      emptyMessage="No queued messages"
      error={q.error?.message}
      toolbar={
        <>
          {
            <Button
              disabled={!q.data?.some((r) => !r.nextRetry)}
              onClick={async () => {
                try {
                  await request("queue-retry");
                  await q.refetch();
                  toast.success("Retry scheduled");
                } catch (e) {
                  toast.danger((e as Error).message);
                }
              }}
            >
              Retry all held
            </Button>
          }
          <Button
            variant="ghost"
            aria-label="Refresh queue"
            icon={<RefreshCw />}
            onClick={() => void q.refetch()}
          />
        </>
      }
      columns={qc.columns([
        qc.accessor("returnPath", {
          header: "Sender",
          priority: 1,
          cardRole: "title",
          cell: (c) => c.getValue() || "Delivery report",
        }),
        ...[
          qc.accessor("recipient", { header: "Recipient", priority: 1 }),
          qc.accessor("attempts", { header: "Attempts", width: 6 }),
        ],
        qc.accessor("size", {
          header: "Size",
          cell: (c) => formatBytes(c.getValue()),
          width: 6,
        }),
        qc.accessor("nextRetry", {
          header: "Next attempt",
          cell: (c) =>
            c.getValue() ? (
              new Date(c.getValue()!).toLocaleString()
            ) : (
              <Badge tone="warning">Held</Badge>
            ),
        }),
      ])}
    />
  );
}
const smtpFields = {
  SMTP2GO_API_KEY: "SMTP2GO API key",
  SMTP2GO_USERNAME: "SMTP username",
  SMTP2GO_PASSWORD: "SMTP password",
};
const oauthFields = {
  GOOGLE_CLIENT_ID: "Google client ID",
  GOOGLE_CLIENT_SECRET: "Google client secret",
  MICROSOFT_CLIENT_ID: "Microsoft 365 client ID",
  MICROSOFT_CLIENT_SECRET: "Microsoft 365 client secret",
};
const providerFields = {
  TYPESAFE_API_KEY: "Jev API key",
  OPENAI_API_KEY: "OpenAI Decisions API key",
};

type NativeProps = { state: State; refresh: () => Promise<void> };

const dnsProviders = [
  { value: "off", label: "Off" },
  { value: "godaddy", label: "GoDaddy" },
  { value: "cloudflare", label: "Cloudflare" },
];
function useDnsHost(zone: string) {
  return useQuery({
    queryKey: ["admin", "dns-detect", zone],
    enabled: !!zone,
    staleTime: 300000,
    retry: false,
    queryFn: () =>
      request<{ provider: string | null; nameservers: string[] }>(
        "dns-detect",
        { domain: zone },
      ),
  });
}
function DnsHost({
  zone,
  provider,
  onChange,
  busy,
}: {
  zone: string;
  provider?: string;
  onChange?: (v: string) => void;
  busy?: boolean;
}) {
  const lookup = useDnsHost(zone);
  const match = dnsProviders.find((p) => p.value === lookup.data?.provider);
  return (
    <div>
      <strong>DNS hosting · {zone}</strong>{" "}
      <div className="admin-actions">
        {lookup.isPending ? (
          <Spinner />
        ) : (
          <span>
            {lookup.isError
              ? "DNS lookup failed"
              : match?.label || "Unknown DNS provider"}
            {lookup.data?.nameservers.length
              ? " · " + lookup.data.nameservers.join(", ")
              : ""}
          </span>
        )}
        {match && provider !== match.value && onChange && (
          <Button
            type="button"
            disabled={busy}
            onClick={() => onChange(match.value)}
          >
            Use {match.label}
          </Button>
        )}
        <Button
          type="button"
          variant="ghost"
          disabled={lookup.isFetching}
          onClick={() => void lookup.refetch()}
        >
          Check again
        </Button>
      </div>
    </div>
  );
}
function DomainServices({
  state,
  provider,
  onChange,
  busy,
}: {
  state: State;
  provider: string;
  onChange: (value: string) => void;
  busy: boolean;
}) {
  const host = state.acme?.hostname || state.host;
  const zones = state.domains.map((d) => d.name);

  const zone = zones
    .filter((z) => host === z || host.endsWith("." + z))
    .sort((a, b) => b.length - a.length)[0];
  return (
    <>
      <strong>Mail certificate</strong>
      <FactList
        variant="rows"
        facts={[
          { label: "TLS hostname", value: host },
          { label: "Expires", value: state.acme?.expires || "Unavailable" },
        ]}
      />
      {!state.acme?.managed && (
        <Notice>
          Install the host renewal timer and enable the certificate mount to use
          automatic renewal.
        </Notice>
      )}
      {zone && (
        <DnsHost
          zone={zone}
          provider={provider}
          onChange={onChange}
          busy={busy}
        />
      )}{" "}
      <SettingRow
        label="Let’s Encrypt renewal"
        description={`Choose the DNS host for ${host}. Each renewal needs permission to update the challenge TXT record.`}
        control={
          <Select
            aria-label="Let’s Encrypt renewal"
            disabled={busy}
            options={dnsProviders}
            value={provider}
            onValueChange={(v) => onChange(v || "off")}
          />
        }
      />
      <Notice>
        Save a{" "}
        <a
          href="https://developer.godaddy.com/keys"
          target="_blank"
          rel="noreferrer"
        >
          GoDaddy personal access token
        </a>{" "}
        with DNS access or a{" "}
        <a
          href="https://dash.cloudflare.com/profile/api-tokens"
          target="_blank"
          rel="noreferrer"
        >
          Cloudflare token
        </a>{" "}
        with Zone Read and DNS Edit for the relevant zones. Domain setup uses
        these tokens to preview and publish DNS records.
      </Notice>
    </>
  );
}
function NativeSettings({
  state,
  refresh,
  fields,
  hosts = false,
  acme = false,
  oauth = false,
}: NativeProps & {
  fields: Record<string, string>;
  hosts?: boolean;
  acme?: boolean;
  oauth?: boolean;
}) {
  const cache = useQueryClient();
  const [changes, setChanges] = useState<Record<string, SecretValue>>({}),
    [provider, setProvider] = useState<string>(),
    [approved, setApproved] = useState<string[]>(),
    [redirect, setRedirect] = useState<string>(),
    [busy, setBusy] = useState(false),
    [error, setError] = useState("");
  const values: Record<string, string | null> = {};
  const managed = [
    ...Object.keys(fields),
    ...(acme ? ["ACME_PROVIDER"] : []),
    ...(hosts ? ["IMPORT_HOSTS"] : []),
    ...(oauth ? ["OAUTH_REDIRECT_URI"] : []),
  ];
  const callback =
    redirect ??
    (state.oauthRedirect || location.origin + "/api/oauth-callback");
  const overridden = managed.filter((name) => state.overrides?.includes(name));
  for (const [name, change] of Object.entries(changes)) {
    const patch = secretPatch(change);
    if (patch !== undefined) values[name] = patch ?? "";
  }
  if (provider !== undefined) values.ACME_PROVIDER = provider;
  if (approved) values.IMPORT_HOSTS = approved.join(",");
  if (
    oauth &&
    (redirect !== undefined ||
      (!state.oauthRedirect && Object.keys(values).length))
  )
    values.OAUTH_REDIRECT_URI = callback.trim();
  async function save(reset = false) {
    setBusy(true);
    setError("");
    try {
      if (reset) {
        if (
          !(await confirm({
            title: "Restore deployment settings?",
            description:
              "Saved changes in this section will be removed. Values from the server environment will apply immediately.",
            confirmLabel: "Restore",
            tone: "warning",
          }))
        )
          return;
      } else if (
        Object.values(changes).some((c) => c.action === "replace" && !c.value)
      ) {
        throw Error("Enter a replacement value or cancel the replacement.");
      }
      await request("settings-save", {
        values: reset
          ? Object.fromEntries(overridden.map((name) => [name, null]))
          : values,
      });
      setChanges({});
      setProvider(undefined);
      setApproved(undefined);
      setRedirect(undefined);
      await refresh();
      if (fields === providerFields)
        await Promise.all(
          ["session", "ai-mailbox", "ai-report"].map((k) =>
            cache.invalidateQueries({ queryKey: [k] }),
          ),
        );
      if (hosts || oauth)
        await cache.invalidateQueries({ queryKey: ["session"] });
      if (hosts) {
        await cache.invalidateQueries({ queryKey: ["sources"] });
      }
      toast.success("Settings saved");
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  }
  return (
    <form
      className="admin-stack"
      autoComplete="off"
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
    >
      {acme && (
        <DomainServices
          state={state}
          provider={provider ?? (state.acme?.provider || "off")}
          onChange={setProvider}
          busy={busy}
        />
      )}
      {oauth && (
        <SettingRow
          label="Redirect URI"
          description="Register this exact URI as a web redirect in Google Cloud or Microsoft Entra. Use HTTPS outside localhost."
          control={
            <UrlInput
              aria-label="Redirect URI"
              openable={false}
              requireTld={false}
              required
              disabled={busy}
              value={callback}
              onValueChange={setRedirect}
              trailing={
                <CopyButton
                  label="Copy redirect URI"
                  className="fa-input-btn"
                  value={callback}
                />
              }
            />
          }
        />
      )}
      {hosts && (
        <SettingRow
          label="Approved import and sync hosts"
          description="Enter a hostname and press Enter. Add a port for a nonstandard TLS connection."
          control={
            <TagInput
              aria-label="Approved import and sync hosts"
              value={approved ?? state.importHosts ?? []}
              onValueChange={setApproved}
              placeholder="imap.example.org"
              disabled={busy}
            />
          }
        />
      )}
      {Object.entries(fields).map(([name, label]) => (
        <SettingRow
          key={name}
          label={label}
          control={
            <SecretInput
              name={label}
              value={changes[name] ?? secretValue(!!state.credentials?.[name])}
              onValueChange={(value) =>
                setChanges((previous) => ({ ...previous, [name]: value }))
              }
              disabled={busy}
            />
          }
        />
      ))}
      {error && <Notice tone="danger">{error}</Notice>}
      <div className="admin-actions">
        <Button
          type="submit"
          variant="primary"
          className="mail-primary"
          disabled={busy || !Object.keys(values).length}
        >
          Save settings
        </Button>
        {!!overridden.length && (
          <Button
            type="button"
            variant="ghost"
            disabled={busy}
            onClick={() => void save(true)}
          >
            Restore deployment settings
          </Button>
        )}
      </div>
    </form>
  );
}

function ExternalDelivery({ state, refresh }: NativeProps) {
  const [busy, setBusy] = useState(false);
  async function change(next: boolean | null) {
    setBusy(true);
    try {
      if (
        !(await confirm({
          title:
            next === null
              ? "Restore the deployment delivery setting?"
              : next
                ? "Enable external delivery?"
                : "Pause external delivery?",
          description:
            next === false
              ? "Only local mail will be delivered."
              : "This applies to all mailboxes and can release queued mail.",
          confirmLabel: next === null ? "Restore" : next ? "Enable" : "Pause",
        }))
      )
        return;
      await request("settings-save", {
        values: { GLASS_OUTBOUND: next === null ? null : next ? "1" : "0" },
      });
      await refresh();
    } catch (e) {
      toast.danger((e as Error).message);
    } finally {
      setBusy(false);
    }
  }
  return (
    <SettingRow
      label="External delivery"
      description={
        state.sandbox
          ? "The sandbox delivers local mail only."
          : state.outbound
            ? "Mail can be sent to other domains."
            : "Local delivery only."
      }
      control={
        <div className="admin-line">
          {state.overrides?.includes("GLASS_OUTBOUND") && !state.sandbox && (
            <Button
              size="sm"
              variant="ghost"
              disabled={busy}
              onClick={() => void change(null)}
            >
              Restore default
            </Button>
          )}
          <Switch
            aria-label="External delivery"
            checked={!!state.outbound}
            disabled={busy || state.sandbox}
            onCheckedChange={(value) => void change(value)}
          />
        </div>
      }
    />
  );
}

type DnsPlan = {
  provider: string;
  zone: string;
  rows: {
    status: "present" | "missing" | "conflict";
    record: {
      name: string;
      type: string;
      content?: string;
      priority?: number;
      data?: Record<string, unknown>;
    };
  }[];
};
function DnsSetup({
  domain,
  state,
  scope = "hosting",
}: NativeProps & { domain: string; scope?: "hosting" | "smtp2go" }) {
  const lookup = useDnsHost(domain);
  const [selected, setSelected] = useState<string>();
  const [services, setServices] = useState(false);
  const [autodiscoverSrv, setAutodiscoverSrv] = useState(false);
  const provider =
    selected ??
    lookup.data?.provider ??
    (state.credentials?.GODADDY_PAT ? "godaddy" : "cloudflare");
  const options = dnsProviders.slice(1);
  const label = options.find((item) => item.value === provider)?.label;
  const configured =
    state.credentials?.[
      provider === "godaddy" ? "GODADDY_PAT" : "CLOUDFLARE_API_TOKEN"
    ];
  const [busy, setBusy] = useState(false);
  const group = scope === "hosting" && services ? "services" : scope;
  const [plan, setPlan] = useState<DnsPlan>();
  const [error, setError] = useState("");
  const active = plan?.provider === provider ? plan : undefined;
  const missing =
    active?.rows.filter((r) => r.status === "missing").length ?? 0;
  const conflict = active?.rows.some((r) => r.status === "conflict");
  function reset() {
    setPlan(undefined);
    setError("");
  }
  async function run(apply = false) {
    setBusy(true);
    setError("");
    const params = { domain, provider, scope: group, autodiscoverSrv };
    try {
      if (apply) {
        if (!active || !missing || conflict || state.sandbox) return;
        if (
          !(await confirm({
            title: "Publish DNS records for " + domain + "?",
            description:
              group === "services"
                ? "Create only the missing SRV records in " +
                  label +
                  ". Existing mail routing stays unchanged."
                : group === "hosting"
                  ? "Publishing MX can redirect incoming mail immediately. Existing records will be preserved."
                  : "Only the listed SMTP2GO CNAME records will be created. Incoming mail routing stays unchanged.",
            confirmLabel: "Publish records",
          }))
        )
          return;
        await request("dns-apply", { ...params, preview: active });
        toast.success(
          label + " accepted the records. Allow time for DNS propagation.",
        );
      }
      setPlan(await request<DnsPlan>("dns-preview", params));
    } catch (e) {
      setPlan(undefined);
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="admin-stack">
      <strong>
        {scope === "hosting" ? "Set up my domain" : "Sender verification"}
      </strong>
      <SettingRow
        label="DNS provider"
        description={
          lookup.data?.provider
            ? "Detected " +
              options.find((p) => p.value === lookup.data?.provider)?.label +
              " for " +
              domain
            : "Choose the provider hosting " + domain
        }
        control={
          <Select
            aria-label="DNS provider"
            options={options}
            value={provider}
            disabled={busy || lookup.isPending}
            onValueChange={(v) => {
              if (v) {
                reset();
                setSelected(v);
              }
            }}
          />
        }
      />
      {scope === "hosting" && (
        <>
          <SettingRow
            label="Mail services only"
            description="Publish SRV records without changing MX, SPF, DKIM, DMARC or aliases."
            control={
              <Switch
                aria-label="Mail services only"
                checked={services}
                disabled={busy}
                onCheckedChange={(v) => {
                  reset();
                  setServices(v);
                }}
              />
            }
          />
          <SettingRow
            label="Include Outlook Autodiscover SRV"
            description={
              "Enable only if https://" +
              state.host +
              "/autodiscover/autodiscover.xml works with trusted TLS on port 443."
            }
            control={
              <Switch
                aria-label="Include Outlook Autodiscover SRV"
                checked={autodiscoverSrv}
                disabled={busy}
                onCheckedChange={(v) => {
                  reset();
                  setAutodiscoverSrv(v);
                }}
              />
            }
          />
        </>
      )}
      {!configured && !lookup.isPending && (
        <Notice>
          Save a {label} token in Domain services to automate DNS setup.
        </Notice>
      )}
      <Button
        disabled={busy || lookup.isPending || !configured}
        onClick={() => void run()}
      >
        Preview {label} changes
      </Button>
      {error && <Notice tone="danger">{error}</Notice>}
      {active && (
        <>
          {active.rows.map(({ record: r, status: s }) => (
            <div key={r.type + r.name}>
              <div className="admin-line">
                <strong>
                  {r.type} · {r.name}
                </strong>
                <Badge>
                  {s === "missing"
                    ? "Create"
                    : s === "present"
                      ? "Already set"
                      : "Conflict"}
                </Badge>
              </div>
              <div className="admin-zone">
                {r.type === "SRV" && r.data
                  ? [
                      r.data.priority,
                      r.data.weight,
                      r.data.port,
                      r.data.target,
                    ].join(" ")
                  : [r.priority, r.content]
                      .filter((v) => v !== undefined)
                      .join(" ")}
              </div>
            </div>
          ))}
          {conflict ? (
            <Notice tone="warning">
              Review conflicting records in {label} before publishing. Glass DMS
              won’t replace them.
            </Notice>
          ) : missing && state.sandbox ? (
            <Notice>DNS publication is disabled in the sandbox.</Notice>
          ) : missing ? (
            <Button
              variant="primary"
              disabled={busy}
              onClick={() => void run(true)}
            >
              Publish {missing} missing records
            </Button>
          ) : (
            <Notice>All records are present.</Notice>
          )}
        </>
      )}
    </div>
  );
}
function Onboarding({
  state,
  refresh,
  adding,
  finish,
  cancel,
}: NativeProps & {
  adding: boolean;
  finish: (name: string) => void;
  cancel: () => void;
}) {
  const [name, setName] = useState(
      adding ? "" : (state.domains.find((d) => d.enabled)?.name ?? ""),
    ),
    [created, setCreated] = useState(false);
  const domain = state.domains.find((d) => d.name === name);
  return (
    <Wizard
      aria-label={adding ? "New domain" : "First-time setup"}
      footerStart={
        <Button variant="ghost" onClick={cancel}>
          {created ? "Close" : "Cancel"}
        </Button>
      }
      finishLabel={adding ? "Manage mailboxes" : "Finish setup"}
      steps={[
        {
          id: "domain",
          label: "Domain",
          content: (
            <div className="admin-stack">
              <strong>
                {adding ? "Add an accepted domain" : "Welcome to Glass DMS"}
              </strong>
              <Notice>
                {adding
                  ? "Adding a domain enables local receipt and DKIM signing. DNS is published separately."
                  : "Review your first domain on " +
                    state.host +
                    ". You can add more domains later."}
              </Notice>
              {adding ? (
                <Field label="Domain name">
                  <DomainInput
                    disabled={created}
                    value={name}
                    onValueChange={(v) => setName(v.trim().toLowerCase())}
                    placeholder="example.org"
                  />
                </Field>
              ) : (
                <Field label="Hosted domain">
                  <Select
                    value={name}
                    options={options(
                      state.domains.filter((d) => d.enabled).map((d) => d.name),
                    )}
                    onValueChange={(v) => setName(v || "")}
                  />
                </Field>
              )}
            </div>
          ),
          validate: async () => {
            if (!name) return "Enter a domain.";
            if (adding && !created) {
              if (domain) return "This domain is already hosted.";
              if (
                !(await confirm({
                  title: "Add " + name + "?",
                  description:
                    "The server will accept this domain immediately. Leaving the wizard afterwards keeps the domain.",
                  confirmLabel: "Add domain",
                }))
              )
                return false;
              await request("domain-add", { domain: name });
              setCreated(true);
            }
            await refresh();
          },
        },
        {
          id: "dns",
          label: "DNS & DKIM",
          content: domain && (
            <div className="admin-stack">
              <Notice>
                Review these records for {name}. Keep existing MX records until
                the mailboxes are ready.
              </Notice>
              <Records text={domain.zone} />
              <Connectivity domain={name} host={state.host} />
              <DnsSetup
                key={name}
                domain={name}
                state={state}
                refresh={refresh}
              />
            </div>
          ),
        },
        {
          id: "delivery",
          label: "Delivery",
          content: (
            <Delivery state={state} refresh={refresh} initialDomain={name} />
          ),
        },
        {
          id: "review",
          label: "Review",
          content: (
            <div className="admin-stack">
              <FactList
                variant="rows"
                facts={[
                  { label: "Domain", value: name },
                  { label: "DKIM", value: domain?.dkim },
                  {
                    label: "Route",
                    value: domain && routeLabel[domain.delivery],
                  },
                  {
                    label: "External delivery",
                    value: state.outbound ? "Enabled" : "Local only",
                  },
                ]}
              />
              <Notice>
                Create mailboxes and verify delivery before switching public MX
                records. Finishing does not publish DNS.
              </Notice>
            </div>
          ),
        },
      ]}
      onFinish={async () => {
        if (!adding) {
          await request("setup-complete");
          await refresh();
        }
        finish(name);
      }}
    />
  );
}
function Delivery({
  initialDomain,
  state,
  refresh,
}: {
  initialDomain: string;
  state: State;
  refresh: () => Promise<void>;
}) {
  const domain = initialDomain;
  const [sender, setSender] = useState<Sender>(),
    [busy, setBusy] = useState(false),
    [error, setError] = useState("");
  const selected = state.domains.find((d) => d.name === domain);
  const route = selected?.delivery;
  const other = route === "direct" ? "smtp2go" : "direct";
  const ready = state.smtpApi && state.smtpUser;
  async function call(action: string, mode?: string, fallback = false) {
    setBusy(true);
    setError("");
    try {
      if (mode) {
        if (
          !(await confirm({
            title:
              "Use " +
              routeLabel[mode] +
              (fallback
                ? " then " +
                  routeLabel[mode === "direct" ? "smtp2go" : "direct"]
                : " only") +
              "?",
            description:
              "This changes outgoing delivery for " +
              domain +
              " only. Local mail stays on this server.",
            confirmLabel: "Change delivery",
          }))
        )
          return;
        await request("route", { domain, mode, fallback });
        await refresh();
        toast.success("Delivery route updated");
      } else {
        if (
          action === "smtp-add" &&
          !(await confirm({
            title: "Register " + domain + " with SMTP2GO?",
            confirmLabel: "Register",
          }))
        )
          return;
        setSender(await request<Sender>(action, { domain }));
      }
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="admin-stack">
      {route && (
        <>
          <SettingRow
            label="First choice"
            description={domain}
            control={
              <Select
                aria-label="First choice"
                disabled={busy}
                value={route}
                options={Object.entries(routeLabel).map(([value, label]) => ({
                  value,
                  label,
                  disabled: value === "smtp2go" && !ready,
                }))}
                onValueChange={(v) => {
                  if (v && v !== route)
                    void call("route", v, !!selected?.fallback);
                }}
              />
            }
          />
          <SettingRow
            label={"Fall back to " + routeLabel[other]}
            description="Try the second route only if the first connection is unavailable, before submitting any mail."
            control={
              <Switch
                aria-label="Enable fallback"
                checked={!!selected?.fallback}
                disabled={busy || (!ready && !selected?.fallback)}
                onCheckedChange={(v) => void call("route", route, v)}
              />
            }
          />
        </>
      )}
      {!state.outbound && (
        <Notice>External delivery is paused for the server.</Notice>
      )}
      <Notice>
        SMTP2GO requires SMTP credentials and a verified DKIM selector and
        return path for this domain. Other domains keep their own delivery
        routes.
      </Notice>
      <div className="admin-actions">
        {[
          ["smtp-view", "Check status"],
          ["smtp-add", "Register"],
          ["smtp-verify", "Verify DNS"],
        ].map(([action, label]) => (
          <Button
            key={action}
            disabled={busy || !state.smtpApi || !domain}
            onClick={() => void call(action)}
          >
            {label}
          </Button>
        ))}
      </div>
      {error && <Notice tone="danger">{error}</Notice>}
      {sender && (
        <>
          <div>
            {status(
              sender.verified,
              "Verified",
              sender.registered ? "Pending verification" : "Unregistered",
            )}
          </div>
          {sender.records.length > 0 && (
            <DnsSetup
              key={domain}
              scope="smtp2go"
              domain={domain}
              state={state}
              refresh={refresh}
            />
          )}
          {sender.records.length > 0 && (
            <Records text={sender.records.join("\n")} />
          )}
        </>
      )}
    </div>
  );
}
function Connectivity({ domain, host }: { domain: string; host: string }) {
  const [pop, setPop] = useState(false);
  const [legacy, setLegacy] = useState(false);
  const ports =
    "25,465,587,993" +
    (pop ? ",995" : "") +
    (legacy ? ",143" + (pop ? ",110" : "") : "");
  if (![domain, host].every((name) => /^[a-z0-9][a-z0-9.-]*$/i.test(name)))
    return <Notice>Configure a public DNS hostname first.</Notice>;
  const command =
    "python3 scripts/check_public_mail.py --domain " +
    domain +
    " --host " +
    host +
    " --services " +
    ports;
  return (
    <div className="admin-stack">
      <strong>External mail check</strong>
      <Notice>
        Run this from a trusted Glass DMS checkout outside your network. It
        checks public MX records, SMTP delivery on 25, submission on 465 and
        587, and IMAP on 993. Each service must answer with a valid TLS
        certificate for {host}.
      </Notice>
      <SettingRow
        label="Include POP3"
        description="Check port 995"
        control={
          <Switch
            aria-label="Include POP3"
            checked={pop}
            onCheckedChange={setPop}
          />
        }
      />
      <SettingRow
        label="Include older client ports"
        description={
          pop
            ? "Check IMAP on 143 and POP3 on 110 with TLS upgrade"
            : "Check IMAP on 143 with STARTTLS"
        }
        control={
          <Switch
            aria-label="Include older client ports"
            checked={legacy}
            onCheckedChange={setLegacy}
          />
        }
      />
      <code style={{ overflowWrap: "anywhere" }}>{command}</code>
      <CopyButton value={command} showLabel label="Copy check command" />
      <small>
        Run after publishing MX. Results appear in your terminal. This check
        does not change forwarding, sign in or send messages.
      </small>
    </div>
  );
}

function Records({ text }: { text: string }) {
  return (
    <>
      <div className="admin-line">
        <strong>DNS records</strong>
        <CopyButton showLabel label="Copy records" value={text} />
      </div>
      <pre className="admin-zone">{text}</pre>
    </>
  );
}
type AccountChange = {
  row: Account | Login;
  action: "disable" | "enable" | "delete";
};

function accountActions<T extends Account | Login>(
  kind: string,
  session: Session,
  accounts: Account[],
  choose: (change: AccountChange) => void,
  reset: (row: Account | Login) => void,
  edit: (id: string) => void,
  extra: Parameters<typeof defineActions<T>>[1] = [],
) {
  const protectedReason = ([row]: readonly T[]) => {
    if (row.address === session.email || row.address === session.primaryEmail)
      return "You can’t change your own account here.";
    if (row.role === "Admin") return "Revoke administrator access first.";
  };
  return defineActions<T>(kind, [
    {
      id: "edit",
      label: kind === "sign-in" ? "Edit access" : "Mailbox settings",
      group: "manage",
      icon: IconKey,
      disabledReason: ([r]) =>
        kind === "mailbox" && r.role !== "User" && r.address !== session.email
          ? "This administrator is protected."
          : undefined,
      run: ([r]) => edit((kind === "sign-in" ? "access:" : "") + r.id),
    },
    {
      id: "copy-address",
      label: "Copy address",
      icon: IconCopy,
      group: "organise",
      run: ([r]) => navigator.clipboard.writeText(r.address),
    },
    ...extra,
    {
      id: "password",
      label: "Reset password",
      icon: IconKey,
      group: "manage",
      disabledReason: ([row]) =>
        row.address === session.email || row.address === session.primaryEmail
          ? "Change your own password in Settings → Password."
          : undefined,
      run: ([row]) => reset(row),
    },

    {
      id: "state",
      icon: IconPower,
      group: "manage",
      label: ([row]) => (row.disabled ? "Enable" : "Disable"),
      disabledReason: protectedReason,
      run: ([row]) =>
        choose({ row, action: row.disabled ? "enable" : "disable" }),
    },
    {
      id: "delete",
      group: "danger",
      label: "Delete",
      icon: IconTrash,
      disabledReason: (rows) =>
        protectedReason(rows) ||
        (accounts.some(
          (a) => a.owner === rows[0].address && a.address !== a.owner,
        ) &&
          "Delete this user’s hosted mailboxes first."),
      run: ([row]) => choose({ row, action: "delete" }),
    },
  ]);
}

function ResetPassword({
  row,
  close,
}: {
  row: Account | Login;
  close: () => void;
}) {
  const [current, setCurrent] = useState(""),
    [password, setPassword] = useState(""),
    [repeat, setRepeat] = useState("");
  return (
    <Editor
      title="Reset password"
      close={close}
      submit="Reset password"
      save={async () => {
        if (!current) throw Error("Enter your administrator password.");
        if ([...password].length < 12)
          throw Error("Use at least 12 characters.");
        if (password !== repeat) throw Error("The new passwords don’t match.");
        await request("password", {
          id: row.id,
          password,
          currentPassword: current,
        });
        toast.success("Password reset for " + row.address);
      }}
    >
      <Notice tone="warning">
        This signs <strong>{row.address}</strong> out of Glass Mail. They may
        need to reconnect linked mailboxes. Existing messages and access
        permissions are preserved.
      </Notice>
      <Field label="Your administrator password">
        <PasswordInput
          required
          purpose="current"
          value={current}
          onValueChange={setCurrent}
        />
      </Field>
      <Field label="New password" hint="At least 12 characters.">
        <PasswordInput
          required
          minLength={12}
          purpose="new"
          value={password}
          onValueChange={setPassword}
        />
      </Field>
      <Field label="Confirm new password">
        <PasswordInput
          required
          purpose="new"
          value={repeat}
          onValueChange={setRepeat}
        />
      </Field>
    </Editor>
  );
}

function ChangeAccount({
  change: { row, action },
  close,
  refresh,
}: {
  change: AccountChange;
  close: () => void;
  refresh: () => Promise<void>;
}) {
  const [typed, setTyped] = useState(""),
    [invalid, setInvalid] = useState(false);
  const verb =
    action === "delete"
      ? "Delete"
      : action === "disable"
        ? "Disable"
        : "Enable";
  const ownsLogin = "hosted" in row || row.login;
  const description =
    action === "delete"
      ? "This permanently removes the account and its local mail and settings. Mail stored at external providers is kept."
      : action === "disable"
        ? ownsLogin
          ? "Sign-in and delivery for this user’s hosted mailboxes will stop. Existing mail is kept."
          : "Mailbox access and delivery will stop. Existing mail is kept."
        : "Access and delivery will resume where domain and owner permissions allow.";
  return (
    <AlertDialog
      open
      onOpenChange={(open) => {
        if (!open) close();
      }}
      title={verb + " " + row.address + "?"}
      description={description}
      confirmLabel={verb}
      tone={
        action === "delete"
          ? "danger"
          : action === "disable"
            ? "warning"
            : "default"
      }
      onConfirm={async () => {
        if (action === "delete" && typed !== row.address) {
          setInvalid(true);
          return false;
        }
        await request("account-" + action, {
          id: row.id,
          ...(action === "delete" ? { confirm: typed } : {}),
        });
        await refresh().catch(() =>
          toast.danger("Account updated. Refresh the list to see changes."),
        );
      }}
    >
      {action === "delete" && (
        <Field
          label="Confirm email address"
          hint={"Type " + row.address + " to delete."}
          error={invalid ? "The address must match exactly." : undefined}
        >
          <Input
            autoComplete="off"
            autoCapitalize="none"
            spellCheck={false}
            value={typed}
            onChange={(e) => {
              setTyped(e.target.value);
              setInvalid(false);
            }}
          />
        </Field>
      )}
    </AlertDialog>
  );
}

export default function Admin({
  session,
  close,
}: {
  session: Session;
  close: () => void;
}) {
  const q = useQuery({
    queryKey: ["admin", "summary", session.identity],
    queryFn: () => request<State>("summary"),
    staleTime: 0,
  });
  const cache = useQueryClient();
  const navigate = useNavigate();
  const hash = useLocation({ select: (l) => l.hash });
  const chosen = [
    "setup",
    "new-domain",
    "domains",
    "accounts",
    "signins",
    "import",
    "domain-services",
    "delivery",
    "queue",
    "activity",
    "oauth",
    "analysis",
    "server",
  ].includes(hash)
    ? hash
    : "";
  function setSection(next: string) {
    setSearch("");
    void navigate({ to: "/admin", hash: next, hashScrollIntoView: false });
  }
  const [importAddress, setImportAddress] = useState("");
  const [editor, setEditor] = useState(""),
    [domain, setDomain] = useState(""),
    [domainTab, setDomainTab] = useState("dns"),
    [relay, setRelay] = useState(false),
    [search, setSearch] = useState("");
  const state = q.data;
  const section =
    chosen || (state?.setupComplete === false ? "setup" : "domains");
  const [change, setChange] = useState<AccountChange>();
  const [reset, setReset] = useState<Account | Login>();
  const actions = state
    ? {
        users: accountActions<Login>(
          "sign-in",
          session,
          state.accounts,
          setChange,
          setReset,
          setEditor,
        ),
        mail: accountActions<Account>(
          "mailbox",
          session,
          state.accounts,
          setChange,
          setReset,
          setEditor,
          [
            {
              id: "import",
              label: "Import mail",
              group: "open",
              icon: IconActivity,
              disabledReason: ([r]) =>
                !r.active ? "Enable this mailbox first." : undefined,
              run: ([r]) => {
                setImportAddress(r.address);
                setSection("import");
              },
            },
            {
              id: "role",
              label: ([r]) =>
                r.role === "Admin"
                  ? "Revoke administrator access"
                  : "Grant administrator access",
              group: "manage",
              icon: IconKey,
              disabledReason: ([r]) =>
                r.login === false
                  ? "This mailbox has no sign-in."
                  : r.address === session.email ||
                      r.address === session.primaryEmail
                    ? "You can’t change your own role."
                    : r.role !== "Admin" && !r.active
                      ? "Enable this mailbox first."
                      : undefined,
              run: ([r]) => changeRole(r),
            },
          ],
        ),
      }
    : undefined;
  async function refresh() {
    await q.refetch({ throwOnError: true });
  }
  const selected = state?.domains.find((d) => d.name === domain);
  function openDomain(d: Domain, tab = "dns") {
    setDomain(d.name);
    setDomainTab(tab);
  }
  const domainActions = defineActions<Domain>("hosted-domain", [
    {
      group: "manage",
      id: "dns",
      label: "DNS & DKIM",
      icon: IconKey,
      run: ([d]) => openDomain(d),
    },
    {
      group: "manage",
      id: "connectivity",
      label: "External mail check",
      icon: IconActivity,
      run: ([d]) => openDomain(d, "connectivity"),
    },
    {
      group: "manage",
      id: "delivery",
      label: "Delivery priorities",
      icon: IconSend,
      run: ([d]) => openDomain(d, "delivery"),
    },
    {
      group: "manage",
      id: "logo",
      label: "Sender logo",
      icon: IconImage,
      run: ([d]) => openDomain(d, "logo"),
    },
    {
      group: "manage",
      id: "state",
      label: ([d]) => (d.enabled ? "Disable" : "Enable"),
      icon: IconPower,
      disabledReason: ([d]) =>
        session.email.toLowerCase().endsWith("@" + d.name)
          ? "Your active domain is protected."
          : undefined,
      run: ([d]) => void toggle(d),
    },
  ]);
  const domainColumn = dc.accessor("name", {
    header: "Domain",
    priority: 1,
    cardRole: "title",
    width: 12,
    cell: ({ row }) => (
      <Button
        size="sm"
        variant="ghost"
        onClick={() =>
          openDomain(row.original, section === "delivery" ? "delivery" : "dns")
        }
      >
        {row.original.name}
      </Button>
    ),
  });
  const primaryColumn = dc.accessor("delivery", {
    header: "1 · Primary",
    priority: 1,
    width: 9,
    cell: (c) => routeLabel[c.getValue()],
  });
  const fallbackColumn = dc.accessor("fallback", {
    header: "2 · Fallback",
    priority: 1,
    width: 9,
    cell: (c) => (c.getValue() ? routeLabel[c.getValue()!] : "Off"),
  });
  const enabled = state?.domains.filter((d) => d.enabled) || [];
  const account = state?.accounts.find((a) => a.id === editor);
  const login = state?.users?.find((u) => "access:" + u.id === editor);
  async function changeRole(account: Account) {
    const grant = account.role !== "Admin";
    if (
      !(await confirm({
        title:
          (grant
            ? "Grant administrator access to "
            : "Remove administrator access from ") +
          account.address +
          "?",
        description: grant
          ? "This mailbox will be able to manage accounts, credentials, domains and delivery for the entire server."
          : "Server administration will no longer be available to this mailbox.",
        confirmLabel: grant ? "Grant access" : "Remove access",
        tone: "warning",
      }))
    )
      return;
    try {
      await request("account-role", { id: account.id, admin: grant });
      await refresh();
      toast.success("Administrator access updated");
    } catch (e) {
      toast.danger((e as Error).message);
    }
  }
  async function toggle(d: Domain) {
    const verb = d.enabled ? "Disable" : "Enable";
    if (
      !(await confirm({
        title: verb + " " + d.name + "?",
        description: d.enabled
          ? "Incoming mail for this domain will no longer be accepted."
          : "The server will accept mail for this domain.",
        tone: d.enabled ? "warning" : "default",
        confirmLabel: verb,
      }))
    )
      return;
    try {
      await request("domain-state", { domain: d.name, enabled: !d.enabled });
      await refresh();
      toast.success("Updated " + d.name);
    } catch (e) {
      toast.danger((e as Error).message);
    }
  }
  const filter = (value: string) =>
    value.toLowerCase().includes(search.toLowerCase().trim());
  const mailboxes = (state?.accounts ?? []).filter((a) =>
    filter(
      [
        a.address,
        a.description,
        a.owner,
        ...a.aliases.map((x) => x.address),
      ].join(" "),
    ),
  );
  const mailboxDomain = (a: Account) =>
    a.address.slice(a.address.lastIndexOf("@") + 1).toLowerCase();
  const counts = new Map<string, number>();
  for (const mailbox of mailboxes) {
    const domain = mailboxDomain(mailbox);
    counts.set(domain, (counts.get(domain) ?? 0) + 1);
  }
  const mailboxGroups = Array.from(counts, ([id, count]) => ({
    id,
    label: id,
    count,
  })).sort((a, b) => a.id.localeCompare(b.id));
  const controls = (kind: string, disabled = false) => (
    <div className="admin-actions">
      <SearchField
        aria-label={
          kind === "mailbox" ? "Search mailboxes" : "Search " + kind + "s"
        }
        placeholder="Search"
        value={search}
        onChange={(e) => setSearch(e.target.value)}
        onClear={() => setSearch("")}
      />
      <Button
        size="sm"
        variant="primary"
        className="mail-primary"
        icon={<Plus />}
        disabled={disabled}
        onClick={() =>
          kind === "domain"
            ? setSection("new-domain")
            : setEditor("new-" + kind)
        }
      >
        New {kind}
      </Button>
    </div>
  );
  const sections: SettingsSection[] = state
    ? [
        {
          label: section === "new-domain" ? "New domain" : "Setup",
          value: section === "new-domain" ? "new-domain" : "setup",
          icon: <Server />,
          layout: "wide",
          content: (
            <Onboarding
              key={section}
              state={state}
              refresh={refresh}
              adding={section === "new-domain"}
              finish={() => {
                setSection("accounts");
              }}
              cancel={() => setSection("domains")}
            />
          ),
        },
        {
          label: "Domains",
          value: "domains",
          icon: <Globe />,
          layout: "fill",
          content: (
            <DataTable
              selectable={false}
              id="mail-domains"
              actions={domainActions}
              onRowOpen={(d) => openDomain(d)}
              label="Accepted domains"
              rows={state.domains.filter((d) => filter(d.name))}
              getRowId={(d) => d.id}
              toolbar={controls("domain")}
              emptyMessage="No domains found"
              columns={dc.columns([
                domainColumn,
                primaryColumn,
                fallbackColumn,
                dc.accessor("enabled", {
                  header: "Incoming mail",
                  width: 9,
                  priority: 1,
                  cardRole: "status",
                  cell: (c) => status(c.getValue(), "Accepted", "Disabled"),
                }),
                dc.accessor("dkim", { header: "DKIM", width: 8 }),
              ])}
            />
          ),
        },
        ...[
          {
            label: "Users and access",
            value: "signins",
            icon: <KeyRound />,
            layout: "fill" as const,
            content: (
              <DataTable
                selectable={false}
                id="mail-signins"
                onRowOpen={(r) => setEditor("access:" + r.id)}
                actions={actions?.users}
                label="Sign-in accounts"
                rows={(state.users ?? []).filter((u) =>
                  filter([u.address, u.description, ...u.domains].join(" ")),
                )}
                getRowId={(u) => u.id}
                toolbar={controls("sign-in")}
                emptyMessage="No sign-ins found"
                columns={uc.columns([
                  uc.accessor("address", {
                    header: "Sign-in email",
                    priority: 1,
                    width: 15,
                    cardRole: "title",
                  }),
                  uc.accessor("disabled", {
                    header: "Sign-in",
                    priority: 1,
                    width: 7,
                    cell: (c) => status(!c.getValue(), "Enabled", "Disabled"),
                  }),
                  uc.accessor("description", { header: "Name", width: 9 }),
                  uc.accessor("hosted", {
                    header: "Sign-in type",
                    width: 10,
                    cell: (c) =>
                      c.getValue() ? "Primary mailbox" : "Independent",
                  }),
                  uc.accessor("domains", {
                    header: "Hosted domains",
                    width: 14,
                    cell: (c) => c.getValue().join(", ") || "None",
                  }),
                  uc.display({
                    id: "access",
                    header: "Manage",
                    priority: 1,
                    width: 7,
                    cell: ({ row }) => (
                      <Button
                        size="sm"
                        variant="ghost"
                        icon={<Settings2 />}
                        aria-label={"Edit access for " + row.original.address}
                        onClick={() => setEditor("access:" + row.original.id)}
                      >
                        Access
                      </Button>
                    ),
                  }),
                ])}
              />
            ),
          },
        ],
        {
          label: "Hosted mailboxes",
          value: "accounts",
          icon: <Users />,
          layout: "fill",
          content: (
            <DataTable
              selectable={false}
              id="mail-accounts"
              onRowOpen={(r) => {
                if (r.role === "User" || r.address === session.email)
                  setEditor(r.id);
              }}
              actions={actions?.mail}
              label="Mail accounts"
              rows={mailboxes}
              grouping={{ groupOf: mailboxDomain, groups: mailboxGroups }}
              getRowId={(a) => a.id}
              toolbar={controls("mailbox", !enabled.length)}
              emptyMessage="No mailboxes found"
              columns={ac.columns([
                ac.accessor("address", {
                  header: "Address",
                  priority: 1,
                  width: 15,
                  cardRole: "title",
                }),
                ...[
                  ac.accessor("owner", {
                    header: "Owner",
                    width: 12,
                    cell: ({ row }) =>
                      row.original.login ? "Primary" : row.original.owner,
                  }),
                  ac.accessor("disabled", {
                    header: "Account",
                    priority: 1,
                    width: 7,
                    cell: (c) => status(!c.getValue(), "Enabled", "Disabled"),
                  }),
                  ac.accessor("active", {
                    header: "Delivery",
                    width: 8,
                    cell: (c) => status(!!c.getValue(), "Active", "Disabled"),
                  }),
                ],
                ac.accessor("role", {
                  header: "Role",
                  width: 6,
                  cell: (c) => (
                    <Badge
                      tone={c.getValue() === "Admin" ? "accent" : "neutral"}
                    >
                      {c.getValue()}
                    </Badge>
                  ),
                }),
                ...[
                  ac.display({
                    id: "admin-access",
                    header: "Administrator",
                    width: 9,
                    priority: 1,
                    cell: ({ row }) => {
                      const a = row.original;
                      if (a.login === false) return "—";
                      if (
                        a.address === session.email ||
                        a.address === session.primaryEmail
                      )
                        return <Badge>Current user</Badge>;
                      return (
                        <Button
                          size="sm"
                          variant="ghost"
                          disabled={a.role !== "Admin" && !a.active}
                          aria-label={
                            (a.role === "Admin"
                              ? "Revoke administrator access for "
                              : "Grant administrator access to ") + a.address
                          }
                          onClick={() => void changeRole(a)}
                        >
                          {a.role === "Admin" ? "Revoke" : "Grant"}
                        </Button>
                      );
                    },
                  }),
                ],
                ac.accessor("used", {
                  header: "Storage",
                  width: 10,
                  cell: ({ row }) =>
                    formatBytes(row.original.used) +
                    (row.original.quota
                      ? " / " + formatBytes(row.original.quota)
                      : ""),
                }),
                ac.display({
                  id: "manage",
                  header: "Manage",
                  priority: 1,
                  width: 7,
                  cell: ({ row }) =>
                    row.original.role === "User" ||
                    row.original.address === session.email ? (
                      <Button
                        size="sm"
                        variant="ghost"
                        icon={<Settings2 />}
                        aria-label={"Manage " + row.original.address}
                        onClick={() => setEditor(row.original.id)}
                      >
                        {row.original.role === "Admin" ? "Aliases" : "Edit"}
                      </Button>
                    ) : (
                      <Badge>Protected</Badge>
                    ),
                }),
              ])}
            />
          ),
        },
        {
          label: "Import",
          value: "import",
          icon: <FileDown />,
          content: (
            <Import state={state} session={session} initial={importAddress} />
          ),
        },
        {
          label: "Domain services",
          value: "domain-services",
          icon: <Globe />,
          layout: "wide",
          content: (
            <NativeSettings
              key="domain-services"
              state={state}
              refresh={refresh}
              fields={{
                GODADDY_PAT: "GoDaddy personal access token",
                CLOUDFLARE_API_TOKEN: "Cloudflare API token",
              }}
              acme
            />
          ),
        },
        {
          label: "Message analysis",
          value: "analysis",
          icon: <ShieldCheck />,
          layout: "wide",
          content: (
            <Analysis identity={session.identity}>
              <NativeSettings
                key="analysis"
                state={state}
                refresh={refresh}
                fields={providerFields}
              />
            </Analysis>
          ),
        },
        {
          label: "Delivery",
          value: "delivery",
          icon: <Send />,
          layout: "fill",
          content: (
            <div className="admin-delivery">
              <ExternalDelivery state={state} refresh={refresh} />
              <SettingRow
                label="SMTP2GO"
                description={
                  state.smtpApi && state.smtpUser
                    ? "API and SMTP credentials configured"
                    : "Set credentials before enabling the relay for a domain."
                }
                control={
                  <Button onClick={() => setRelay(true)}>
                    Configure relay
                  </Button>
                }
              />
              <DataTable
                selectable={false}
                id="delivery-priorities"
                rows={state.domains.filter((d) => filter(d.name))}
                getRowId={(d) => d.id}
                toolbar={
                  <SearchField
                    aria-label="Search sender domains"
                    placeholder="Search sender domains"
                    value={search}
                    onChange={(e) => setSearch(e.target.value)}
                    onClear={() => setSearch("")}
                  />
                }
                label="Delivery priorities"
                actions={domainActions}
                onRowOpen={(d) => openDomain(d, "delivery")}
                emptyMessage={
                  search
                    ? "No matching domains"
                    : "Add a domain to configure delivery"
                }
                columns={dc.columns([
                  domainColumn,
                  primaryColumn,
                  fallbackColumn,
                  dc.display({
                    id: "state",
                    header: "Status",
                    priority: 1,
                    cell: ({ row }) =>
                      status(
                        row.original.enabled && !!state.outbound,
                        "Enabled",
                        row.original.enabled ? "Paused" : "Disabled",
                      ),
                  }),
                ])}
              />
            </div>
          ),
        },
        {
          label: "Queue",
          value: "queue",
          icon: <ListClock />,
          layout: "fill",
          content: <Queue />,
        },
        ...[
          {
            label: "Activity",
            value: "activity",
            layout: "fill" as const,
            icon: <IconActivity />,
            content: <Activity identity={session.identity} />,
          },
          {
            label: "Mailbox OAuth",
            value: "oauth",
            icon: <ShieldCheck />,
            layout: "wide" as const,
            content: (
              <NativeSettings
                key="oauth"
                state={state}
                refresh={refresh}
                fields={oauthFields}
                oauth
              />
            ),
          },
        ],
        {
          label: "Server settings",
          layout: "wide",
          value: "server",
          icon: <Settings2 />,
          content: (
            <div className="admin-stack">
              <NativeSettings
                key="hosts"
                state={state}
                refresh={refresh}
                fields={{}}
                hosts
              />
              <strong>Mail authentication</strong>
              <FactList
                variant="rows"
                facts={[
                  {
                    label: "SPF · envelope",
                    value: ruleText(state.auth.spfFromVerify),
                  },
                  { label: "DKIM", value: ruleText(state.auth.dkimVerify) },
                  { label: "DMARC", value: ruleText(state.auth.dmarcVerify) },
                  { label: "DKIM signing", value: ruleText(state.signing) },
                ]}
              />
            </div>
          ),
        },
      ]
    : [
        {
          value: "domains",
          label: "Server",
          icon: <Server />,
          content: q.isPending ? (
            <Spinner />
          ) : (
            <Notice tone="danger">{q.error?.message}</Notice>
          ),
        },
      ];
  useTabTitle(
    (sections.find((s) => s.value === section)?.label || "Server") +
      " – Administration",
  );
  return (
    <>
      <main className="admin-panel" aria-label="Administration">
        <header>
          <Shield />
          <div>
            <strong>Glass DMS</strong>
            <small>{state?.host}</small>
          </div>
          <Button
            variant="ghost"
            icon={<RefreshCw />}
            disabled={q.isFetching}
            onClick={() => {
              if (section === "queue")
                void cache.invalidateQueries({ queryKey: ["admin", "queue"] });
              else if (section === "activity")
                void cache.invalidateQueries({
                  queryKey: ["admin", "activity", session.identity],
                });
              else void q.refetch();
            }}
          >
            Refresh
          </Button>
          <Button onClick={close}>Back to Mail</Button>
        </header>
        <SettingsSections
          label="Administration"
          section={state ? section : "domains"}
          onSectionChange={(v) => {
            setImportAddress("");
            setSection(v);
          }}
          sections={sections}
        />
      </main>
      {state && selected && (
        <SettingsDialog
          open
          key={selected.name}
          title={selected.name}
          subtitle="Domain settings"
          icon={<Globe />}
          section={domainTab}
          onSectionChange={setDomainTab}
          onOpenChange={(v) => {
            if (!v) setDomain("");
          }}
          footer={<Button onClick={() => setDomain("")}>Done</Button>}
          sections={[
            {
              label: "External mail check",
              value: "connectivity",
              icon: <IconActivity />,
              content: (
                <Connectivity domain={selected.name} host={state.host} />
              ),
            },
            {
              label: "DNS & DKIM",
              value: "dns",
              icon: <KeyRound />,
              content: (
                <div className="admin-stack">
                  <DnsHost zone={selected.name} />{" "}
                  <FactList
                    variant="rows"
                    facts={[
                      { label: "DKIM management", value: selected.dkim },
                      {
                        label: "Outgoing mail",
                        value: routeLabel[selected.delivery],
                      },
                      ...state.keys
                        .filter((k) => k.domainId === selected.id)
                        .map((k) => ({
                          label: k.selector,
                          value: (
                            <Badge
                              tone={
                                k.stage === "active" ? "success" : "neutral"
                              }
                            >
                              {k.stage}
                            </Badge>
                          ),
                        })),
                    ]}
                  />
                  <Notice>
                    Publish these records with your DNS provider. They show the
                    server configuration. Verify them with your DNS provider.
                  </Notice>
                  <Records text={selected.zone || ""} />
                  {selected.enabled && (
                    <DnsSetup
                      key={selected.name}
                      domain={selected.name}
                      state={state}
                      refresh={refresh}
                    />
                  )}
                </div>
              ),
            },
            {
              label: "Delivery",
              value: "delivery",
              icon: <Send />,
              content: (
                <Delivery
                  state={state}
                  refresh={refresh}
                  initialDomain={selected.name}
                />
              ),
            },
            {
              label: "Sender logo",
              value: "logo",
              icon: <Globe />,
              content: <BimiRecord domain={selected.name} />,
            },
          ]}
        />
      )}
      {state && relay && (
        <Dialog.Root open onOpenChange={setRelay}>
          <Dialog.Popup size="md">
            <Dialog.Header title="SMTP2GO credentials" />
            <Dialog.Body>
              <NativeSettings
                key="smtp"
                fields={smtpFields}
                refresh={refresh}
                state={state}
              />
            </Dialog.Body>
            <Dialog.Footer>
              <Button onClick={() => setRelay(false)}>Done</Button>
            </Dialog.Footer>
          </Dialog.Popup>
        </Dialog.Root>
      )}
      {reset && <ResetPassword row={reset} close={() => setReset(undefined)} />}
      {change && (
        <ChangeAccount
          change={change}
          close={() => setChange(undefined)}
          refresh={refresh}
        />
      )}
      {state && (login || editor === "new-sign-in") && (
        <LoginEditor
          user={login}
          state={state}
          close={() => setEditor("")}
          update={refresh}
        />
      )}
      {(account || editor === "new-mailbox") && (
        <MailboxEditor
          accounts={state?.accounts ?? []}
          account={account}
          domains={enabled}
          update={refresh}
          close={() => setEditor("")}
        />
      )}
    </>
  );
}
