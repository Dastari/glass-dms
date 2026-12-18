import { Select } from "glass-ux/select";
import { Input } from "glass-ux/input";
import { Button } from "glass-ux/button";
import { Plus, X } from "lucide-react";
import {
  type Item,
  type ContactField,
  channels,
  labels,
  contactFields,
  withFields,
} from "./organizerData";
export function ContactFields({
  item,
  set,
}: {
  item: Item;
  set: (i: Item) => void;
}) {
  return (
    <>
      {channels.map((kind) => {
        const name = { email: "Email", phone: "Phone", address: "Address" }[
          kind
        ];
        const rows = contactFields(item, kind);
        if (!rows.length) rows.push({ kind, label: "home", value: "" });
        function change(next: ContactField[]) {
          set(
            withFields(
              item,
              channels.flatMap((k) =>
                k === kind ? next : contactFields(item, k),
              ),
            ),
          );
        }
        return (
          <div className="contact-fields" key={kind}>
            <div>
              <strong>{name}</strong>
              <Button
                type="button"
                variant="ghost"
                size="sm"
                icon={<Plus />}
                onClick={() =>
                  change([
                    ...rows,
                    {
                      kind,
                      label: rows.some((r) => r.label === "work")
                        ? "other"
                        : "work",
                      value: "",
                    },
                  ])
                }
              >
                Add {kind}
              </Button>
            </div>
            {rows.map((row, n) => {
              const title = name + (n ? " " + (n + 1) : "");
              const update = (patch: Partial<ContactField>) =>
                change(rows.map((r) => (r === row ? { ...r, ...patch } : r)));
              return (
                <div className="contact-line" key={n}>
                  <Select
                    aria-label={title + " type"}
                    value={row.label}
                    options={Object.entries(labels)
                      .filter(
                        ([k]) =>
                          k === row.label ||
                          kind === "phone" ||
                          !["cell", "fax"].includes(k),
                      )
                      .map(([value, label]) => ({ value, label }))}
                    onValueChange={(v) => update({ label: v || "other" })}
                  />
                  <Input
                    aria-label={title}
                    type={
                      kind === "phone"
                        ? "tel"
                        : kind === "address"
                          ? "text"
                          : "email"
                    }
                    value={row.value}
                    placeholder={name}
                    onChange={(e) => update({ value: e.target.value })}
                  />
                  <Button
                    type="button"
                    aria-label={"Remove " + title}
                    variant="ghost"
                    icon={<X />}
                    disabled={!row.value && rows.length === 1}
                    onClick={() => change(rows.filter((r) => r !== row))}
                  />
                </div>
              );
            })}
          </div>
        );
      })}
    </>
  );
}
