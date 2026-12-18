import { Checkbox } from "glass-ux/checkbox";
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
  state?: string;
  total?: number;
  copied?: number;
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
  const [batch, setBatch] = useState<string[]>([]);
  const [mode, setMode] = useState("sync"),
    [choices, setChoices] = useState<string[]>([]);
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
      q.state.data?.entries.some(
        (s) =>
          s.state === "running" ||
          s.state === "queued" ||
          (!s.state && s.queued),
      )
        ? 4000
        : 30000,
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
      if (action === "discover") {
        const list = await api<{ name: string; role: string }[]>("sources", {
          ...target,
          action,
          host: selected,
          username,
          secret,
        });
        setChoices(list.map((f) => f.name));
        setBatch([]);
        return;
      }
      await api(
        "sources",
        action === "add"
          ? {
              ...target,
              action,
              once: mode === "once",
              folders:
                mode === "once" &&
                protocol === "imap" &&
                choices.length &&
                batch.length
                  ? batch
                  : undefined,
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
      setBatch([]);
      setChoices([]);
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
      <strong>Copy mail from another server</strong>
      <Segmented
        block
        aria-label="Import mode"
        value={mode}
        onValueChange={setMode}
        options={[
          { value: "sync", label: "Ongoing retrieval" },
          { value: "once", label: "One-time import" },
        ]}
      />
      <small>
        {mode === "once"
          ? "Copy selected folders into " +
            email +
            " without moving or deleting the originals. Jobs continue when you close Glass Mail. Use the same source and folder to update credentials."
          : "Copy new messages into " +
            email +
            " every five minutes, even while signed out."}
      </small>
      {sources.data?.entries.map((s) => (
        <div key={s.id} className="linked-entry">
          <div>
            {s.username} · {s.host}
            <br />
            {s.remote ? "IMAP · " + s.remote : "POP3 inbox"} → {s.local}
            <br />
            <small>
              {s.state ? (
                <>
                  {s.copied} {s.total != null ? "of " + s.total : ""} copied ·{" "}
                  {
                    (
                      {
                        running: "Importing",
                        queued: "Queued",
                        retry:
                          "Retrying in up to 10 minutes. Check source access and storage.",
                        paused: "Paused",
                        complete: "Complete",
                        changed:
                          "Stopped. Source folder identifiers changed. Review copied mail before starting over.",
                      } as Record<string, string>
                    )[s.state]
                  }
                  {s.total != null && s.total > 0 && (
                    <progress max={s.total} value={s.copied} />
                  )}
                </>
              ) : s.queued ? (
                "Queued"
              ) : s.error ? (
                "Retrieval failed. Check the credentials and quota."
              ) : s.last ? (
                "Last synced " + new Date(s.last * 1000).toLocaleString()
              ) : (
                "Waiting"
              )}
            </small>
          </div>
          {s.state ? (
            !["complete", "changed"].includes(s.state) && (
              <Button
                type="button"
                disabled={busy}
                onClick={() =>
                  void change(
                    ["paused", "retry"].includes(s.state!) ? "resume" : "pause",
                    s.id,
                  )
                }
              >
                {s.state === "paused"
                  ? "Resume"
                  : s.state === "retry"
                    ? "Retry"
                    : "Pause"}
              </Button>
            )
          ) : (
            <Button
              type="button"
              variant="ghost"
              disabled={busy || s.queued}
              onClick={() => void change("sync", s.id)}
            >
              Sync now
            </Button>
          )}
          <Button
            type="button"
            variant="ghost"
            disabled={busy}
            onClick={() => void change("remove", s.id)}
          >
            {s.state ? "Remove" : "Stop"}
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
              onValueChange={(v) => {
                setChoices([]);
                setHost(v || "");
              }}
            />
          </Field>
          <Field label="Source username">
            <Input
              value={username}
              onChange={(e) => {
                setChoices([]);
                setUsername(e.target.value);
              }}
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
            <>
              <Button
                type="button"
                disabled={busy || !secret || !username}
                onClick={() => void change("discover")}
              >
                Find folders
              </Button>
              {mode === "once" && !!choices.length && (
                <>
                  <small>
                    Choose several folders to keep their names and map standard
                    folders automatically. Leave unchecked for a single custom
                    destination.
                  </small>
                  <div
                    style={{
                      display: "grid",
                      gap: 8,
                      maxHeight: "12rem",
                      overflowY: "auto",
                    }}
                  >
                    {choices.map((f) => (
                      <Checkbox
                        key={f}
                        checked={batch.includes(f)}
                        onCheckedChange={(v) =>
                          setBatch(
                            v ? [...batch, f] : batch.filter((n) => n !== f),
                          )
                        }
                      >
                        {f}
                      </Checkbox>
                    ))}
                  </div>
                </>
              )}
              {!(mode === "once" && choices.length && batch.length) && (
                <Field label="Source folder">
                  {choices.length ? (
                    <Select
                      options={choices.map((value) => ({
                        value,
                        label: value,
                      }))}
                      value={remote}
                      onValueChange={(v) => {
                        if (v) {
                          setRemote(v);
                          if (mode === "once") setLocal(v);
                        }
                      }}
                    />
                  ) : (
                    <Input
                      value={remote}
                      onChange={(e) => setRemote(e.target.value)}
                      required
                    />
                  )}
                </Field>
              )}
            </>
          )}
          {!(
            mode === "once" &&
            protocol === "imap" &&
            choices.length &&
            batch.length
          ) && (
            <Field label="Local folder">
              <Input
                value={local}
                onChange={(e) => setLocal(e.target.value)}
                required
              />
            </Field>
          )}
          <Button type="submit" disabled={busy}>
            {mode === "once" ? "Start import" : "Start retrieval"}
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
