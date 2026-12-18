import ICAL from "ical.js";
export type Kind = "contact" | "event";
export type Item = {
  calendarSource?: string;
  calendarColor?: string;
  davRaw?: string;
  davPath?: string;
  davTag?: string;
  id: string;
  name: string;
  email?: string;
  fields?: ContactField[];
  phone?: string;
  company?: string;
  address?: string;
  notes?: string;
  location?: string;
  start?: string;
  end?: string;
  repeat?: string;
  until?: string;
  byDay?: string;
  monthDay?: string;
  exceptions?: string;
  interval?: string;
  allDay?: boolean;
  group?: string;
  color?: string;
};
export const channels = ["email", "phone", "address"] as const;
export type Channel = (typeof channels)[number];
export type ContactField = {
  kind: Channel;
  label: string;
  value: string;
  source?: number;
};
export const labels: Record<string, string> = {
  home: "Home",
  work: "Work",
  cell: "Mobile",
  fax: "Fax",
  main: "Main",
  other: "Other",
};
const propertyNames = { email: "email", phone: "tel", address: "adr" };
export function contactFields(item: Item, kind: Channel) {
  const fields = item.fields?.filter((f) => f.kind === kind) ?? [];
  // The first value remains available to older clients and quick actions.
  if (item[kind] && fields[0]?.value !== item[kind]) {
    return [
      { ...(fields[0] ?? { kind, label: "other" }), value: item[kind]! },
      ...fields.slice(1),
    ];
  }
  return fields;
}
export function withFields(item: Item, fields: ContactField[]): Item {
  const first = (kind: Channel) =>
    fields.find((f) => f.kind === kind)?.value || "";
  return {
    ...item,
    fields,
    email: first("email"),
    phone: first("phone"),
    address: first("address"),
  };
}
function readFields(card: ICAL.Component) {
  return channels
    .flatMap((kind) =>
      card.getAllProperties(propertyNames[kind]).map((p, source) => {
        const type = String(p.getParameter("type") || "")
          .toLowerCase()
          .split(",");
        const label =
          type.find((t) => Object.hasOwn(labels, t)) ||
          (type.includes("pref") || p.getParameter("pref") === "1"
            ? "main"
            : "other");
        const raw = p.getFirstValue();
        const value = Array.isArray(raw)
          ? raw.filter(Boolean).join(", ")
          : String(raw ?? "").replace(/^tel:/i, "");
        return { kind, label, value, source };
      }),
    )
    .filter((f) => f.value);
}
function updateFields(card: ICAL.Component, item: Item) {
  const old = readFields(card);
  const v4 = card.getFirstPropertyValue("version") === "4.0";
  for (const kind of channels) {
    const name = propertyNames[kind];
    const before = card.getAllProperties(name).slice();
    const keep = new Set<ICAL.Property>();
    for (const field of contactFields(item, kind)) {
      const { value, label, source } = field;
      if (!value) continue;
      const prior = old.find((f) => f.kind === kind && f.source === source);
      const existing = source === undefined ? undefined : before[source];
      const p = existing || new ICAL.Property(name);
      if (prior?.value !== value) {
        if (kind === "address") p.setValue(["", "", value, "", "", "", ""]);
        else if (kind === "phone")
          p.setValue(
            (existing ? /^tel:/i.test(String(p.getFirstValue())) : v4)
              ? "tel:" + value
              : value,
          );
        else p.setValue(value);
      }
      if (prior?.label !== label) {
        const types = String(p.getParameter("type") || "")
          .split(",")
          .filter(
            (t) =>
              t &&
              !Object.hasOwn(labels, t.toLowerCase()) &&
              t.toLowerCase() !== "pref",
          );
        p.removeParameter("pref");
        if (label === "main" && v4) p.setParameter("pref", "1");
        else if (label !== "other")
          types.push(label === "main" ? "PREF" : label.toUpperCase());
        if (types.length) p.setParameter("type", types);
        else p.removeParameter("type");
      }
      if (!existing) card.addProperty(p);
      keep.add(p);
    }
    for (const p of before) if (!keep.has(p)) card.removeProperty(p);
  }
}

