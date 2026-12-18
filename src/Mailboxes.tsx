import { DavSettings } from "./DavSettings";
import { CalendarDays } from "lucide-react";
import { EmailInput } from "glass-ux/email-field";
import { behaviourSections } from "./Behaviour";
import { DataTable, createDataTableColumns } from "glass-ux/data-table";
import { Badge } from "glass-ux/badge";
import { Dialog, SettingsDialog, type SettingsSection } from "glass-ux/dialog";
import { defineActions } from "glass-ux/actions";
import { IconSettings, IconLinkOff, IconArrowRight } from "glass-ux/icons";
import { toast } from "glass-ux/toast";
import { Spinner } from "glass-ux/spinner";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  Plus,
  Contact,
  MonitorSmartphone,
  Settings2,
  ArrowRight,
  ArrowRightLeft,
  Download,
  RefreshCw,
  Mailbox as MailboxIcon,
} from "lucide-react";
import { MailboxSettings } from "./MailboxSettings";
import { Sources } from "./Sources";
import { FactList } from "glass-ux/fact-list";

import { LoginFlow, loginProvider } from "glass-ux/login-flow";
import { MailLogo } from "./MailLogo";
import { Surface } from "glass-ux/surface";
import { Select } from "glass-ux/select";
import "./mailboxes.css";
import { Field } from "glass-ux/field";
import { Input } from "glass-ux/input";
import { PasswordInput } from "glass-ux/password-field";
import { Segmented } from "glass-ux/segmented";
import { Button } from "glass-ux/button";
import { Notice } from "glass-ux/notice";
import { confirm } from "glass-ux/alert-dialog";
import { useState } from "react";
import { api, type Session } from "./api";

type Mailbox = Session["mailboxes"][number];
function reset() {
  localStorage.setItem("glass-session", crypto.randomUUID());
  location.reload();
}
type Address = Pick<Mailbox, "email" | "protocol">;
export async function switchMailbox(
  { email, protocol }: Address,
  folder = "INBOX",
) {
  await api("mailboxes", { action: "switch", email, protocol });
  sessionStorage.setItem(
    "glass-open-folder",
    JSON.stringify([email, protocol, folder]),
  );
  reset();
}
export function MailboxSetup({
  session,
  logout,
}: {
  session: Session;
  logout: () => Promise<void>;
}) {
  const [error, setError] = useState("");
  return (
    <main className="mailbox-setup">
      <Surface padding="dialog" className="mailbox-setup-card">
        <header>
          <div className="brand">
            <MailLogo />
            Glass Mail
          </div>
          <Button
            variant="ghost"
            onClick={() =>
              void logout().catch((e: Error) => setError(e.message))
            }
          >
            Sign out
          </Button>
        </header>
        <div>
          <h1>
            {session.mailboxes.length
              ? "Choose a mailbox"
              : "Set up your first mailbox"}
          </h1>
          <p>Signed in as {session.primaryEmail}</p>
        </div>
        {error && (
          <Notice tone="danger" role="alert">
            {error}
          </Notice>
        )}
        <Mailboxes session={session} />
      </Surface>
    </main>
  );
}

const oauthProviders = {
  google: { label: "Gmail", origin: "https://accounts.google.com" },
  microsoft: {
    label: "Microsoft 365",
    origin: "https://login.microsoftonline.com",
  },
} as const;

const options = (values: string[]) =>
  values.map((value) => ({ label: value, value }));

const columns = createDataTableColumns<Mailbox>();
const protocolName = (m: Mailbox) => (m.protocol === "pop" ? "POP3" : "IMAP");
const description = (m: Mailbox) => m.email + " · " + protocolName(m);

