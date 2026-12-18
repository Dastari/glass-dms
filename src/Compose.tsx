import { useSwipe, usePhone } from "./MobileMail";
import { X, ArrowUp } from "lucide-react";
import type { Hold } from "./useUndoSend";
import { AttachmentPreview, isPicture } from "./Attachment";
import { AttachmentChip } from "glass-ux/ai";
import { ContextMenu } from "glass-ux/context-menu";
import { TagInput } from "glass-ux/tag-input";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import {
  cleanHtml,
  escapeLines,
  alternative,
  imagePreview,
} from "./HtmlMessage";
import { RichTextInput, type RichTextHandle } from "glass-ux/rich-text";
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
// Migrate legacy local drafts once. Never round-trip authored HTML through Markdown.
function openDraft(draft: Draft): Draft {
  const legacy = draft.markdown || draft.body;
  const html = cleanHtml(
    draft.html ||
      renderer
        .render(legacy)
        .replace(
          /src="\/glass-inline\/([a-f0-9-]{36})"/g,
          'src="cid:$1@glass-mail"',
        ) + (draft.originalHtml || ""),
  );
  return { ...draft, html, markdown: "", originalHtml: "" };
}

function saved(draft: Draft) {
  const html = cleanHtml(draft.html || "");
  return { ...draft, html, body: alternative(html) };
}

