import { AIMailbox } from "./AIMailbox";
import { Sparkles } from "lucide-react";
import { MailRoutes } from "./MailRoutes";
import { EmailInput } from "glass-ux/email-field";
import { useState } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { SettingRow, SettingRowSkeleton } from "glass-ux/setting-row";
import { Switch } from "glass-ux/switch";
import { Button } from "glass-ux/button";
import { Dialog, type SettingsSection } from "glass-ux/dialog";
import { DataTable, createDataTableColumns } from "glass-ux/data-table";
import { Field } from "glass-ux/field";
import { Checkbox } from "glass-ux/checkbox";
import { SearchField } from "glass-ux/input";
import {
  IconDatabase,
  IconMail,
  IconImage,
  IconGitBranch,
  IconBan,
  IconFilter,
  IconPlus,
  IconUserCheck,
} from "glass-ux/icons";
import { Notice } from "glass-ux/notice";
import { Badge } from "glass-ux/badge";
import { confirm } from "glass-ux/alert-dialog";
import { toast } from "glass-ux/toast";
import { defineActions } from "glass-ux/actions";
import { api, type Session } from "./api";
import { FactList } from "glass-ux/fact-list";
import { formatBytes } from "glass-ux/byte-size-field";
import { BrandSettings } from "./BrandSettings";
import SafeSenders from "./SafeSenders";
import { MailRules, type RuleSet } from "./Rules";
import "./behaviour.css";

type Block = { address: string; global: boolean };
type Rules = {
  moveBlocked: boolean;
  moveSpam: boolean;
  deleteBlocked: boolean;
};
type Behaviour = Rules &
  RuleSet & { blocked: Block[]; safe: Block[]; ruleFolders: string[] };
type Change =
  | ({ action: "rules" } & RuleSet)
  | ({ action: "save" } & Rules)
  | ({ action: "block" | "unblock" | "trust" | "untrust" } & Block);

const key = (s: Session) => ["behaviour", s.identity, s.email, s.protocol];
function request(s: Session, input: Change | { action: "get" }) {
  return api<Behaviour>("behaviour", {
    mailboxEmail: s.email,
    mailboxProtocol: s.protocol,
    ...input,
  });
}
export function useBehaviour(session: Session) {
  return useQuery({
    queryKey: key(session),
    queryFn: () => request(session, { action: "get" }),
    enabled: session.native && session.protocol !== "account",
    retry: false,
    refetchOnWindowFocus: true,
  });
}

export function useChange(session: Session) {
  const cache = useQueryClient();
  return useMutation({
    mutationFn: (input: Change) => request(session, input),
    onSuccess: async (result, input) => {
      await cache.cancelQueries({ queryKey: key(session) });
      cache.setQueryData(key(session), result);
      if ("global" in input && input.global)
        void cache.invalidateQueries({
          queryKey: ["behaviour", session.identity],
        });
    },
    onError: (e) => toast.danger(e.message),
  });
}
const rows = [
  [
    "moveBlocked",
    "Move blocked senders to Junk",
    "Route new mail from blocked addresses to Junk.",
  ],
  [
    "moveSpam",
    "Move spam to Junk",
    "Move messages classified as spam out of the Inbox.",
  ],
  [
    "deleteBlocked",
    "Silently delete blocked emails",
    "Permanently delete new mail from blocked senders, bypassing Junk and Trash.",
  ],
] as const;
function RulesPanel({ session }: { session: Session }) {
  const { data, error } = useBehaviour(session);
  const change = useChange(session);
  const [saving, setSaving] = useState<keyof Rules>();
  if (error) return <Notice tone="danger">{error.message}</Notice>;
  if (!data)
    return (
      <>
        {rows.map(([id]) => (
          <SettingRowSkeleton key={id} />
        ))}
      </>
    );
  async function update(id: keyof Rules, checked: boolean) {
    if (!data || change.isPending) return;
    if (
      id === "deleteBlocked" &&
      checked &&
      !(await confirm({
        title: "Silently delete blocked emails?",
        description: `New blocked mail for ${session.email} will be permanently deleted. ${session.protocol === "pop" ? "This deletes only the local POP3 copy." : session.remote ? "This also deletes the message from the IMAP provider." : ""} This includes senders blocked for all your mailboxes. You cannot undo these deletions.`,
        tone: "danger",
        confirmLabel: "Enable silent deletion",
      }))
    )
      return;
    const { moveBlocked, deleteBlocked, moveSpam } = data;
    const next = { moveBlocked, deleteBlocked, moveSpam, [id]: checked };
    if (id === "deleteBlocked" && checked) next.moveBlocked = false;
    if (id === "moveBlocked" && checked) next.deleteBlocked = false;
    setSaving(id);
    change.mutate({ action: "save", ...next });
  }
  return (
    <div>
      {rows.map(([id, label, description]) => (
        <SettingRow
          key={id}
          label={label}
          description={description}
          status={
            saving !== id
              ? "idle"
              : change.isPending
                ? "pending"
                : change.isError
                  ? "error"
                  : change.isSuccess
                    ? "success"
                    : "idle"
          }
          error={change.error?.message}
          control={
            <Switch
              aria-label={label}
              checked={data[id]}
              disabled={change.isPending}
              onCheckedChange={(v) => void update(id, v)}
            />
          }
        />
      ))}
    </div>
  );
}
const columns = createDataTableColumns<Block>();
const scope = (entry: Block) =>
  entry.global ? "All my mailboxes" : "This mailbox";

