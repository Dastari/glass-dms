import { Checkbox } from "glass-ux/checkbox";
import { useState } from "react";
import { useQueries, useQuery, useQueryClient } from "@tanstack/react-query";
import { Button } from "glass-ux/button";
import { Dialog } from "glass-ux/dialog";
import { Input } from "glass-ux/input";
import { Field } from "glass-ux/field";
import { Select } from "glass-ux/select";
import { Notice } from "glass-ux/notice";
import { ChevronDown, ChevronRight, Plus } from "lucide-react";
import { IconButton } from "./AppChrome";
import { api } from "./api";
import type { Source } from "./DavSettings";
import { colors, palette, readCollection, type Item } from "./organizerData";

type Category = { name: string; color: string };
const readEvents = (rows: Item[]) => readCollection("event", rows);
const categoryKey = ["calendar-categories"];
const localId = (group = "") => "local:" + group;
export function useCalendars(
  enabled: boolean,
  local: Item[],
  collections: Source[],
  pause: boolean,
  owner: string,
) {
  const categories = useQuery({
    queryKey: categoryKey,
    queryFn: () =>
      api<Category[]>("organizer", { kind: "event", action: "categories" }),
    enabled,
  });
  const groups = new Map((categories.data ?? []).map((c) => [c.name, c.color]));
  for (const e of local)
    if (enabled && e.group && !groups.has(e.group)) groups.set(e.group, "");
  const choices = [
    {
      id: localId(),
      label: "Calendar",
      email: owner,
      group: "",
      source: "local",
      color: palette[0],
    },
    ...Array.from(groups, ([group, color], i) => ({
      id: localId(group),
      group,
      source: "local",
      email: owner,
      label: group,
      color:
        palette[colors.indexOf(color)] ?? palette[(i + 1) % palette.length],
    })),
    ...collections.map((c, i) => ({
      id: c.id,
      source: c.id,
      group: "",
      label: c.label,
      email: c.email,
      color: palette[(i + 2) % palette.length],
    })),
  ];
  // Keep filters across route changes without storing calendar names on disk.
  const client = useQueryClient();
  const visibilityKey = ["hidden-calendars", owner];
  const [hidden, hide] = useState(
    () => client.getQueryData<string[]>(visibilityKey) ?? [],
  );
  const visible = (id: string) => !hidden.includes(id);
  function show(id: string, on: boolean) {
    const next = on ? hidden.filter((x) => x !== id) : [...hidden, id];
    hide(next);
    client.setQueryData(visibilityKey, next);
  }
  const providers = enabled ? collections.filter((c) => visible(c.id)) : [];
  const queries = useQueries({
    queries: providers.map(({ id }) => ({
      queryKey: ["organizer", "event", id],
      queryFn: () =>
        api<Item[]>("dav", { action: "list", kind: "event", source: id }),
      select: readEvents,
      refetchInterval: pause ? (false as const) : 60000,
      refetchOnWindowFocus: !pause,
      retry: false,
    })),
  });
  const tints = new Map(choices.map((c) => [c.id, c.color]));
  const entries = enabled
    ? local
        .filter((e) => visible(localId(e.group)))
        .map((e) => ({
          ...e,
          calendarSource: "local",
          calendarColor: tints.get(localId(e.group)),
        }))
    : [];
  const errors: string[] = [];
  let skipped = 0;
  queries.forEach((query, i) => {
    const c = providers[i];
    if (query.error) errors.push(c.label + " · " + query.error.message);
    skipped += query.data?.skipped ?? 0;
    for (const item of query.data?.entries ?? [])
      entries.push({
        ...item,
        calendarSource: c.id,
        calendarColor: tints.get(c.id),
      });
  });
  return {
    entries,
    choices,
    visible,
    show,
    skipped,
    errors,
    loading: queries.some((q) => q.isPending),
    refresh() {
      void categories.refetch();
      for (const query of queries) void query.refetch();
    },
    categoryError: categories.error,
  };
}
export type Calendars = ReturnType<typeof useCalendars>;
export function CalendarList({
  model,
  owner,
}: {
  model: Calendars;
  owner: string;
}) {
  const [closed, fold] = useState<string[]>([]);
  const [adding, add] = useState(false);
  const [name, setName] = useState("");
  const [color, setColor] = useState(colors[1]);
  const [busy, wait] = useState(false);
  const [error, fail] = useState("");
  const client = useQueryClient();
  async function save() {
    wait(true);
    fail("");
    try {
      const data = await api<Category[]>("organizer", {
        action: "category-add",
        kind: "event",
        name: name.trim(),
        color,
      });
      client.setQueryData(categoryKey, data);
      model.show(localId(name.trim()), true);
      setName("");
      add(false);
    } catch (e) {
      fail((e as Error).message);
    } finally {
      wait(false);
    }
  }
  const mailboxes = new Set(model.choices.map((c) => c.email));
  return (
    <div className="calendar-list">
      {model.categoryError && (
        <Notice tone="danger">{model.categoryError.message}</Notice>
      )}
      {Array.from(mailboxes, (email) => {
        const collapsed = closed.includes(email);
        return (
          <section key={email}>
            <header>
              <button
                type="button"
                aria-expanded={!collapsed}
                onClick={() =>
                  fold(
                    collapsed
                      ? closed.filter((x) => x !== email)
                      : [...closed, email],
                  )
                }
              >
                {collapsed ? <ChevronRight /> : <ChevronDown />}
                <strong>{email}</strong>
              </button>
              {email === owner && (
                <IconButton
                  name="New category"
                  onClick={() => {
                    fail("");
                    add(true);
                  }}
                >
                  <Plus />
                </IconButton>
              )}
            </header>
            {!collapsed &&
              model.choices
                .filter((c) => c.email === email)
                .map((c) => (
                  <Checkbox
                    key={c.id}
                    label={c.label}
                    checked={model.visible(c.id)}
                    style={
                      {
                        "--_on": c.color,
                        "--_on-fill": "none",
                        "--_on-edge": c.color,
                        "--_on-glow": "transparent",
                      } as React.CSSProperties
                    }
                    onCheckedChange={(v) => model.show(c.id, !!v)}
                  />
                ))}
          </section>
        );
      })}
      <Dialog.Root
        open={adding}
        onOpenChange={(v) => {
          if (!busy) add(v);
        }}
      >
        <Dialog.Popup size="sm">
          <Dialog.Header title="New category" close />
          <Dialog.Body>
            <form
              id="new-category"
              className="book-edit"
              onSubmit={(e) => {
                e.preventDefault();
                void save();
              }}
            >
              <Field label="Category name">
                <Input
                  required
                  maxLength={80}
                  autoFocus
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                />
              </Field>
              <Field label="Color">
                <Select
                  value={color}
                  onValueChange={(v) => setColor(v || colors[0])}
                  options={colors.map((value) => ({ value, label: value }))}
                />
              </Field>
              {error && <Notice tone="danger">{error}</Notice>}
            </form>
          </Dialog.Body>
          <Dialog.Footer>
            <Button disabled={busy} variant="ghost" onClick={() => add(false)}>
              Cancel
            </Button>
            <Button
              type="submit"
              form="new-category"
              variant="primary"
              disabled={busy || !name.trim()}
            >
              Create category
            </Button>
          </Dialog.Footer>
        </Dialog.Popup>
      </Dialog.Root>
    </div>
  );
}
