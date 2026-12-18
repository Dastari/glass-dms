import { Field } from "glass-ux/field";
import { Select } from "glass-ux/select";
import { NumberField } from "glass-ux/number-field";
import { repeats, weekCodes, weekdays, type Item } from "./organizerData";

export function Recurrence({
  item,
  set,
}: {
  item: Item;
  set: (item: Item) => void;
}) {
  const index = new Date(item.start?.slice(0, 10) || "").getUTCDay() || 0;
  const weekly = (item.byDay || weekCodes[index]).split(",");
  const interval = Number(item.interval || 1);
  const unit = (
    {
      Daily: "day",
      Weekly: "week",
      Monthly: "month",
      Yearly: "year",
    } as Record<string, string>
  )[item.repeat || ""];
  const ordinal = item.byDay?.slice(0, -2);
  const pattern = item.monthDay ? "last" : ordinal || "date";
  const weekday = item.byDay?.slice(-2) || weekCodes[index];
  return (
    <>
      <div className="book-fields">
        <Field label="Repeat">
          <Select
            value={item.repeat || "Never"}
            options={["Never", ...repeats].map((value) => ({
              value,
              label: value,
            }))}
            onValueChange={(v) =>
              set({
                ...item,
                repeat: v === "Never" ? "" : v || "",
                until: "",
                byDay: "",
                monthDay: "",
                interval: "1",
              })
            }
          />
        </Field>
        {item.repeat && (
          <Field label="Every">
            <NumberField
              min={1}
              max={999}
              step={1}
              value={interval}
              unit={unit + (interval === 1 ? "" : "s")}
              onValueChange={(n) =>
                set({ ...item, interval: String(Math.round(n || 1)) })
              }
            />
          </Field>
        )}
      </div>
      {item.repeat === "Weekly" && (
        <div className="book-weekdays" role="group" aria-label="Repeat on">
          {weekCodes.map((code, i) => (
            <button
              key={code}
              type="button"
              aria-label={weekdays[i]}
              aria-pressed={weekly.includes(code)}
              onClick={() => {
                const next = weekly.includes(code)
                  ? weekly.filter((c) => c !== code)
                  : [...weekly, code];
                if (next.length) set({ ...item, byDay: next.join(",") });
              }}
            >
              {weekdays[i].slice(0, 2)}
            </button>
          ))}
        </div>
      )}
      {item.repeat === "Monthly" && (
        <div className="book-fields">
          <Field label="On">
            <Select
              value={pattern}
              options={[
                "Day of start date",
                "Last day of month",
                "First",
                "Second",
                "Third",
                "Fourth",
                "Fifth",
                "Last",
              ].map((label, i) => ({
                label,
                value: ["date", "last", "1", "2", "3", "4", "5", "-1"][i],
              }))}
              onValueChange={(v) =>
                set({
                  ...item,
                  monthDay: v === "last" ? "-1" : "",
                  byDay: v && !["last", "date"].includes(v) ? v + weekday : "",
                })
              }
            />
          </Field>
          {ordinal && (
            <Field label="Weekday">
              <Select
                value={weekday}
                options={weekdays.map((label, i) => ({
                  label,
                  value: weekCodes[i],
                }))}
                onValueChange={(v) =>
                  set({ ...item, byDay: ordinal + (v || weekday) })
                }
              />
            </Field>
          )}
        </div>
      )}
    </>
  );
}
