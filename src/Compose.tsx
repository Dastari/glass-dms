import { useSwipe, usePhone } from "./MobileMail";
import { X, ArrowUp } from "lucide-react";
import type { Hold } from "./useUndoSend";
import { AttachmentPreview, isPicture } from "./Attachment";
import { AttachmentChip } from "glass-ux/ai";
import { ContextMenu } from "glass-ux/context-menu";
import { TagInput } from "glass-ux/tag-input";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { RichTextInput } from "glass-ux/rich-text";
import { Select } from "glass-ux/select";
import MarkdownIt from "markdown-it";

import { Input } from "glass-ux/input";

import { Notice } from "glass-ux/notice";
import { confirm } from "glass-ux/alert-dialog";
import {
  useImperativeHandle,
  type Ref,
  useEffect,
  useRef,
  useState,
  useCallback,
} from "react";
import { Button } from "glass-ux/button";
import { Send, Paperclip, Trash2, Copy, Eye } from "lucide-react";
import { api, params, type Session, type Draft } from "./api";

const renderer = new MarkdownIt({ html: false, breaks: true });
// Parse inert HTML so generating the alternative never requests linked images.
function alternative(html: string) {
  const template = document.createElement("template");
  template.innerHTML = html;
  function text(node: Node): string {
    if (node.nodeType === Node.TEXT_NODE) return node.textContent || "";
    const children = Array.from(node.childNodes, text).join("");
    switch (node.nodeName) {
      case "BR":
        return "\n";
      case "LI":
        return "• " + children.trim() + "\n";
      case "BLOCKQUOTE":
        return (
          children
            .trim()
            .split("\n")
            .map((line) => "> " + line)
            .join("\n") + "\n"
        );
      case "A": {
        const href = (node as HTMLAnchorElement).getAttribute("href");
        return href && href !== children
          ? children + " <" + href + ">"
          : children;
      }
      case "IMG":
        return (node as HTMLImageElement).alt;
      default:
        return children;
    }
  }
  return text(template.content).trimEnd();
}
function withSignature(draft: Draft, signature: string): Draft {
  const original = draft.markdown ?? draft.body;
  const previous = draft.insertedSignature;
  // If a user has edited or removed the signature, keep their changes.
  if (previous && !original.includes(previous)) return draft;
  const next = signature.trim()
    ? "\n\n" + signature.replace(/([\\`*_{}[\]()<>#+.!|~\-])/g, "\\$1")
    : "";
  const quote = original.search(/\n\n(?:On |[^\n]+ wrote:)/);
  const offset = quote < 0 ? original.length : quote;
  const markdown = previous
    ? original.replace(previous, () => next)
    : original.slice(0, offset) + next + original.slice(offset);
  return { ...draft, body: markdown, markdown, insertedSignature: next };
}

type Recipient = "To" | "Cc" | "Bcc";
const recipients = (s: string) =>
  s
    .split(/[,;\n](?=(?:[^"]*"[^"]*")*[^"]*$)/)
    .map((v) => v.trim())
    .filter(Boolean);
function recipientError(value: string) {
  const address = value.match(/<([^<>]+)>$/)?.[1] ?? value;
  if (!/^[^\s@<>;,]+@[^\s@<>;,]+$/u.test(address))
    return "Enter a complete email address.";
}

export function Compose({
  hold,
  dismissRef,
  initial,
  retireOriginal,
  finish,
  session,
}: {
  hold: Hold;
  dismissRef: Ref<() => Promise<boolean>>;
  initial: Draft;
  retireOriginal: (discard: boolean) => Promise<void>;
  session: Session;
  finish: (notice: string) => void;
}) {
  const [draft, setDraft] = useState(() =>
      session.settings.signature &&
      initial.insertedSignature === undefined &&
      (!initial.body || /^\s+[^\n]+ wrote:/.test(initial.body)) &&
      (!initial.From || initial.From === session.email)
        ? withSignature(initial, session.settings.signature)
        : initial,
    ),
    [files, setFiles] = useState<{ id: string; name: string; size: number }[]>(
      [],
    ),
    [busy, setBusy] = useState(false),
    [error, setError] = useState("");

  const starting = useRef(draft);
  const qc = useQueryClient();
  const from = draft.From || session.email;
  const protocol = draft.fromProtocol || session.protocol;
  const sender = session.mailboxes.find(
    (m) => m.canSend && m.email === from && m.protocol === protocol,
  );
  const [bcc, setBcc] = useState(Boolean(initial.Bcc));
  const [dragging, setDragging] = useState(false);
  const picker = useRef<HTMLInputElement>(null);
  const sendButton = useRef<HTMLButtonElement>(null);
  const toInput = useRef<HTMLInputElement>(null);
  const bccInput = useRef<HTMLInputElement>(null);
  const history = useQuery({
    queryKey: ["recipient-history", session.identity, from, protocol],
    queryFn: () =>
      api<{ value: string; label: string }[]>(
        "recipients?" + params({ From: from, fromProtocol: protocol }),
      ),
    gcTime: 0,
  });
  useEffect(() => {
    if (!initial.To && !initial["In-Reply-To"]) toInput.current?.focus();
  }, [initial]);
  // Lexical discards empty leading Markdown paragraphs when importing.
  // Keep two editable paragraphs before the attribution (and signature).
  const source = draft.markdown || draft.body;
  const replying =
    /^\n\n[^\n]+ wrote:/.test(initial.body) && !initial.originalId;
  const markdown =
    replying && source.startsWith("\n\n")
      ? "\u200b\n\n\u200b" + source
      : source;
  const focused = useRef(false);
  const editor = useCallback(
    (el: HTMLDivElement | HTMLTextAreaElement | null) => {
      if (!el || focused.current || (!initial["In-Reply-To"] && !replying))
        return;
      requestAnimationFrame(() => {
        if (!el.isConnected || focused.current) return;
        focused.current = true;
        el.focus({ preventScroll: true });
        if (el instanceof HTMLTextAreaElement) el.setSelectionRange(0, 0);
        else {
          const start = el.querySelector("p") || el;
          window.getSelection()?.collapse(start.firstChild || start, 0);
        }
        el.scrollTop = 0;
      });
    },
    [initial, replying],
  );
  const [preview, setPreview] = useState<{ id: string; name: string }>();
  const filesRevision = useRef(0);
  const [status, setStatus] = useState("");
  const queue = useRef(Promise.resolve()),
    timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const draftHref = (id: string) =>
    "/api/draft-download?" + params({ draft: initial.id, id });
  const filePath = "draft-files?draft=" + encodeURIComponent(initial.id);
  useEffect(() => {
    let active = true;
    const revision = filesRevision.current;
    void api<typeof files>(filePath)
      .then((v) => {
        if (active && revision === filesRevision.current) setFiles(v);
      })
      .catch((e) => setError(e.message));
    return () => {
      active = false;
    };
  }, [filePath]);
  async function changeFiles(upload: File[] | string) {
    if (busy) return;
    filesRevision.current++;
    setBusy(true);
    setError("");
    try {
      await queue.current;
      if (typeof upload === "string")
        setFiles(
          await api(
            filePath + "&id=" + encodeURIComponent(upload),
            {},
            "DELETE",
          ),
        );
      else {
        await api("drafts", draft);
        const data = new FormData();
        upload.forEach((f) => data.append("files", f));
        setFiles(await api(filePath, data));
      }
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  }
  useEffect(() => {
    if (draft === starting.current) return;
    let current = true;
    setStatus("Saving…");
    timer.current = setTimeout(() => {
      queue.current = queue.current
        .then(async () => {
          await api("drafts", draft);
          void qc.invalidateQueries({ queryKey: ["drafts"] });
          if (current) setStatus("Draft saved");
        })
        .catch(() => {
          if (current) setStatus("Draft save failed");
        });
    }, 700);
    return () => {
      current = false;
      clearTimeout(timer.current);
    };
  }, [draft, qc]);
  useImperativeHandle(dismissRef, () => () => submit("save"));
  async function submit(mode: "send" | "save" | "discard") {
    if (busy) return false;
    if (
      mode === "discard" &&
      !(await confirm({
        title: "Discard this draft?",
        tone: "danger",
        confirmLabel: "Discard",
      }))
    )
      return false;
    clearTimeout(timer.current);
    setBusy(true);
    setError("");
    try {
      await queue.current;
      // Opening a composer alone shouldn't create a new draft or replace an IMAP original.
      if (
        mode === "save" &&
        draft === starting.current &&
        !initial.updatedAt &&
        !filesRevision.current
      ) {
        if (initial.originalId) await api("drafts", { id: draft.id }, "DELETE");
        finish("");
        return true;
      }
      const html = renderer
        .render(markdown.replace(/\u200b(?=\n\n)/g, ""))
        .replaceAll(
          "<blockquote>",
          '<blockquote style="margin:0 0 0 .5em;padding-left:1em;border-left:3px solid #8c9bb3">',
        );
      const message = {
        ...draft,
        From: from,
        fromProtocol: protocol,
        html,
        body: alternative(html),
      };
      if (mode === "send" && !sender)
        throw Error("Choose a connected mailbox in From.");
      if (mode === "save") {
        await api("drafts", draft);
        if (sender && protocol === "imap") {
          try {
            await api("save-to-mailbox", message);
          } catch {
            // Partial addresses and disconnected IMAP servers must not trap the user.
            finish("Draft saved locally. Could not sync to the mailbox.");
            return true;
          }
          let warning = "";
          try {
            await retireOriginal(false);
          } catch {
            warning = " The old mailbox copy could not be removed.";
          }
          try {
            await api("drafts", { id: draft.id }, "DELETE");
          } catch {
            finish("Saved in Drafts. A local recovery copy remains.");
            return true;
          }
          finish("Draft saved" + warning);
          return true;
        }
        finish("Draft saved");
        return true;
      }
      let notice = "Draft discarded";
      if (mode === "send") {
        if (![draft.To, draft.Cc, draft.Bcc].some((v) => v.trim()))
          throw Error("Enter at least one recipient.");
        if (
          [draft.To, draft.Cc, draft.Bcc].some((field) =>
            recipients(field).some(recipientError),
          )
        )
          throw Error("Check the highlighted recipient addresses.");
        await api("drafts", draft);
        const form = new FormData();
        Object.entries(message).forEach(([k, v]) => form.append(k, String(v)));
        const deliver = async () => {
          const result = await api<{ warning: string }>("send", form);
          let sent = result.warning || "Message sent";
          try {
            await retireOriginal(false);
          } catch {
            sent += " The old mailbox draft could not be removed.";
          }
          try {
            await api("drafts", { id: draft.id }, "DELETE");
          } catch {
            sent += " · Could not remove saved draft";
          }
          return sent;
        };
        if ((session.sendDelay ?? 10) > 0) {
          hold(draft, deliver);
          finish("");
        } else finish(await deliver());
        return true;
      } else await retireOriginal(true);
      try {
        await api("drafts", { id: draft.id }, "DELETE");
      } catch {
        notice += " · Could not remove saved draft";
      }
      finish(notice);
      return true;
    } catch (e) {
      if (mode === "save") setStatus("Draft save failed");
      setError((e as Error).message);
      return false;
    } finally {
      setBusy(false);
    }
  }
  function addressField(k: Recipient) {
    return (
      <div
        className="compose-field"
        onPasteCapture={(e) => {
          const text = e.clipboardData.getData("text");
          if (
            !text.includes('"') ||
            !text.includes("<") ||
            !(e.target instanceof HTMLInputElement) ||
            e.target.value
          )
            return;
          e.preventDefault();
          e.stopPropagation();
          setDraft((prev) => ({
            ...prev,
            [k]: [
              ...new Set([...recipients(prev[k]), ...recipients(text)]),
            ].join(", "),
          }));
        }}
      >
        <span>{k}</span>
        <TagInput
          ref={k === "To" ? toInput : k === "Bcc" ? bccInput : undefined}
          aria-label={k}
          value={recipients(draft[k])}
          suggestions={history.data}
          disabled={busy}
          validate={recipientError}
          onValueChange={(values) =>
            setDraft((prev) => ({ ...prev, [k]: values.join(", ") }))
          }
        />
      </div>
    );
  }
  function hasFiles(event: React.DragEvent) {
    return event.dataTransfer.types.includes("Files");
  }
  const phone = usePhone();
  const [formatting, setFormatting] = useState(false);
  const [expanded, setExpanded] = useState(Boolean(initial.Cc || initial.Bcc));
  const compactFields =
    phone &&
    !expanded &&
    !draft.Cc &&
    !draft.Bcc &&
    !!sender &&
    session.mailboxes.filter((m) => m.canSend).length === 1;
  const dismissSwipe = useSwipe("y", (dy) => {
    if (dy > 65 && !busy) void submit("save");
  });
  return (
    <section
      className="reader compose"
      aria-label="Compose message"
      data-dragging={dragging || undefined}
      onDragOverCapture={(e) => {
        if (hasFiles(e)) {
          e.preventDefault();
          e.stopPropagation();
          e.dataTransfer.dropEffect = busy ? "none" : "copy";
          setDragging(!busy);
        }
      }}
      onDragLeave={(e) => {
        if (!e.currentTarget.contains(e.relatedTarget as Node | null))
          setDragging(false);
      }}
      onDropCapture={(e) => {
        setDragging(false);
        if (!hasFiles(e)) return;
        e.preventDefault();
        e.stopPropagation();
        const files = Array.from(e.dataTransfer.files);
        if (files.length) void changeFiles(files);
      }}
      onKeyDownCapture={(e) => {
        if (preview) return;
        if (e.key === "Enter" && (e.ctrlKey || e.metaKey)) {
          e.preventDefault();
          e.stopPropagation();
          if (e.target instanceof HTMLInputElement) e.target.blur();
          requestAnimationFrame(() => sendButton.current?.click());
        }
      }}
    >
      {dragging && (
        <div className="file-overlay" role="status">
          <Paperclip />
          Drop to attach
        </div>
      )}
      <header {...(phone ? dismissSwipe : {})}>
        {phone && (
          <Button
            variant="ghost"
            aria-label="Dismiss"
            icon={<X />}
            disabled={busy}
            onClick={() => void submit("save")}
          />
        )}
        <strong data-compose-title title={draft.Subject}>
          {draft.Subject.trim() ||
            (initial["In-Reply-To"] ? "Reply" : "New message")}
        </strong>
        {phone ? (
          <Button
            ref={sendButton}
            variant="primary"
            aria-label="Send"
            disabled={busy || !sender}
            icon={<ArrowUp />}
            onClick={() => void submit("send")}
          />
        ) : (
          <Button
            variant="ghost"
            disabled={busy}
            onClick={() => void submit("save")}
          >
            Dismiss
          </Button>
        )}
      </header>
      <article>
        <div
          className="compose-fields"
          data-simple={compactFields || undefined}
        >
          <div className="compose-field">
            <span>From</span>
            <Select
              aria-label="From"
              disabled={busy}
              value={sender ? protocol + ":" + from : null}
              placeholder={
                session.mailboxes.some((m) => m.canSend)
                  ? "Choose mailbox"
                  : "Sending unavailable"
              }
              options={session.mailboxes
                .filter((m) => m.canSend)
                .map((m) => ({
                  value: m.protocol + ":" + m.email,
                  label: m.email + " · " + m.protocol.toUpperCase(),
                }))}
              onValueChange={async (v) => {
                const m = session.mailboxes.find(
                  (m) => m.protocol + ":" + m.email === v,
                );
                if (!m || m === sender) return;
                setBusy(true);
                setError("");
                try {
                  const identity = { From: m.email, fromProtocol: m.protocol };
                  const profile = session.native
                    ? await api<Session["settings"]>("mailbox-settings", {
                        action: "sender",
                        ...identity,
                      })
                    : session.settings;
                  setDraft((prev) =>
                    withSignature({ ...prev, ...identity }, profile.signature),
                  );
                } catch (e) {
                  setError((e as Error).message);
                } finally {
                  setBusy(false);
                }
              }}
            />
          </div>
          <div className="copy-line">
            {addressField("To")}
            {compactFields && (
              <Button
                variant="ghost"
                size="sm"
                onClick={() => setExpanded(true)}
              >
                Cc/Bcc
              </Button>
            )}
          </div>
          <div className="copy-line">
            {addressField("Cc")}
            {!draft.Bcc && (
              <Button
                size="sm"
                variant="ghost"
                aria-label="Toggle Bcc"
                aria-expanded={bcc}
                disabled={busy}
                onClick={() => {
                  setBcc(!bcc);
                  if (!bcc)
                    requestAnimationFrame(() => bccInput.current?.focus());
                }}
              >
                {bcc ? "Hide Bcc" : "Bcc"}
              </Button>
            )}
          </div>
          {bcc && addressField("Bcc")}
          <label className="compose-field">
            <span>Subject</span>
            <Input
              aria-label="Subject"
              disabled={busy}
              value={draft.Subject}
              onChange={(e) => setDraft({ ...draft, Subject: e.target.value })}
            />
          </label>
        </div>
        <RichTextInput
          ref={editor}
          aria-label="Message body"
          disabled={busy}
          placeholder="Write a message…"
          className={
            phone && !formatting
              ? "compose-editor simple-editor"
              : "compose-editor"
          }
          minHeight={60}
          resize={false}
          value={markdown}
          onValueChange={(value) =>
            setDraft((prev) => ({ ...prev, markdown: value, body: value }))
          }
        />
        {files.length > 0 && (
          <div
            className="compose-attachments"
            role="list"
            aria-label="Attachments"
          >
            {files.map((f) => (
              <ContextMenu.Root key={f.id} disabled={busy}>
                <ContextMenu.Trigger role="listitem">
                  <AttachmentChip
                    attachment={
                      isPicture(f) ? { ...f, previewUrl: draftHref(f.id) } : f
                    }
                    layout="auto"
                    onPreview={busy ? undefined : () => setPreview(f)}
                    onRemove={busy ? undefined : () => void changeFiles(f.id)}
                  />
                </ContextMenu.Trigger>
                <ContextMenu.Popup>
                  <ContextMenu.Item
                    icon={<Eye />}
                    onClick={() => setPreview(f)}
                  >
                    Preview
                  </ContextMenu.Item>
                  <ContextMenu.Item
                    icon={<Copy />}
                    onClick={() =>
                      void navigator.clipboard
                        .writeText(f.name)
                        .catch(() => setError("Could not copy the filename."))
                    }
                  >
                    Copy filename
                  </ContextMenu.Item>
                  <ContextMenu.Item
                    icon={<Trash2 />}
                    onClick={() => void changeFiles(f.id)}
                  >
                    Remove attachment
                  </ContextMenu.Item>
                </ContextMenu.Popup>
              </ContextMenu.Root>
            ))}
          </div>
        )}
      </article>
      {preview && (
        <AttachmentPreview
          files={files.map((file) => ({ ...file, href: draftHref(file.id) }))}
          initialIndex={files.findIndex((file) => file.id === preview.id)}
          onClose={() => setPreview(undefined)}
        />
      )}
      {error && (
        <Notice tone="danger" role="alert">
          {error}
        </Notice>
      )}
      <footer>
        {!phone && (
          <Button
            ref={sendButton}
            variant="primary"
            className="mail-primary"
            disabled={busy || !sender}
            icon={<Send />}
            onClick={() => void submit("send")}
          >
            Send
          </Button>
        )}
        {phone && (
          <Button
            variant="ghost"
            aria-label="Formatting"
            aria-pressed={formatting}
            onClick={() => setFormatting(!formatting)}
          >
            Aa
          </Button>
        )}
        <input
          type="file"
          hidden
          multiple
          ref={picker}
          onChange={(e) => {
            const selected = Array.from(e.target.files ?? []);
            e.target.value = "";
            if (selected.length) void changeFiles(selected);
          }}
        />
        <Button
          variant="ghost"
          aria-label="Attach files"
          tooltip="Attach files"
          icon={<Paperclip />}
          disabled={busy}
          onClick={() => picker.current?.click()}
        />
        <small role="status">{status}</small>
        <Button
          variant="ghost"
          disabled={busy}
          onClick={() => void submit("discard")}
        >
          Discard
        </Button>
      </footer>
    </section>
  );
}
