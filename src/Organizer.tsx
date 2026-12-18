import { useState, useRef, useMemo, useEffect, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useBlocker } from "@tanstack/react-router";
import { Dialog } from "glass-ux/dialog";
import { Panel } from "glass-ux/surface";
import { Button } from "glass-ux/button";
import { Field } from "glass-ux/field";
import { Input, SearchField } from "glass-ux/input";
import { Select } from "glass-ux/select";
import { Checkbox } from "glass-ux/checkbox";
import { Notice } from "glass-ux/notice";
import { confirm } from "glass-ux/alert-dialog";
import {
  PanelLeft,
  Ellipsis,
  Plus,
  Share2,
  Settings,
  ChevronLeft,
  ContactRound,
  CalendarDays,
  Mail,
} from "lucide-react";
import {
  Scheduler,
  visibleDays,
  type SchedulerView,
  type SchedulerSlot,
} from "glass-ux/scheduler";
import { Menu } from "glass-ux/menu";
import { ContactFields } from "./ContactFields";
import { Contacts, ContactLists } from "./Contacts";
import { AppBar, DrawerTools, IconButton } from "./AppChrome";
import { useSwipe } from "./MobileMail";
import { Upcoming } from "./Upcoming";
import { Sheet } from "glass-ux/sheet";
import { useDavSources } from "./DavSettings";
import { RefreshCw } from "lucide-react";
import { api, type Session } from "./api";
import { EditableAvatar } from "glass-ux/avatar";
import { imagePreview } from "./HtmlMessage";
import {
  type Item,
  withFields,
  type Kind,
  day,
  readCollection,
  writeResource,
  calendarEvents,
  colors,
  addDays,
  local,
  onDate,
  changeSeries,
  firstMatch,
  encode,
  decode,
} from "./organizerData";
import "./organizer.css";
import { Recurrence } from "./Recurrence";