function BlockedPanel({ session }: { session: Session }) {
  const { data, error, isLoading } = useBehaviour(session);
  const change = useChange(session);
  const [search, setSearch] = useState("");
  const [adding, setAdding] = useState(false);
  const [address, setAddress] = useState("");
  const [global, setGlobal] = useState(false);
  const term = search.toLowerCase().trim();
  const blocked = data?.blocked ?? [];
  const matches = blocked.filter((row) =>
    row.address.toLowerCase().includes(term),
  );
  const duplicate = blocked.some(
    (row) =>
      row.address.toLowerCase() === address.trim().toLowerCase() &&
      row.global === global,
  );
  if (error) return <Notice tone="danger">{error.message}</Notice>;
  function unblock(row: Block) {
    if (change.isPending) return;
    change.mutate(
      { action: "unblock", address: row.address, global: row.global },
      { onSuccess: () => toast.success("Sender removed from this block list") },
    );
  }
  const actions = defineActions<Block>("blocked-sender", [
    {
      id: "unblock",
      group: "manage",
      label: "Unblock",
      icon: IconUserCheck,
      run: ([row]) => unblock(row),
    },
  ]);
  return (
    <>
      <DataTable
        id="mailbox-blocked-senders"
        label="Blocked senders"
        height="fill"
        rows={matches}
        loading={isLoading}
        selectable={false}
        getRowId={(r) => JSON.stringify([r.address, r.global])}
        getRowLabel={(r) => r.address + " · " + scope(r)}
        actions={actions}
        emptyMessage={
          term ? "No senders match this search." : "No blocked senders."
        }
        toolbar={
          <div className="block-controls">
            <SearchField
              aria-label="Search blocked senders"
              placeholder="Search"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              onClear={() => setSearch("")}
            />
            <Button
              variant="primary"
              icon={<IconPlus />}
              size="sm"
              onClick={() => {
                setAddress("");
                setGlobal(false);
                change.reset();
                setAdding(true);
              }}
            >
              Block sender
            </Button>
          </div>
        }
        columns={columns.columns([
          columns.accessor("address", {
            header: "Email address",
            priority: 1,
            cardRole: "title",
            width: 17,
          }),
          columns.display({
            id: "scope",
            header: "Applies to",
            priority: 1,
            cardRole: "status",
            width: 11,
            cell: ({ row }) => (
              <Badge tone={row.original.global ? "accent" : "neutral"}>
                {scope(row.original)}
              </Badge>
            ),
          }),
          columns.display({
            id: "manage",
            header: "Manage",
            priority: 1,
            width: 7,
            cell: ({ row }) => (
              <Button
                size="sm"
                variant="ghost"
                disabled={change.isPending}
                aria-label={
                  "Unblock " +
                  row.original.address +
                  " · " +
                  scope(row.original)
                }
                onClick={() => unblock(row.original)}
              >
                Unblock
              </Button>
            ),
          }),
        ])}
      />
      {adding && (
        <Dialog.Root
          open
          onOpenChange={(v) => {
            if (!change.isPending) setAdding(v);
          }}
        >
          <Dialog.Popup size="sm">
            <Dialog.Header
              title="Block sender"
              subtitle={session.email}
              close
            />
            <Dialog.Body>
              <form
                id="blocked-address"
                className="linked-mail"
                onSubmit={(e) => {
                  e.preventDefault();
                  if (duplicate || change.isPending || !address.trim()) return;
                  change.mutate(
                    { action: "block", address: address.trim(), global },
                    {
                      onSuccess: () => {
                        setSearch("");
                        setAdding(false);
                      },
                    },
                  );
                }}
              >
                <Field label="Sender email address">
                  <EmailInput
                    required
                    autoComplete="off"
                    value={address}
                    onValueChange={setAddress}
                    maxLength={320}
                  />
                </Field>
                <Checkbox
                  label="Block across all my mailboxes"
                  checked={global}
                  onCheckedChange={setGlobal}
                />
                {duplicate && <Notice>Already blocked for this scope.</Notice>}
                {data?.deleteBlocked && (
                  <Notice tone="warning">
                    This mailbox silently deletes new mail from blocked senders.
                  </Notice>
                )}
                {change.isError && (
                  <Notice tone="danger">{change.error.message}</Notice>
                )}
              </form>
            </Dialog.Body>
            <Dialog.Footer>
              <Button
                variant="ghost"
                disabled={change.isPending}
                onClick={() => setAdding(false)}
              >
                Cancel
              </Button>
              <Button
                variant="primary"
                type="submit"
                form="blocked-address"
                disabled={duplicate || change.isPending}
              >
                Block
              </Button>
            </Dialog.Footer>
          </Dialog.Popup>
        </Dialog.Root>
      )}
    </>
  );
}

