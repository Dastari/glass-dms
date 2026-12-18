import { OutboxMessage, OutboxRows, queueKey } from "./Outbox";
import { CalendarDays, ContactRound, SendHorizontal } from "lucide-react";
import { useBadge } from "./useBadge";
import { SwipeRow, usePhone, usePhoneViewport, useSwipe } from "./MobileMail";
import { ChevronLeft, ChevronUp } from "lucide-react";
import { PullRefresh } from "./PullRefresh";
import { useInboxNotifications, useNotificationInbox } from "./Notifications";
import { useNavigate } from "@tanstack/react-router";
import { usePrepareUpdate } from "./pwa";
import { useUndoSend } from "./useUndoSend";
import { ReactionBar, ReactionPicker, useReactions } from "./Reactions";
import { Fragment, useMemo } from "react";
import { useMailWindow } from "./useMailWindow";
import { useTabTitle } from "./tabTitle";
import { source, splitTarget, useVIP } from "./smart";
import { useAppearance } from "glass-ux/appearance";
import { useDarkMail } from "./accountAppearance";
import { IconBan, IconMoon, IconSun } from "glass-ux/icons";
import { useMailHistory, type Receipt } from "./useMailHistory";
import { Undo2 } from "lucide-react";
import { useProcess, Tags, MailboxMenu, urgent, type Scope } from "./Process";
import { Sparkles, BrushCleaning } from "lucide-react";

import { IconGitBranch } from "glass-ux/icons";
import { Tooltip } from "glass-ux/tooltip";
import { MailFlow } from "./MailFlow";
import { MailboxEditor, switchMailbox } from "./Mailboxes";
import type { SettingsPage } from "./PersonalSettings";
import { ChevronDown, ChevronRight, UserRound, Mailbox } from "lucide-react";
import { DragDropProvider, DropZone, useDraggable } from "glass-ux/drag-drop";
import { Checkbox } from "glass-ux/checkbox";
import { ListChecks, CheckCircle2, Circle, X } from "lucide-react";
import type { ComponentProps } from "react";
import { MailLogo } from "./MailLogo";
import { lazy, Suspense, useRef } from "react";
import { ContextMenu } from "glass-ux/context-menu";
import {
  Copy,
  FolderPlus,
  Pencil,
  Bell,
  BellOff,
  Inbox as Restore,
  Trash,
  MailCheck,
} from "lucide-react";
import { Menu } from "glass-ux/menu";
import {
  Settings,
  ListFilter,
  ArrowDownUp,
  Ellipsis,
  FolderInput,
  Star,
} from "lucide-react";
import { Pagination } from "glass-ux/pagination";
import { Sheet } from "glass-ux/sheet";
import { Spinner } from "glass-ux/spinner";
import { createContext, useContext, useSyncExternalStore } from "react";
import { PaneLayout, layoutOf, row, sized, stack } from "glass-ux/pane-layout";
import { Toolbar } from "glass-ux/toolbar";
import { toast } from "glass-ux/toast";
import { SenderAvatar } from "./SenderAvatar";
import { Avatar } from "glass-ux/avatar";
import { Field } from "glass-ux/field";
import { Input, SearchField } from "glass-ux/input";
import { ListRow } from "glass-ux/list-row";

import { Dialog } from "glass-ux/dialog";
import { FactList } from "glass-ux/fact-list";
import { Palette, Info, Search, FileText } from "lucide-react";
import { confirm } from "glass-ux/alert-dialog";
import { Notice } from "glass-ux/notice";
import { Attachment, AttachmentPreview, type PreviewFile } from "./Attachment";
import { EmptyState } from "glass-ux/empty-state";
import { useEffect, useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Button } from "glass-ux/button";
import {
  HtmlMessage,
  cleanHtml,
  remapImages,
  alternative,
  escapeLines,
} from "./HtmlMessage";
import {
  Mail,
  Inbox,
  Send,
  Archive,
  Trash2,
  Folder as FolderIcon,
  FilePenLine,
  ShieldAlert,
  SquarePen,
  LogOut,
  Plus,
  RefreshCw,
  PanelLeft,
  Flag,
  Reply,
  ReplyAll,
  Forward,
  Paperclip,
  Download,
  MailOpen,
  ArrowLeft,
} from "lucide-react";
import {
  api,
  getFolders,
  getDrafts,
  params,
  newDraft,
  type Session,
  type Summary,
  type Message,
  type Draft,
} from "./api";
import { Compose } from "./Compose";

// Defer per-message actions until the popup mounts.
type MailTarget = {
  folder: string;
  generation: string;
  id: string;
  ids?: string[];
};
type LinkedBox = Session["mailboxes"][number];
type Configure = (box: LinkedBox, section?: string) => void;
function BoxHeading({
  children,
  box,
  configure,
  processBox,
  native,
}: {
  children: ReactNode;
  box: LinkedBox;
  configure: Configure;
  processBox: () => void;
  native: boolean;
}) {
  const label = "Mailbox actions for " + box.email;
  const items = (M: typeof ContextMenu | typeof Menu) => (
    <>
      <M.Item icon={<Settings />} onClick={() => configure(box)}>
        Mailbox settings
      </M.Item>
      {native && (
        <M.Item
          icon={<IconGitBranch />}
          onClick={() => configure(box, "rules")}
        >
          Rules
        </M.Item>
      )}
      <M.Item icon={<Sparkles />} onClick={processBox}>
        Process
      </M.Item>
    </>
  );
  return (
    <ContextMenu.Root>
      <ContextMenu.Trigger className="linked-heading box-heading">
        {children}
        <Menu.Root>
          <Tooltip content="Mailbox actions">
            <Menu.Trigger
              render={
                <Button
                  className="box-more"
                  variant="ghost"
                  size="sm"
                  aria-label={label}
                  icon={<Ellipsis />}
                />
              }
            />
          </Tooltip>
          <Menu.Popup align="end">{items(Menu)}</Menu.Popup>
        </Menu.Root>
      </ContextMenu.Trigger>
      <ContextMenu.Popup>{items(ContextMenu)}</ContextMenu.Popup>
    </ContextMenu.Root>
  );
}
function OtherMailbox({
  configure,
  native,
  box,
  busy,
  open,
  drop,
  pick,
  processBox,
  filter = "",
}: {
  configure?: Configure;
  native?: boolean;
  box: LinkedBox;
  busy: boolean;
  open: (name: string) => void;
  drop?: (target: MailTarget, name: string) => Promise<void>;
  pick?: (name: string) => void;
  processBox?: (scope: Scope) => void;
  filter?: string;
}) {
  const [expanded, setExpanded] = useState(false);
  const { email, protocol } = box;
  const listing = useQuery({
    queryKey: ["linked-folders", email, protocol],
    enabled: expanded,
    staleTime: 15000,
    retry: false,
    refetchInterval: expanded ? 60000 : false,
    queryFn: () =>
      api<
        {
          name: string;
          role: string;
          unread?: number;
          delimiter?: string | null;
          canNest?: boolean;
        }[]
      >("mailboxes", {
        email,
        protocol,
        action: "folders",
      }),
  });
  const bin = listing.data?.find((f) => f.role === "trash");
  const prefix =
    bin?.canNest && bin.delimiter ? bin.name + bin.delimiter : "[Deleted] ";
  const nested = (f: { name: string; role: string }) =>
    !pick && bin && f.role === "folder" && f.name.startsWith(prefix);
  const row = (name: string, content: ReactNode) => {
    const child =
      processBox && name ? (
        <MailboxMenu
          key={name}
          onRules={
            native && !box.disabled
              ? () => processBox({ box, folder: name, rules: true })
              : undefined
          }
          onProcess={() => processBox({ box, folder: name || undefined })}
        >
          {content}
        </MailboxMenu>
      ) : (
        content
      );
    return drop && !box.disabled ? (
      <DropZone<MailTarget>
        key={name}
        id={JSON.stringify([email, protocol, name])}
        appearance="fill"
        label={email + " · " + name}
        accept="messages"
        disabled={busy}
        onDrop={({ item }) => drop(item.data, name || "INBOX")}
      >
        {child}
      </DropZone>
    ) : (
      child
    );
  };
  const heading = (
    <>
      {" "}
      <IconButton
        name={(expanded ? "Collapse " : "Expand ") + email}
        onClick={() => setExpanded(!expanded)}
      >
        {expanded ? <ChevronDown /> : <ChevronRight />}
      </IconButton>
      {row(
        "",
        <Button
          variant="ghost"
          disabled={busy}
          aria-label={email}
          onClick={() => (pick ? setExpanded(!expanded) : open("INBOX"))}
        >
          <span>{email}</span>
        </Button>,
      )}
    </>
  );
  return (
    <section className="linked-tree">
      {configure && processBox ? (
        <BoxHeading
          box={box}
          configure={configure}
          native={!!native}
          processBox={() => processBox({ box })}
        >
          {heading}
        </BoxHeading>
      ) : (
        <div className="linked-heading">{heading}</div>
      )}
      {box.disabled && <small>History only</small>}
      {expanded &&
        (listing.isPending ? (
          <Spinner label="Loading folders" />
        ) : listing.isError ? (
          <Button variant="ghost" onClick={() => void listing.refetch()}>
            Retry folders
          </Button>
        ) : (
          listing.data
            .flatMap((f) =>
              nested(f)
                ? []
                : f === bin
                  ? [f, ...listing.data.filter(nested)]
                  : [f],
            )
            .filter(
              (f) =>
                f.role !== "special" &&
                f.name.toLowerCase().includes(filter.trim().toLowerCase()),
            )
            .map((f) => {
              const Icon = icons[f.role] || FolderIcon;
              const child = (
                <ListRow
                  key={f.name}
                  title={nested(f) ? f.name.slice(prefix.length) : f.name}
                  icon={<Icon />}
                  trailing={f.unread || undefined}
                  disabled={busy}
                  onClick={() => (pick || open)(f.name)}
                />
              );
              return nested(f) ? (
                <div className="trash-children" key={f.name}>
                  {row(f.name, child)}
                </div>
              ) : (
                row(f.name, child)
              );
            })
        ))}
    </section>
  );
}
// Glass UX positions its ghost relative to the point grabbed on the row.
// Offset the smaller preview by that same point without changing hit testing.
function placeMailPreview(el: HTMLSpanElement | null) {
  if (!el || document.documentElement.dataset.dndInput !== "pointer") return;
  const lift = el.closest<HTMLElement>(".fa-dnd-lift");
  if (!lift) return;
  const [x, y] = lift.style.transformOrigin.split(" ").map(parseFloat);
  if (Number.isFinite(x) && Number.isFinite(y)) {
    lift.style.translate = x + 10 + "px calc(" + (y - 8) + "px - 100%)";
    lift.style.borderRadius = "var(--radius-item)";
    lift.style.scale = "1";
  }
}
function DraggableMail({
  target,
  subject,
  enabled,
  ...props
}: ComponentProps<typeof ListRow> & {
  target: MailTarget;
  subject: string;
  enabled: boolean;
}) {
  const count = target.ids?.length || 1;
  const label = count > 1 ? count + " messages" : subject;
  const drag = useDraggable({
    id: JSON.stringify([target.folder, target.generation, target.id]),
    type: "messages",
    label,
    data: target,
    liftKeys: [" "],
    grip: false,
    preview: (
      <span ref={placeMailPreview} className="mail-drag-preview">
        <Mail size={17} />
        {label}
      </span>
    ),
  });
  return (
    <ListRow
      {...props}
      {...(enabled
        ? { ...drag.handleProps, ref: drag.ref, "data-dnd-item": "" }
        : {})}
    />
  );
}
type FileListTarget = Pick<MailTarget, "folder" | "generation" | "id"> & {
  subject: string;
};
function MessageFiles({
  target: { subject, ...target },
  close,
}: {
  target: FileListTarget;
  close: () => void;
}) {
  const files = useQuery({
    queryKey: ["attachment-list", target],
    queryFn: () => api<Message["attachments"]>("attachments?" + params(target)),
    gcTime: 0,
  });
  if (files.data?.length) {
    return (
      <AttachmentPreview
        files={messageFiles(files.data, target)}
        initialIndex={0}
        onClose={close}
      />
    );
  }
  return (
    <Dialog.Root open onOpenChange={(open) => !open && close()}>
      <Dialog.Popup size="sm">
        <Dialog.Header title="Attachments" subtitle={subject} close />
        <Dialog.Body>
          {files.isPending ? (
            <Spinner label="Loading attachments" />
          ) : files.isError ? (
            <Notice tone="danger">{files.error.message}</Notice>
          ) : (
            <EmptyState icon={<Paperclip />}>No attachments found</EmptyState>
          )}
        </Dialog.Body>
      </Dialog.Popup>
    </Dialog.Root>
  );
}
function messageFiles(
  files: Message["attachments"],
  target: Pick<MailTarget, "folder" | "generation" | "id">,
): PreviewFile[] {
  return files.map((file) => ({
    ...file,
    href: "/api/download?" + params({ ...target, part: String(file.index) }),
  }));
}
function ReaderFiles({ files }: { files: PreviewFile[] }) {
  const [index, setIndex] = useState<number>();
  return (
    <>
      <div className="reader-attachments" aria-label="Attachments" role="group">
        {files.map((file, i) => (
          <Attachment
            key={file.href}
            file={file}
            onPreview={() => setIndex(i)}
          />
        ))}
      </div>
      {index !== undefined && (
        <AttachmentPreview
          files={files}
          initialIndex={index}
          onClose={() => setIndex(undefined)}
        />
      )}
    </>
  );
}
function RowActions({
  subject,
  busy,
  render,
}: {
  subject: string;
  busy: boolean;
  render: () => ReactNode;
}) {
  return (
    <Menu.Root>
      <Menu.Trigger
        render={
          <Button
            className="mail-row-more"
            variant="ghost"
            size="sm"
            icon={<Ellipsis />}
            aria-label={"Actions for " + subject}
            disabled={busy}
          />
        }
      />
      <Menu.Popup align="end">
        <MessageMenuItems render={render} />
      </Menu.Popup>
    </Menu.Root>
  );
}
function MessageMenuItems({ render }: { render: () => ReactNode }) {
  return <>{render()}</>;
}
const PersonalSettings = lazy(() => import("./PersonalSettings"));

