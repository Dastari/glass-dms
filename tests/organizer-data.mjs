import assert from "node:assert/strict";
import {
  encode,
  firstMatch,
  changeSeries,
  onDate,
  withFields,
  decode,
  occurs,
  calendarEvents,
  upcomingEvents,
  readCollection,
  writeResource,
} from "../src/organizerData.ts";

const event = {
  id: "one",
  name: "Monthly break",
  group: "Bills & travel",
  start: "2026-01-31T00:00",
  end: "2026-02-01T00:00",
  allDay: true,
  repeat: "Monthly",
  until: "2026-03-31",
};
const [copy] = decode("event", encode("event", [event]));
for (const [key, value] of Object.entries(event))
  assert.equal(copy[key], value);
const on = (date, item = copy) => occurs(item, new Date(date + "T12:00"));
assert.ok(on("2026-02-01"));
assert.ok(!on("2026-02-28"));
assert.ok(!on("2026-03-03"));
assert.ok(on("2026-04-01"));
assert.ok(!on("2026-04-02"));
assert.ok(!on("2026-04-01", { ...copy, allDay: false }));
const instances = calendarEvents([copy], ["2026-04-01", "2026-04-02"]);
assert.equal(instances.length, 1);
assert.equal(instances[0].start, "2026-03-31");
assert.equal(instances[0].end, "2026-04-02");
assert.equal(instances[0].item, copy);
const timed = calendarEvents(
  [
    {
      ...event,
      start: "2026-10-02T22:00",
      end: "2026-10-03T08:00",
      repeat: "Daily",
      until: "2026-10-04",
      allDay: false,
    },
  ],
  ["2026-10-03", "2026-10-04", "2026-10-05"],
);
assert.deepEqual(
  timed.map((i) => i.end),
  ["2026-10-03T08:00", "2026-10-04T08:00", "2026-10-05T08:00"],
);
const contact = {
  id: "abc",
  name: "Ada Sample",
  address: "Example Street",
  email: "ada@example.test",
  phone: "+610001",
  notes: "Two lines,\nincluding punctuation.",
};
const [person] = decode("contact", encode("contact", [contact]));
for (const [key, value] of Object.entries(contact))
  assert.equal(person[key], value);
console.log("Calendar recurrence, ICS and vCard round trips passed");

const card =
  "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:sample\r\nFN:Sample\r\nEMAIL;TYPE=HOME:test@example.org\r\nEMAIL;TYPE=WORK:another@example.org\r\nX-CUSTOM:keep\r\nEND:VCARD\r\n";
const { entries, skipped } = readCollection("contact", [
  { davRaw: card, davTag: '"tag"' },
  { davRaw: "not a contact" },
]);
assert.equal(skipped, 1);
const updated = writeResource("contact", {
  ...entries[0],
  email: "changed@example.org",
});
assert.match(updated, /EMAIL;TYPE=HOME:changed@example.org/i);
assert.match(updated, /EMAIL;TYPE=WORK:another@example.org/i);
assert.match(updated, /X-CUSTOM:keep/);
const alarm =
  "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:one\r\nDTSTART:20261216T093000Z\r\nDTEND:20261216T101500Z\r\nSUMMARY:Meeting\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER:-PT10M\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
const meeting = readCollection("event", [{ davRaw: alarm }]).entries[0];
const moved = writeResource("event", { ...meeting, name: "Updated" });
assert.match(moved, /SUMMARY:Updated/);
assert.match(moved, /TRIGGER:-PT10M/);
assert.match(moved, /DTSTART:20261216T093000Z/);
console.log("DAV metadata preservation and malformed entry isolation passed");

const weekly = {
  ...event,
  repeat: "Weekly",
  interval: "2",
  byDay: "WE",
  start: "2026-01-07T09:00",
  end: "2026-01-07T10:00",
  allDay: false,
  until: "2026-06-30",
};
for (const [dt, yes] of [
  ["2026-01-07", true],
  ["2026-01-14", false],
  ["2026-01-21", true],
  ["2026-01-22", false],
])
  assert.equal(on(dt, weekly), yes);
