import { useState } from "react";
import { useQuery, useMutation } from "@tanstack/react-query";
import { Button } from "glass-ux/button";
import { confirm } from "glass-ux/alert-dialog";
import { EmailInput } from "glass-ux/email-field";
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
  const [alias, setAlias] = useState("");
  const [choice, setChoice] = useState<string>();
  const request = (action: string, address?: string) =>
    api<Routes>("mailbox-settings", {
      action,
      address,
      mailboxEmail: s.email,
      mailboxProtocol: s.protocol,
    });
  const query = useQuery({
    queryKey: ["routes", s.identity, s.email, s.protocol],
    queryFn: () => request("routing"),
    retry: false,
  });
  const change = useMutation({
    mutationFn: ({ action, address }: { action: string; address: string }) =>
      request(action, address),
    onSuccess: async (_, input) => {
      if (input.action === "alias-add") setAlias("");
      if (input.action === "forward") setChoice(undefined);
      await query.refetch();
      toast.success("Delivery settings updated");
    },
    onError: (e) => toast.danger(e.message),
  });
  if (query.error) return <Notice tone="danger">{query.error.message}</Notice>;
  const data = query.data;
  if (!data) return <p>Loading delivery settings…</p>;
  const selected = choice ?? data.forward ?? "";
  return (
    <div className="linked-mail">
      <strong>Aliases</strong>
      <p>
        Mail to these addresses is delivered to {s.email} and follows its
        forwarding settings.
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
      <Field
        label="New alias"
        description={"Authorised domains · " + data.domains.join(", ")}
      >
        <EmailInput
          value={alias}
          onValueChange={setAlias}
          placeholder={"name@" + data.domains[0]}
        />
      </Field>
      <Button
        disabled={!alias.trim() || change.isPending}
        onClick={() => change.mutate({ action: "alias-add", address: alias })}
      >
        Add alias
      </Button>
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
