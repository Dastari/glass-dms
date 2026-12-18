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
export type Source = Collection & {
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
  external = false,
}: {
  email: string;
  protocol: string;
  only?: Kind;
  external?: boolean;
}) {
  const sources = useDavSources(),
    client = useQueryClient();
  const [kind, setKind] = useState<Kind>(only ?? "event"),
    [suggestions, suggest] = useState<string[]>([]),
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
  async function lookup() {
    reset();
    setPassword("");
    wait(true);
    try {
      const urls = await api<string[]>("dav", {
        action: "endpoint",
        kind,
        mailboxEmail: email,
        mailboxProtocol: protocol,
      });
      suggest(urls);
      setUrl(urls[0] ?? "");
      if (!urls.length)
        fail("This domain advertises no DAV service. Check with the provider.");
    } catch (e) {
      fail((e as Error).message);
    } finally {
      wait(false);
    }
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
        ?.filter((s) =>
          only ? s.kind === only : s.email === email && s.protocol === protocol,
        )
        .map((s) => (
          <SettingRow
            key={s.id}
            label={only ? s.email + " · " + s.label : s.label}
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
      {!external ? (
        <>
          <SettingRow
            label="Device server"
            description={location.origin + "/dav/"}
          />
          <SettingRow label="Username" description={email} />
          <Notice>
            Use your sign-in password or a device password with the matching
            service enabled in User settings → App passwords. Connect provider
            collections in the external mailbox’s settings.
          </Notice>
          {sources.error && (
            <Notice tone="danger">{sources.error.message}</Notice>
          )}
        </>
      ) : (
        <>
          <Notice>
            Find your provider’s service or enter a collection URL. Review the
            host before entering credentials. Changes sync directly to the
            provider.
          </Notice>
          {!only && (
            <Field label="Service">
              <Select
                disabled={busy}
                value={kind}
                options={[
                  { label: "Calendar · CalDAV", value: "event" },
                  { label: "Contacts · CardDAV", value: "contact" },
                ]}
                onValueChange={(v) => {
                  setUrl("");
                  suggest([]);
                  setPassword("");
                  setKind(v === "contact" ? "contact" : "event");
                  reset();
                }}
              />
            </Field>
          )}
          <Button disabled={busy} onClick={lookup}>
            Find server for {email}
          </Button>
          {suggestions.length > 1 && (
            <Field label="Discovered servers">
              <Select
                value={url}
                options={suggestions.map((value) => ({ value, label: value }))}
                onValueChange={(v) => {
                  reset();
                  setPassword("");
                  setUrl(v || "");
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
                setPassword("");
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
        </>
      )}
    </div>
  );
}
