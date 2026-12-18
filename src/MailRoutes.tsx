import { useState } from "react";
import { useQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { Button } from "glass-ux/button";
import { confirm } from "glass-ux/alert-dialog";
import { Input } from "glass-ux/input";
import { Field } from "glass-ux/field";
import { Notice } from "glass-ux/notice";
import { Select } from "glass-ux/select";
import { SettingRow } from "glass-ux/setting-row";
import { toast } from "glass-ux/toast";
import { api, type Session } from "./api";

type Routes = {
  domains: string[];
  aliases: string[];
  targets: string[];
  managed: boolean;
  forward: string | null;
};
export function MailRoutes({ session: s }: { session: Session }) {
  const cache = useQueryClient();
  const [alias, setAlias] = useState("");
  const [domain, setDomain] = useState<string>();
  const [choice, setChoice] = useState<string>();
  const request = (action: string, address?: string, allDomains?: string[]) =>
    api<Routes>("mailbox-settings", {
      action,
      address,
      allDomains,
      mailboxEmail: s.email,
      mailboxProtocol: s.protocol,
    });
  const query = useQuery({
    queryKey: ["routes", s.identity, s.email, s.protocol],
    queryFn: () => request("routing"),
    retry: false,
  });
  const change = useMutation({
    mutationFn: ({
      action,
      address,
      allDomains,
    }: {
      action: string;
      address: string;
      allDomains?: string[];
    }) => request(action, address, allDomains),
    onSuccess: async (_, input) => {
      if (input.action === "alias-add") {
        setAlias("");
        setDomain(undefined);
      }
      if (input.action === "forward") setChoice(undefined);
      await Promise.all([
        query.refetch(),
        cache.invalidateQueries({ queryKey: ["session"] }),
      ]);
      toast.success("Delivery settings updated");
    },
    onError: (e) => toast.danger(e.message),
  });
  if (query.error) return <Notice tone="danger">{query.error.message}</Notice>;
  const data = query.data;
  if (!data) return <p>Loading delivery settings…</p>;
  const ownDomain = s.email.split("@")[1];
  const target =
    domain ?? (data.domains.includes(ownDomain) ? ownDomain : data.domains[0]);
  const all = target === "*";
  const local = alias.trim();
  const invalid = local.includes("@") || /\s/.test(local);
  const selected = choice ?? data.forward ?? "";
  return (
    <div className="linked-mail">
      <strong>Aliases</strong>
      <p>
        Mail to these addresses is delivered to {s.email} and follows its
        forwarding settings. Choose an active alias in From when composing.
      </p>
      {data.aliases.map((address) => (
        <SettingRow
          key={address}
          label={address}
          description={
            data.domains.includes(address.split("@")[1])
              ? undefined
              : "Domain access disabled"
          }
          control={
            <Button
              variant="ghost"
              disabled={change.isPending}
              onClick={async () => {
                if (
                  await confirm({
                    title: "Remove " + address + "?",
                    tone: "danger",
                    confirmLabel: "Remove",
                  })
                )
                  change.mutate({ action: "alias-remove", address });
              }}
            >
              Remove
            </Button>
          }
        />
      ))}
      {data.domains.length ? (
        <>
          <div
            style={{
              display: "grid",
              gridTemplateColumns:
                "repeat(auto-fit, minmax(min(100%, 14rem), 1fr))",
              gap: "0.75rem",
            }}
          >
            <Field label="Alias name">
              <Input
                value={alias}
                autoCapitalize="none"
                autoComplete="off"
                disabled={change.isPending}
                placeholder="orders"
                onChange={(e) => {
                  const value = e.target.value;
                  const [part, suffix, ...extra] = value.trim().split("@");
                  if (
                    !extra.length &&
                    suffix &&
                    data.domains.includes(suffix.toLowerCase())
                  ) {
                    setAlias(part);
                    setDomain(suffix.toLowerCase());
                  } else setAlias(value);
                }}
              />
            </Field>
            <Field label="Domain">
              <Select
                aria-label="Alias domain"
                disabled={change.isPending}
                value={target}
                onValueChange={(v) => setDomain(v || undefined)}
                options={[
                  ...data.domains.map((value) => ({
                    value,
                    label: "@" + value,
                  })),
                  ...(data.domains.length > 1
                    ? [{ value: "*", label: "All authorised domains" }]
                    : []),
                ]}
              />
            </Field>
          </div>
          {invalid ? (
            <Notice tone="danger">
              Enter just the name before @ or paste an address on an authorised
              domain.
            </Notice>
          ) : (
            local && (
              <small style={{ overflowWrap: "anywhere" }}>
                {(all ? data.domains : [target])
                  .map((d) => local + "@" + d)
                  .join(", ")}
              </small>
            )
          )}
          <Button
            disabled={!local || invalid || change.isPending}
            onClick={() =>
              change.mutate(
                all
                  ? {
                      action: "alias-add",
                      address: local,
                      allDomains: data.domains,
                    }
                  : { action: "alias-add", address: local + "@" + target },
              )
            }
          >
            {all ? "Add " + data.domains.length + " aliases" : "Add alias"}
          </Button>
        </>
      ) : (
        <Notice>No authorised domains are available for new aliases.</Notice>
      )}
      <strong>Forwarding</strong>
      {data.managed ? (
        <Notice>Forwarding is managed by your administrator.</Notice>
      ) : (
        <>
          <Field
            label="Deliver new mail to"
            description="Forwarded mail is delivered only to the chosen mailbox. Existing messages stay here."
          >
            <Select
              aria-label="Forwarding destination"
              value={selected || "off"}
              onValueChange={(v) => setChoice(v === "off" ? "" : (v ?? ""))}
              options={[
                { label: "This mailbox (forwarding off)", value: "off" },
                ...data.targets.map((value) => ({ value, label: value })),
                ...(data.forward && !data.targets.includes(data.forward)
                  ? [
                      {
                        label: data.forward + " (disabled)",
                        value: data.forward,
                        disabled: true,
                      },
                    ]
                  : []),
              ]}
            />
          </Field>
          <Button
            disabled={change.isPending || selected === (data.forward ?? "")}
            onClick={async () => {
              if (
                !selected ||
                (await confirm({
                  title: "Forward new mail to " + selected + "?",
                  description: "No copy will be kept in " + s.email + ".",
                  confirmLabel: "Forward mail",
                }))
              )
                change.mutate({ action: "forward", address: selected });
            }}
          >
            Save forwarding
          </Button>
        </>
      )}
    </div>
  );
}