export function local(d: Date) {
  return new Date(d.getTime() - d.getTimezoneOffset() * 60000)
    .toISOString()
    .slice(0, 16);
}
export const day = (d: Date) => local(d).slice(0, 10);
export const repeats = ["Daily", "Weekly", "Monthly", "Yearly"];
export const weekCodes = ["SU", "MO", "TU", "WE", "TH", "FR", "SA"];
export const weekdays = [
  "Sunday",
  "Monday",
  "Tuesday",
  "Wednesday",
  "Thursday",
  "Friday",
  "Saturday",
];
const diff = (a: string, b: string) =>
  (Date.parse(a) - Date.parse(b)) / 86400000;
export function matchesDay(item: Item, key: string) {
  const first = item.start!.slice(0, 10);
  if (
    key < first ||
    (item.until && key > item.until) ||
    item.exceptions?.split(",").includes(key)
  )
    return false;
  if (!item.repeat) return first === key;
  const interval = Number(item.interval || 1);
  const start = new Date(first),
    current = new Date(key);
  const date = current.getUTCDate(),
    code = weekCodes[current.getUTCDay()];
  const months =
    (current.getUTCFullYear() - start.getUTCFullYear()) * 12 +
    current.getUTCMonth() -
    start.getUTCMonth();
  switch (item.repeat) {
    case "Daily":
      return diff(key, first) % interval === 0;
    case "Weekly": {
      const weeks = Math.floor(
        (diff(key, first) + ((start.getUTCDay() + 6) % 7)) / 7,
      );
      return (
        weeks % interval === 0 &&
        (item.byDay || weekCodes[start.getUTCDay()]).split(",").includes(code)
      );
    }
    case "Monthly": {
      if (months % interval) return false;
      const remaining =
        new Date(
          Date.UTC(current.getUTCFullYear(), current.getUTCMonth() + 1, 0),
        ).getUTCDate() - date;
      if (item.monthDay === "-1") return remaining === 0;
      if (item.byDay)
        return (
          item.byDay === Math.ceil(date / 7) + code ||
          (remaining < 7 && item.byDay === "-1" + code)
        );
      return date === start.getUTCDate();
    }
    case "Yearly":
      return months % (12 * interval) === 0 && date === start.getUTCDate();
    default:
      return false;
  }
}
function occurrenceOn(item: Item, key: string) {
  const first = item.start!.slice(0, 10);
  const span =
    diff(item.end!.slice(0, 10), first) -
    (!item.allDay && item.end!.endsWith("T00:00") ? 1 : 0);
  if (!item.repeat)
    return key >= first && diff(key, first) <= span ? first : undefined;
  const limit = item.until && item.until < key ? item.until : key;
  const earliest = addDays(key, -span);
  for (let d = limit; d >= first && d >= earliest; d = addDays(d, -1)) {
    if (matchesDay(item, d)) return d;
  }
}
export function onDate(item: Item, date: string): Item {
  const span = diff(item.end!.slice(0, 10), item.start!.slice(0, 10));
  return {
    ...item,
    start: date + item.start!.slice(10),
    end: addDays(date, span) + item.end!.slice(10),
  };
}
export function changeSeries(
  original: Item,
  occurrence: string,
  edited: Item,
  future: boolean,
  remove = false,
): Item[] {
  const excluded = original.exceptions?.split(",").filter(Boolean) ?? [];
  const next = {
    ...edited,
    exceptions: edited.repeat
      ? excluded.filter((d) => d >= occurrence).join(",")
      : "",
  };
  if (future && occurrence === original.start!.slice(0, 10))
    return remove ? [] : [next];
  const previous = future
    ? {
        ...original,
        until: addDays(occurrence, -1),
        exceptions: excluded.filter((d) => d < occurrence).join(","),
      }
    : {
        ...original,
        exceptions: [...new Set([...excluded, occurrence])].sort().join(","),
      };
  if (remove) return [previous];
  const copy = {
    ...next,
    id: crypto.randomUUID(),
    davRaw: undefined,
    davTag: undefined,
    davPath: undefined,
  };
  if (!future)
    Object.assign(copy, {
      repeat: "",
      interval: "",
      byDay: "",
      monthDay: "",
      exceptions: "",
      until: "",
    });
  return [previous, copy];
}
export function occurs(item: Item, date: Date) {
  return !!occurrenceOn(item, day(date));
}
export function addDays(key: string, delta: number) {
  return new Date(Date.parse(key) + delta * 86400000)
    .toISOString()
    .slice(0, 10);
}
export const palette = [
  "#3286ed",
  "#37aa62",
  "#ea4778",
  "#a270ed",
  "#e59225",
  "#23a7a9",
];
export const colors = ["Blue", "Green", "Rose", "Purple", "Orange", "Teal"];
// Only expand the visible range. Include a series that started before the grid
// and retain its original record for editing, sharing and deletion.
export function calendarEvents(items: Item[], days: string[]) {
  return items.flatMap((item) => {
    const first = item.start!.slice(0, 10),
      last = item.end!.slice(0, 10);
    if (first > days.at(-1)! || (!item.repeat && last < days[0])) return [];
    const span = (Date.parse(last) - Date.parse(first)) / 86400000;
    const starts = item.repeat
      ? days.filter((d) => matchesDay(item, d))
      : [first];
    // Overnight repeats can have both a start and the preceding end on
    // the first day. Bound overlapping instances for imported long series.
    if (item.repeat && span > 0) {
      let cursor = days[0];
      const earliest = addDays(
        days[0],
        -span + (!item.allDay && item.end!.endsWith("T00:00") ? 1 : 0),
      );
      for (let n = 0; n < 42 && cursor > earliest; n++) {
        const prior = occurrenceOn(item, addDays(cursor, -1));
        if (!prior || prior < earliest) break;
        starts.unshift(prior);
        cursor = prior;
      }
    }
    const color =
      palette[colors.indexOf(item.color || "")] ??
      item.calendarColor ??
      palette[
        Array.from(item.id).reduce((sum, c) => sum + c.charCodeAt(0), 0) %
          palette.length
      ];
    return starts.flatMap((start) => {
      return [
        {
          id:
            (item.calendarSource ? item.calendarSource + ":" : "") +
            item.id +
            "@" +
            start,
          item,
          occurrence: start,
          title: item.name,
          description: item.location,
          color,
          allDay: item.allDay,
          start: item.allDay ? start : start + item.start!.slice(10),
          end: item.allDay
            ? addDays(start, span + 1)
            : addDays(start, span) + item.end!.slice(10),
        },
      ];
    });
  });
}
// The drawer follows today independently of the month shown in the grid.
export function upcomingEvents(items: Item[], start: string, now: string) {
  const days = Array.from({ length: 30 }, (_, i) => addDays(start, i));
  const groups = new Map<string, ReturnType<typeof calendarEvents>>();
  const cutoff = now > start ? now : start + "T00:00";
  for (const event of calendarEvents(items, days)) {
    if (event.end <= cutoff) continue;
    const date = event.occurrence < start ? start : event.occurrence;
    const group = groups.get(date) ?? [];
    group.push(event);
    groups.set(date, group);
  }
  for (const group of groups.values())
    group.sort(
      (a, b) =>
        Number(!!b.allDay) - Number(!!a.allDay) ||
        a.start.localeCompare(b.start) ||
        a.title.localeCompare(b.title),
    );
  return new Map([...groups].sort(([a], [b]) => a.localeCompare(b)));
}