const panes = createContext<Record<string, ReactNode>>({});
function MailPanel({ id }: { id: string }) {
  return useContext(panes)[id];
}
const desktop = layoutOf(
  row(
    sized(stack("nav"), 16),
    sized(stack("list"), 26),
    sized(stack("reader"), 58),
  ),
);
const wide = window.matchMedia("(min-width: 901px)");
function watchSize(cb: () => void) {
  wide.addEventListener("change", cb);
  return () => wide.removeEventListener("change", cb);
}

const icons: Record<string, typeof Inbox> = {
  inbox: Inbox,
  sent: Send,
  drafts: FilePenLine,
  archive: Archive,
  trash: Trash2,
  junk: ShieldAlert,
  folder: FolderIcon,
};
const roleOrder = [
  "inbox",
  "drafts",
  "sent",
  "junk",
  "trash",
  "archive",
  "special",
  "folder",
];
const Organizer = lazy(() => import("./Organizer"));
const OUTBOX = "\u0000outbox";
const LOCAL = "\u0000drafts";
function IconButton({
  name,
  onClick,
  children,
  disabled,
}: {
  name: string;
  onClick: () => void;
  children: ReactNode;
  disabled?: boolean;
}) {
  return (
    <Button
      className="icon"
      variant="ghost"
      size="sm"
      aria-label={name}
      disabled={disabled}
      onClick={onClick}
      icon={children}
    />
  );
}
function stamp(t: number, full = false) {
  if (!t) return "";
  const date = new Date(t * 1000);
  if (!full) {
    const now = new Date();
    if (date.toDateString() === now.toDateString())
      return date.toLocaleTimeString(undefined, {
        hour: "numeric",
        minute: "2-digit",
      });
    now.setDate(now.getDate() - 1);
    if (date.toDateString() === now.toDateString()) return "Yesterday";
  }
  return full
    ? date.toLocaleString()
    : date.toLocaleDateString(undefined, { month: "short", day: "numeric" });
}
const label = (address: string) =>
  address.split("<")[0].trim().replace(/^"|"$/g, "") || address;
