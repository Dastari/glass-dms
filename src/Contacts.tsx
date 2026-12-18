import { useState, Fragment, type ReactNode } from "react";
import { IconButton } from "./AppChrome";
import { useSwipe } from "./MobileMail";
import { confirm } from "glass-ux/alert-dialog";
import { Avatar } from "glass-ux/avatar";
import { Button } from "glass-ux/button";
import {
  ArrowDownAZ,
  X,
  Check,
  ArrowUpZA,
  ChevronLeft,
  ContactRound,
  Mail,
  MessageCircle,
  Pencil,
  Phone,
  Share2,
  Users,
} from "lucide-react";
import { type Item, channels, contactFields, labels } from "./organizerData";

export function ContactLists({
  entries,
  group,
  setGroup,
}: {
  entries: Item[];
  group: string;
  setGroup: (value: string) => void;
}) {
  const counts = new Map<string, number>();
  for (const i of entries)
    if (i.group) counts.set(i.group, (counts.get(i.group) ?? 0) + 1);
  const groups = [
    "",
    ...Array.from(counts.keys()).sort((a, b) => a.localeCompare(b)),
  ];
  return (
    <nav aria-label="Contact lists">
      <h3>Lists</h3>
      {groups.map((g) => (
        <button
          className="person"
          key={g}
          aria-pressed={g === group}
          onClick={() => setGroup(g)}
        >
          {g ? <Users /> : <ContactRound />}
          <span>{g || "All Contacts"}</span>
          <small>{g ? counts.get(g) : entries.length}</small>
        </button>
      ))}
    </nav>
  );
}

export function ContactEditor({
  title,
  name,
  busy,
  phone,
  cancel,
  remove,
  children,
}: {
  title: string;
  name: string;
  busy: boolean;
  phone: boolean;
  cancel: () => void;
  remove: ReactNode;
  children: ReactNode;
}) {
  const swipe = useSwipe("y", async (dy) => {
    if (
      dy > 65 &&
      !busy &&
      (await confirm({
        title: "Discard changes to this contact?",
        confirmLabel: "Discard",
        tone: "danger",
      }))
    )
      cancel();
  });
  const save = (
    <Button
      disabled={busy}
      form="organizer-edit"
      type="submit"
      variant="primary"
      aria-label="Save"
      icon={phone ? <Check /> : undefined}
    >
      {!phone && "Save"}
    </Button>
  );
  return (
    <section className="reader compose contact-editor" aria-label={title}>
      <header {...(phone ? swipe : {})}>
        {phone && (
          <Button
            disabled={busy}
            aria-label="Cancel"
            icon={<X />}
            variant="ghost"
            onClick={cancel}
          />
        )}
        <strong data-compose-title>{name.trim() || title}</strong>
        {phone ? (
          save
        ) : (
          <Button disabled={busy} variant="ghost" onClick={cancel}>
            Cancel
          </Button>
        )}
      </header>
      <article>
        {children}
        {phone && remove}
      </article>
      {!phone && (
        <footer>
          {save}
          {remove}
        </footer>
      )}
    </section>
  );
}