export function Mailboxes({ session }: { session: Session }) {
  const setup = session.protocol === "account";
  const [edit, setEdit] = useState<Mailbox>();
  const [adding, setAdding] = useState(false);
  const [busy, setBusy] = useState(false);
  const active = (m: Mailbox) =>
    m.email === session.email && m.protocol === session.protocol;
  const open = (m: Mailbox) => (setup ? void change("switch", m) : setEdit(m));
  async function change(action: "switch" | "remove", m: Mailbox) {
    if (busy) return;
    if (
      action === "remove" &&
      (m.primary ||
        !(await confirm({
          title: "Unlink " + description(m) + "?",
          description: "Mail on the server will be kept.",
          confirmLabel: "Unlink",
          tone: "danger",
        })))
    )
      return;
    setBusy(true);
    try {
      if (action === "switch") return await switchMailbox(m);
      await api("mailboxes", { action, email: m.email, protocol: m.protocol });
      reset();
    } catch (e) {
      toast.danger((e as Error).message);
      setBusy(false);
    }
  }
  if (setup && !session.mailboxes.length)
    return <MailboxForm session={session} />;
  const actions = defineActions<Mailbox>("linked-mailbox", [
    {
      id: "configure",
      group: "manage",
      label: "Configure",
      icon: IconSettings,
      disabledReason: () => setup && "Open a mailbox first.",
      run: ([m]) => setEdit(m),
    },
    {
      id: "switch",
      group: "manage",
      label: "Switch to mailbox",
      icon: IconArrowRight,
      disabledReason: ([m]) => active(m) && "This mailbox is active.",
      run: ([m]) => change("switch", m),
    },
    {
      id: "unlink",
      group: "danger",
      label: "Unlink",
      icon: IconLinkOff,
      disabledReason: ([m]) =>
        m.primary && "The primary mailbox cannot be unlinked.",
      run: ([m]) => change("remove", m),
    },
  ]);
  return (
    <>
      <DataTable
        id="linked-mailboxes"
        label="Linked mailboxes"
        rows={session.mailboxes}
        height={setup ? "auto" : "fill"}
        selectable={false}
        getRowId={(m) => m.protocol + ":" + m.email}
        getRowLabel={description}
        rowOpen="click"
        onRowOpen={open}
        actions={actions}
        toolbar={
          <Button
            variant="primary"
            icon={<Plus />}
            onClick={() => setAdding(true)}
          >
            Add mailbox
          </Button>
        }
        columns={columns.columns([
          columns.accessor("email", {
            header: "Mailbox",
            priority: 1,
            cardRole: "title",
            width: 15,
          }),
          columns.accessor("protocol", {
            header: "Protocol",
            priority: 1,
            cardRole: "subtitle",
            width: 6,
            cell: ({ row }) => protocolName(row.original),
          }),
          columns.display({
            id: "status",
            header: "Status",
            cardRole: "status",
            priority: 1,
            width: 9,
            cell: ({ row: { original: m } }) => (
              <Badge
                tone={m.disabled ? "warning" : active(m) ? "accent" : "neutral"}
              >
                {m.disabled
                  ? "History only"
                  : active(m)
                    ? "Active"
                    : !m.canSend
                      ? "Receive only"
                      : "Linked"}
              </Badge>
            ),
          }),
          columns.display({
            id: "provider",
            header: "Connection",
            priority: 2,
            width: 10,
            cell: ({ row: { original: m } }) =>
              m.oauth
                ? oauthProviders[m.oauth].label
                : m.server || (m.primary ? "Primary" : "Hosted"),
          }),
          columns.display({
            id: "manage",
            header: "Manage",
            priority: 1,
            width: 7,
            cell: ({ row: { original: m } }) => (
              <Button
                variant="ghost"
                size="sm"
                disabled={busy}
                icon={setup ? <ArrowRight /> : <Settings2 />}
                aria-label={
                  (setup ? "Switch to " : "Configure ") + description(m)
                }
                onClick={() => open(m)}
              >
                {setup ? "Switch" : "Configure"}
              </Button>
            ),
          }),
        ])}
      />
      {adding && (
        <Dialog.Root open onOpenChange={(v) => !v && setAdding(false)}>
          <Dialog.Popup size="md">
            <Dialog.Header title="Add mailbox" close />
            <Dialog.Body>
              <MailboxForm session={session} />
            </Dialog.Body>
          </Dialog.Popup>
        </Dialog.Root>
      )}
      {edit && (
        <MailboxEditor
          session={session}
          mailbox={edit}
          close={() => setEdit(undefined)}
        />
      )}
    </>
  );
}