export function encode(kind: Kind, items: Item[]) {
  const cal = new ICAL.Component("vcalendar");
  cal.updatePropertyWithValue("version", "2.0");
  cal.updatePropertyWithValue("prodid", "-//Glass Mail//Calendar//EN");
  const cards: string[] = [];
  for (const i of items) {
    const c = new ICAL.Component(kind === "event" ? "vevent" : "vcard");
    const put = (key: string, val?: string) => {
      if (val) c.updatePropertyWithValue(key, val);
    };
    if (kind === "event") {
      const e = new ICAL.Event(c);
      e.uid = i.id;
      e.summary = i.name;
      const date = (v: string, end = false) => {
        const d = new Date(v);
        if (i.allDay && end) d.setDate(d.getDate() + 1);
        return i.allDay
          ? ICAL.Time.fromDateString(day(d))
          : ICAL.Time.fromJSDate(d, !i.repeat);
      };
      e.startDate = date(i.start!);
      e.endDate = date(i.end!, true);
      c.updatePropertyWithValue(
        "dtstamp",
        ICAL.Time.fromJSDate(new Date(), true),
      );
      put("description", i.notes);
      put("location", i.location);
      put("categories", i.group);
      if (i.repeat) {
        const rule = ICAL.Recur.fromString(
          "FREQ=" +
            i.repeat.toUpperCase() +
            (Number(i.interval) > 1 ? ";INTERVAL=" + i.interval : "") +
            (i.byDay ? ";BYDAY=" + i.byDay : "") +
            (i.monthDay ? ";BYMONTHDAY=" + i.monthDay : ""),
        );
        if (i.exceptions)
          for (const key of i.exceptions.split(",")) {
            c.addPropertyWithValue("exdate", date(key + i.start!.slice(10)));
          }
        if (i.until) rule.until = date(i.until + "T23:59");
        c.updatePropertyWithValue("rrule", rule);
      }
      cal.addSubcomponent(c);
    } else {
      put("version", "4.0");
      put("uid", i.id);
      put("fn", i.name);
      updateFields(c, i);
      put("note", i.notes);
      put("org", i.company);
      put("categories", i.group);

      cards.push(c.toString());
    }
  }
  return (kind === "event" ? cal.toString() : cards.join("\r\n")) + "\r\n";
}
export function decode(kind: Kind, text: string): Item[] {
  const components =
    kind === "contact"
      ? (text.match(/BEGIN:VCARD[\s\S]*?END:VCARD/gi) || []).map(
          (card) => new ICAL.Component(ICAL.parse(card)),
        )
      : new ICAL.Component(ICAL.parse(text)).getAllSubcomponents("vevent");
  if (!components.length) throw Error("No matching entries in this file.");
  return components.map((c) => {
    const read = (key: string) => String(c.getFirstPropertyValue(key) ?? "");
    const id = read("uid") || crypto.randomUUID();
    if (kind === "contact")
      return withFields(
        {
          id,
          name: read("fn") || read("email"),
          company: read("org"),
          group: read("categories"),
          notes: read("note"),
        },
        readFields(c),
      );
    const e = new ICAL.Event(c),
      start = e.startDate.toJSDate(),
      end = e.endDate.toJSDate(),
      allDay = e.startDate.isDate;
    if (allDay) end.setDate(end.getDate() - 1);
    if (end <= start) end.setTime(start.getTime() + (allDay ? 0 : 3600000));
    const rule = c.getFirstPropertyValue("rrule");
    const recur = rule instanceof ICAL.Recur ? rule : undefined;
    const byDay = recur?.getComponent("BYDAY").join(",") || "";
    const monthDay = recur?.getComponent("BYMONTHDAY").join(",") || "";
    const exceptions = c
      .getAllProperties("exdate")
      .flatMap((p) =>
        p.getValues().map((v) => {
          if (!(v instanceof ICAL.Time)) throw Error("Invalid exception");
          return day(v.toJSDate());
        }),
      )
      .join(",");
    if (
      c.hasProperty("recurrence-id") ||
      c.hasProperty("rdate") ||
      c.getAllProperties("rrule").length > 1 ||
      (rule &&
        (!recur ||
          !repeats.some((f) => f.toUpperCase() === recur.freq) ||
          !recur
            .toString()
            .split(";")
            .every((p) => /^(FREQ|INTERVAL|BYDAY|BYMONTHDAY|UNTIL)=/.test(p)) ||
          recur.interval > 999 ||
          (byDay &&
            !(
              (recur.freq === "WEEKLY" &&
                byDay.split(",").every((c) => weekCodes.includes(c))) ||
              (recur.freq === "MONTHLY" &&
                /^(-1|[1-5])(MO|TU|WE|TH|FR|SA|SU)$/.test(byDay))
            )) ||
          (monthDay &&
            (recur.freq !== "MONTHLY" || monthDay !== "-1" || byDay))))
    )
      throw Error(
        "This calendar contains a recurrence pattern or exception that Glass Mail cannot import.",
      );
    const until = rule instanceof ICAL.Recur ? rule.until : null;
    return {
      id,
      name: e.summary || "Untitled event",
      allDay,
      start: local(start),
      end: local(end),
      location: e.location,
      group: read("categories"),
      notes: e.description,
      repeat: repeats.find(
        (r) =>
          r.toUpperCase() === (rule instanceof ICAL.Recur ? rule.freq : ""),
      ),
      byDay,
      monthDay,
      interval: String(recur?.interval || 1),
      exceptions,
      until: until ? day(until.toJSDate()) : "",
    };
  });
}