export function Contacts({
  loading,
  phone,
  options,
  create,
  collection,
  editor,
  editingId,
  searchBar,
  card,
  photo,
  entries,
  matching,
  group,
  selected,
  select,
  edit,
  write,
  share,
}: {
  loading: "pending" | "loading" | "ready";
  phone: boolean;
  options: ReactNode;
  create: ReactNode;
  collection: ReactNode;
  editor: ReactNode;
  editingId?: string;
  searchBar: ReactNode;
  card?: Item;
  photo?: string;
  entries: Item[];
  matching: Item[];
  group: string;

  selected?: string;
  select: (id?: string) => void;
  edit: (i: Item) => void;
  write: (email: string) => void;
  share: (i: Item) => void;
}) {
  const [descending, reverse] = useState(false);
  const visible = matching
    .filter((i) => !group || i.group === group)
    .sort(
      (a, b) =>
        (descending ? -1 : 1) *
        a.name.localeCompare(b.name, undefined, { sensitivity: "base" }),
    );
  const active =
    loading !== "ready" && !selected
      ? undefined
      : selected && selected === card?.id
        ? card
        : (visible.find((i) => i.id === selected) ?? visible[0] ?? card);
  const picture = photo ? "data:image/png;base64," + photo : undefined;
  const letter = (i: Item) =>
    Array.from(i.name.trim())[0]?.toLocaleUpperCase() || "#";
  const number = active?.phone?.replace(/[^0-9+*]/g, "");
  return (
    <div
      className="people"
      data-pane={
        editor || (active && selected === active.id) ? "detail" : "directory"
      }
    >
      <section className="list directory" inert={!!editor}>
        {searchBar}
        <div className="list-heading">
          <div>
            <h1>{group || "All Contacts"}</h1>
            <span aria-live="polite">
              {loading === "ready"
                ? visible.length.toLocaleString() +
                  (visible.length === 1 ? " Contact" : " Contacts")
                : loading === "loading"
                  ? "Loading contacts…"
                  : "\u00a0"}
            </span>
          </div>
          <div className="list-actions">
            <IconButton
              name={descending ? "Sort A to Z" : "Sort Z to A"}
              onClick={() => reverse(!descending)}
            >
              {descending ? <ArrowUpZA /> : <ArrowDownAZ />}
            </IconButton>
            {!phone && (
              <>
                {options}
                <span className="compact-create">{create}</span>
              </>
            )}
          </div>
        </div>
        {collection}
        <div key={group} className="directory-rows">
          {card && (
            <button
              type="button"
              className="person my-card"
              aria-pressed={editingId ? editingId === card.id : active === card}
              onClick={() => select(card.id)}
            >
              <Avatar src={picture} name={card.name} decorative size="lg" />
              <span>
                <strong>{card.name}</strong>
                <small>My Card</small>
              </span>
            </button>
          )}
          {loading === "ready" && !card && !visible.length && (
            <p>{entries.length ? "No matches" : "No contacts yet"}</p>
          )}
          {visible.map((i, n) => (
            <Fragment key={i.id}>
              {(!n || letter(i) !== letter(visible[n - 1])) && (
                <h4>{letter(i)}</h4>
              )}
              <button
                className="person"
                aria-pressed={editingId ? editingId === i.id : i === active}
                onClick={() => select(i.id)}
              >
                <Avatar name={i.name} decorative size="lg" />
                <span>
                  <strong>{i.name}</strong>
                  <small>{i.company || i.email || i.phone}</small>
                </span>
              </button>
            </Fragment>
          ))}
        </div>
      </section>
      {editor || (
        <section className="person-card">
          <header>
            <Button
              className="people-back"
              variant="ghost"
              icon={<ChevronLeft />}
              onClick={() => select()}
            >
              Contacts
            </Button>
            {active && (
              <>
                <IconButton
                  name={"Share " + active.name}
                  onClick={() => share(active)}
                >
                  <Share2 />
                </IconButton>
                <IconButton name="Edit" onClick={() => edit(active)}>
                  <Pencil />
                </IconButton>
              </>
            )}
            {create}
          </header>
          {active && (
            <article key={active.id}>
              <Avatar
                size="2xl"
                className="person-avatar"
                src={active === card ? picture : undefined}
                name={active.name}
                decorative
              />
              <h2>{active.name}</h2>
              {active.company && <p>{active.company}</p>}
              <div className="person-actions">
                {number && (
                  <>
                    <a
                      href={"sms:" + number}
                      aria-label={"Message " + active.name}
                    >
                      <MessageCircle />
                    </a>
                    <a
                      href={"tel:" + number}
                      aria-label={"Call " + active.name}
                    >
                      <Phone />
                    </a>
                  </>
                )}
                {active.email && (
                  <button
                    aria-label={"Email " + active.name}
                    onClick={() => write(active.email!)}
                  >
                    <Mail />
                  </button>
                )}
              </div>
              <dl>
                {channels.flatMap((kind) =>
                  contactFields(active, kind).map((f, n) => (
                    <div key={kind + n}>
                      <dt>
                        {labels[f.label]} {kind}
                      </dt>
                      <dd>
                        {kind === "email" ? (
                          <button onClick={() => write(f.value)}>
                            {f.value}
                          </button>
                        ) : kind === "phone" ? (
                          <a href={"tel:" + f.value.replace(/[^0-9+*]/g, "")}>
                            {f.value}
                          </a>
                        ) : (
                          f.value
                        )}
                      </dd>
                    </div>
                  )),
                )}
                {(["group", "notes"] as const).map(
                  (k) =>
                    active[k] && (
                      <div key={k}>
                        <dt>{k}</dt>
                        <dd>{active[k]}</dd>
                      </div>
                    ),
                )}
              </dl>
            </article>
          )}
        </section>
      )}
    </div>
  );
}