export default function Organizer({
  session,
  kind,
  desktop,
  phone,
  account,
  appearance,
  settingsDialog,
  openSettings,
  switchApp,
  write,
  share,
}: {
  session: Session;
  kind: Kind;
  desktop: boolean;
  phone: boolean;
  account: ReactNode;
  appearance: () => void;
  settingsDialog: ReactNode;
  openSettings: () => void;
  switchApp: (tool?: Kind) => void;
  write: (email: string) => void;
  share: (title: string, file: File) => void;
}) {
  // This private sender profile is never included in bulk exports or DAV writes.
  const [cardId] = useState(() => crypto.randomUUID());
  const profile = session.settings.myCard;
  const [photo, setPhoto] = useState("");
  const [sharePhoto, setSharePhoto] = useState(false);
  const [source, choose] = useState("local");
  const sources = useDavSources();
  const remote = source !== "local";
  const collections = sources.data?.filter((c) => c.kind === kind) ?? [];
  const client = useQueryClient(),
    key = ["organizer", kind, source],
    calendar = kind === "event";
  const [date, setDate] = useState(() => day(new Date())),
    [view, setView] = useState<SchedulerView>("month"),
    [group, setGroup] = useState(""),
    [selected, select] = useState<string>(),
    [search, find] = useState(""),
    [edit, set] = useState<Item>(),
    [busy, wait] = useState(false),
    [error, fail] = useState("");
  useBlocker({
    disabled: !edit && !busy,
    shouldBlockFn: async ({ action }) => {
      if (busy) return true;
      // Share intentionally opens a draft. History navigation can discard edits.
      if (action === "PUSH" || action === "REPLACE") return false;
      return !(await confirm({
        title: "Discard changes to this " + kind + "?",
        confirmLabel: "Discard",
        tone: "danger",
      }));
    },
  });
  const input = useRef<HTMLInputElement>(null);
  const list = useQuery({
    queryKey: key,
    queryFn: () =>
      api<Item[]>(remote ? "dav" : "organizer", {
        source,
        kind,
        action: "list",
      }),
    refetchInterval: edit || busy ? false : 60000,
    refetchOnWindowFocus: !edit,
    retry: false,
  });
  const { entries, skipped } = useMemo(
    () => readCollection(kind, list.data ?? []),
    [list.data, kind],
  );
  const card =
    !calendar && !remote && session.native
      ? withFields(
          {
            id: cardId,
            name: session.settings.displayName || session.email,
            company: profile?.company,
            notes: profile?.notes,
          },
          profile?.fields ?? [
            { kind: "email", label: "work", value: session.email },
          ],
        )
      : undefined;
  const editingCard = !!card && edit?.id === cardId;
  const matches = (i: Item) =>
    [
      i.name,
      i.email,
      ...(i.fields ?? []).map((f) => f.value),
      i.company,
      i.phone,
      i.group,
      i.location,
      i.notes,
      i.address,
    ]
      .join(" ")
      .toLowerCase()
      .includes(search.toLowerCase());
  const filtered = entries.filter(matches);
  const events = useMemo(
    () =>
      calendar ? calendarEvents(entries, visibleDays("month", date, 7)) : [],
    [calendar, entries, date],
  );
  const [series, setSeries] = useState<{ original: Item; date: string }>();
  const [scope, setScope] = useState<{ item: Item; remove: boolean }>();
  function openEditor(item: Item, occurrence?: string) {
    fail("");
    setScope(undefined);
    if (item === card) {
      setPhoto(profile?.photo || "");
      setSharePhoto(!!profile?.sharePhoto);
    }
    if (calendar && item.repeat && item.davTag !== undefined) {
      const date = occurrence || item.start!.slice(0, 10);
      setSeries({ original: item, date });
      set(onDate(item, date));
    } else {
      setSeries(undefined);
      set(item);
    }
  }
  function cancel() {
    if (!busy) {
      set(undefined);
      fail("");
    }
  }
  function createEvent(slot?: SchedulerSlot) {
    openEditor({
      id: crypto.randomUUID(),
      name: "",
      allDay: slot?.allDay ?? false,
      start: slot ? local(slot.start) : date + "T09:00",
      end: slot?.days
        ? addDays(slot.days.end, -1) + "T00:00"
        : slot
          ? local(slot.end)
          : date + "T10:00",
    });
  }
  function sendEntry(i: Item) {
    share(
      i.name,
      new File([encode(kind, [i])], calendar ? "event.ics" : "contact.vcf", {
        type: calendar ? "text/calendar" : "text/vcard",
      }),
    );
  }
  const existing =
    !!edit &&
    (edit.davTag !== undefined || entries.some((i) => i.id === edit.id));
  async function save(items: Item[], remove = false, split = false) {
    wait(true);
    fail("");
    try {
      const first = items[0];
      if (editingCard && first.id === cardId) {
        const settings = await api<Session["settings"]>("mailbox-settings", {
          action: "my-card",
          mailboxEmail: session.email,
          mailboxProtocol: session.protocol,
          card: {
            name: first.name,
            fields: first.fields || [],
            company: first.company,
            notes: first.notes,
            photo,
            sharePhoto,
          },
        });
        client.setQueryData(
          ["linked-profile", session.identity, session.email, session.protocol],
          settings,
        );
        client.setQueryData<Session>(["session"], (current) =>
          current?.identity === session.identity
            ? { ...current, settings }
            : current,
        );
        select(cardId);
        find("");
        set(undefined);
        return;
      }
      const action = remove ? "delete" : "save";
      const raw =
        !remove && (remote || first.davRaw)
          ? writeResource(kind, first)
          : undefined;
      let rows: Item[];
      await client.cancelQueries({ queryKey: key });
      if (remote) {
        if (!split && items.length !== 1)
          throw Error("Import files into Glass Mail first.");
        await api("dav", {
          action,
          source,
          kind,
          raw,
          additional: split && items[1] ? encode(kind, [items[1]]) : undefined,
          path: first.davPath,
          tag: first.davTag,
        });
        rows = readCollection(kind, (await list.refetch()).data ?? []).entries;
      } else {
        const result = await api<Item[]>("organizer", {
          kind,
          action,
          split,
          items: items.map(({ davRaw, davPath, davTag, ...data }) => data),
          tag: first.davTag,
          raw,
          id: first.id,
        });
        client.setQueryData(key, result);
        rows = readCollection(kind, result).entries;
      }
      if (!calendar)
        void client.invalidateQueries({ queryKey: ["recipient-history"] });
      if (calendar && !remove && (!series || !existing))
        setDate(items[0].start!.slice(0, 10));
      if (!calendar) {
        if (
          (group && !rows.some((i) => i.group === group)) ||
          (!remove && items[0].group !== group)
        )
          setGroup("");
        select(remove ? undefined : items[0].id);
      }
      set(undefined);
      find("");
    } catch (e) {
      fail((e as Error).message);
    } finally {
      wait(false);
    }
  }
  function apply(item: Item, remove = false, future?: boolean) {
    if (!calendar && item.fields)
      item = withFields(
        item,
        item.fields.filter((f) => f.value.trim()),
      );
    if (series && future === undefined) {
      setScope({ item, remove });
      return;
    }
    setScope(undefined);
    try {
      const next =
        calendar && !remove && (!series || future) ? firstMatch(item) : item;
      if (series) {
        const changes = changeSeries(
          series.original,
          series.date,
          next,
          !!future,
          remove,
        );
        if (!changes.length) void save([series.original], true);
        else void save(changes, false, true);
      } else void save([next], remove);
    } catch (e) {
      fail((e as Error).message);
    }
  }
  function field(
    k: keyof Item,
    label: string,
    type = "text",
    required = false,
  ) {
    const v = String(edit?.[k] || "");
    return (
      <Field label={label}>
        <Input
          required={required}
          type={type}
          value={type === "date" ? v.slice(0, 10) : v}
          onChange={(e) => {
            const value = e.target.value;
            const next =
              type === "date" && k !== "until" && value
                ? value + "T00:00"
                : value;
            const updated = { ...edit!, [k]: next };
            if (k === "start" && next && edit?.end && next >= edit.end) {
              updated.end = edit.allDay
                ? next
                : local(new Date(new Date(next).getTime() + 3600000));
            }
            set(updated);
          }}
        />
      </Field>
    );
  }
  function exportAll() {
    const link = document.createElement("a");
    link.href = URL.createObjectURL(
      new Blob([encode(kind, entries)], {
        type: calendar ? "text/calendar" : "text/vcard",
      }),
    );
    link.download = calendar ? "Calendar.ics" : "Contacts.vcf";
    link.click();
    setTimeout(() => URL.revokeObjectURL(link.href), 5000);
  }
  const title = calendar ? "Calendar" : "Contacts";
  const [collapsed, collapse] = useState(false);
  const [sheet, showSheet] = useState(false);
  const drawerLabel = calendar ? "Upcoming" : "Lists";
  const Content = phone ? "div" : Panel;
  const edge = useSwipe("x", (dx) => {
    if (dx < 60 || busy) return;
    if (calendar) switchApp();
    else if (selected) select(undefined);
    else showSheet(true);
  });
  useEffect(() => {
    if (desktop) showSheet(false);
  }, [desktop]);
  function selectSource(next: string) {
    choose(next);
    find("");
    setGroup("");
    select(undefined);
    fail("");
  }
  useEffect(() => {
    if (
      remote &&
      sources.data &&
      !sources.data.some((c) => c.kind === kind && c.id === source)
    )
      selectSource("local");
  }, [remote, sources.data, kind, source]);
  const collection = (collections.length > 0 || remote) && (
    <div className="dav-collection">
      <Select
        aria-label="Collection"
        disabled={busy}
        value={source}
        onValueChange={(v) => selectSource(v || "local")}
        options={[
          { value: "local", label: "Glass Mail" },
          ...collections.map((c) => ({
            value: c.id,
            label: c.label + " · " + c.email,
          })),
        ]}
      />
    </div>
  );
  const drawer = (
    <aside className="mail-nav book-nav">
      <DrawerTools
        app={kind}
        desktop={desktop}
        phone={phone}
        hide={() => (desktop ? collapse(true) : showSheet(false))}
        open={(next) => {
          if (!busy) switchApp(next);
        }}
        settings={() => {
          showSheet(false);
          openSettings();
        }}
      />
      {calendar ? (
        <Upcoming
          key={source}
          entries={entries}
          loading={list.isPending}
          open={(item, occurrence) => {
            showSheet(false);
            openEditor(item, occurrence);
          }}
        />
      ) : (
        <ContactLists
          entries={entries}
          group={group}
          setGroup={(g) => {
            setGroup(g);
            select(undefined);
            showSheet(false);
          }}
        />
      )}
    </aside>
  );
  return (
    <main className="organizer" aria-label={title}>
      {phone ? (
        <div className="phone-nav">
          <IconButton
            name={calendar ? "Mail" : "Lists"}
            disabled={busy}
            onClick={() => (calendar ? switchApp() : showSheet(true))}
          >
            <ChevronLeft />
          </IconButton>
          <strong>Glass {title}</strong>
          {account}
        </div>
      ) : (
        <AppBar app={kind} appearance={appearance} account={account} />
      )}
      {phone && collection}
      <Content className="organizer-panel">
        {desktop ? (
          !collapsed && drawer
        ) : phone && calendar ? null : (
          <Sheet.Root open={sheet} side="left" onOpenChange={showSheet}>
            <Sheet.Popup
              size="sm"
              className="mailbox-sheet"
              aria-label={drawerLabel}
            >
              {drawer}
            </Sheet.Popup>
          </Sheet.Root>
        )}
        <div className="book-main">
          {phone && <div className="phone-edge" aria-hidden {...edge} />}
          <div className={phone ? "search-line book-bottom" : "book-tools"}>
            {!phone && (!desktop || collapsed) && (
              <IconButton
                name={desktop ? "Show sidebar" : drawerLabel}
                onClick={() => (desktop ? collapse(false) : showSheet(true))}
              >
                <PanelLeft />
              </IconButton>
            )}
            {!phone && collection}
            <div className={phone ? "search" : "book-search"}>
              <SearchField
                aria-label={"Search " + title}
                onClear={() => find("")}
                placeholder={phone ? "Search" : "Search " + title.toLowerCase()}
                value={search}
                onChange={(e) => {
                  find(e.target.value);
                  select(undefined);
                }}
              />
            </div>
            <Menu.Root>
              <Menu.Trigger
                render={
                  <Button
                    icon={<Ellipsis />}
                    className="book-options"
                    variant="ghost"
                    aria-label={title + " options"}
                  />
                }
              />
              <Menu.Popup align={phone ? "start" : "end"}>
                {phone && (
                  <>
                    {!calendar && (
                      <Menu.Item
                        icon={<Mail />}
                        disabled={busy}
                        onClick={() => switchApp()}
                      >
                        Mail
                      </Menu.Item>
                    )}
                    <Menu.Item
                      icon={calendar ? <ContactRound /> : <CalendarDays />}
                      disabled={busy}
                      onClick={() => switchApp(calendar ? "contact" : "event")}
                    >
                      {calendar ? "Contacts" : "Calendar"}
                    </Menu.Item>
                    <Menu.Item
                      icon={<Settings />}
                      onClick={() => openSettings()}
                    >
                      {title} settings
                    </Menu.Item>
                    <Menu.Separator />
                  </>
                )}
                <Menu.Item
                  icon={<RefreshCw />}
                  disabled={busy || list.isFetching}
                  onClick={() => {
                    fail("");
                    void list.refetch();
                  }}
                >
                  Refresh
                </Menu.Item>
                {!remote && (
                  <Menu.Item
                    disabled={busy}
                    onClick={() => input.current?.click()}
                  >
                    Import {calendar ? "ICS" : "vCard"}
                  </Menu.Item>
                )}
                <Menu.Item disabled={!entries.length} onClick={exportAll}>
                  Export
                </Menu.Item>
              </Menu.Popup>
            </Menu.Root>
            <Button
              className={phone ? "icon" : undefined}
              variant={phone ? "ghost" : "primary"}
              aria-label={"New " + kind}
              disabled={busy}
              icon={<Plus />}
              onClick={() =>
                calendar
                  ? createEvent()
                  : openEditor({ id: crypto.randomUUID(), name: "", group })
              }
            >
              {!phone && <span>New {kind}</span>}
            </Button>
            <input
              hidden
              type="file"
              ref={input}
              accept={calendar ? ".ics" : ".vcf"}
              onChange={async (e) => {
                const f = e.target.files?.[0];
                e.target.value = "";
                if (!f) return;
                try {
                  if (f.size > 4000000)
                    throw Error("Choose a file smaller than 4 MB.");
                  const items = decode(kind, await f.text());
                  if (
                    await confirm({
                      title: "Import " + items.length + " entries?",
                      description:
                        "Entries with matching identifiers will be updated.",
                      confirmLabel: "Import",
                    })
                  )
                    await save(items);
                } catch (err) {
                  fail((err as Error).message);
                }
              }}
            />
          </div>
          {skipped > 0 && (
            <Notice>
              {skipped} unsupported{" "}
              {skipped === 1 ? "entry was" : "entries were"} skipped. The
              originals are unchanged.
            </Notice>
          )}
          {sources.error && (
            <Notice tone="danger">{sources.error.message}</Notice>
          )}
          {((!edit && error) || list.error) && (
            <Notice tone="danger">{error || list.error?.message}</Notice>
          )}
          {calendar ? (
            search ? (
              <section className="book-results">
                {!filtered.length && <p>No matches</p>}
                {filtered
                  .sort((a, b) => a.start!.localeCompare(b.start!))
                  .map((i) => (
                    <button key={i.id} onClick={() => openEditor(i)}>
                      <strong>{i.name}</strong>
                      <small>
                        {[
                          i.start!.slice(0, 10),
                          i.allDay ? "All day" : i.start!.slice(11),
                          i.repeat,
                          i.location,
                        ]
                          .filter(Boolean)
                          .join(" · ")}
                      </small>
                    </button>
                  ))}
              </section>
            ) : (
              <Scheduler
                aria-label="Calendar"
                events={events}
                date={date}
                onDateChange={setDate}
                views={["day", "week", "month", "agenda"]}
                view={view}
                onViewChange={setView}
                weekStartsOn={7}
                loading={list.isPending}
                onEventClick={(event) =>
                  openEditor(event.item, event.occurrence)
                }
                onSlotSelect={(slot, details) => {
                  details.clearSelection();
                  createEvent(slot);
                }}
              />
            )
          ) : (
            <Contacts
              key={source}
              card={
                card &&
                !group &&
                (matches(card) || "my card".includes(search.toLowerCase()))
                  ? card
                  : undefined
              }
              photo={profile?.photo}
              entries={entries}
              matching={filtered}
              group={group}
              selected={selected}
              select={select}
              edit={openEditor}
              write={write}
              share={sendEntry}
            />
          )}
        </div>
      </Content>
      {settingsDialog}
      {edit && (
        <Dialog.Root
          open
          onOpenChange={(v) => {
            if (!v) cancel();
          }}
        >
          <Dialog.Popup size="md">
            <Dialog.Header
              title={
                editingCard
                  ? "Edit My Card"
                  : (existing ? "Edit " : "New ") + kind
              }
              close
            />
            <Dialog.Body>
              {error && <Notice tone="danger">{error}</Notice>}
              <form
                id="organizer-edit"
                className="book-edit"
                onSubmit={(e) => {
                  e.preventDefault();
                  if (
                    calendar &&
                    (!edit.start ||
                      !edit.end ||
                      (edit.allDay
                        ? edit.end.slice(0, 10) < edit.start.slice(0, 10)
                        : edit.end <= edit.start) ||
                      (edit.until && edit.until < edit.start.slice(0, 10)))
                  ) {
                    fail("Check the start, end and repeat dates.");
                    return;
                  }
                  apply(
                    edit.allDay
                      ? {
                          ...edit,
                          start: edit.start!.slice(0, 10) + "T00:00",
                          end: edit.end!.slice(0, 10) + "T00:00",
                        }
                      : edit,
                  );
                }}
              >
                {editingCard && (
                  <>
                    <div className="my-card-photo">
                      <EditableAvatar
                        name={edit.name || session.email}
                        src={
                          photo ? "data:image/png;base64," + photo : undefined
                        }
                        output={{ size: 96, type: "image/png" }}
                        disabled={busy}
                        onSave={async (change) => {
                          const data = await imagePreview(change.blob);
                          setPhoto(data.split(",")[1]);
                        }}
                        onRemove={() => {
                          setPhoto("");
                          setSharePhoto(false);
                        }}
                      />
                      <div>
                        <strong>{session.email}</strong>
                        <p>
                          Your name appears on outgoing mail. Contact details
                          stay private unless you share the card.
                        </p>
                      </div>
                    </div>
                    <Checkbox
                      disabled={!photo}
                      checked={sharePhoto}
                      onCheckedChange={(v) => setSharePhoto(!!v)}
                      label="Send my photo with mail from this mailbox and its aliases"
                      description="Compatible mail apps can show a small image from the Face header."
                    />
                  </>
                )}
                {field("name", calendar ? "Title" : "Name", "text", true)}
                {calendar ? (
                  <>
                    <Checkbox
                      checked={!!edit.allDay}
                      onCheckedChange={(v) => set({ ...edit, allDay: !!v })}
                      label="All day"
                    />
                    <div className="book-fields">
                      {field(
                        "start",
                        "Starts",
                        edit.allDay ? "date" : "datetime-local",
                        true,
                      )}
                      {field(
                        "end",
                        "Ends",
                        edit.allDay ? "date" : "datetime-local",
                        true,
                      )}
                    </div>
                    <div className="book-fields">
                      {field("location", "Location")}
                      <Field label="Color">
                        <Select
                          value={edit.color || "Automatic"}
                          options={["Automatic", ...colors].map((value) => ({
                            value,
                            label: value,
                          }))}
                          onValueChange={(v) =>
                            set({ ...edit, color: v || "" })
                          }
                        />
                      </Field>
                    </div>
                    <Recurrence item={edit} set={set} />
                    {edit.repeat && field("until", "Repeat until", "date")}
                  </>
                ) : (
                  <>
                    <ContactFields item={edit} set={set} />
                    <div className="book-fields">
                      {field("company", "Company")}
                      {!editingCard && field("group", "Group")}
                    </div>
                  </>
                )}
                <Field label="Notes">
                  <textarea
                    rows={4}
                    value={edit.notes ?? ""}
                    onChange={(e) => set({ ...edit, notes: e.target.value })}
                  />
                </Field>
              </form>
            </Dialog.Body>
            <Dialog.Footer>
              {existing && calendar && (
                <Button
                  disabled={busy}
                  variant="ghost"
                  icon={<Share2 />}
                  onClick={() =>
                    sendEntry(entries.find((i) => i.id === edit.id) ?? edit)
                  }
                >
                  Share
                </Button>
              )}
              {existing && (
                <Button
                  variant="ghost"
                  disabled={busy}
                  onClick={async () => {
                    if (series) {
                      apply(edit, true);
                      return;
                    }
                    if (
                      await confirm({
                        title:
                          "Delete " +
                          (edit.repeat ? "entire series" : kind) +
                          "?",
                        tone: "danger",
                        confirmLabel: "Delete",
                      })
                    )
                      void save([edit], true);
                  }}
                >
                  Delete
                </Button>
              )}
              <Button disabled={busy} variant="ghost" onClick={cancel}>
                Cancel
              </Button>
              <Button
                disabled={busy}
                form="organizer-edit"
                type="submit"
                variant="primary"
              >
                Save
              </Button>
            </Dialog.Footer>
            {scope && series && (
              <Dialog.Root
                open
                onOpenChange={(v) => {
                  if (!v) setScope(undefined);
                }}
              >
                <Dialog.Popup size="sm">
                  <Dialog.Header
                    title={
                      scope.remove
                        ? "Delete repeating event?"
                        : "Save repeating event?"
                    }
                    close
                  />
                  <Dialog.Body>
                    <div className="book-edit">
                      <p>
                        {series.original.name} · {series.date}
                      </p>
                      <Button
                        onClick={() => apply(scope.item, scope.remove, false)}
                      >
                        Only this event
                      </Button>
                      <Button
                        onClick={() => apply(scope.item, scope.remove, true)}
                      >
                        This and future events
                      </Button>
                      <Button
                        variant="ghost"
                        onClick={() => setScope(undefined)}
                      >
                        Cancel
                      </Button>
                    </div>
                  </Dialog.Body>
                </Dialog.Popup>
              </Dialog.Root>
            )}
          </Dialog.Popup>
        </Dialog.Root>
      )}
    </main>
  );
}