assert.ok(on("2026-01-23", { ...weekly, byDay: "WE,FR" }));
const second = firstMatch({
  ...weekly,
  repeat: "Monthly",
  interval: "1",
  byDay: "2WE",
});
assert.equal(second.start, "2026-01-14T09:00");
assert.ok(on("2026-02-11", second));
assert.ok(!on("2026-02-18", second));
assert.ok(on("2026-02-28", { ...second, byDay: "", monthDay: "-1" }));
assert.ok(on("2026-02-25", { ...second, byDay: "-1WE" }));
const [original, replacement] = changeSeries(
  weekly,
  "2026-01-21",
  { ...onDate(weekly, "2026-01-21"), name: "Different" },
  false,
);
assert.equal(replacement.start, "2026-01-21T09:00");
assert.equal(replacement.repeat, "");
assert.ok(!on("2026-01-21", original));
assert.ok(on("2026-02-04", original));
const [past, future] = changeSeries(
  original,
  "2026-02-04",
  { ...onDate(original, "2026-02-04"), name: "New" },
  true,
);
assert.equal(past.until, "2026-02-03");
assert.ok(on("2026-01-07", past));
assert.ok(!on("2026-02-04", past));
assert.ok(on("2026-02-18", future));
assert.ok(!on("2026-01-21", future));
const roundTrip = decode("event", encode("event", [past, future, second]));
assert.equal(roundTrip[0].exceptions, "2026-01-21");
assert.equal(roundTrip[1].interval, "2");
assert.equal(roundTrip[2].byDay, "2WE");
const multi = withFields(
  contact,
  ["email", "phone", "address"].flatMap((kind) =>
    ["home", "work"].map((label) => ({
      kind,
      label,
      value: kind === "email" ? label + "@example.test" : label + " value",
    })),
  ),
);
const wire = encode("contact", [multi]);
const decoded = decode("contact", wire)[0];
assert.deepEqual(
  decoded.fields.map(({ source, ...f }) => f),
  multi.fields,
);
const revised = writeResource(
  "contact",
  withFields(
    { ...decoded, davRaw: wire },
    decoded.fields
      .filter((f) => f.value !== "home@example.test")
      .map((f) =>
        f.kind === "phone" && f.label === "work" ? { ...f, value: "12345" } : f,
      ),
  ),
);
assert.doesNotMatch(revised, /home@example.test/);
assert.match(revised, /EMAIL;TYPE=WORK:work@example.test/i);
assert.match(revised, /TEL;TYPE=WORK:tel:12345/i);
console.log(
  "Advanced calendar rules, occurrence changes and labeled contacts passed",
);

const daily = {
  id: "daily",
  name: "Standup",
  start: "2026-01-01T09:00",
  end: "2026-01-01T10:00",
  repeat: "Daily",
  exceptions: "2026-01-03",
};
const groups = upcomingEvents(
  [
    daily,
    {
      id: "overnight",
      name: "Overnight",
      start: "2026-01-01T23:00",
      end: "2026-01-02T11:00",
    },
    {
      id: "past",
      name: "Ended",
      start: "2026-01-02T08:00",
      end: "2026-01-02T09:30",
    },
    {
      id: "all",
      name: "Holiday",
      allDay: true,
      start: "2026-01-02T00:00",
      end: "2026-01-02T00:00",
    },
  ],
  "2026-01-02",
  "2026-01-02T09:30",
);
assert.deepEqual(
  groups.get("2026-01-02").map((e) => e.title),
  ["Holiday", "Overnight", "Standup"],
);
assert.ok(!groups.has("2026-01-03"));
assert.equal(groups.get("2026-01-04")[0].occurrence, "2026-01-04");
assert.equal([...groups.keys()].at(-1), "2026-01-31");
console.log("Upcoming events, ongoing events and exceptions passed");
