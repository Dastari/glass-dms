import { useEffect, useMemo, useState } from "react";
import { Button } from "glass-ux/button";
import { CalendarDays } from "lucide-react";
import {
  addDays,
  day,
  local,
  upcomingEvents,
  type Item,
} from "./organizerData";

const heading = new Intl.DateTimeFormat(undefined, {
  weekday: "long",
  month: "short",
  day: "numeric",
});
const time = new Intl.DateTimeFormat(undefined, {
  hour: "numeric",
  minute: "2-digit",
});

export function Upcoming({
  entries,
  open,
  loading,
}: {
  entries: Item[];
  open: (item: Item, occurrence: string) => void;
  loading: "pending" | "loading" | "ready";
}) {
  const [now, setNow] = useState(() => new Date());
  const [offset, setOffset] = useState(0);
  useEffect(() => {
    const refresh = () => setNow(new Date());
    const timer = window.setInterval(refresh, 60000);
    document.addEventListener("visibilitychange", refresh);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", refresh);
    };
  }, []);
  const today = day(now);
  const start = addDays(today, offset);
  const end = addDays(start, 29);
  const minute = local(now);
  const groups = useMemo(
    () => upcomingEvents(entries, start, minute),
    [entries, start, minute],
  );
  return (
    <nav aria-label="Upcoming events" className="upcoming" key={start}>
      <h3>Upcoming</h3>
      {offset > 0 && (
        <Button size="sm" variant="ghost" onClick={() => setOffset(0)}>
          Back to today
        </Button>
      )}
      {loading === "loading" ? (
        <p>Loading events…</p>
      ) : loading === "ready" && !groups.size ? (
        <p>
          No upcoming events through {heading.format(new Date(end + "T12:00"))}.
        </p>
      ) : null}
      {Array.from(groups, ([date, events]) => (
        <section key={date}>
          <h4 data-today={date === today}>
            <time dateTime={date}>
              {heading.format(new Date(date + "T12:00"))}
            </time>
          </h4>
          {events.map((event) => (
            <button
              key={event.id}
              type="button"
              onClick={() => open(event.item, event.occurrence)}
            >
              <CalendarDays
                aria-hidden
                style={{ backgroundColor: event.color }}
              />
              <span>{event.title}</span>
              <time dateTime={event.start}>
                {event.allDay
                  ? "All-day"
                  : event.start < minute
                    ? "Now"
                    : time.format(new Date(event.start))}
              </time>
            </button>
          ))}
        </section>
      ))}
      {loading === "ready" && (
        <Button
          size="sm"
          variant="ghost"
          onClick={() => setOffset(offset + 30)}
        >
          Next 30 days
        </Button>
      )}
    </nav>
  );
}
