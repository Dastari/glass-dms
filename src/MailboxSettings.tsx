import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Button } from "glass-ux/button";
import { emailSchema } from "glass-ux/email-field";
import { Field } from "glass-ux/field";
import { FileDrop, FileList, FileRow } from "glass-ux/file-drop";
import {
  Form,
  FormActions,
  FormStack,
  formBehaviour,
  useAppForm,
} from "glass-ux/form";
import { Notice } from "glass-ux/notice";
import { Select } from "glass-ux/select";
import { Download, Upload } from "lucide-react";
import { toast } from "glass-ux/toast";
import { api, params, type Session } from "./api";

function mailboxTarget(session: Session) {
  return { mailboxEmail: session.email, mailboxProtocol: session.protocol };
}
function Profile({ session }: { session: Session }) {
  const cache = useQueryClient();
  const [error, setError] = useState("");
  const form = useAppForm({
    ...formBehaviour,
    defaultValues: session.settings,
    onSubmit: async ({ value }) => {
      setError("");
      const settings = await api<Session["settings"]>("mailbox-settings", {
        ...mailboxTarget(session),
        action: "save",
        ...value,
      });
      cache.setQueryData(
        ["linked-profile", session.identity, session.email, session.protocol],
        settings,
      );
      toast.success("Mailbox profile saved");
      cache.setQueryData<Session>(["session"], (current) =>
        current?.email === session.email &&
        current.protocol === session.protocol
          ? { ...current, settings }
          : current,
      );
    },
  });
  return (
    <Form form={form} onError={(e) => setError((e as Error).message)}>
      <FormStack>
        <form.AppField name="displayName">
          {(field) => (
            <field.TextField
              label="Display name"
              placeholder={session.email}
              maxLength={128}
              autoComplete="name"
            />
          )}
        </form.AppField>
        <form.AppField name="replyTo" validators={{ onDynamic: emailSchema() }}>
          {(field) => (
            <field.EmailField
              label="Reply-to address"
              placeholder={session.email}
              optional
              clearable
            />
          )}
        </form.AppField>
        <form.AppField name="signature">
          {(field) => (
            <field.TextareaField
              label="Signature"
              minRows={4}
              maxRows={8}
              maxLength={4096}
            />
          )}
        </form.AppField>
        {error && (
          <Notice tone="danger" role="alert">
            {error}
          </Notice>
        )}
        <FormActions>
          <form.SubmitButton>Save changes</form.SubmitButton>
        </FormActions>
      </FormStack>
    </Form>
  );
}

const maxUpload = 25 * 1024 * 1024;

function Transfer({ session }: { session: Session }) {
  const cache = useQueryClient();
  const folders = useQuery({
    queryKey: [
      "transfer-folders",
      session.identity,
      session.email,
      session.protocol,
    ],
    queryFn: () =>
      api<{ label: string; value: string }[]>("mailbox-settings", {
        ...mailboxTarget(session),
        action: "folders",
      }),
  });
  const [folder, setFolder] = useState("INBOX");
  const [files, setFiles] = useState<File[]>([]);
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [busy, setBusy] = useState(false);
  const options = folders.data ?? [];
  const label = options.find((o) => o.value === folder)?.label ?? folder;
  const ready = options.some((option) => option.value === folder);
  async function upload() {
    if (!ready || !files.length || busy) return;
    const body = new FormData();
    for (const [key, value] of Object.entries(mailboxTarget(session)))
      body.set(key, value);
    body.set("action", "import");
    body.set("folder", folder);
    files.forEach((file) => body.append("files", file));
    setBusy(true);
    setError("");
    setNotice("");
    try {
      const result = await api<{ copied: number; skipped: number }>(
        "mailbox-settings",
        body,
      );
      const copied =
        result.copied === 1
          ? "1 message"
          : `${result.copied.toLocaleString()} messages`;
      const skipped =
        result.skipped === 1
          ? "1 duplicate"
          : `${result.skipped.toLocaleString()} duplicates`;
      setNotice(
        `Imported ${copied} into ${label}.` +
          (result.skipped ? ` Skipped ${skipped}.` : ""),
      );
      setFiles([]);
      void cache.invalidateQueries({ queryKey: ["messages", label] });
      void cache.invalidateQueries({ queryKey: ["folders"] });
      void cache.invalidateQueries({
        queryKey: ["linked-folders", session.email, session.protocol],
      });
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  }
  return (
    <section className="linked-mail">
      {session.protocol === "pop" && (
        <Notice>
          Transfers use the hosted mailbox. Local POP3 cache folders are
          separate.
        </Notice>
      )}
      <Field label="Folder" error={folders.error?.message}>
        <Select
          options={options}
          value={ready ? folder : null}
          disabled={busy || folders.isPending}
          placeholder={
            folders.isPending ? "Loading folders…" : "Choose a folder"
          }
          onValueChange={(value) => {
            setFolder(value ?? "");
            setNotice("");
            setError("");
          }}
        />
      </Field>
      <Button
        type="button"
        icon={<Download />}
        disabled={busy || !ready}
        onClick={() => {
          const download = document.createElement("a");
          download.href =
            "/api/mailbox-export?" +
            params({ ...mailboxTarget(session), folder });
          download.download = label + ".mbox";
          download.click();
        }}
      >
        Export folder as mbox
      </Button>
      <Field label="Import messages">
        <FileDrop
          accept=".eml,.mbox"
          multiple
          maxSize={maxUpload}
          maxFiles={100}
          existing={files.length}
          disabled={busy}
          hint="EML or mbox · 25 MiB total · Up to 1,000 messages"
          onFiles={(accepted, rejected) => {
            setNotice("");
            const next = [...files, ...accepted];
            if (
              rejected.length ||
              next.reduce((n, f) => n + f.size, 0) >= maxUpload
            ) {
              setError(
                "Choose up to 100 EML or mbox files under 25 MiB in total.",
              );
              return;
            }
            setError("");
            setFiles(next);
          }}
        />
      </Field>
      {files.length > 0 && (
        <FileList>
          {files.map((file, index) => (
            <FileRow
              key={index}
              name={file.name}
              size={file.size}
              onRemove={
                busy
                  ? undefined
                  : () => {
                      setFiles(files.filter((_, i) => i !== index));
                      setError("");
                    }
              }
            />
          ))}
        </FileList>
      )}
      {error && (
        <Notice tone="danger" role="alert">
          {error}
        </Notice>
      )}
      {notice && (
        <Notice tone="success" role="status">
          {notice}
        </Notice>
      )}
      <Button
        type="button"
        variant="primary"
        icon={<Upload />}
        status={busy ? "pending" : "idle"}
        pendingLabel="Importing…"
        disabledReason={
          !files.length
            ? "Choose files to import."
            : !ready
              ? "Choose a folder."
              : undefined
        }
        onClick={() => void upload()}
      >
        Import into folder
      </Button>
    </section>
  );
}

export function MailboxSettings({
  session,
  section,
}: {
  session: Session;
  section: "profile" | "transfer";
}) {
  return section === "profile" ? (
    <Profile key={session.email} session={session} />
  ) : (
    <Transfer key={session.email} session={session} />
  );
}
