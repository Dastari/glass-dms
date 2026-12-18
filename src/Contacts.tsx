import { useState, Fragment } from "react";
import { Avatar } from "glass-ux/avatar";
import { Button } from "glass-ux/button";
import {
  ArrowDownAZ,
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

export function Contacts({
  card,
  photo,
  entries,
  matching,
  group,
  setGroup,
  selected,
  select,
  edit,
  write,
  share,
}: {
  card?: Item;
  photo?: string;
  entries: Item[];
  matching: Item[];
  group: string;
  setGroup: (g: string) => void;
  selected?: string;
  select: (id?: string) => void;
  edit: (i: Item) => void;
  write: (email: string) => void;
  share: (i: Item) => void;
}) {
  const [descending, reverse] = useState(false);
  const [lists, showLists] = useState(false);
  const counts = new Map<string, number>();
  for (const i of entries)
    if (i.group) counts.set(i.group, (counts.get(i.group) ?? 0) + 1);
  const groups = [
    "",
    ...Array.from(counts.keys()).sort((a, b) => a.localeCompare(b)),
  ];
  const visible = matching
    .filter((i) => !group || i.group === group)
    .sort(
      (a, b) =>
        (descending ? -1 : 1) *
        a.name.localeCompare(b.name, undefined, { sensitivity: "base" }),
    );
  const active =
    selected && selected === card?.id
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
        lists
          ? "lists"
          : active && selected === active.id
            ? "detail"
            : "directory"
      }
    >
      <aside>
        <h3>Lists</h3>
        {groups.map((g) => (
          <button
            className="person"
            key={g}
            aria-pressed={g === group}
            onClick={() => {
              setGroup(g);
              select();
              showLists(false);
            }}
          >
            {g ? <Users /> : <ContactRound />}
            <span>{g || "All Contacts"}</span>
            <small>{g ? counts.get(g) : entries.length}</small>
          </button>
        ))}
      </aside>
      <section className="directory">
        <header>
          <Button
            className="people-back"
            variant="ghost"
            icon={<ChevronLeft />}
            onClick={() => showLists(true)}
          >
            Lists
          </Button>
          <strong>{group || "All Contacts"}</strong>
          <Button
            variant="ghost"
            aria-label={descending ? "Sort A to Z" : "Sort Z to A"}
            icon={descending ? <ArrowUpZA /> : <ArrowDownAZ />}
            onClick={() => reverse(!descending)}
          />
        </header>
        <div key={group} className="directory-rows">
          {card && (
            <button
              type="button"
              className="person my-card"
              aria-pressed={active === card}
              onClick={() => select(card.id)}
            >
              <Avatar src={picture} name={card.name} decorative size="lg" />
              <span>
                <strong>{card.name}</strong>
                <small>My Card</small>
              </span>
            </button>
          )}
          {!card && !visible.length && (
            <p>{entries.length ? "No matches" : "No contacts yet"}</p>
          )}
          {visible.map((i, n) => (
            <Fragment key={i.id}>
              {(!n || letter(i) !== letter(visible[n - 1])) && (
                <h4>{letter(i)}</h4>
              )}
              <button
                className="person"
                aria-pressed={i === active}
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
      <section className="person-card">
        {active && (
          <>
            <header>
              <Button
                className="people-back"
                variant="ghost"
                icon={<ChevronLeft />}
                onClick={() => select()}
              >
                Contacts
              </Button>
              <Button
                variant="ghost"
                aria-label={"Share " + active.name}
                icon={<Share2 />}
                onClick={() => share(active)}
              />
              <Button
                variant="ghost"
                icon={<Pencil />}
                onClick={() => edit(active)}
              >
                Edit
              </Button>
            </header>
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
          </>
        )}
      </section>
    </div>
  );
}
