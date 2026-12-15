import { Segmented } from "glass-ux/segmented";
import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Field } from "glass-ux/field";
import { Button } from "glass-ux/button";
import { Select } from "glass-ux/select";
import { Input } from "glass-ux/input";
import { PasswordInput } from "glass-ux/password-field";
import { Notice } from "glass-ux/notice";
import { confirm } from "glass-ux/alert-dialog";
import { api } from "./api";
type Source = {
  id: number;
  host: string;
  username: string;
  remote: string;
  local: string;
  last: number | null;
  error: boolean;
  queued: boolean;
};
export function Sources({
  email,
  mailboxProtocol,
}: {
  email: string;
  mailboxProtocol?: string;
}) {
  const target = mailboxProtocol
    ? { mailboxEmail: email, mailboxProtocol }
    : {};
  const [host, setHost] = useState(""),
    [protocol, setProtocol] = useState("imap"),
    [remote, setRemote] = useState("INBOX"),
    [local, setLocal] = useState("INBOX"),
    [username, setUsername] = useState(""),
    [secret, setSecret] = useState(""),
    [busy, setBusy] = useState(false),
    [error, setError] = useState("");
  const sources = useQuery({
    queryKey: ["sources", email, mailboxProtocol],
    queryFn: () =>
      api<{ hosts: string[]; entries: Source[] }>("sources", {
        ...target,
        action: "list",
      }),
    refetchInterval: (q) =>
      q.state.data?.entries.some((s) => s.queued) ? 4000 : 30000,
  });
  const hosts = sources.data?.hosts || [];
  const selected = host || hosts[0];
  async function change(action: string, id?: number) {
    if (
      action === "remove" &&
      !(await confirm({
        title: "Stop retrieving this folder?",
        description:
          "Copies already in Glass Mail will be kept. Reconnecting later can create duplicates.",
        confirmLabel: "Stop retrieval",
        tone: "danger",
      }))
    )
      return;
    setBusy(true);
    setError("");
    try {
      await api(
        "sources",
        action === "add"
          ? {
              ...target,
              action,
              protocol,
              host: selected,
              remote: protocol === "imap" ? remote : "",
              local,
              username,
              secret,
            }
          : { ...target, action, id },
      );
      setSecret("");
      await sources.refetch();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  }
  return (
    <form
      className="linked-mail"
      onSubmit={(e) => {
        e.preventDefault();
        void change("add");
      }}
    >
      <strong>Retrieve mail from another server</strong>
      <small>
        Copy new messages into {email} every five minutes, even while signed
        out. Read status and deletions stay separate after the first copy.
      </small>
      {sources.data?.entries.map((s) => (
        <div key={s.id} className="linked-entry">
          <div>
            {s.username} · {s.host}
            <br />
            {s.remote ? "IMAP · " + s.remote : "POP3 inbox"} → {s.local}
            <br />
            <small>
              {s.queued
                ? "Queued"
                : s.error
                  ? "Retrieval failed. Check the credentials and quota."
                  : s.last
                    ? "Last synced " + new Date(s.last * 1000).toLocaleString()
                    : "Waiting"}
            </small>
          </div>
          <Button
            type="button"
            variant="ghost"
            disabled={busy || s.queued}
            onClick={() => void change("sync", s.id)}
          >
            Sync now
          </Button>
          <Button
            type="button"
            variant="ghost"
            disabled={busy}
            onClick={() => void change("remove", s.id)}
          >
            Stop
          </Button>
        </div>
      ))}
      {(error || sources.error) && (
        <Notice tone="danger">{error || sources.error?.message}</Notice>
      )}
      {hosts.length ? (
        <>
          <Segmented
            block
            aria-label="Retrieval protocol"
            options={[
              { value: "imap", label: "IMAP" },
              { value: "pop", label: "POP3" },
            ]}
            value={protocol}
            onValueChange={setProtocol}
          />
          {protocol === "pop" && (
            <small>
              Requires POP3 over TLS with UIDL support. Messages stay on the
              source server.
            </small>
          )}
          <Field label="Source server">
            <Select
              options={hosts.map((value) => ({ value, label: value }))}
              value={selected}
              onValueChange={(v) => setHost(v || "")}
            />
          </Field>
          <Field label="Source username">
            <Input
              value={username}
              onChange={(e) => setUsername(e.target.value)}
              required
            />
          </Field>
          <Field label="Source password">
            <PasswordInput
              value={secret}
              onChange={(e) => setSecret(e.target.value)}
              required
            />
          </Field>
          {protocol === "imap" && (
            <Field label="Source folder">
              <Input
                value={remote}
                onChange={(e) => setRemote(e.target.value)}
                required
              />
            </Field>
          )}
          <Field label="Local folder">
            <Input
              value={local}
              onChange={(e) => setLocal(e.target.value)}
              required
            />
          </Field>
          <Button type="submit" disabled={busy}>
            Start retrieval
          </Button>
        </>
      ) : (
        sources.data && (
          <Notice>
            Ask an administrator to approve an IMAP or POP3 server in Server
            administration → Server settings.
          </Notice>
        )
      )}
    </form>
  );
}