export function Workspace({
  session,
  logout,
}: {
  session: Session;
  logout: () => Promise<void>;
}) {
  const qc = useQueryClient();

  function processBox(scope: Scope) {
    setNav(false);
    void processMail(scope);
  }
  const routeTo = useNavigate();
  const [settings, setSettings] = useState<SettingsPage>(),
    [folderError, setFolderError] = useState(""),
    [info, setInfo] = useState<{
      folder: string;
      total: number;
      unread: number;
      uidValidity?: number;
      nextUid?: number;
    }>(),
    [flow, setFlow] = useState<string>(),
    [editingBox, setEditingBox] = useState<{
      box: LinkedBox;
      section?: string;
    }>(),
    [boxClosed, setBoxClosed] = useState(false),
    [original, setOriginal] = useState<string>(),
    [details, setDetails] = useState(false),
    [collapsed, setCollapsed] = useState(false);
  const opener = useRef<HTMLElement | null>(null);
  const reader = useRef<HTMLElement | null>(null);
  const dismissRef = useRef<(() => Promise<boolean>) | null>(null);
  const navigating = useRef(false);
  async function navigate(action: () => void | Promise<void>) {
    if (navigating.current) return;
    navigating.current = true;
    try {
      if (draft && !(await dismissRef.current?.())) return;
      await action();
    } catch (e) {
      toast.danger((e as Error).message);
    } finally {
      navigating.current = false;
    }
  }
  const editDraft = (d: Draft) => {
    if (d.id !== draft?.id) void navigate(() => setDraft(d));
  };
  const compose = () =>
    void navigate(() => {
      setNav(false);
      setDraft(newDraft());
    });
  const openAdmin = async () => {
    if (draft && !(await dismissRef.current?.())) return;
    setNav(false);
    void routeTo({ to: "/admin" });
  };
  const back = () => {
    setSelected(null);
    setQueueSelection("");
    requestAnimationFrame(() => {
      opener.current?.focus({ preventScroll: true });
      opener.current?.scrollIntoView({ block: "nearest" });
    });
  };

  useEffect(() => {
    sessionStorage.removeItem("glass-open-folder");
  }, []);
  const [folder, setFolder] = useState<string>(() => {
      try {
        const [email, protocol, name] = JSON.parse(
          sessionStorage.getItem("glass-open-folder") || "[]",
        );
        if (
          email === session.email &&
          protocol === session.protocol &&
          typeof name === "string" &&
          name
        )
          return name;
      } catch {}
      return "INBOX";
    }),
    [page, setPage] = useState(0),
    [q, setQ] = useState(""),
    [input, setInput] = useState("");
  const [selected, setSelected] = useState<Summary | null>(null),
    [draft, setDraft] = useState<Draft | null>(null),
    [nav, setNav] = useState(false),
    [folderEdit, setFolderEdit] = useState<{
      from?: string;
      prefix?: string;
    }>(),
    [mailbox, setMailbox] = useState(""),
    [busy, setBusy] = useState(false);

  useEffect(() => {
    setDetails(false);
    if (selected && window.innerWidth <= 700) reader.current?.focus();
  }, [selected]);
  const [view, setView] = useState("all");
  const smart = view === "smart-flagged" || view === "vip";
  const vip = useVIP(session);
  const [selectedGeneration, setSelectedGeneration] = useState("");
  const folders = useQuery({
    queryKey: ["folders"],
    queryFn: getFolders,
    refetchInterval: 30000,
    refetchOnWindowFocus: true,
  });
  useBadge(session.identity, folders.dataUpdatedAt);
  const { data: smartCounts } = useQuery({
    queryKey: ["folders", "smart-counts"],
    queryFn: () => api<{ flagged: number; vip: number }>("smart?view=counts"),
    refetchInterval: 30000,
    refetchOnWindowFocus: true,
  });
  const [sorts, setSorts] = useState<Map<string, string>>(() => new Map());
  const sort = sorts.get(folder) ?? "newest";
  const draftFolder = folders.data?.find((f) => f.role === "drafts");
  const phone = usePhone();
  const isOutbox = folder === OUTBOX;
  const isDrafts = folder === LOCAL || draftFolder?.name === folder;
  const windowList = useMailWindow(
    folder,
    q,
    view,
    sort,
    smart,
    folder !== LOCAL && !isOutbox,
    isDrafts ? page : null,
  );
  const { list } = windowList;
  const drafts = useQuery({
    queryKey: ["drafts"],
    queryFn: getDrafts,
    refetchInterval: 30000,
    refetchOnWindowFocus: true,
  });
  useEffect(() => {
    if (session.protocol === "pop" && folder === "INBOX" && list.dataUpdatedAt)
      void qc.invalidateQueries({ queryKey: ["folders"] });
  }, [session.protocol, folder, list.dataUpdatedAt, qc]);
  const generation = list.data?.generation || "";
  const [selection, remember] = useState<Summary[]>([]);
  const [selectMode, setSelectMode] = useState(false);
  const anchor = useRef("");
  useEffect(() => {
    if (folder === LOCAL && draftFolder) setFolder(draftFolder.name);
  }, [folder, draftFolder]);
  const [tool, setTool] = useState<"contact" | "event">();
  const [queueSelection, setQueueSelection] = useState("");
  const delayed = useUndoSend(
    session.identity,
    isOutbox,
    session.sendDelay ?? 10,
    (saved) => {
      if (!draft && !navigating.current) setDraft(saved);
      else toast.info("Sending cancelled. Your message is in Drafts.");
    },
  );
  const outgoingRows = isOutbox
    ? delayed.rows.filter(
        (r) =>
          !q ||
          [r.subject, r.to, ...(r.recipients ?? []).map((v) => v.address)]
            .join(" ")
            .toLowerCase()
            .includes(q.trim().toLowerCase()),
      )
    : [];
  const queued = outgoingRows.find((r) => queueKey(r) === queueSelection);
  useEffect(() => {
    if (!queued) setQueueSelection("");
    else if (phone) reader.current?.focus();
  }, [queued && queueSelection, phone]);
  usePrepareUpdate(async () => {
    if (busy || navigating.current) {
      toast.info("Finish the current mail action before updating.");
      return false;
    }
    return !draft || !!(await dismissRef.current?.());
  });
  const localDrafts = (drafts.data ?? []).filter(
    (d) => !delayed.hidden.has(d.id),
  );
  const replaced = new Set(
    (drafts.data ?? [])
      .filter(
        (d) =>
          d.originalFolder === folder && d.originalGeneration === generation,
      )
      .map((d) => d.originalId),
  );
  const visible = windowList.items.filter(
    (i) => !isDrafts || !replaced.has(i.id),
  );
  const matches = isDrafts
    ? localDrafts
        .filter((d) =>
          [d.To, d.Cc, d.Bcc, d.Subject, d.body, d.originalText].some((v) =>
            v?.toLowerCase().includes(q.trim().toLowerCase()),
          ),
        )
        .sort((a, b) => {
          if (sort === "recipient")
            return label(a.To).localeCompare(label(b.To));
          if (sort === "subject") return a.Subject.localeCompare(b.Subject);
          const delta = (b.updatedAt ?? 0) - (a.updatedAt ?? 0);
          return sort === "oldest" ? -delta : delta;
        })
    : [];
  const mergedTotal =
    matches.length +
    (list.data?.total ?? 0) -
    ((list.data?.items.length ?? 0) - visible.length);
  const draftCount = Math.max(
    localDrafts.length,
    (draftFolder?.total ?? 0) + localDrafts.filter((d) => !d.originalId).length,
  );
  const picked = selection.map(
    (item) => visible.find((v) => v.id === item.id) ?? item,
  );
  function setSelection(next: string[]) {
    if (next.length > 50) {
      toast.info("Select up to 50 messages at a time.");
      return;
    }
    const items = new Map([...picked, ...visible].map((i) => [i.id, i]));
    remember(next.flatMap((id) => items.get(id) ?? []));
  }
  function selectBatch() {
    const start = Math.min(
      windowList.firstVisible,
      Math.max(0, visible.length - 50),
    );
    return visible.slice(start, start + 50).map((i) => i.id);
  }
  const ids = picked.map((i) => i.id);
  const choosing = selectMode || ids.length > 0;
  const batchIds = selectBatch();
  const allSelected =
    batchIds.length > 0 && batchIds.every((id) => ids.includes(id));
  function clearSelection() {
    setSelection([]);
    setSelectMode(false);
    anchor.current = "";
  }
  useEffect(() => {
    clearSelection();
  }, [folder, generation, q, page, view, sort]);
  function selectPage() {
    setSelectMode(true);
    setSelection(allSelected ? [] : batchIds);
    anchor.current = batchIds[0] || "";
  }
  function toggle(id: string, range = false, add = false) {
    const start = visible.findIndex(
      (i) => i.id === (anchor.current || selected?.id),
    );
    const end = visible.findIndex((i) => i.id === id);
    const base = choosing
      ? ids
      : selected && selected.id !== id
        ? [selected.id]
        : [];
    if (range && start >= 0) {
      const span = visible
        .slice(Math.min(start, end), Math.max(start, end) + 1)
        .map((i) => i.id);
      setSelection(add ? [...new Set([...base, ...span])] : span);
    } else {
      anchor.current = id;
      setSelection(
        base.includes(id) ? base.filter((x) => x !== id) : [...base, id],
      );
    }
  }
  function targetFor(id: string): MailTarget {
    return { folder, generation, id, ...(ids.includes(id) ? { ids } : {}) };
  }
  const ref = source({
    folder,
    generation: selectedGeneration,
    id: selected?.id || "",
  });
  const [destination, setDestination] = useState<{
    action: "move" | "copy";
    target: MailTarget;
  }>();
  const [folderFilter, setFolderFilter] = useState("");
  const [fileList, setFileList] = useState<FileListTarget>();
  function chooseDestination(action: "move" | "copy", target: MailTarget) {
    setFolderFilter("");
    setDestination({ action, target });
  }
  const detail = useQuery({
    queryKey: ["message", ref],
    queryFn: () => api<Message>("message?" + params(ref)),
    enabled: !!selected && !!generation,
    staleTime: 0,
  });
  const current = detail.data;
  const { resolvedMode } = useAppearance();
  const [darkMail] = useDarkMail();
  const [readerOverride, setReaderOverride] = useState<boolean>();
  useEffect(
    () => setReaderOverride(undefined),
    [folder, selected?.id, selectedGeneration, darkMail, resolvedMode],
  );
  const useDarkColors = readerOverride ?? darkMail;
  const toggleLabel = useDarkColors
    ? "Show original colours"
    : "Use dark colours";

  useEffect(() => {
    if (current) {
      void qc.invalidateQueries({ queryKey: ["messages", folder] });
      void qc.invalidateQueries({ queryKey: ["folders"] });
    }
  }, [current, folder, qc]);
  useEffect(() => {
    if (selected && generation && selectedGeneration !== generation)
      setSelected(null);
  }, [selected, generation, selectedGeneration]);
  function switchFolder(name: string, filter = "all") {
    clearSelection();
    setQueueSelection("");
    setFolder(name);
    setView(filter);
    setQ("");
    setInput("");
    setPage(0);
    setSelected(null);
    setNav(false);
  }
  async function run(fn: () => Promise<void>) {
    setBusy(true);

    try {
      await fn();
    } catch (e) {
      toast.danger((e as Error).message);
    } finally {
      setBusy(false);
    }
  }
  const history = useMailHistory(busy, run, async (entry) => {
    if (entry.restoreFolder && entry.folder === entry.restoreFolder.name)
      switchFolder(entry.folder);
    clearSelection();
    if (
      !entry.link &&
      entry.folder === ref.folder &&
      selected &&
      ref.generation === entry.generation &&
      entry.ids.includes(ref.id)
    ) {
      if (["move", "delete", "unread"].includes(entry.action))
        setSelected(null);
      else if (["flag", "unflag"].includes(entry.action))
        setSelected({ ...selected, flagged: entry.action === "flag" });
    }
    await Promise.all(
      ["messages", "folders", "linked-folders"].map((key) =>
        qc.invalidateQueries({ queryKey: [key] }),
      ),
    );
  });
  const processMail = useProcess(
    session,
    ({ folder, generation, ids }) => {
      if (
        ref.folder === folder &&
        ref.generation === generation &&
        ids.includes(ref.id)
      )
        setSelected(null);
      clearSelection();
    },
    (target, dest, receipt) => {
      history.remember("move", target, receipt, dest);
      if (
        ref.folder === target.folder &&
        ref.generation === target.generation &&
        ref.id === target.id
      )
        setSelected(null);
      clearSelection();
    },
  );
  async function act(
    action: string,
    dest?: string,
    target: MailTarget = ref,
  ): Promise<void> {
    if (target.generation === "smart") {
      for (const real of splitTarget(target))
        if (real.folder !== dest) await act(action, dest, real);
      return;
    }
    try {
      const result = await api<Receipt>("action", { ...target, action, dest });
      if (action === "delete")
        history.forget(target.folder, target.ids || [target.id]);
      else history.remember(action, target, result, dest);
    } catch (error) {
      void qc.invalidateQueries({ queryKey: ["messages"] });
      throw error;
    }
    void qc.invalidateQueries({ queryKey: ["folders"] });
    if (target.ids) clearSelection();
    if (
      selected &&
      (target.ids?.includes(ref.id) ?? target.id === ref.id) &&
      target.folder === ref.folder &&
      target.generation === ref.generation
    ) {
      if (["move", "delete", "unread"].includes(action)) {
        setSelected(null);
        qc.removeQueries({ queryKey: ["message", ref] });
      } else if (action === "flag" || action === "unflag")
        setSelected({ ...selected, flagged: action === "flag" });
    }
    await qc.invalidateQueries({ queryKey: ["messages"] });
  }
  async function moveRole(role: string, target: MailTarget = ref) {
    let dest = folders.data?.find((f) => f.role === role)?.name;
    if (!dest) {
      dest = role === "trash" ? "Trash" : role === "junk" ? "Junk" : "Archive";
      await api("folders", { name: dest });
      await folders.refetch();
    }
    await act("move", dest, target);
  }
  async function removeMessage(target: MailTarget = ref, bypass = false) {
    if (!isTrash && !bypass) return moveRole("trash", target);
    if (
      await confirm({
        title:
          target.ids && target.ids.length > 1
            ? "Permanently delete " + target.ids.length + " messages?"
            : "Permanently delete this message?",
        description:
          bypass && !isTrash
            ? "This will bypass Trash. You cannot undo permanent deletion."
            : "You cannot undo permanent deletion.",
        confirmLabel: "Delete",
        tone: "danger",
      })
    )
      await act("delete", undefined, target);
  }
  async function respond(
    mode: "reply" | "all" | "forward" | "edit",
    target = ref,
  ) {
    const current = await qc.fetchQuery({
      queryKey: ["message", target],
      queryFn: () => api<Message>("message?" + params(target)),
      staleTime: Infinity,
    });
    void qc.invalidateQueries({ queryKey: ["messages"] });
    const d = newDraft(),
      forward = mode === "forward";
    d.To = forward ? "" : current.replyTo;
    const address = (a: string) =>
      (a.match(/<([^>]+)>/)?.[1] || a.trim()).toLowerCase();
    const seen = new Set([
      session.email.toLowerCase(),
      ...(activeBox?.sendingAliases ?? []),
      ...d.To.split(/,(?=(?:[^"]*"[^"]*")*[^"]*$)/).map(address),
    ]);
    if (mode === "all")
      d.Cc = [current.to, current.cc]
        .filter(Boolean)
        .join(", ")
        .split(/,(?=(?:[^"]*"[^"]*")*[^"]*$)/)
        .map((a) => a.trim())
        .filter((a) => {
          const key = address(a);
          if (!key || seen.has(key)) return false;
          seen.add(key);
          return true;
        })
        .join(", ");
    d.Subject =
      (forward ? "Fwd: " : "Re: ") +
      current.subject.replace(forward ? /^fwd:\s*/i : /^re:\s*/i, "");
    const attribution =
      (stamp(current.date, true)
        ? "On " + stamp(current.date, true) + ", "
        : "") +
      current.sender +
      " wrote:";
    const label = document.createElement("p");
    label.textContent = attribution;
    const original = current.html
      ? cleanHtml(current.body)
      : "<p>" + escapeLines(current.body) + "</p>";
    d.html =
      mode === "edit"
        ? original
        : "<p><br></p><p><br></p>" +
          label.outerHTML +
          '<blockquote type="cite" style="margin:0 0 0 .5em;padding-left:1em;border-left:3px solid #8c9bb3">' +
          original +
          "</blockquote>";
    if (!forward) {
      d["In-Reply-To"] = current.messageId;
      d.References = [current.references, current.messageId]
        .filter(Boolean)
        .join(" ");
    }
    if (mode === "edit") {
      d.originalFolder = target.folder;
      d.originalGeneration = target.generation;
      d.originalId = target.id;
      const savedFrom = address(current.sender);
      // A removed alias must prompt for a new identity instead of exposing
      // the primary address when an old IMAP draft is reopened.
      if (
        activeBox?.sendingAliases &&
        savedFrom &&
        savedFrom !== session.email.toLowerCase()
      )
        d.sendAs = savedFrom;
      d.To = current.to;
      d.Cc = current.cc;
      d.Bcc = current.bcc;
      d.Subject = current.subject;
      d["In-Reply-To"] = current.inReplyTo;
      d.References = current.references;
    }
    let files: { id: string }[] = [];
    const copies = current.attachments.filter(
      (a) =>
        forward ||
        mode === "edit" ||
        (a.cid && d.html?.includes('src="cid:' + a.cid + '"')),
    );
    if (copies.length) {
      const data = new FormData();
      for (const a of copies) {
        const response = await fetch(
          "/api/download?" + params({ ...target, part: String(a.index) }),
        );
        if (!response.ok) throw Error("Could not copy attachment " + a.name);
        data.append("files", await response.blob(), a.name);
      }
      files = await api<{ id: string }[]>(
        "draft-files?draft=" + encodeURIComponent(d.id),
        data,
      );
    }
    const inline = new Set<string>();
    d.html = remapImages(d.html, (cid) => {
      const index = copies.findIndex((a) => a.cid === cid);
      if (index < 0) return;
      const id = files[index].id;
      inline.add(id);
      return "cid:" + id + "@glass-mail";
    });
    d.inlineIds = [...inline];
    d.body = alternative(d.html);
    if (files.length) {
      try {
        await api("drafts", d);
      } catch (error) {
        await api("drafts", { id: d.id }, "DELETE");
        throw error;
      }
    }
    void qc.invalidateQueries({ queryKey: ["folders"] });
    setDraft(d);
  }
  const names = [...(folders.data || [])].sort(
    (a, b) =>
      roleOrder.indexOf(a.role) - roleOrder.indexOf(b.role) ||
      a.name.localeCompare(b.name),
  );
  const trashFolder = names.find((f) => f.role === "trash");
  const binPrefix =
    trashFolder?.canNest && trashFolder.delimiter
      ? trashFolder.name + trashFolder.delimiter
      : "[Deleted] ";
  const inTrash = (name: string) => name.startsWith(binPrefix) && !!trashFolder;
  const displayName = (name: string) =>
    inTrash(name) ? name.slice(binPrefix.length) : name;
  const addMailbox = () =>
    void navigate(() => {
      setNav(false);
      setSettings("mailboxes");
    });
  const title = isOutbox
    ? "Outbox"
    : isDrafts
      ? "Drafts"
      : folder.toUpperCase() === "INBOX"
        ? "Inbox"
        : displayName(folder);
  const role = names.find((f) => f.name === folder)?.role;
  const isTrash = role === "trash";
  const outgoing = role === "sent" || role === "drafts";
  useEffect(() => {
    if (page > 0 && list.data && page * 50 >= list.data.total) {
      setPage(Math.max(0, Math.ceil(list.data.total / 50) - 1));
      setSelected(null);
    }
  }, [page, list.data]);
  const error =
    folders.error ||
    list.error ||
    windowList.error ||
    detail.error ||
    drafts.error;
  const failedResource = folders.error
    ? "folders"
    : list.error || windowList.error
      ? "messages"
      : detail.error
        ? "this message"
        : "drafts";
  useEffect(() => {
    if (!error) return;
    const id = toast.danger(`Couldn’t load ${failedResource}`, {
      description: /\b502\b/.test(error.message)
        ? "The mail server is temporarily unavailable (502)."
        : error.message,
      timeout: 0,
      action: {
        label: "Retry",
        onClick: () => {
          void qc.refetchQueries({
            type: "active",
            predicate: ({ queryKey, state }) =>
              state.status === "error" &&
              ["folders", "messages", "message", "drafts"].includes(
                String(queryKey[0]),
              ),
          });
        },
      },
    });
    return () => toast.dismiss(id);
  }, [error, failedResource, qc]);

  usePhoneViewport(phone);
  const desktopMode =
    useSyncExternalStore(watchSize, () => wide.matches) && !phone;
  const sortOptions = [
    { value: "newest", label: "Newest first" },
    { value: "oldest", label: "Oldest first" },
    outgoing || isDrafts
      ? { value: "recipient", label: "Recipient" }
      : { value: "sender", label: "Sender" },
    { value: "subject", label: "Subject" },
  ];
  const filters = [
    { value: "all", label: "All messages" },
    { value: "unread", label: "Unread" },
    { value: "flagged", label: "Flagged" },
    ...(session.providers.length
      ? [
          "urgent",
          "spam",
          "phishing",
          "promotional",
          "personal",
          "work",
          "finance",
          "receipt",
          "newsletter",
          "notification",
          "travel",
          "other",
        ].map((k) => ({
          value: "category/" + k,
          label: k[0].toUpperCase() + k.slice(1),
        }))
      : []),
  ];
  const heading = smart
    ? view === "vip"
      ? "VIP"
      : "Flagged"
    : view === "all"
      ? title
      : filters.find((x) => x.value === view)?.label;
  useTabTitle(
    [
      draft
        ? draft["In-Reply-To"]
          ? "Reply"
          : draft.Subject.startsWith("Fwd: ")
            ? "Forward"
            : "New message"
        : choosing
          ? ids.length + " selected"
          : queued?.subject || selected?.subject,
      q.trim() && "Search",
      heading,
      session.email,
    ]
      .filter(Boolean)
      .join(" – "),
  );
  const selectView = (v: string) => {
    setView(v);
    setPage(0);
    setSelected(null);
  };
  type MailFolder = (typeof names)[number];
  const cleanupKey =
    "glass-mail.cleanup." +
    JSON.stringify([session.primaryEmail, session.email, session.protocol]);
  const cleanupOptions = [
    "spam",
    "phishing",
    "promotional",
    "newsletter",
    "notification",
    "other",
    "receipt",
    "finance",
    "travel",
    "personal",
    "work",
  ];
  const [cleanupTags, setCleanupTags] = useState<string[]>(() => {
    try {
      const saved = JSON.parse(localStorage.getItem(cleanupKey) || "null");
      if (
        Array.isArray(saved) &&
        saved.length &&
        saved.every((tag) => cleanupOptions.includes(tag))
      )
        return saved;
    } catch {}
    return ["spam", "phishing"];
  });
  useInboxNotifications(session, cleanupTags);
  useNotificationInbox(
    session,
    (mailbox) =>
      void navigate(() => {
        if (
          mailbox.email !== session.email ||
          mailbox.protocol !== session.protocol
        )
          return switchMailbox(mailbox);
        switchFolder("INBOX");
        void qc.invalidateQueries({ queryKey: ["messages", "INBOX"] });
      }),
  );
  async function moveFolderMessages(
    action: "cleanup" | "empty",
    source: string,
  ) {
    try {
      const result = await api<{
        ok: boolean;
        generation: string;
        dest: string;
        moved: number;
        receipts: Receipt[];
      }>("folders", {
        action,
        folder: source,
        tags: action === "cleanup" ? cleanupTags : undefined,
      });
      for (const receipt of result.receipts) {
        history.remember(
          "move",
          { folder: source, generation: result.generation },
          receipt,
          result.dest,
        );
      }
      if (
        ref.folder === source &&
        result.moved &&
        (action === "empty" ||
          result.receipts.some(
            (r) => r.changed.includes(ref.id) || !r.changed.length,
          ))
      )
        setSelected(null);
      if (folder === source || smart) clearSelection();
      if (!result.ok)
        toast.danger("Move interrupted. Check both folders before retrying.");
      else if (result.moved)
        toast.success(
          `Moved ${result.moved} ${result.moved === 1 ? "message" : "messages"} to ${result.dest}`,
        );
      else
        toast.info(
          action === "cleanup"
            ? "No messages matched the cleanup categories."
            : "Junk is already empty.",
        );
    } finally {
      await Promise.all(
        ["folders", "messages"].map((key) =>
          qc.invalidateQueries({ queryKey: [key] }),
        ),
      );
    }
  }
  async function changeFolder(action: string, source: string, name?: string) {
    const separator = names.find((f) => f.name === source)?.delimiter;
    if (action === "status") {
      const status = await api<{
        total: number;
        unread: number;
        uidValidity?: number;
        nextUid?: number;
      }>("folders", { action, folder: source });
      setNav(false);
      setInfo({ folder: source, ...status });
      return;
    }
    const recycle = action === "trash-folder";
    const result = await api<Receipt>("folders", {
      action: recycle ? "rename" : action,
      folder: source,
      name,
    });
    if (recycle && name) {
      history.deletedFolder(source, name, separator);
      if (
        folder === source ||
        (separator && folder.startsWith(source + separator))
      )
        switchFolder("INBOX");
      if (smart) setSelected(null);
      toast.success("Moved folder to Trash");
    }
    if (action === "rename" && name) history.rename(source, name, separator);
    if (["empty", "empty-bypass", "delete"].includes(action))
      history.forget(source);
    if (action === "empty" && trashFolder?.name === source) {
      for (const child of names)
        if (inTrash(child.name)) history.forget(child.name);
      if (inTrash(folder)) switchFolder(source);
      if (smart && inTrash(ref.folder)) setSelected(null);
    }
    if (["read", "unread"].includes(action))
      history.remember(
        action,
        { folder: source, generation: result.generation },
        result,
      );
    if (action === "delete" && source === folder) switchFolder("INBOX");
    if (["empty", "empty-bypass"].includes(action) && source === folder)
      switchFolder(folder);
    if (
      smart &&
      ["empty", "empty-bypass", "delete"].includes(action) &&
      ref.folder === source
    )
      setSelected(null);
    if (
      action === "rename" &&
      name &&
      (folder === source ||
        (separator && folder.startsWith(source + separator)))
    )
      switchFolder(name + folder.slice(source.length));
    if (action === "create" && name) switchFolder(name);
    if (
      ["empty", "empty-bypass", "delete", "rename", "trash-folder"].includes(
        action,
      )
    ) {
      qc.removeQueries({ queryKey: ["message"], type: "inactive" });
      qc.removeQueries({ queryKey: ["messages"], type: "inactive" });
    }
    await Promise.all([
      qc.invalidateQueries({ queryKey: ["folders"] }),
      qc.invalidateQueries({ queryKey: ["messages"] }),
    ]);
  }
  function editFolder(from?: string, prefix?: string) {
    setNav(false);
    setFolderError("");
    setMailbox(from || "");
    setFolderEdit({ from, prefix });
  }
  async function destroyFolder(
    action: "empty" | "empty-bypass" | "delete",
    f: MailFolder,
  ) {
    if (action === "empty" && f.role === "junk") {
      await moveFolderMessages("empty", f.name);
      return;
    }
    if (action === "delete" && !f.name.startsWith(binPrefix)) {
      const target = binPrefix + f.name;
      if (
        names.some(
          (item) =>
            item.name === target ||
            (f.delimiter && item.name.startsWith(target + f.delimiter)),
        )
      ) {
        toast.info("Restore or rename the previously deleted folder first.");
        return;
      }
      if (
        await confirm({
          title: "Delete “" + f.name + "”?",
          description:
            "Move the folder and its contents to Trash. You can undo this or choose Restore folder later.",
          confirmLabel: "Delete",
        })
      )
        await changeFolder("trash-folder", f.name, target);
      return;
    }
    const verb = action === "delete" ? "Delete" : "Empty";
    if (
      await confirm({
        title: verb + " “" + displayName(f.name) + "”?",
        description:
          action === "empty" && f.role === "trash"
            ? "Permanently delete all messages and subfolders in Trash, including everything inside them. This cannot be undone."
            : action !== "delete"
              ? "Permanently delete every message in this folder. This cannot be undone. Subfolders are unaffected."
              : "Permanently delete this folder and all its messages. This cannot be undone.",
        tone: "danger",
        confirmLabel:
          action === "delete" || action === "empty-bypass" || f.role === "trash"
            ? "Delete permanently"
            : verb,
      })
    )
      await changeFolder(action, f.name);
  }
  const activeBox = session.mailboxes.find(
    (m) => m.email === session.email && m.protocol === session.protocol,
  );
  const configure: Configure = (box, section) =>
    void navigate(() => {
      setNav(false);
      setEditingBox({ box, section });
    });
  const others = session.mailboxes.filter((m) => m !== activeBox);
  async function transfer(
    box: LinkedBox,
    target: MailTarget,
    dest: string,
    copy = false,
  ) {
    if (
      busy ||
      (!smart && (target.folder !== folder || target.generation !== generation))
    )
      return;
    setBusy(true);
    try {
      for (const part of splitTarget(target)) {
        const ids = part.ids || [part.id];
        const result = await api<Receipt>("mailboxes", {
          action: "transfer",
          email: box.email,
          protocol: box.protocol,
          folder: part.folder,
          generation: part.generation,
          ids,
          dest,
          copy,
        });
        history.remember(copy ? "copy" : "move", part, result, dest, box);
        if (
          !copy &&
          selected &&
          part.folder === ref.folder &&
          ids.includes(ref.id)
        )
          setSelected(null);
      }
      clearSelection();
      setDestination(undefined);
      toast.success(
        (copy ? "Copied to " : "Moved to ") + box.email + " · " + dest,
      );
    } catch (e) {
      toast.danger((e as Error).message);
    } finally {
      for (const key of ["folders", "messages", "linked-folders"])
        void qc.invalidateQueries({ queryKey: [key] });
      setBusy(false);
    }
  }
  const folderRow = (f: MailFolder) => {
    const Icon = icons[f.role] || FolderIcon;
    const custom = f.role === "folder";
    const deleted = custom && f.name.startsWith(binPrefix);
    const folderName =
      custom || f.role === "special"
        ? displayName(f.name)
        : f.role[0].toUpperCase() + f.role.slice(1);
    const badge = (f.role === "drafts" ? draftCount : f.unread) || undefined;
    const command = (action: string) =>
      void run(() => changeFolder(action, f.name));
    const children =
      !!f.delimiter &&
      names.some((n) => n.name.startsWith(f.name + f.delimiter));
    return (
      <DropZone<MailTarget>
        key={f.name}
        id={"folder-" + f.name}
        label={f.name}
        appearance="fill"
        accept="messages"
        disabled={busy || (!smart && f.name === folder) || f.role === "special"}
        onDrop={({ item }) => {
          if (
            busy ||
            item.data.folder !== folder ||
            item.data.generation !== generation ||
            (!smart && folder === f.name)
          )
            return false;
          setBusy(true);
          return act("move", f.name, item.data)
            .then(() => toast.success("Moved to " + f.name))
            .catch((e) => {
              toast.danger(e.message);
              throw e;
            })
            .finally(() => setBusy(false));
        }}
      >
        <ContextMenu.Root disabled={busy}>
          <ContextMenu.Trigger>
            <ListRow
              title={folderName}
              aria-label={folderName}
              aria-description={
                badge
                  ? badge + (f.role === "drafts" ? " drafts" : " unread")
                  : undefined
              }
              trailing={badge}
              selected={f.name === folder && view === "all"}
              icon={<Icon />}
              onClick={() => void navigate(() => switchFolder(f.name))}
            />
          </ContextMenu.Trigger>
          <ContextMenu.Popup>
            <ContextMenu.Item
              icon={<FolderIcon />}
              onClick={() => void navigate(() => switchFolder(f.name))}
            >
              Open folder
            </ContextMenu.Item>
            <ContextMenu.Item
              icon={<Sparkles />}
              onClick={() => processBox({ folder: f.name })}
            >
              Process
            </ContextMenu.Item>
            {session.native && !activeBox?.disabled && (
              <ContextMenu.Item
                icon={<IconGitBranch />}
                onClick={() => processBox({ folder: f.name, rules: true })}
              >
                Run rules
              </ContextMenu.Item>
            )}
            {f.canNest && f.delimiter && (
              <ContextMenu.Item
                icon={<FolderPlus />}
                onClick={() => editFolder(undefined, f.name + f.delimiter)}
              >
                New subfolder
              </ContextMenu.Item>
            )}
            {deleted && (
              <ContextMenu.Item
                icon={<Restore />}
                onClick={() =>
                  void run(() =>
                    changeFolder(
                      "rename",
                      f.name,
                      f.name.slice(binPrefix.length),
                    ),
                  )
                }
              >
                Restore folder
              </ContextMenu.Item>
            )}
            {custom && (
              <ContextMenu.Item
                icon={<Pencil />}
                onClick={() => editFolder(f.name)}
              >
                Rename
              </ContextMenu.Item>
            )}
            <ContextMenu.Separator />
            <ContextMenu.Item
              icon={<MailOpen />}
              onClick={() => command("read")}
            >
              Mark all as read
            </ContextMenu.Item>
            <ContextMenu.Item icon={<Mail />} onClick={() => command("unread")}>
              Mark all as unread
            </ContextMenu.Item>
            {f.subscribed != null && (
              <ContextMenu.Item
                icon={f.subscribed ? <BellOff /> : <Bell />}
                onClick={() =>
                  command(f.subscribed ? "unsubscribe" : "subscribe")
                }
              >
                {f.subscribed ? "Unsubscribe" : "Subscribe"}
              </ContextMenu.Item>
            )}
            <ContextMenu.Item icon={<Info />} onClick={() => command("status")}>
              Folder information
            </ContextMenu.Item>
            {(custom || f.role === "inbox") && (
              <ContextMenu.Item
                icon={<BrushCleaning />}
                disabled={busy}
                onClick={() =>
                  void run(() => moveFolderMessages("cleanup", f.name))
                }
              >
                Cleanup
              </ContextMenu.Item>
            )}
            {(custom || f.role === "junk" || f.role === "trash") && (
              <>
                <ContextMenu.Separator />
                <ContextMenu.Item
                  tone={f.role === "junk" ? undefined : "danger"}
                  disabled={busy}
                  icon={<Trash />}
                  onClick={() => void run(() => destroyFolder("empty", f))}
                >
                  Empty
                </ContextMenu.Item>
                {f.role === "junk" && (
                  <ContextMenu.Item
                    tone="danger"
                    disabled={busy}
                    icon={<Trash2 />}
                    onClick={() =>
                      void run(() => destroyFolder("empty-bypass", f))
                    }
                  >
                    Empty bypass Trash
                  </ContextMenu.Item>
                )}
              </>
            )}
            {custom && (
              <>
                <ContextMenu.Item
                  tone="danger"
                  icon={<Trash2 />}
                  disabledReason={
                    children && deleted
                      ? "Move or delete subfolders first"
                      : undefined
                  }
                  onClick={() => void run(() => destroyFolder("delete", f))}
                >
                  {deleted ? "Delete folder permanently" : "Delete folder"}
                </ContextMenu.Item>
              </>
            )}
          </ContextMenu.Popup>
        </ContextMenu.Root>
      </DropZone>
    );
  };
  const reactions = useReactions(session.primaryEmail);
  const [pickerTarget, setPickerTarget] = useState<MailTarget>();
  const sendReaction = (target: MailTarget, emoji: string) =>
    void run(async () => {
      const payload = { ...target, emoji, request: crypto.randomUUID() };
      let confirmedAuthor: string | undefined;
      if (session.confirmReactions !== false) {
        const { author, subject } = await api<{
          author: string;
          subject: string;
        }>("reaction-preview", payload);
        if (
          !(await confirm({
            title: "Send reaction?",
            tone: "default",
            icon: <Send />,
            description: (
              <div className="reaction-confirm">
                <span className="mail-emoji">{emoji}</span>
                <strong>
                  <bdi>{author}</bdi>
                </strong>
                <span>
                  <bdi>{subject}</bdi>
                </span>
              </div>
            ),
            confirmLabel: "Send reaction",
          }))
        )
          return;
        confirmedAuthor = author;
      }
      const sent = await api<{ warning?: string }>("react", {
        ...payload,
        confirmedAuthor,
      });
      if (sent.warning) toast.info(sent.warning);
      else {
        reactions.remember(emoji);
        toast.success("Reaction sent " + emoji);
      }
      void qc.invalidateQueries({ queryKey: ["folders"] });
      void qc.invalidateQueries({ queryKey: ["messages"] });
    });
  function reactionBar(target: MailTarget, context?: boolean) {
    if (
      outgoing ||
      isDrafts ||
      activeBox?.canSend === false ||
      activeBox?.disabled
    )
      return null;
    return (
      <ReactionBar
        quick={reactions.quick}
        disabled={busy}
        context={context}
        more={() => setPickerTarget(target)}
        send={(emoji) => sendReaction(target, emoji)}
      />
    );
  }
  const messageActions = (
    item: Summary,
    gen: string,
    context: boolean,
    row = context,
  ) => {
    const group = row && ids.includes(item.id) && ids.length > 1;
    const allRead = group ? picked.every((i) => i.seen) : item.seen;
    const allFlagged = group ? picked.every((i) => i.flagged) : item.flagged;
    const target = source({ folder, generation: gen, id: item.id });
    const batch: MailTarget = row ? targetFor(item.id) : target;
    const M = context ? ContextMenu : Menu;
    const address = item.sender.match(/<([^>]+)>/)?.[1] || item.sender.trim();
    const apply = (action: string, dest?: string) =>
      void run(() => act(action, dest, batch));
    const reply = (mode: "reply" | "all" | "forward" | "edit") =>
      void navigate(() => respond(mode, target));
    return (
      <>
        {!group && row && reactionBar(target, context)}
        {!row && current && (
          <M.Item icon={<Info />} onClick={() => setDetails(true)}>
            Message details
          </M.Item>
        )}
        <M.Item
          icon={<Sparkles />}
          onClick={() => processBox({ ...batch, ids: batch.ids || [batch.id] })}
        >
          Process
        </M.Item>
        {session.native && !activeBox?.disabled && (
          <M.Item
            icon={<IconGitBranch />}
            onClick={() =>
              processBox({
                ...batch,
                ids: batch.ids || [batch.id],
                rules: true,
              })
            }
          >
            Run rules
          </M.Item>
        )}
        {!group && vip.blockActions(address, context)}
        {row && (
          <M.Item
            icon={<ListChecks />}
            onClick={() => {
              setSelectMode(true);
              toggle(item.id);
            }}
          >
            {ids.includes(item.id) ? "Deselect" : "Select message"}
          </M.Item>
        )}
        {row && !group && (
          <>
            <M.Item
              icon={<MailOpen />}
              onClick={() =>
                void navigate(() => {
                  clearSelection();
                  setSelectedGeneration(gen);
                  setSelected(item);
                })
              }
            >
              Open message
            </M.Item>
          </>
        )}
        {!group && (row || !phone) && (
          <>
            <M.Item icon={<Reply />} onClick={() => reply("reply")}>
              Reply
            </M.Item>
            <M.Item icon={<ReplyAll />} onClick={() => reply("all")}>
              Reply all
            </M.Item>
            <M.Item icon={<Forward />} onClick={() => reply("forward")}>
              Forward
            </M.Item>
            <M.Separator />
          </>
        )}
        <M.Item
          icon={allRead ? <Mail /> : <MailCheck />}
          onClick={() => apply(allRead ? "unread" : "read")}
        >
          {allRead ? "Mark unread" : "Mark read"}
        </M.Item>
        <M.Item
          icon={<Flag />}
          onClick={() => apply(allFlagged ? "unflag" : "flag")}
        >
          {allFlagged ? "Remove flag" : "Flag message"}
        </M.Item>
        <M.Separator />
        {(["move", "copy"] as const).map((action) => (
          <M.Item
            key={action}
            icon={action === "move" ? <FolderInput /> : <Copy />}
            onClick={() => chooseDestination(action, batch)}
          >
            {action === "move" ? "Move to" : "Copy to"}
          </M.Item>
        ))}
        {role !== "archive" && (
          <M.Item
            icon={<Archive />}
            onClick={() => void run(() => moveRole("archive", batch))}
          >
            Archive
          </M.Item>
        )}
        {role === "junk" || isTrash || role === "archive" ? (
          <M.Item icon={<Restore />} onClick={() => apply("move", "INBOX")}>
            Move to Inbox
          </M.Item>
        ) : (
          <M.Item
            icon={<ShieldAlert />}
            onClick={() => void run(() => moveRole("junk", batch))}
          >
            Move to Junk
          </M.Item>
        )}
        <M.Separator />
        {!group && (
          <>
            <M.Item icon={<FilePenLine />} onClick={() => reply("edit")}>
              Edit a copy
            </M.Item>
            {address && (
              <M.Submenu label="Sender" icon={<Mail />}>
                <M.Item
                  icon={<Star />}
                  onClick={() => void vip.toggle(address)}
                >
                  {vip.has(address) ? "Remove from VIP" : "Add to VIP"}
                </M.Item>
                <M.Item
                  icon={<Copy />}
                  onClick={() =>
                    void run(async () => {
                      await navigator.clipboard.writeText(address);
                      toast.success("Address copied");
                    })
                  }
                >
                  Copy email address
                </M.Item>
                <M.Item
                  icon={<SquarePen />}
                  onClick={() => editDraft({ ...newDraft(), To: address })}
                >
                  New message
                </M.Item>
                <M.Item
                  icon={<Search />}
                  onClick={() => {
                    selectView("all");
                    setInput(address);
                    setQ(address);
                  }}
                >
                  Search this folder
                </M.Item>
              </M.Submenu>
            )}
            <M.Item
              icon={<IconGitBranch />}
              onClick={() =>
                void run(async () => {
                  setFlow(await api<string>("headers?" + params(target)));
                })
              }
            >
              Mail flow
            </M.Item>
            <M.Item
              icon={<FileText />}
              onClick={() =>
                void run(async () => {
                  const response = await fetch(
                    "/api/download?" + params(target),
                  );
                  if (!response.ok)
                    throw Error("Could not load original message");
                  setOriginal(await response.text());
                })
              }
            >
              View source
            </M.Item>
            <M.LinkItem
              icon={<Download />}
              href={"/api/download?" + params(target)}
            >
              Download original
            </M.LinkItem>
          </>
        )}
        <M.Item
          icon={<Trash2 />}
          tone="danger"
          onClick={() => void run(() => removeMessage(batch))}
        >
          {isTrash ? "Delete permanently" : "Move to Trash"}
        </M.Item>
      </>
    );
  };
  const draftActions = (d: Draft) => (
    <>
      {" "}
      <Menu.Item icon={<FilePenLine />} onClick={() => editDraft(d)}>
        Edit draft
      </Menu.Item>
      <Menu.Item
        tone="danger"
        icon={<Trash2 />}
        disabled={d.id === draft?.id}
        onClick={() =>
          void run(async () => {
            if (
              await confirm({
                title: "Discard this draft?",
                confirmLabel: "Discard",
                tone: "danger",
              })
            ) {
              if (d.originalFolder && d.originalGeneration && d.originalId)
                await moveRole("trash", {
                  folder: d.originalFolder,
                  generation: d.originalGeneration,
                  id: d.originalId,
                });
              await api("drafts", { id: d.id }, "DELETE");
              await drafts.refetch();
            }
          })
        }
      >
        Discard draft
      </Menu.Item>
    </>
  );
  const [shortcuts, setShortcuts] = useState(false);
  const [jump, setJump] = useState<{ end: boolean; open: boolean }>();
  useEffect(() => {
    setJump(undefined);
  }, [folder, view, sort, q, generation]);
  useEffect(() => {
    if (!jump || windowList.loading) return;
    setJump(undefined);
    const entries =
      windowList.rows.current?.querySelectorAll<HTMLElement>(".mail-row");
    const target = entries?.[jump.end ? entries.length - 1 : 0];
    if (
      !target ||
      document.querySelector('[role="dialog"],[role="alertdialog"]')
    )
      return;
    target.focus();
    if (jump.open) target.click();
  }, [jump, windowList.loading, windowList.rows]);
  useEffect(() => {
    function key(e: KeyboardEvent) {
      const el = e.target;
      if (
        e.defaultPrevented ||
        e.isComposing ||
        e.altKey ||
        busy ||
        draft ||
        !(el instanceof HTMLElement) ||
        el.isContentEditable ||
        document.querySelector(
          "[role=dialog],[role=alertdialog],[role=menu]:not([data-closed]),[role=listbox],[data-dnd]",
        )
      )
        return;
      const key = e.key.toLowerCase(),
        mod = e.metaKey || e.ctrlKey;
      const root = document.querySelector<HTMLElement>(".mail-window");
      if (!root || (el !== document.body && !root.contains(el))) return;
      const search = root.querySelector<HTMLInputElement>(".search input");
      const rows = Array.from(
        root.querySelectorAll<HTMLElement>(".rows .mail-row"),
      );
      const folders = Array.from(
        root.querySelectorAll<HTMLElement>(".mail-nav .fa-list-row"),
      );
      const row = el.closest<HTMLElement>(".mail-row");
      const nav = el.closest<HTMLElement>(".mail-nav .fa-list-row");
      const step = (entries: HTMLElement[], index: number) => {
        if (key === "home") return 0;
        if (key === "end") return entries.length - 1;
        const distance = key.startsWith("page")
          ? Math.max(
              1,
              Math.floor(
                (entries[0]?.closest(".rows,nav")?.clientHeight || 0) /
                  (entries[0]?.offsetHeight || 1),
              ),
            )
          : 1;
        return Math.max(
          0,
          Math.min(
            entries.length - 1,
            index + (key.endsWith("up") ? -distance : distance),
          ),
        );
      };
      const openList = () =>
        rows.find((x) => x.hasAttribute("data-selected")) ?? rows[0] ?? search;
      const openNav = () =>
        folders.find((x) => x.hasAttribute("data-selected")) ?? folders[0];
      const movement = [
        "arrowup",
        "arrowdown",
        "home",
        "end",
        "pageup",
        "pagedown",
      ].includes(key);
      if (el === search && key === "arrowdown") {
        e.preventDefault();
        rows[0]?.focus();
        return;
      }
      if (
        el.closest(
          "input,textarea,select,[role=textbox],[role=combobox],[role=slider]",
        )
      )
        return;
      if (key === "f6" && !mod) {
        e.preventDefault();
        const panes = [openNav(), openList(), reader.current].filter(
          (x): x is HTMLElement => !!x && x.getClientRects().length > 0,
        );
        const index = panes.findIndex((x) =>
          x.closest(".list,.reader,.mail-nav")?.contains(el),
        );
        panes[
          (index + (e.shiftKey ? -1 : 1) + panes.length) % panes.length
        ]?.focus();
        return;
      }
      if (!mod && key === "?") {
        e.preventDefault();
        setShortcuts(true);
        return;
      }
      if (!mod && key === "/") {
        e.preventDefault();
        search?.focus();
        search?.select();
        return;
      }
      if (!mod && key === "c" && !e.repeat) {
        e.preventDefault();
        compose();
        return;
      }
      if (nav) {
        if (!mod && movement) {
          e.preventDefault();
          folders[step(folders, folders.indexOf(nav))]?.focus();
        }
        if (key === "arrowright") {
          e.preventDefault();
          openList()?.focus();
        }
        return;
      }
      if (!el.closest(".list,.reader") && el !== document.body) return;
      if (key === "escape") {
        if (choosing) {
          e.preventDefault();
          clearSelection();
        } else if (selected || queued) {
          e.preventDefault();
          back();
        }
        return;
      }
      if (mod && key === "a" && !isOutbox && !isDrafts && el.closest(".list")) {
        e.preventDefault();
        setSelectMode(true);
        setSelection(selectBatch());
        anchor.current = selectBatch()[0] || "";
        return;
      }
      if (!row && el.closest("button,a,[role=button],[role=toolbar]")) return;
      if (row && key === "arrowleft") {
        e.preventDefault();
        openNav()?.focus();
        return;
      }
      if (row && key === "arrowright" && (selected || queued) && !choosing) {
        e.preventDefault();
        reader.current?.focus();
        return;
      }
      if (!row && el.closest(".reader") && key === "arrowleft") {
        e.preventDefault();
        openList()?.focus();
        return;
      }
      const index = row
        ? rows.indexOf(row)
        : isOutbox
          ? outgoingRows.findIndex((r) => r === queued)
          : visible.findIndex((i) => i.id === selected?.id);
      if (
        movement &&
        rows.length &&
        (row ||
          el === document.body ||
          (el === reader.current && key.startsWith("arrow")))
      ) {
        e.preventDefault();
        const viewport = windowList.rows.current;
        if (
          windowList.windowed &&
          viewport &&
          (key === "home" || key === "end") &&
          !e.shiftKey
        ) {
          viewport.scrollTop = key === "end" ? viewport.scrollHeight : 0;
          windowList.measure(viewport);
          setJump({ end: key === "end", open: !mod && !selectMode });
          return;
        }
        const next = step(rows, index);
        rows[next].focus();
        if (isDrafts || (mod && !e.shiftKey)) return;
        if (isOutbox) {
          rows[next].click();
          return;
        }
        const id = visible[next]?.id;
        if (!id) return;
        if (e.shiftKey) {
          if (!anchor.current) anchor.current = visible[index]?.id || id;
          toggle(id, true, mod);
        } else if (!selectMode) rows[next].click();
        return;
      }
      if (isOutbox || isDrafts || e.repeat) return;
      const item = visible[index];
      if (!item) return;
      if (row && mod && key === " ") {
        e.preventDefault();
        toggle(item.id);
        return;
      }
      if (mod) return;
      if (row && key === "enter" && choosing) {
        e.preventDefault();
        clearSelection();
        opener.current = row;
        anchor.current = item.id;
        setSelectedGeneration(generation);
        setSelected(item);
        return;
      }
      if (choosing && !ids.length) return;
      const target = targetFor(ids[0] ?? item.id);
      const group = ids.length ? picked : [item];
      if (key === "delete") {
        e.preventDefault();
        void run(() => removeMessage(target, e.shiftKey));
      } else if (key === "f" || key === "u") {
        e.preventDefault();
        const action =
          key === "f"
            ? group.every((x) => x.flagged)
              ? "unflag"
              : "flag"
            : group.every((x) => x.seen)
              ? "unread"
              : "read";
        void run(() => act(action, undefined, target));
      } else if (key === "m" || key === "y") {
        e.preventDefault();
        chooseDestination(key === "m" ? "move" : "copy", target);
      } else if (key === "e" && role !== "archive") {
        e.preventDefault();
        void run(() => moveRole("archive", target));
      } else if ((key === "r" || key === "w") && group.length === 1) {
        e.preventDefault();
        void navigate(() =>
          respond(
            key === "w" ? "forward" : e.shiftKey ? "all" : "reply",
            source(target),
          ),
        );
      }
    }
    // Glass UX reserves unmodified Space for keyboard drag on the row.
    function selectionKey(event: KeyboardEvent) {
      if ((event.ctrlKey || event.metaKey) && event.key === " ") key(event);
    }
    window.addEventListener("keydown", selectionKey, true);
    window.addEventListener("keydown", key);
    return () => {
      window.removeEventListener("keydown", selectionKey, true);
      window.removeEventListener("keydown", key);
    };
  });
  const settingsShortcut = (
    <IconButton
      name="User settings"
      onClick={() =>
        void navigate(() => {
          setNav(false);
          setSettings("user");
        })
      }
    >
      <Settings />
    </IconButton>
  );
  const [actionsOpen, setActionsOpen] = useState(false);
  useEffect(() => {
    setActionsOpen(false);
  }, [selected?.id, phone]);
  const edge = useSwipe("x", (dx) => {
    if (dx < 60 || busy) return;
    if (selected || queued) back();
    else if (choosing) clearSelection();
    else setNav(true);
  });
  const index = visible.findIndex((i) => i.id === selected?.id);
  function step(direction: number) {
    if (queued) {
      const next = outgoingRows[outgoingRows.indexOf(queued) + direction];
      if (next) setQueueSelection(queueKey(next));
      return;
    }
    const i = visible[index + direction];
    if (!i || index < 0) return;
    anchor.current = i.id;
    setSelectedGeneration(generation);
    setSelected(i);
    setDetails(false);
    opener.current =
      windowList.rows.current?.querySelectorAll<HTMLElement>(".mail-row")[
        index + direction
      ] ?? null;
  }
  const filterMenu = (
    <>
      {!isDrafts && (
        <Menu.Root>
          <Menu.Trigger
            render={
              <Button
                aria-label="Filter messages"
                variant="ghost"
                size="sm"
                icon={<ListFilter />}
              />
            }
          />
          <Menu.Popup align="end">
            {filters.map((v) => (
              <Menu.Item
                key={v.value}
                onClick={() => selectView(v.value)}
                trail={view === v.value ? "✓" : undefined}
              >
                {v.label}
              </Menu.Item>
            ))}
          </Menu.Popup>
        </Menu.Root>
      )}
    </>
  );
  const accountMenu = (
    <Menu.Root>
      <Menu.Trigger
        render={
          <Button variant="ghost" aria-label="Account menu" size="sm">
            <Avatar
              size="md"
              name={session.settings.displayName || session.email}
              src={
                session.settings.myCard?.photo
                  ? "data:image/png;base64," + session.settings.myCard.photo
                  : undefined
              }
            />
          </Button>
        }
      />
      <Menu.Popup align="end">
        <Menu.Item disabled>{session.email}</Menu.Item>
        <Menu.Item trail="?" onClick={() => setShortcuts(true)}>
          Keyboard shortcuts
        </Menu.Item>
        <Menu.Item
          icon={<Undo2 />}
          trail={navigator.platform.includes("Mac") ? "⌘Z" : "Ctrl+Z"}
          disabled={busy || !history.label}
          onClick={history.undo}
        >
          {history.label ? "Undo " + history.label.toLowerCase() : "Undo"}
        </Menu.Item>
        {session.mailboxes
          .filter(
            (m) => m.email !== session.email || m.protocol !== session.protocol,
          )
          .map((m) => (
            <Menu.Item
              key={m.protocol + m.email}
              onClick={() => void navigate(() => switchMailbox(m))}
            >
              {m.email} · {m.protocol === "pop" ? "POP3" : "IMAP"}
            </Menu.Item>
          ))}
        <Menu.Separator />
        <Menu.Item
          icon={<UserRound />}
          onClick={() => void navigate(() => setSettings("user"))}
        >
          User settings
        </Menu.Item>
        <Menu.Item
          icon={<Mailbox />}
          onClick={() => void navigate(() => setSettings("mailbox"))}
        >
          Mailbox settings
        </Menu.Item>
        <Menu.Item icon={<Palette />} onClick={() => setSettings("appearance")}>
          Appearance
        </Menu.Item>

        {session.admin && (
          <Menu.Item icon={<Settings />} onClick={openAdmin}>
            Server administration
          </Menu.Item>
        )}
        <Menu.Separator />
        <Menu.Item icon={<SquarePen />} onClick={compose}>
          New message
        </Menu.Item>
        <Menu.Item icon={<LogOut />} onClick={() => void navigate(logout)}>
          Sign out
        </Menu.Item>
      </Menu.Popup>
    </Menu.Root>
  );
  const contents = {
    nav: (
      <aside className="mail-nav">
        <div className="nav-tools">
          <IconButton
            name={desktopMode ? "Hide sidebar" : "Close mailboxes"}
            onClick={() => (desktopMode ? setCollapsed(true) : setNav(false))}
          >
            {phone ? <ChevronLeft /> : <PanelLeft />}
          </IconButton>
          {phone && <strong>Mailboxes</strong>}
          <div className="top-tools">
            {phone && (
              <IconButton name="Compose" onClick={compose}>
                <SquarePen />
              </IconButton>
            )}
            <IconButton name="Calendar" onClick={() => setTool("event")}>
              <CalendarDays />
            </IconButton>
            <IconButton name="Contacts" onClick={() => setTool("contact")}>
              <ContactRound />
            </IconButton>
            {settingsShortcut}
          </div>
        </div>
        <nav aria-label="Mail folders">
          {activeBox && (
            <BoxHeading
              box={activeBox}
              configure={configure}
              native={session.native}
              processBox={() => processBox({})}
            >
              <IconButton
                name={(boxClosed ? "Expand " : "Collapse ") + session.email}
                onClick={() => setBoxClosed(!boxClosed)}
              >
                {boxClosed ? <ChevronRight /> : <ChevronDown />}
              </IconButton>
              <Button
                className="current-mailbox"
                variant="ghost"
                aria-expanded={!boxClosed}
                onClick={() => setBoxClosed(!boxClosed)}
              >
                <span>{session.email}</span>
              </Button>
            </BoxHeading>
          )}
          {!boxClosed && (
            <>
              {activeBox?.disabled && (
                <Notice>
                  History only. Sending and receiving are disabled.
                </Notice>
              )}
              {names.filter((f) => f.role === "inbox").map(folderRow)}
              <ListRow
                title="Outbox"
                icon={<SendHorizontal />}
                trailing={delayed.rows.length || undefined}
                selected={isOutbox}
                onClick={() => void navigate(() => switchFolder(OUTBOX))}
              />
              {(["vip", "smart-flagged"] as const).map((kind) => {
                const isVip = kind === "vip";
                const title = isVip ? "VIP" : "Flagged";
                const count = isVip ? smartCounts?.vip : smartCounts?.flagged;
                const icon = isVip ? <Star className="star" /> : <Flag />;
                const open = () =>
                  void navigate(() => switchFolder("INBOX", kind));
                return (
                  <ContextMenu.Root key={kind}>
                    <ContextMenu.Trigger>
                      <ListRow
                        title={title}
                        aria-label={title}
                        aria-description={
                          count
                            ? count + (isVip ? " unread" : " flagged")
                            : undefined
                        }
                        trailing={count || undefined}
                        selected={view === kind}
                        icon={icon}
                        onClick={open}
                      />
                    </ContextMenu.Trigger>
                    <ContextMenu.Popup>
                      <ContextMenu.Item icon={icon} onClick={open}>
                        Open {title}
                      </ContextMenu.Item>
                      <ContextMenu.Item
                        icon={<RefreshCw />}
                        onClick={() => {
                          void qc.invalidateQueries({ queryKey: ["messages"] });
                          void qc.invalidateQueries({
                            queryKey: ["folders", "smart-counts"],
                          });
                        }}
                      >
                        Refresh
                      </ContextMenu.Item>
                    </ContextMenu.Popup>
                  </ContextMenu.Root>
                );
              })}
              {names
                .filter((f) => f.role !== "inbox" && f.role !== "folder")
                .map((f) => (
                  <Fragment key={f.name}>
                    {folderRow(f)}
                    {f.role === "trash" && (
                      <div className="trash-children">
                        {names
                          .filter((d) => d.role === "folder" && inTrash(d.name))
                          .map(folderRow)}
                      </div>
                    )}
                  </Fragment>
                ))}
              {!draftFolder && folders.data && (
                <ListRow
                  title="Drafts"
                  icon={<FilePenLine />}
                  trailing={draftCount || undefined}
                  selected={folder === LOCAL}
                  onClick={() => void navigate(() => switchFolder(LOCAL))}
                />
              )}
              <div className="nav-title">
                Folders
                <IconButton
                  name="Create mailbox"
                  onClick={() => {
                    editFolder();
                  }}
                >
                  <Plus />
                </IconButton>
              </div>
              {names
                .filter((f) => f.role === "folder" && !inTrash(f.name))
                .map(folderRow)}
            </>
          )}
          {others.map((box) => (
            <OtherMailbox
              key={box.email + box.protocol}
              box={box}
              busy={busy}
              open={(name) => void navigate(() => switchMailbox(box, name))}
              configure={configure}
              native={session.native}
              processBox={processBox}
              drop={(target, name) => transfer(box, target, name)}
            />
          ))}
          <ContextMenu.Root>
            <ContextMenu.Trigger
              className="nav-empty"
              aria-label="Folder list options"
            />
            <ContextMenu.Popup>
              <ContextMenu.Item icon={<Plus />} onClick={addMailbox}>
                Add mailbox
              </ContextMenu.Item>
            </ContextMenu.Popup>
          </ContextMenu.Root>
        </nav>
        <footer className="inbox-cleanup">
          <ListRow
            title="Cleanup"
            aria-description="Move matching Inbox messages to Junk"
            icon={<BrushCleaning />}
            disabled={busy}
            onClick={() =>
              void run(() =>
                moveFolderMessages(
                  "cleanup",
                  names.find((f) => f.role === "inbox")?.name || "INBOX",
                ),
              )
            }
          />
          <Menu.Root>
            <Menu.Trigger
              render={
                <Button
                  variant="ghost"
                  size="sm"
                  icon={<ChevronDown />}
                  aria-label="Cleanup categories"
                />
              }
            />
            <Menu.Popup align="end">
              <Menu.Group>
                <Menu.GroupLabel>Move to Junk</Menu.GroupLabel>
                {cleanupOptions.map((tag) => (
                  <Menu.CheckboxItem
                    key={tag}
                    checked={cleanupTags.includes(tag)}
                    closeOnClick={false}
                    disabledReason={
                      cleanupTags.length === 1 && cleanupTags.includes(tag)
                        ? "Keep at least one category"
                        : undefined
                    }
                    onCheckedChange={(checked) => {
                      const next = checked
                        ? [...cleanupTags, tag]
                        : cleanupTags.filter((t) => t !== tag);
                      if (!next.length) return;
                      setCleanupTags(next);
                      try {
                        localStorage.setItem(cleanupKey, JSON.stringify(next));
                      } catch {
                        toast.info("Cleanup categories will reset on reload.");
                      }
                    }}
                  >
                    {tag[0].toUpperCase() + tag.slice(1)}
                  </Menu.CheckboxItem>
                ))}
              </Menu.Group>
            </Menu.Popup>
          </Menu.Root>
        </footer>
      </aside>
    ),
    list: (
      <section className="list">
        {phone && (
          <div className="phone-nav">
            {" "}
            {(!desktopMode || collapsed) && (
              <IconButton
                name="Mailboxes"
                onClick={() =>
                  desktopMode ? setCollapsed(false) : setNav(true)
                }
              >
                {phone ? <ChevronLeft /> : <PanelLeft />}
              </IconButton>
            )}
            <span />
            {!isOutbox && !isDrafts && !choosing && (
              <Button
                variant="ghost"
                onClick={() => setSelectMode(true)}
                disabled={!visible.length}
              >
                Select
              </Button>
            )}
            {accountMenu}
          </div>
        )}
        <div className="search-line">
          {phone && !isOutbox && filterMenu}
          {!phone && (!desktopMode || collapsed) && (
            <IconButton
              name="Mailboxes"
              onClick={() => (desktopMode ? setCollapsed(false) : setNav(true))}
            >
              {phone ? <ChevronLeft /> : <PanelLeft />}
            </IconButton>
          )}
          <form
            className="search"
            onSubmit={(e) => {
              e.preventDefault();
              setQ(input);
              setPage(0);
              setSelected(null);
            }}
          >
            <SearchField
              aria-label="Search mailbox"
              placeholder="Search"
              value={input}
              onClear={() => {
                setInput("");
                setQ("");
                setPage(0);
                setSelected(null);
              }}
              onChange={(e) => {
                setInput(e.target.value);
                if (!e.target.value) {
                  setQ("");
                  setPage(0);
                  setSelected(null);
                }
              }}
            />
          </form>
          {phone && (
            <IconButton name="Compose" onClick={compose}>
              <SquarePen />
            </IconButton>
          )}
        </div>
        <div className="list-heading">
          <div>
            <h1>{heading}</h1>
            <span aria-live="polite">
              {choosing
                ? ids.length + " selected"
                : isOutbox
                  ? outgoingRows.length +
                    (outgoingRows.length === 1 ? " Message" : " Messages")
                  : isDrafts
                    ? mergedTotal.toLocaleString() +
                      (mergedTotal === 1 ? " Draft" : " Drafts")
                    : (list.data?.total?.toLocaleString() ?? "…") +
                      " " +
                      (list.data?.cached ? "cached messages" : "Messages")}
            </span>
          </div>
          {isOutbox ? (
            <IconButton
              name="Refresh"
              onClick={() => void delayed.query.refetch()}
            >
              <RefreshCw />
            </IconButton>
          ) : choosing ? (
            <div className="list-actions mail-selection">
              <Checkbox
                aria-label="Select all visible messages"
                checked={allSelected}
                indeterminate={ids.length > 0 && !allSelected}
                onCheckedChange={selectPage}
              />

              <IconButton
                name="Move selected"
                disabled={busy || !ids.length}
                onClick={() => chooseDestination("move", targetFor(ids[0]))}
              >
                <FolderInput />
              </IconButton>
              <IconButton
                name="Copy selected"
                disabled={busy || !ids.length}
                onClick={() => chooseDestination("copy", targetFor(ids[0]))}
              >
                <Copy />
              </IconButton>
              <IconButton
                name={
                  isTrash ? "Delete selected permanently" : "Trash selected"
                }
                disabled={busy || !ids.length}
                onClick={() => void run(() => removeMessage(targetFor(ids[0])))}
              >
                <Trash2 />
              </IconButton>
              <Menu.Root>
                <Menu.Trigger
                  render={
                    <Button
                      variant="ghost"
                      icon={<Ellipsis />}
                      size="sm"
                      aria-label="Selection actions"
                      disabled={!ids.length || busy}
                    />
                  }
                />
                <Menu.Popup align="end">
                  {picked[0] &&
                    messageActions(picked[0], generation, false, true)}
                </Menu.Popup>
              </Menu.Root>
              <IconButton name="Cancel selection" onClick={clearSelection}>
                <X />
              </IconButton>
            </div>
          ) : (
            <div className="list-actions">
              {!phone && !isDrafts && (
                <IconButton
                  name="Select messages"
                  disabled={!visible.length}
                  onClick={() => {
                    setSelectMode(true);
                  }}
                >
                  <ListChecks />
                </IconButton>
              )}
              {!phone && filterMenu}
              <Menu.Root>
                <Menu.Trigger
                  render={
                    <Button
                      aria-label="Sort messages"
                      variant="ghost"
                      size="sm"
                      icon={<ArrowDownUp />}
                    />
                  }
                />
                <Menu.Popup align="end">
                  {phone && (
                    <>
                      <Menu.Item
                        icon={<RefreshCw />}
                        onClick={() => void qc.invalidateQueries()}
                      >
                        Refresh
                      </Menu.Item>
                      <Menu.Separator />
                    </>
                  )}
                  {sortOptions.map(({ value, label }) => (
                    <Menu.Item
                      key={value}
                      trail={sort === value ? "✓" : undefined}
                      onClick={() => {
                        if (value === sort) return;
                        setSorts((prev) => new Map(prev).set(folder, value));
                        setPage(0);
                        setSelected(null);
                      }}
                    >
                      {label}
                    </Menu.Item>
                  ))}
                </Menu.Popup>
              </Menu.Root>
              {!phone && (
                <IconButton
                  name="Refresh"
                  onClick={() => void qc.invalidateQueries()}
                >
                  <RefreshCw />
                </IconButton>
              )}
            </div>
          )}
        </div>
        <PullRefresh rows={windowList.rows} />
        <div
          className="rows"
          ref={windowList.rows}
          onScroll={(event) => windowList.measure(event.currentTarget)}
          data-windowed={windowList.windowed || undefined}
          aria-busy={windowList.loading}
        >
          {isOutbox && (
            <OutboxRows
              rows={outgoingRows}
              queue={delayed}
              selected={queued}
              open={(r) => void navigate(() => setQueueSelection(queueKey(r)))}
            />
          )}
          {windowList.windowed && (
            <div aria-hidden className="mail-row-measure" />
          )}
          {isDrafts &&
            page === 0 &&
            matches.map((d) => (
              <ContextMenu.Root key={d.id}>
                <ContextMenu.Trigger className="mail-list-entry">
                  <ListRow
                    className="mail-row"
                    icon={
                      <Avatar
                        decorative
                        size="lg"
                        name={label(d.To || d.Cc || d.Bcc || "Draft")}
                      />
                    }
                    title={
                      <span className="row-head">
                        <strong>
                          {d.To ? "To " + label(d.To) : "Unaddressed draft"}
                        </strong>
                        {!!d.updatedAt && <time>{stamp(d.updatedAt)}</time>}
                      </span>
                    }
                    meta={
                      <>
                        <span className="subject">
                          {d.Subject || "(No subject)"}
                        </span>
                        <span className="preview">
                          {(d.body || d.originalText || "").slice(0, 100)}
                        </span>
                      </>
                    }
                    onClick={() => editDraft(d)}
                  />
                  <RowActions
                    subject={d.Subject || "draft"}
                    busy={busy}
                    render={() => draftActions(d)}
                  />
                </ContextMenu.Trigger>
                <ContextMenu.Popup>{draftActions(d)} </ContextMenu.Popup>
              </ContextMenu.Root>
            ))}
          <div
            className="mail-window-items"
            style={
              windowList.windowed
                ? {
                    height:
                      "calc(var(--mail-row-height) * " + list.data?.total + ")",
                  }
                : undefined
            }
          >
            {visible.map((i, index) => (
              <Fragment key={JSON.stringify([folder, generation, i.id])}>
                {windowList.gaps.has(index) && (
                  <div
                    aria-hidden
                    style={{
                      height:
                        "calc(var(--mail-row-height) * " +
                        windowList.gaps.get(index) +
                        ")",
                    }}
                  />
                )}
                <SwipeRow
                  settings={session.swipes}
                  archived={role === "archive"}
                  archive={() =>
                    void run(() =>
                      role === "archive"
                        ? act("move", "INBOX", targetFor(i.id))
                        : moveRole("archive", targetFor(i.id)),
                    )
                  }
                  busy={busy}
                  enabled={phone && !choosing && !isDrafts}
                  seen={i.seen}
                  flagged={i.flagged}
                  trash={isTrash}
                  read={() =>
                    void run(() =>
                      act(
                        i.seen ? "unread" : "read",
                        undefined,
                        targetFor(i.id),
                      ),
                    )
                  }
                  flag={() =>
                    void run(() =>
                      act(
                        i.flagged ? "unflag" : "flag",
                        undefined,
                        targetFor(i.id),
                      ),
                    )
                  }
                  remove={() => void run(() => removeMessage(targetFor(i.id)))}
                >
                  <ContextMenu.Root disabled={busy}>
                    <ContextMenu.Trigger className="mail-list-entry">
                      <DraggableMail
                        target={targetFor(i.id)}
                        subject={i.subject}
                        enabled={desktopMode && !collapsed && !busy}
                        aria-pressed={choosing ? ids.includes(i.id) : undefined}
                        className={
                          "mail-row" +
                          (!i.seen ? " unseen" : "") +
                          (urgent(i.decisions) ? " urgent" : "") +
                          (vip.blockedSender(i.sender) ? " blocked-sender" : "")
                        }
                        icon={
                          <span
                            className="mail-row-avatar"
                            data-picking={choosing || undefined}
                          >
                            <SenderAvatar
                              brand={outgoing ? undefined : i.brand}
                              size="lg"
                              name={
                                label(outgoing ? i.to : i.sender) || "Unknown"
                              }
                            />
                            {choosing &&
                              (ids.includes(i.id) ? (
                                <CheckCircle2 className="pick-icon" />
                              ) : (
                                <Circle className="pick-icon" />
                              ))}
                          </span>
                        }
                        selected={
                          choosing ? ids.includes(i.id) : selected?.id === i.id
                        }

                        onClick={(e) => {
                          if (
                            selectMode ||
                            e.metaKey ||
                            e.ctrlKey ||
                            e.shiftKey
                          ) {
                            toggle(i.id, e.shiftKey, e.metaKey || e.ctrlKey);
                            return;
                          }
                          const element = e.currentTarget as HTMLElement;
                          if (
                            isDrafts &&
                            i.id === draft?.originalId &&
                            folder === draft.originalFolder
                          )
                            return;
                          void navigate(() => {
                            clearSelection();
                            if (isDrafts)
                              return respond("edit", {
                                folder,
                                generation,
                                id: i.id,
                              });
                            anchor.current = i.id;
                            opener.current = element;
                            setSelectedGeneration(generation);
                            setSelected(i);
                          });
                        }}
                        title={
                          <span className="row-head">
                            {vip.blockedSender(i.sender) && (
                              <IconBan
                                label="Blocked sender"
                                className="blocked-icon"
                              />
                            )}
                            <strong className={i.seen ? "" : "unread"}>
                              {outgoing
                                ? i.to
                                  ? "To " + label(i.to)
                                  : isDrafts
                                    ? "Unaddressed draft"
                                    : "Undisclosed recipients"
                                : label(i.sender)}
                            </strong>
                            <Tags decisions={i.decisions} compact />
                            <time>{stamp(i.date)}</time>
                          </span>
                        }
                        meta={
                          <>
                            <span className="subject">{i.subject}</span>
                            <span className="preview">
                              {i.flagged && <Flag size={12} />}{" "}
                              {i.preview || (outgoing ? i.sender : i.to)}
                            </span>
                          </>
                        }
                      />
                      <Button
                        className="mail-row-flag"
                        variant="ghost"
                        size="sm"
                        aria-label={i.flagged ? "Remove flag" : "Flag message"}
                        aria-pressed={i.flagged}
                        disabled={busy}
                        icon={
                          <Flag fill={i.flagged ? "currentColor" : "none"} />
                        }
                        onClick={() =>
                          void run(() =>
                            act(i.flagged ? "unflag" : "flag", undefined, {
                              folder,
                              generation,
                              id: i.id,
                            }),
                          )
                        }
                      />
                      {i.hasAttachments && (
                        <Button
                          className="mail-row-attachments"
                          variant="ghost"
                          size="sm"
                          aria-label={
                            "Attachments for " + (i.subject || "message")
                          }
                          aria-haspopup="dialog"
                          icon={<Paperclip />}
                          disabled={busy}
                          onClick={() =>
                            setFileList({
                              ...source({ folder, generation, id: i.id }),
                              subject: i.subject,
                            })
                          }
                        />
                      )}
                      <RowActions
                        subject={i.subject}
                        busy={busy}
                        render={() =>
                          messageActions(i, generation, false, true)
                        }
                      />
                    </ContextMenu.Trigger>
                    <ContextMenu.Popup>
                      <MessageMenuItems
                        render={() => messageActions(i, generation, true)}
                      />
                    </ContextMenu.Popup>
                  </ContextMenu.Root>
                </SwipeRow>
              </Fragment>
            ))}
          </div>
          {windowList.loading && !visible.length && (
            <div className="mail-window-loading">
              <Spinner label="Loading messages" />
            </div>
          )}
          {(isDrafts
            ? !mergedTotal &&
              !drafts.isPending &&
              (folder === LOCAL || !list.isPending)
            : list.data?.total === 0) && (
            <EmptyState icon={<Inbox />}>
              {q
                ? "No matching messages"
                : isDrafts
                  ? "No drafts"
                  : "No messages here"}
            </EmptyState>
          )}
          {!isOutbox && folder !== LOCAL && list.isPending && (
            <p className="empty-list">
              <Spinner label="Loading messages" />
            </p>
          )}
        </div>
        {isDrafts && folder !== LOCAL && list.data && list.data.total > 50 && (
          <Pagination
            compact
            label="Message pages"
            pageIndex={page}
            pageSize={50}
            pageRows={list.data.items.length}
            rowCount={list.data.total}
            onPageChange={(index) => {
              setPage(index);
              setSelected(null);
            }}
          />
        )}
      </section>
    ),
    reader: draft ? (
      <Compose
        hold={delayed.hold}
        dismissRef={dismissRef}
        session={session}
        key={draft.id}
        initial={draft}
        retireOriginal={async (discard) => {
          if (
            !draft.originalFolder ||
            !draft.originalId ||
            !draft.originalGeneration
          )
            return;
          const original = {
            folder: draft.originalFolder,
            generation: draft.originalGeneration,
            id: draft.originalId,
          };
          if (discard) await moveRole("trash", original);
          else await act("delete", undefined, original);
        }}
        finish={(msg) => {
          setDraft(null);
          if (msg) toast.info(msg);
          void qc.invalidateQueries();
        }}
      />
    ) : (
      <section
        ref={reader}
        tabIndex={-1}
        className="reader"
        aria-label="Message"
      >
        {phone && (selected || queued) ? (
          <div className="phone-nav">
            <IconButton name="Back to messages" onClick={back}>
              <ChevronLeft />
            </IconButton>
            <span />
            <div className="phone-pill">
              <IconButton
                name="Previous message"
                disabled={
                  busy ||
                  (queued ? outgoingRows.indexOf(queued) <= 0 : index <= 0)
                }
                onClick={() => step(-1)}
              >
                <ChevronUp />
              </IconButton>
              <IconButton
                name="Next message"
                disabled={
                  busy ||
                  (queued
                    ? outgoingRows.indexOf(queued) >= outgoingRows.length - 1
                    : index < 0 || index >= visible.length - 1)
                }
                onClick={() => step(1)}
              >
                <ChevronDown />
              </IconButton>
            </div>
          </div>
        ) : (
          <header>
            {/* The message menu already contains every collapsible action. */}
            {selected && (
              <Toolbar.Root
                aria-label="Message actions"
                className="actions"
                overflow={false}
              >
                <Toolbar.Button
                  label="Back to messages"
                  priority="always"
                  onClick={back}
                  icon={<ArrowLeft />}
                />
                <Toolbar.Button
                  label="Reply"
                  priority="high"
                  disabled={!current || busy}
                  onClick={() => void run(() => respond("reply"))}
                  icon={<Reply />}
                />
                <Toolbar.Button
                  className="reader-secondary"
                  label="Reply all"
                  disabled={!current || busy}
                  onClick={() => void run(() => respond("all"))}
                  icon={<ReplyAll />}
                />
                <Toolbar.Button
                  className="reader-secondary"
                  label="Forward"
                  disabled={!current || busy}
                  onClick={() => void run(() => respond("forward"))}
                  icon={<Forward />}
                />
                <Toolbar.Button
                  className="reader-secondary"
                  label="Move message"
                  icon={<FolderInput />}
                  disabled={busy}
                  onClick={() => chooseDestination("move", ref)}
                />
                <Toolbar.Button
                  className="reader-compact-hide"
                  label={isTrash ? "Delete permanently" : "Move to Trash"}
                  disabled={busy}
                  onClick={() => void run(() => removeMessage())}
                  icon={<Trash2 />}
                />
                <Toolbar.Button
                  className="reader-compact-hide"
                  label="Process"
                  priority="high"
                  icon={<Sparkles />}
                  disabled={busy}
                  onClick={() => processBox({ ...ref, ids: [ref.id] })}
                />
                <Toolbar.Item>
                  <Menu.Root>
                    <Menu.Trigger
                      render={
                        <Button
                          variant="ghost"
                          size="sm"
                          aria-label="More actions"
                          disabled={busy}
                          icon={<Ellipsis />}
                        />
                      }
                    />
                    <Menu.Popup align="end">
                      {messageActions(
                        visible.find((i) => i.id === selected.id) ?? selected,
                        selectedGeneration,
                        false,
                      )}
                    </Menu.Popup>
                  </Menu.Root>
                </Toolbar.Item>
              </Toolbar.Root>
            )}
            {selected && current && reactionBar(ref)}
            <IconButton name="Compose" onClick={compose}>
              <SquarePen />
            </IconButton>
          </header>
        )}
        {queued ? (
          <OutboxMessage
            key={queueKey(queued)}
            identity={session.identity}
            row={queued}
            remove={delayed.remove}
            dark={resolvedMode === "dark" && useDarkColors}
          />
        ) : !selected ? (
          <div className="reader-empty">
            <EmptyState icon={<Mail />}>
              Select a message to read it here.
            </EmptyState>
          </div>
        ) : current ? (
          <article key={"reader:" + JSON.stringify(ref)}>
            <div className="sender">
              <SenderAvatar
                name={label(current.sender) || "Unknown"}
                size="xl"
                brand={current.brand}
              />
              <div className="sender-name">
                <div className="sender-line">
                  <strong>
                    {vip.addresses(current.sender, label(current.sender))}
                  </strong>
                  <Tags decisions={current.decisions} />
                </div>
                <span>To: {vip.addresses(current.to)}</span>
              </div>
              <div className="sender-time">
                <time>{stamp(current.date)}</time>
                {current.html && resolvedMode === "dark" && (
                  <Tooltip content={toggleLabel}>
                    <Button
                      size="sm"
                      variant="ghost"
                      aria-label={toggleLabel}
                      icon={useDarkColors ? <IconSun /> : <IconMoon />}
                      onClick={() => setReaderOverride(!useDarkColors)}
                    />
                  </Tooltip>
                )}
              </div>
            </div>
            {details && (
              <Dialog.Root open onOpenChange={setDetails}>
                <Dialog.Popup size="sm">
                  <Dialog.Header title="Message details" />
                  <Dialog.Body>
                    <div className="mail-details">
                      <strong>{current.subject}</strong>
                      <div>From: {vip.addresses(current.sender)}</div>
                      <div>To: {vip.addresses(current.to)}</div>
                      {current.cc && <div>Cc: {vip.addresses(current.cc)}</div>}
                      {current.bcc && (
                        <div>Bcc: {vip.addresses(current.bcc)}</div>
                      )}
                      <div>{stamp(current.date, true)}</div>
                      {current.decisions.map((d) => (
                        <p key={d.provider}>
                          GlassAI · {d.category} · Spam{" "}
                          {Math.round(d.spam * 100)}% · Phishing{" "}
                          {Math.round(d.phishing * 100)}% · Urgent{" "}
                          {Math.round(d.urgent * 100)}%
                        </p>
                      ))}
                    </div>
                  </Dialog.Body>
                  <Dialog.Footer>
                    <Button onClick={() => setDetails(false)}>Done</Button>
                  </Dialog.Footer>
                </Dialog.Popup>
              </Dialog.Root>
            )}
            <h1 title={current.subject}>{current.subject}</h1>
            {current.reaction && (
              <div className="reaction-received" aria-label="Email reaction">
                {current.reaction}
              </div>
            )}
            {current.reaction &&
            !current.html &&
            current.body.trim() === current.reaction ? null : current.html ? (
              <HtmlMessage
                body={current.body}
                images={current.attachments
                  .filter((a) => a.cid)
                  .map((a) => [
                    a.cid!,
                    "/api/download?" +
                      params({ ...ref, part: String(a.index) }),
                  ])}
                dark={resolvedMode === "dark" && useDarkColors}
              />
            ) : (
              <div className="body-text">{current.body}</div>
            )}
          </article>
        ) : (
          <p className="empty-list">
            {detail.isError ? (
              "Could not open message"
            ) : (
              <Spinner label="Opening message" />
            )}
          </p>
        )}
        {selected && current && current.attachments.length > 0 && (
          <ReaderFiles
            key={JSON.stringify(ref)}
            files={messageFiles(current.attachments, ref)}
          />
        )}
        {phone && selected && (
          <div className="phone-reader-tools">
            <div className="phone-pill">
              <IconButton
                name={isTrash ? "Delete permanently" : "Move to Trash"}
                disabled={busy}
                onClick={() => void run(() => removeMessage())}
              >
                <Trash2 />
              </IconButton>
              <IconButton
                name="Move message"
                disabled={busy}
                onClick={() => chooseDestination("move", ref)}
              >
                <FolderInput />
              </IconButton>
              <IconButton
                name="Reply and actions"
                disabled={busy || !current}
                onClick={() => setActionsOpen(true)}
              >
                <Reply />
              </IconButton>
            </div>
            <Sheet.Root
              side="bottom"
              open={actionsOpen}
              onOpenChange={setActionsOpen}
            >
              <Sheet.Popup
                className="phone-actions"
                aria-label="Message actions"
              >
                <Sheet.Body>
                  <div className="phone-action-title">
                    <strong>{selected.subject}</strong>
                    <IconButton
                      name="Close actions"
                      onClick={() => setActionsOpen(false)}
                    >
                      <X />
                    </IconButton>
                  </div>
                  <div className="phone-action-grid">
                    {(["reply", "all", "forward"] as const).map((mode, k) => (
                      <Button
                        key={mode}
                        icon={[<Reply />, <ReplyAll />, <Forward />][k]}
                        onClick={() => {
                          setActionsOpen(false);
                          void run(() => respond(mode));
                        }}
                      >
                        {["Reply", "Reply all", "Forward"][k]}
                      </Button>
                    ))}
                    <Button
                      icon={<Trash2 />}
                      className="phone-delete"
                      onClick={() => {
                        setActionsOpen(false);
                        void run(() => removeMessage());
                      }}
                    >
                      {isTrash ? "Delete permanently" : "Move to Trash"}
                    </Button>
                  </div>
                  <div className="phone-replies">
                    {current && reactionBar(ref)}
                  </div>
                  <Menu.Root>
                    <Menu.Trigger
                      render={
                        <Button variant="ghost" icon={<Ellipsis />}>
                          More actions
                        </Button>
                      }
                    />
                    <Menu.Popup
                      align="start"
                      onClick={() => setActionsOpen(false)}
                    >
                      {messageActions(
                        visible[index] ?? selected,
                        selectedGeneration,
                        false,
                      )}
                    </Menu.Popup>
                  </Menu.Root>
                </Sheet.Body>
              </Sheet.Popup>
            </Sheet.Root>
            <IconButton name="Compose" onClick={compose}>
              <SquarePen />
            </IconButton>
          </div>
        )}
      </section>
    ),
  };
  return (
    <DragDropProvider>
      <div className="mail-window">
        {pickerTarget && (
          <ReactionPicker
            recent={reactions.recent}
            close={() => setPickerTarget(undefined)}
            send={(emoji) => sendReaction(pickerTarget, emoji)}
          />
        )}
        {shortcuts && (
          <Dialog.Root open onOpenChange={setShortcuts}>
            <Dialog.Popup size="sm">
              <Dialog.Header title="Keyboard shortcuts" />
              <Dialog.Body>
                <dl className="mail-shortcuts">
                  {[
                    ["F6 / Shift+F6", "Cycle panes"],
                    ["↑ ↓ / Home / End", "Navigate folders or messages"],
                    ["Page Up / Down", "Jump by one screen"],
                    ["← →", "Move between panes"],
                    ["Enter / Esc", "Open / clear selection or return"],
                    ["Shift + ↑ ↓", "Extend selection"],
                    ["Ctrl/⌘ + Space", "Toggle selection"],
                    ["Ctrl/⌘ + A", "Select up to 50 messages"],
                    ["Space", "Start keyboard drag"],
                    ["Delete", "Move to Trash or empty from Trash"],
                    ["Shift + Delete", "Delete permanently with confirmation"],
                    ["F / U", "Toggle flag / read status"],
                    ["M / Y / E", "Move / copy / archive"],
                    [
                      "C / R / Shift+R / W",
                      "Compose / reply / reply all / forward",
                    ],
                    ["Ctrl/⌘ + Z", "Undo"],
                    ["/", "Search"],
                    ["?", "Keyboard shortcuts"],
                  ].map(([shortcut, label]) => (
                    <div key={shortcut}>
                      <dt>{shortcut}</dt>
                      <dd>{label}</dd>
                    </div>
                  ))}
                </dl>
              </Dialog.Body>
            </Dialog.Popup>
          </Dialog.Root>
        )}
        <header className="mail-top">
          <div className="brand">
            <MailLogo />
            <span>
              Glass <b>Mail</b>
            </span>
          </div>
          <div className="top-tools">
            {!desktopMode && (
              <IconButton name="Compose" onClick={compose}>
                <SquarePen />
              </IconButton>
            )}
            {!phone && (desktopMode ? collapsed : !nav) && settingsShortcut}
            <IconButton
              name="Appearance"
              onClick={() => setSettings("appearance")}
            >
              <Palette />
            </IconButton>
            {!phone && accountMenu}
          </div>
        </header>
        <main
          className={
            "workspace " +
            (nav ? "nav-open " : "") +
            (selected || queued || draft ? "reading" : "")
          }
        >
          {desktopMode ? (
            <panes.Provider value={contents}>
              <PaneLayout
                key={String(collapsed)}
                storageKey={
                  collapsed ? "glass-mail-two" : "glass-mail-three-v2"
                }
                locked
                chrome="flush"
                collapseBelow="0rem"
                defaultLayout={
                  collapsed
                    ? layoutOf(
                        row(
                          sized(stack("list"), 31),
                          sized(stack("reader"), 69),
                        ),
                      )
                    : desktop
                }
                panel={(id) => ({
                  title:
                    id === "nav"
                      ? "Mailboxes"
                      : id === "list"
                        ? "Messages"
                        : "Message",
                  component: MailPanel,
                  minSize:
                    id === "reader"
                      ? "19rem"
                      : id === "list"
                        ? "17rem"
                        : "11rem",
                  primary: id === "list",
                })}
              />
            </panes.Provider>
          ) : (
            <>
              <Sheet.Root open={nav} side="left" onOpenChange={setNav}>
                <Sheet.Popup
                  className="mailbox-sheet"
                  size="sm"
                  aria-label="Mailboxes"
                >
                  {contents.nav}
                </Sheet.Popup>
              </Sheet.Root>
              {phone && !draft && (
                <div aria-hidden className="phone-edge" {...edge} />
              )}
              {contents.list}
              {contents.reader}
            </>
          )}

          {fileList && (
            <MessageFiles
              target={fileList}
              close={() => setFileList(undefined)}
            />
          )}
          {destination && (
            <Dialog.Root
              open
              onOpenChange={(open) => {
                if (!open && !busy) setDestination(undefined);
              }}
            >
              <Dialog.Popup size="sm">
                <Dialog.Header
                  title={
                    (destination.action === "copy" ? "Copy " : "Move ") +
                    (destination.target.ids && destination.target.ids.length > 1
                      ? destination.target.ids.length + " messages"
                      : "message") +
                    " to"
                  }
                  close={!busy}
                />
                <Dialog.Body>
                  <SearchField
                    autoFocus
                    aria-label="Find a folder"
                    placeholder="Find a folder"
                    value={folderFilter}
                    onChange={(e) => setFolderFilter(e.target.value)}
                    onClear={() => setFolderFilter("")}
                  />
                  <div className="folder-destinations">
                    {names
                      .filter(
                        (f) =>
                          (smart || f.name !== destination.target.folder) &&
                          f.name
                            .toLowerCase()
                            .includes(folderFilter.toLowerCase().trim()),
                      )
                      .map((f) => {
                        const Icon = icons[f.role] || FolderIcon;
                        return (
                          <ListRow
                            key={f.name}
                            icon={<Icon />}
                            title={f.name}
                            disabled={busy}
                            onClick={() =>
                              void run(async () => {
                                await act(
                                  destination.action,
                                  f.name,
                                  destination.target,
                                );
                                setDestination(undefined);
                                toast.success(
                                  (destination.action === "copy"
                                    ? "Copied to "
                                    : "Moved to ") + f.name,
                                );
                              })
                            }
                          />
                        );
                      })}
                    {others
                      .filter((m) => !m.disabled)
                      .map((box) => (
                        <OtherMailbox
                          key={box.email + box.protocol}
                          box={box}
                          busy={busy}
                          open={() => {}}
                          filter={folderFilter}
                          pick={(name) =>
                            void transfer(
                              box,
                              destination.target,
                              name,
                              destination.action === "copy",
                            )
                          }
                        />
                      ))}
                  </div>
                </Dialog.Body>
                <Dialog.Footer>
                  <Button
                    variant="ghost"
                    disabled={busy}
                    onClick={() => setDestination(undefined)}
                  >
                    Cancel
                  </Button>
                </Dialog.Footer>
              </Dialog.Popup>
            </Dialog.Root>
          )}
          {info && (
            <Dialog.Root
              open
              onOpenChange={(open) => {
                if (!open) setInfo(undefined);
              }}
            >
              <Dialog.Popup size="sm">
                <Dialog.Header title="Folder information" close />
                <Dialog.Body>
                  <FactList
                    variant="rows"
                    facts={[
                      { label: "Folder", value: info.folder },
                      {
                        label: "Storage",
                        value:
                          session.protocol === "pop"
                            ? "Local POP3 cache"
                            : "IMAP server",
                      },
                      { label: "Messages", value: info.total.toLocaleString() },
                      { label: "Unread", value: info.unread.toLocaleString() },
                      ...(info.uidValidity
                        ? [
                            {
                              label: "UID validity",
                              value: String(info.uidValidity),
                            },
                            {
                              label: "Next UID",
                              value: String(info.nextUid ?? "—"),
                            },
                          ]
                        : []),
                    ]}
                  />
                </Dialog.Body>
              </Dialog.Popup>
            </Dialog.Root>
          )}
          {editingBox && (
            <MailboxEditor
              session={session}
              mailbox={editingBox.box}
              initialSection={editingBox.section}
              close={() => setEditingBox(undefined)}
            />
          )}
          {flow !== undefined && (
            <MailFlow raw={flow} close={() => setFlow(undefined)} />
          )}
          {original !== undefined && (
            <Dialog.Root
              open
              onOpenChange={(open) => {
                if (!open) setOriginal(undefined);
              }}
            >
              <Dialog.Popup size="xl">
                <Dialog.Header title="Message source" close />
                <Dialog.Body>
                  <pre className="message-source">{original}</pre>
                </Dialog.Body>
              </Dialog.Popup>
            </Dialog.Root>
          )}
          {folderEdit && (
            <Dialog.Root
              open
              onOpenChange={(open) => {
                if (!open && !busy) setFolderEdit(undefined);
              }}
            >
              <Dialog.Popup size="sm">
                <form
                  onSubmit={async (e) => {
                    e.preventDefault();
                    if (busy || !mailbox.trim()) return;
                    setBusy(true);
                    setFolderError("");
                    try {
                      const name = (folderEdit.prefix || "") + mailbox.trim();
                      if (name !== folderEdit.from)
                        await changeFolder(
                          folderEdit.from ? "rename" : "create",
                          folderEdit.from || "",
                          name,
                        );
                      setFolderEdit(undefined);
                    } catch (err) {
                      setFolderError((err as Error).message);
                    } finally {
                      setBusy(false);
                    }
                  }}
                >
                  <Dialog.Header
                    title={
                      folderEdit.from
                        ? "Rename folder"
                        : folderEdit.prefix
                          ? "New subfolder"
                          : "Create mailbox"
                    }
                    close={!busy}
                  />
                  <Dialog.Body>
                    <Field
                      label={
                        folderEdit.from ? "Folder name" : "New mailbox name"
                      }
                      hint={folderEdit.prefix}
                    >
                      <Input
                        required
                        autoFocus
                        maxLength={200}
                        value={mailbox}
                        onChange={(e) => setMailbox(e.target.value)}
                      />
                    </Field>
                    {folderError && (
                      <Notice tone="danger">{folderError}</Notice>
                    )}
                  </Dialog.Body>
                  <Dialog.Footer>
                    <Button
                      type="button"
                      variant="ghost"
                      disabled={busy}
                      onClick={() => setFolderEdit(undefined)}
                    >
                      Cancel
                    </Button>
                    <Button
                      type="submit"
                      variant="primary"
                      disabled={
                        busy ||
                        !mailbox.trim() ||
                        mailbox.trim() === folderEdit.from
                      }
                    >
                      {folderEdit.from ? "Rename" : "Create"}
                    </Button>
                  </Dialog.Footer>
                </form>
              </Dialog.Popup>
            </Dialog.Root>
          )}
          {tool && (
            <Suspense fallback={<Spinner label="Opening" />}>
              <Organizer
                session={session}
                kind={tool}
                close={() => setTool(undefined)}
                write={(email) => {
                  setTool(undefined);
                  void navigate(() => {
                    setNav(false);
                    setDraft({ ...newDraft(), To: email });
                  });
                }}
                share={(title, file) => {
                  setTool(undefined);
                  void navigate(async () => {
                    const d = { ...newDraft(), Subject: title };
                    const form = new FormData();
                    form.append("files", file);
                    await api("drafts", d);
                    await api(
                      "draft-files?draft=" + encodeURIComponent(d.id),
                      form,
                    );
                    setNav(false);
                    setDraft({ ...d, updatedAt: Date.now() });
                  });
                }}
              />
            </Suspense>
          )}
          {settings && (
            <Suspense fallback={<Spinner label="Opening settings" />}>
              <PersonalSettings
                session={session}
                page={settings}
                close={() => setSettings(undefined)}
              />
            </Suspense>
          )}
        </main>
      </div>
    </DragDropProvider>
  );
}