export function readCollection(kind: Kind, rows: Item[]) {
  const entries: Item[] = [];
  let skipped = 0;
  for (const row of rows) {
    if (!row.davRaw) {
      entries.push(row);
      continue;
    }
    try {
      const items = decode(kind, row.davRaw);
      if (
        items.length !== 1 ||
        !items[0].name ||
        !/^(UID[;:])/im.test(row.davRaw)
      )
        throw Error();
      entries.push({ ...row, ...items[0] });
    } catch {
      skipped++;
    }
  }
  return { entries, skipped };
}

// Patch the original DAV resource to retain alarms and provider extensions.
export function writeResource(kind: Kind, item: Item) {
  const original = item.davRaw;
  const fresh = encode(kind, [item]);
  if (!original) return fresh;
  const old = decode(kind, original)[0];
  const root = new ICAL.Component(ICAL.parse(original)),
    model = new ICAL.Component(ICAL.parse(fresh));
  const calendar = kind === "event";
  const before = calendar ? root.getFirstSubcomponent("vevent")! : root;
  const after = calendar ? model.getFirstSubcomponent("vevent")! : model;
  function replace(name: string) {
    const prior = before.getFirstProperty(name),
      next = after.getFirstProperty(name);
    if (prior) before.removeProperty(prior);
    if (next) before.addProperty(next);
  }
  const keys: Partial<Record<keyof Item, string>> = calendar
    ? {
        name: "summary",
        notes: "description",
        location: "location",
        group: "categories",
      }
    : {
        name: "fn",
        notes: "note",
        group: "categories",
        company: "org",
      };
  for (const [k, name] of Object.entries(keys)) {
    const key = k as keyof Item;
    if ((item[key] || "") === (old[key] || "")) continue;
    const prior = before.getFirstProperty(name);
    if (prior && item[key]) prior.setValue(String(item[key]));
    else replace(name);
  }
  if (!calendar) updateFields(root, item);
  if (calendar) {
    const dt = before.getFirstPropertyValue("dtstart");
    const keepTime =
      old.start === item.start &&
      old.end === item.end &&
      !!old.allDay === !!item.allDay;
    // An unchanged UTC series must retain UTC exclusions and end limits.
    if (
      keepTime &&
      dt instanceof ICAL.Time &&
      dt.zone === ICAL.Timezone.utcTimezone
    ) {
      for (const p of after.getAllProperties("exdate")) {
        const v = p.getFirstValue();
        if (v instanceof ICAL.Time)
          p.setValue(ICAL.Time.fromJSDate(v.toJSDate(), true));
      }
      const recurrence = after.getFirstPropertyValue("rrule");
      if (recurrence instanceof ICAL.Recur && recurrence.until) {
        recurrence.until = ICAL.Time.fromJSDate(
          recurrence.until.toJSDate(),
          true,
        );
        after.updatePropertyWithValue("rrule", recurrence);
      }
    }
    if (!keepTime) {
      replace("dtstart");
      replace("dtend");
      before.removeAllProperties("duration");
    }
    if (
      old.repeat !== item.repeat ||
      old.until !== item.until ||
      old.byDay !== item.byDay ||
      old.monthDay !== item.monthDay ||
      old.interval !== item.interval ||
      !keepTime
    )
      replace("rrule");
    if (
      old.exceptions !== item.exceptions ||
      !keepTime ||
      old.repeat !== item.repeat
    ) {
      before.removeAllProperties("exdate");
      for (const p of after.getAllProperties("exdate").slice())
        before.addProperty(p);
    }
    replace("dtstamp");
  }
  return root.toString() + "\r\n";
}

// Keep DTSTART on the recurrence pattern even when a different weekday is chosen.
export function firstMatch(item: Item) {
  if (!item.repeat) return item;
  const start = item.start!.slice(0, 10);
  for (let i = 0; i < 100; i++) {
    const date = addDays(start, i);
    if (matchesDay({ ...item, interval: "1", exceptions: "" }, date))
      return onDate(item, date);
  }
  throw Error("No matching date before the repeat end date.");
}
