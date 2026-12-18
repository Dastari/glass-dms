import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Button } from "glass-ux/button";
import { SettingRow } from "glass-ux/setting-row";
import { Field } from "glass-ux/field";
import { Input } from "glass-ux/input";
import { PasswordInput } from "glass-ux/password-field";
import { Select } from "glass-ux/select";
import { Notice } from "glass-ux/notice";
import { confirm } from "glass-ux/alert-dialog";
import { api } from "./api";
import type { Kind } from "./organizerData";

type Collection = { label: string; url: string };
type Source = Collection & {
  email: string;
  protocol: string;
  id: string;
  kind: Kind;
};
export function useDavSources() {
  return useQuery({
    queryKey: ["dav-sources"],
    queryFn: () => api<Source[]>("dav", { action: "sources" }),
  });
}
export function DavSettings({
  email,
  protocol,
  only,
}: {
  email: string;
  protocol: string;
  only?: Kind;
}) {
  const sources = useDavSources(),
    client = useQueryClient();
  const [kind, setKind] = useState<Kind>(only ?? "event"),
    [url, setUrl] = useState(""),
    [username, setName] = useState(email),
    [password, setPassword] = useState(""),
    [choices, setChoices] = useState<Collection[]>([]),
    [busy, wait] = useState(false),
    [error, fail] = useState(""),
    [selected, select] = useState("");
  function reset() {
    setChoices([]);
    select("");
    fail("");
  }
  async function run(
    action: "discover" | "connect" | "disconnect",
    source?: string,
  ) {
    if (
      action === "disconnect" &&
      !(await confirm({
        title: "Disconnect this collection?",
        description: "The provider keeps all entries.",
        confirmLabel: "Disconnect",
      }))
    )
      return;
    wait(true);
    fail("");
    try {
      if (action === "disconnect") {
        await api("dav", { action, source });
        client.removeQueries({ queryKey: ["organizer", "event", source] });
        client.removeQueries({ queryKey: ["organizer", "contact", source] });
      } else {
        const address = new URL(url);
        if (address.pathname === "/")
          address.pathname =
            kind === "event" ? "/.well-known/caldav" : "/.well-known/carddav";
        const result = await api<Collection[]>("dav", {
          action,
          kind,
          url: action === "connect" ? selected : address.href,
          username,
          password,
          mailboxEmail: email,
          mailboxProtocol: protocol,
        });
        if (action === "discover") {
          setChoices(result);
          select(result[0].url);
          return;
        }
        setPassword("");
        reset();
      }
      await sources.refetch();
    } catch (e) {
      fail((e as Error).message);
    } finally {
      wait(false);
    }
  }
  return (
    <div style={{ display: "grid", gap: 16 }}>
      <strong>
        {only === "event"
          ? "CalDAV calendars"
          : only === "contact"
            ? "CardDAV address books"
            : "Connected collections"}
      </strong>
      {sources.data
        ?.filter(
          (s) =>
            s.email === email &&
            s.protocol === protocol &&
            (!only || s.kind === only),
        )
        .map((s) => (
          <SettingRow
            key={s.id}
            label={s.label}
            description={
              (s.kind === "event" ? "CalDAV" : "CardDAV") +
              " · " +
              new URL(s.url).host
            }
            control={
              <Button disabled={busy} onClick={() => run("disconnect", s.id)}>
                Disconnect
              </Button>
            }
          />
        ))}
      <Notice>
        Choose the connected collection in Calendar or Contacts. Edits go
        directly to the provider. Your Glass Mail entries stay separate.
      </Notice>
      {!only && (
        <Field label="Service">
          <Select
            value={kind}
            options={[
              { label: "Calendar · CalDAV", value: "event" },
              { label: "Contacts · CardDAV", value: "contact" },
            ]}
            onValueChange={(v) => {
              setKind(v === "contact" ? "contact" : "event");
              reset();
            }}
          />
        </Field>
      )}
      <Field
        label="Server or collection URL"
        hint="Use the approved HTTPS address supplied by your provider."
      >
        <Input
          type="url"
          placeholder="https://dav.example.org"
          value={url}
          onChange={(e) => {
            setUrl(e.target.value.trim());
            reset();
          }}
        />
      </Field>
      <Field label="DAV username">
        <Input
          value={username}
          onChange={(e) => {
            setName(e.target.value);
            reset();
          }}
        />
      </Field>
      <Field label="Provider app password">
        <PasswordInput
          value={password}
          onValueChange={(v) => {
            setPassword(v);
            reset();
          }}
        />
      </Field>
      {choices.length > 0 && (
        <Field label="Collection">
          <Select
            value={selected}
            options={choices.map((c) => ({ label: c.label, value: c.url }))}
            onValueChange={(v) => select(v || "")}
          />
        </Field>
      )}
      {(error || sources.error) && (
        <Notice tone="danger">{error || sources.error?.message}</Notice>
      )}
      <Button
        variant="primary"
        disabled={!url || !password || !username || busy}
        onClick={() => run(selected ? "connect" : "discover")}
      >
        {busy
          ? "Connecting…"
          : selected
            ? "Connect collection"
            : "Find collections"}
      </Button>
    </div>
  );
}