function IncomingRules({ session }: { session: Session }) {
  const { data, error, refetch } = useBehaviour(session);
  const change = useChange(session);
  if (error) return <Notice tone="danger">{error.message}</Notice>;
  if (!data) return <SettingRowSkeleton />;
  return (
    <MailRules
      session={session}
      rules={data.rules}
      ruleFolders={data.ruleFolders}
      revision={data.revision}
      pending={change.isPending}
      save={async (next) => {
        try {
          await change.mutateAsync({ action: "rules", ...next });
        } catch (error) {
          void refetch();
          throw error;
        }
      }}
    />
  );
}

function MailboxUsage({ session }: { session: Session }) {
  const { data, error } = useQuery({
    queryKey: ["usage", session.identity, session.email, session.protocol],
    refetchInterval: 30000,
    queryFn: () =>
      api<{ messages: number; bytes: number; unread: number; quota: number }>(
        "behaviour",
        {
          action: "usage",
          mailboxEmail: session.email,
          mailboxProtocol: session.protocol,
        },
      ),
  });
  if (error) return <Notice tone="danger">{error.message}</Notice>;
  if (!data) return <SettingRowSkeleton />;
  const cached = session.remote || session.protocol === "pop";
  return (
    <FactList
      variant="rows"
      facts={[
        {
          label: cached ? "Local message data" : "Mailbox size",
          value: formatBytes(data.bytes),
        },
        {
          label: cached ? "Cached messages" : "Messages",
          value: data.messages.toLocaleString(),
        },
        { label: "Unread", value: data.unread.toLocaleString() },
        ...(!cached
          ? [
              {
                label: "Quota",
                value: data.quota ? formatBytes(data.quota) : "Unlimited",
              },
            ]
          : []),
      ]}
    />
  );
}

export function behaviourSections(session: Session): SettingsSection[] {
  const analysis = {
    value: "ai",
    label: "AI processing",
    icon: <Sparkles />,
    content: <AIMailbox session={session} />,
  };
  if (!session.native) return [analysis];
  return [
    {
      value: "behaviour",
      label: "Behaviour",
      icon: <IconFilter />,
      content: <RulesPanel session={session} />,
    },
    analysis,
    {
      value: "rules",
      label: "Rules",
      icon: <IconGitBranch />,
      content: <IncomingRules session={session} />,
    },
    {
      value: "safe",
      label: "Safe senders",
      layout: "fill",
      icon: <IconUserCheck />,
      content: <SafeSenders session={session} />,
    },
    {
      value: "blocked",
      label: "Blocked senders",
      layout: "fill",
      icon: <IconBan />,
      content: <BlockedPanel session={session} />,
    },
    ...(!session.remote
      ? [
          {
            value: "routing",
            label: "Aliases and forwarding",
            icon: <IconMail />,
            content: <MailRoutes key={session.email} session={session} />,
          },
        ]
      : []),
    ...(!session.remote && session.protocol === "imap"
      ? [
          {
            value: "brands",
            label: "Sender logos",
            icon: <IconImage />,
            content: <BrandSettings key={session.email} session={session} />,
          },
        ]
      : []),
    {
      value: "usage",
      label: "Storage",
      icon: <IconDatabase />,
      content: <MailboxUsage session={session} />,
    },
  ];
}