export function MailboxEditor({
  initialSection,
  session,
  mailbox: m,
  close,
}: {
  session: Session;
  mailbox: Mailbox;
  initialSection?: string;
  close: () => void;
}) {
  const remote = !!m.server || !!m.oauth;
  const profile = useQuery({
    queryKey: ["linked-profile", session.identity, m.email, m.protocol],
    queryFn: () =>
      api<Session["settings"]>("mailbox-settings", {
        action: "profile",
        mailboxEmail: m.email,
        mailboxProtocol: m.protocol,
      }),
    enabled: session.native,
    retry: false,
    gcTime: 0,
  });
  const selected = {
    ...session,
    email: m.email,
    protocol: m.protocol,
    remote,
    settings: profile.data ?? session.settings,
  };
  const sections: SettingsSection[] = [];
  if (session.native)
    sections.push({
      value: "profile",
      label: "Sender details",
      icon: <Contact />,
      content: profile.isError ? (
        <Notice tone="danger">{profile.error.message}</Notice>
      ) : profile.data ? (
        <MailboxSettings session={selected} section="profile" />
      ) : (
        <Spinner label="Loading profile" />
      ),
    });
  sections.push(...behaviourSections(selected));
  sections.push({
    value: "connection",
    label: "Connection details",
    icon: <MonitorSmartphone />,
    content: remote ? (
      <FactList
        variant="rows"
        facts={[
          { label: "Incoming server", value: m.server ?? "—" },
          { label: "Username", value: m.username || m.email },
          { label: "Outgoing server", value: m.smtp || "Receive only" },
          {
            label: "Authentication",
            value: m.oauth
              ? oauthProviders[m.oauth].label + " · OAuth"
              : "Password",
          },
        ]}
      />
    ) : (
      <ConnectionDetails session={selected} />
    ),
  });
  sections.push({
    value: "dav",
    label: "Calendars and contacts",
    icon: <CalendarDays />,
    content: (
      <DavSettings
        external={remote}
        email={remote ? m.email : session.primaryEmail}
        protocol={m.protocol}
      />
    ),
  });
  if (remote && m.protocol === "imap")
    sections.push({
      value: "mapping",
      label: "Special folders",
      icon: <MailboxIcon />,
      content: <FolderMapping m={m} />,
    });
  if (!m.primary)
    sections.push({
      value: "reconnect",
      label: "Reconnect",
      icon: <RefreshCw />,
      content: <MailboxForm session={session} reconnect={m} />,
    });
  if (session.native && !remote)
    sections.push(
      {
        value: "retrieval",
        label: "Mail retrieval",
        icon: <Download />,
        content: <Sources email={m.email} mailboxProtocol={m.protocol} />,
      },
      {
        value: "transfer",
        label: "Import and export",
        icon: <ArrowRightLeft />,
        content: <MailboxSettings session={selected} section="transfer" />,
      },
    );
  return (
    <SettingsDialog
      open
      defaultSection={initialSection}
      title="Mailbox settings"
      subtitle={description(m)}
      icon={<MailboxIcon />}
      sections={sections}
      onOpenChange={(v) => !v && close()}
      footer={<Button onClick={close}>Done</Button>}
    />
  );
}