function withSignature(draft: Draft, signature: string): Draft {
  const original = draft.html || "<p><br></p>";
  const previous = draft.insertedSignature;
  if (previous && !original.includes(previous)) return draft;
  const next = signature.trim() ? "<p>" + escapeLines(signature) + "</p>" : "";
  const quote = original.search(/<p>[^<]* wrote:<\/p>\s*<blockquote/i);
  const offset = quote < 0 ? original.length : quote;
  const html = previous
    ? original.replace(previous, () => next)
    : original.slice(0, offset) + next + original.slice(offset);
  return { ...draft, html, insertedSignature: next };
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
  const [draft, setDraft] = useState(() => {
      const opened = openDraft(initial);
      return session.settings.signature &&
        initial.insertedSignature === undefined &&
        !initial.originalId &&
        !initial.updatedAt &&
        (!initial.From || initial.From === session.email)
        ? withSignature(opened, session.settings.signature)
        : opened;
    }),
    [files, setFiles] = useState<{ id: string; name: string; size: number }[]>(
      [],
    ),
    [busy, setBusy] = useState(false),
    [error, setError] = useState("");

  const starting = useRef(draft);
  const qc = useQueryClient();
  const from = draft.From || session.email;
  const protocol = draft.fromProtocol || session.protocol;
  const identities = session.mailboxes
    .filter((m) => m.canSend)
    .flatMap((m) =>
      ["", ...(m.sendingAliases ?? [])].map((alias) => ({
        mailbox: m,
        alias,
        value: JSON.stringify([m.protocol, m.email, alias]),
        label: alias
          ? alias + " · Alias of " + m.email
          : m.email + " · " + m.protocol.toUpperCase(),
      })),
    );
  const sender = identities.find(
    (i) =>
      i.mailbox.email === from &&
      i.mailbox.protocol === protocol &&
      i.alias === (draft.sendAs || ""),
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
  const draftHref = useCallback(
    (id: string) => "/api/draft-download?" + params({ draft: initial.id, id }),
    [initial.id],
  );
  const editor = useRef<RichTextHandle>(null);
  useEffect(() => {
    if (
      initial.originalId ||
      initial.updatedAt ||
      (!initial["In-Reply-To"] && !initial.html?.includes("<blockquote"))
    )
      return;
    const frame = requestAnimationFrame(() => editor.current?.focus("start"));
    return () => cancelAnimationFrame(frame);
  }, [initial]);
  const [preview, setPreview] = useState<{ id: string; name: string }>();
  const filesRevision = useRef(0);
  const [status, setStatus] = useState("");
  const queue = useRef(Promise.resolve()),
    timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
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
  const [images, setImages] = useState(new Map<string, string>());
  useEffect(() => {
    const controller = new AbortController();
    for (const id of initial.inlineIds || []) {
      void fetch(draftHref(id), { signal: controller.signal })
        .then(async (response) => {
          if (!response.ok) throw Error();
          const url = await imagePreview(await response.blob());
          if (!controller.signal.aborted)
            setImages((prev) =>
              new Map(prev).set("cid:" + id + "@glass-mail", url),
            );
        })
        .catch(() => {
          if (!controller.signal.aborted)
            setError("An inline image could not be displayed.");
        });
    }
    return () => controller.abort();
  }, [initial, draftHref]);
  const resolveImage = useCallback((src: string) => images.get(src), [images]);
  // Serialize multi-file pastes and ordinary attachments with autosaves. The
  // server returns the complete file list in insertion order.
  function mutateFiles(upload: File[] | string) {
    filesRevision.current++;
    const task = queue.current.then(async () => {
      let result: typeof files;
      if (typeof upload === "string") {
        result = await api(
          filePath + "&id=" + encodeURIComponent(upload),
          {},
          "DELETE",
        );
      } else {
        const data = new FormData();
        upload.forEach((f) => data.append("files", f));
        result = await api(filePath, data);
      }
      setFiles(result);
      return result;
    });
    queue.current = task.then(
      () => {},
      () => {},
    );
    return task;
  }
  async function inlineImage(file: File) {
    const url = await imagePreview(file);
    const result = await mutateFiles([file]);
    const id = result[result.length - 1].id;
    const cid = "cid:" + id + "@glass-mail";
    setImages((prev) => new Map(prev).set(cid, url));
    setDraft((prev) => ({
      ...prev,
      inlineIds: [...(prev.inlineIds || []), id],
    }));
    return { kind: "image" as const, url: cid, id, label: file.name };
  }
  async function changeFiles(upload: File[] | string) {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      await mutateFiles(upload);
      setDraft((prev) => ({ ...prev }));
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
          await api("drafts", saved(draft));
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
    const uploads = editor.current?.uploads();
    if (uploads?.pending || (uploads?.failed && mode !== "discard")) {
      setError(
        uploads.pending
          ? "Wait for image uploads to finish."
          : "Retry or remove failed images first.",
      );
      return false;
    }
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
        if (
          initial.originalId ||
          initial.inlineIds?.length ||
          initial.originalHtml
        )
          await api("drafts", { id: draft.id }, "DELETE");
        finish("");
        return true;
      }
      const { html, body } = saved(draft);
      if (mode !== "discard") {
        const fragment = document.createElement("template");
        fragment.innerHTML = html;
        for (const img of fragment.content.querySelectorAll("img")) {
          if (
            !files.some(
              (f) => "cid:" + f.id + "@glass-mail" === img.getAttribute("src"),
            )
          )
            throw Error(
              "Inline image missing. Wait for loading to finish or reinsert it.",
            );
        }
        if (html.includes("/api/draft-download?"))
          throw Error("Remove the private draft link before sending.");
      }
      const message = {
        id: draft.id,
        To: draft.To,
        Cc: draft.Cc,
        Bcc: draft.Bcc,
        Subject: draft.Subject,
        References: draft.References,
        "In-Reply-To": draft["In-Reply-To"],
        inlineFiles: draft.inlineIds?.join(",") || "",
        From: from,
        fromProtocol: protocol,
        sendAs: draft.sendAs || "",
        html,
        body,
      };
      if (mode === "send" && !sender)
        throw Error("Choose a connected mailbox in From.");
      if (mode === "save") {
        await api("drafts", saved(draft));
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
        await api("drafts", saved(draft));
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
          await hold(saved(draft), message);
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
  const attachments = files.filter(
    (file) => !draft.inlineIds?.includes(file.id),
  );
  const phone = usePhone();
  const [formatting, setFormatting] = useState(false);
  const [expanded, setExpanded] = useState(Boolean(initial.Cc || initial.Bcc));
  const compactFields =
    phone &&
    !expanded &&
    !draft.Cc &&
    !draft.Bcc &&
    !!sender &&
    identities.length === 1;
  const dismissSwipe = useSwipe("y", (dy) => {
    if (dy > 65 && !busy) void submit("save");
  });
  return (
    <section
      className="reader compose"
      aria-label="Compose message"
      data-dragging={dragging || undefined}
      onDragOverCapture={(e) => {
        if ((e.target as Element).closest(".fa-rich-text-editable")) {
          if (hasFiles(e)) e.preventDefault();
          setDragging(false);
          return;
        }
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
      onDropCapture={() => setDragging(false)}
      onDrop={(e) => {
        // The editor consumes inline drops. Fully declined files bubble here.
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
              value={sender?.value ?? null}
              placeholder={
                identities.length
                  ? "Choose From address"
                  : "Sending unavailable"
              }
              options={identities}
              onValueChange={async (v) => {
                const next = identities.find((i) => i.value === v);
                if (!next || next === sender) return;
                const m = next.mailbox;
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
                    withSignature(
                      { ...prev, ...identity, sendAs: next.alias },
                      profile.signature,
                    ),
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
          editorRef={editor}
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
          format="html"
          value={draft.html || ""}
          sanitizeHtml={cleanHtml}
          resolveImage={resolveImage}
          uploadAttachment={inlineImage}
          attachmentAccept="image/png,image/jpeg,image/gif,image/webp"
          onDeclinedFiles={(files) => void changeFiles([...files])}
          onValueChange={(html) => setDraft((prev) => ({ ...prev, html }))}
        />
        {attachments.length > 0 && (
          <div
            className="compose-attachments"
            role="list"
            aria-label="Attachments"
          >
            {attachments.map((f) => (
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
          files={attachments.map((file) => ({
            ...file,
            href: draftHref(file.id),
          }))}
          initialIndex={attachments.findIndex((file) => file.id === preview.id)}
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