function MailboxForm({
  session,
  reconnect,
}: {
  session: Session;
  reconnect?: Mailbox;
}) {
  const setup = session.protocol === "account";
  const servers = session.native ? session.servers : [];
  const providers = (session.native ? (session.oauth ?? []) : []).filter(
    (p) => !reconnect || reconnect.oauth === p,
  );
  const [mode, setMode] = useState(
      reconnect
        ? reconnect.oauth
          ? "oauth"
          : reconnect.server
            ? "external"
            : "add"
        : providers.length
          ? "oauth"
          : setup && servers.length
            ? "external"
            : setup && session.domains.length
              ? "create"
              : "add",
    ),
    [email, setEmail] = useState(
      reconnect?.email ?? (setup ? session.primaryEmail : ""),
    ),
    [local, setLocal] = useState(""),
    [domain, setDomain] = useState(session.domains[0]),
    [server, setServer] = useState(reconnect?.server ?? ""),
    [smtp, setSmtp] = useState(reconnect?.smtp ?? ""),
    [username, setUsername] = useState(reconnect?.username ?? ""),
    [password, setPassword] = useState(""),
    [protocol, setProtocol] = useState(reconnect?.protocol ?? "imap"),
    [busy, setBusy] = useState(false),
    [error, setError] = useState("");
  const create = mode === "create",
    external = mode === "external",
    oauth = mode === "oauth";
  const modes = [
    ...(providers.length
      ? [
          {
            value: "oauth",
            label: providers.map((p) => oauthProviders[p].label).join(" or "),
          },
        ]
      : []),
    {
      value: "add",
      label: providers.length ? "Existing hosted mailbox" : "Existing",
    },
    ...(servers.length
      ? [
          {
            value: "external",
            label: providers.length ? "External with password" : "External",
          },
        ]
      : []),
    ...(session.domains.length
      ? [
          {
            value: "create",
            label: providers.length ? "Create hosted mailbox" : "Create",
          },
        ]
      : []),
  ];
  function changeMode(next: string) {
    setPassword("");
    setError("");
    setMode(next);
  }
  async function change(action: string, m: Address) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      const linked = await api<Address>("mailboxes", {
        action,
        ...m,
        password,
        ...(action === "external"
          ? { server, smtp, username: username.trim() }
          : {}),
      });
      // Reconnecting an active mailbox already rotates its session identity.
      if (setup) return await switchMailbox(linked);
      reset();
    } catch (e) {
      setError((e as Error).message);
      setBusy(false);
    }
  }
  return (
    <form
      className="linked-mail"
      onSubmit={(e) => {
        e.preventDefault();
        if (oauth) return;
        const address = create ? local.trim() + "@" + domain : email.trim();
        void change(mode, {
          email: address,
          protocol: create ? "imap" : protocol,
        });
      }}
    >
      {reconnect ? null : providers.length ? (
        <Field label="Mailbox type" nativeLabel={false}>
          <Select
            aria-label="Mailbox type"
            options={modes}
            value={mode}
            disabled={busy}
            onValueChange={(v) => v && changeMode(v)}
          />
        </Field>
      ) : (
        modes.length > 1 && (
          <Segmented
            aria-label="Mailbox type"
            block
            options={modes}
            disabled={busy}
            value={mode}
            onValueChange={changeMode}
          />
        )
      )}
      <small>
        {oauth
          ? "Enter your mailbox address, then continue with your provider to authorize incoming and outgoing mail."
          : create
            ? "Receive mail directly on this server. Choose an address on a domain assigned to your account."
            : external
              ? "Connect to your provider over TLS. Your provider may require an app password."
              : "Connect with the mailbox password for an existing address on " +
                session.host +
                "."}
      </small>
      {setup && !servers.length && !providers.length && session.native && (
        <small>
          Ask your administrator to approve an incoming server to use an
          external address.
        </small>
      )}
      {reconnect ? null : create ? (
        <div className="mailbox-new-address">
          <Field label="Mailbox name">
            <Input
              required
              autoComplete="off"
              spellCheck={false}
              autoCapitalize="none"
              pattern="[^@ ]+"
              value={local}
              onChange={(e) => setLocal(e.target.value)}
            />
          </Field>
          <Field label="Domain" nativeLabel={false}>
            <Select
              aria-label="Domain"
              options={session.domains.map((value) => ({
                value,
                label: "@" + value,
              }))}
              value={domain}
              onValueChange={(v) => v && setDomain(v)}
            />
          </Field>
        </div>
      ) : (
        <>
          <Segmented
            aria-label="Incoming protocol"
            disabled={busy}
            block
            options={[
              { value: "imap", label: "IMAP" },
              { value: "pop", label: "POP3" },
            ]}
            value={protocol}
            onValueChange={setProtocol}
          />
          <Field label="Mailbox address">
            <EmailInput
              disabled={busy}
              autoCapitalize="none"
              spellCheck={false}
              required
              value={email}
              onValueChange={setEmail}
              autoComplete="off"
            />
          </Field>
        </>
      )}
      {external && (
        <>
          <Field label="Incoming server" nativeLabel={false}>
            <Select
              aria-label="Incoming server"
              required
              placeholder="Choose a server"
              options={options(servers)}
              value={server || null}
              onValueChange={(v) => {
                setServer(v || "");
                setPassword("");
              }}
            />
          </Field>
          <Field label="Outgoing SMTP server" nativeLabel={false}>
            <Select
              aria-label="Outgoing SMTP server"
              options={[
                { value: "", label: "Receive only" },
                ...options(servers),
              ]}
              value={smtp}
              onValueChange={(v) => {
                setSmtp(v || "");
                setPassword("");
              }}
            />
          </Field>
          <Field
            label="Username"
            hint="Leave blank to use the mailbox address."
          >
            <Input
              autoComplete="off"
              autoCapitalize="none"
              spellCheck={false}
              value={username}
              onChange={(e) => setUsername(e.target.value)}
            />
          </Field>
        </>
      )}
      {oauth && !providers.length ? (
        <Notice>
          This provider is unavailable. Contact your administrator.
        </Notice>
      ) : oauth ? (
        <LoginFlow
          surface={false}
          heading={false}
          providers={providers.map((id) =>
            loginProvider(id, {
              label: oauthProviders[id].label,
              disabledReason: !email.trim()
                ? "Enter the mailbox address first."
                : undefined,
            }),
          )}
          onProviderSignIn={async ({ id }) => {
            const provider = providers.find((p) => p === id);
            if (!provider || !email.trim())
              return {
                status: "error",
                message: "Enter the mailbox address first.",
              };
            setBusy(true);
            try {
              const { url } = await api<{ url: string }>("mailboxes", {
                action: "oauth",
                provider,
                email: email.trim(),
                protocol,
              });
              const next = new URL(url);
              if (
                next.origin !== oauthProviders[provider].origin ||
                next.username ||
                next.password
              )
                throw Error("Invalid provider sign-in address.");
              sessionStorage.setItem("glass-oauth", provider);
              location.assign(next.href);
            } catch (e) {
              setBusy(false);
              return { status: "error", message: (e as Error).message };
            }
          }}
        />
      ) : (
        <Field
          label="Mailbox password"
          hint={create ? "Use at least 12 characters." : undefined}
        >
          <PasswordInput
            required
            minLength={create ? 12 : undefined}
            purpose={create ? "new" : "current"}
            value={password}
            onChange={(e) => setPassword(e.target.value)}
          />
        </Field>
      )}
      {error && (
        <Notice tone="danger" role="alert">
          {error}
        </Notice>
      )}
      {!oauth && (
        <Button
          type="submit"
          variant="primary"
          disabled={
            busy ||
            (external &&
              (!servers.includes(server) ||
                (!!smtp && !servers.includes(smtp))))
          }
        >
          {reconnect
            ? "Reconnect mailbox"
            : create
              ? "Create mailbox"
              : "Connect mailbox"}
        </Button>
      )}
    </form>
  );
}
export function ConnectionDetails({ session }: { session: Session }) {
  return (
    <section className="linked-mail">
      <strong>Mail apps and iPhone</strong>
      {session.sandbox ? (
        <Notice>
          This sandbox is available on this computer only. A phone needs a
          network address and a trusted certificate.
        </Notice>
      ) : (
        <>
          <small>
            Use the full address and password on both servers. Keep SSL enabled.
            For a device password, select IMAP and SMTP in User settings → App
            passwords.
          </small>
          {session.native && !session.remote && (
            <form method="post" action="/email.mobileconfig">
              <input type="hidden" name="email" value={session.email} />
              <Button type="submit">Download Apple Mail profile</Button>
              <small>
                Open in Safari and review the downloaded profile in Settings. It
                contains the server settings and your address. Enter your
                password on the device.
              </small>
            </form>
          )}
        </>
      )}
      <FactList
        variant="rows"
        facts={[
          {
            label: "Server",
            value: session.sandbox ? "localhost" : session.host,
          },
          { label: "Username", value: session.email },
          {
            label: "IMAP · TLS",
            value: session.sandbox ? "10993" : "993",
          },
          {
            label: "SMTP · TLS",
            value: session.sandbox ? "10465" : "465",
          },
          {
            label: "SMTP · STARTTLS",
            value: session.sandbox ? "10587" : "587",
          },
          ...(session.sandbox || !session.native || session.advertisePop3
            ? [
                {
                  label: "POP3 · TLS",
                  value: session.sandbox ? "10995" : "995",
                },
              ]
            : []),
        ]}
      />
    </section>
  );
}

function FolderMapping({ m }: { m: Mailbox }) {
  const client = useQueryClient();
  const target = { mailboxEmail: m.email, mailboxProtocol: m.protocol };
  const listing = useQuery({
    queryKey: ["mapping", target],
    queryFn: () =>
      api<{
        folders: { name: string; role: string }[];
        mapping: Record<string, string>;
      }>("folder-mapping", target),
  });
  const [edits, setEdits] = useState<Record<string, string>>();
  const [busy, setBusy] = useState(false);
  if (listing.error)
    return <Notice tone="danger">{listing.error.message}</Notice>;
  if (!listing.data) return <Spinner label="Reading IMAP folders" />;
  const { folders, mapping } = listing.data,
    values = edits ?? mapping;
  const options = folders
    .filter((f) => f.role !== "inbox")
    .map((f) => ({ label: f.name, value: f.name }));
  return (
    <div className="linked-mail">
      <strong>Special folders</strong>
      <small>
        Automatic follows the server’s folder flags. Changing the destination
        leaves existing messages in place.
      </small>
      {["Sent", "Drafts", "Archive", "Junk", "Trash"].map((label) => {
        const key = label.toLowerCase(),
          auto = folders.find((f) => f.role === key)?.name || label;
        return (
          <Field key={key} label={label}>
            <Select
              aria-label={label}
              value={values[key] || "\u0000auto"}
              placeholder={"Automatic · " + auto}
              options={[
                { value: "\u0000auto", label: "Automatic · " + auto },
                ...options,
              ]}
              onValueChange={(v) => {
                const next = { ...values };
                if (v && v !== "\u0000auto") next[key] = v;
                else delete next[key];
                setEdits(next);
              }}
            />
          </Field>
        );
      })}
      <Button
        disabled={!edits || busy}
        onClick={async () => {
          setBusy(true);
          try {
            await api("folder-mapping", { ...target, mapping: values });
            await Promise.all(
              ["folders", "linked-folders", "mapping"].map((key) =>
                client.invalidateQueries({ queryKey: [key] }),
              ),
            );
            setEdits(undefined);
            toast.info("Folder mapping saved");
          } catch (e) {
            toast.danger((e as Error).message);
          } finally {
            setBusy(false);
          }
        }}
      >
        Save folders
      </Button>
      <Button variant="ghost" onClick={() => setEdits({})}>
        Use automatic folders
      </Button>
    </div>
  );
}
