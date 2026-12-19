import { useQuery, useMutation, useQueryClient } from "@tanstack/react-query";
import { SettingRow, SettingRowSkeleton } from "glass-ux/setting-row";
import { Switch } from "glass-ux/switch";
import { Notice } from "glass-ux/notice";
import { confirm } from "glass-ux/alert-dialog";
import { toast } from "glass-ux/toast";
import { api, type Session } from "./api";

type Consent = {
  enabled: boolean;
  provider: string;
  model: string;
  ready: boolean;
  region: string;
  bulk: boolean;
  automatic: boolean;
  scope: string;
  bodyLimit: number;
  excludeSensitive: boolean;
  redactCodes: boolean;
  redactFinance: boolean;
  redactLinks: boolean;
};

export function AIMailbox({ session: s }: { session: Session }) {
  const client = useQueryClient();
  const key = ["ai-mailbox", s.identity, s.email, s.protocol];
  const target = { mailboxEmail: s.email, mailboxProtocol: s.protocol };
  const { data, error } = useQuery({
    queryKey: key,
    queryFn: () => api<Consent>("ai-mailbox", target),
    retry: false,
  });
  const change = useMutation({
    mutationFn: (enabled: boolean) =>
      api<Consent>("ai-mailbox", { ...target, scope: data?.scope, enabled }),
    onSuccess: (result) => {
      client.setQueryData(key, result);
      toast.success(
        result.enabled ? "AI processing enabled" : "AI processing disabled",
      );
    },
    onError: (e) => {
      toast.danger(e.message);
      void client.invalidateQueries({ queryKey: key });
    },
  });
  if (error) return <Notice tone="danger">{error.message}</Notice>;
  if (!data) return <SettingRowSkeleton />;
  if (data.provider === "Off")
    return (
      <Notice tone="info">
        The administrator has turned off AI processing.
      </Notice>
    );
  const filters = [
    data.excludeSensitive && "sensitive messages skipped",
    data.redactCodes && "codes masked",
    data.redactLinks && "links masked",
    data.redactFinance && "financial identifiers masked",
  ]
    .filter(Boolean)
    .join(", ");
  const description =
    "For " +
    s.email +
    ", " +
    data.provider +
    " (" +
    data.region +
    ") may receive sender and reply addresses, the subject" +
    (data.bodyLimit
      ? " and up to " +
        data.bodyLimit.toLocaleString() +
        " characters of body text"
      : "") +
    ". AI rules may also send recipient addresses, filenames, questions and answer labels. Attachment contents are excluded.";
  return (
    <>
      <SettingRow
        label="Allow AI processing"
        description={description}
        control={
          <Switch
            aria-label="Allow AI processing"
            disabled={change.isPending || (!data.ready && !data.enabled)}
            checked={data.enabled}
            onCheckedChange={async (enabled) => {
              if (
                enabled &&
                !(await confirm({
                  title: "Allow " + data.provider + " to analyse this mailbox?",
                  description:
                    description +
                    (data.automatic
                      ? " Enabled AI rules can run automatically when mail arrives."
                      : ""),
                  confirmLabel: "Allow processing",
                }))
              )
                return;
              change.mutate(enabled);
            }}
          />
        }
      />
      {!data.ready && (
        <Notice tone="warning">
          The provider needs configuration in Message analysis.
        </Notice>
      )}
      <SettingRow
        label="Provider"
        description={data.model}
        control={
          <span>
            {data.provider} · {data.region}
          </span>
        }
      />
      <SettingRow
        label="Automatic rules"
        description="When permitted, enabled AI rules can run as mail arrives."
        control={<span>{data.automatic ? "Permitted" : "Off"}</span>}
      />
      <SettingRow
        label="Bulk processing"
        control={<span>{data.bulk ? "Requires confirmation" : "Off"}</span>}
      />
      <Notice tone="info">
        {filters
          ? "Privacy filters · " + filters + "."
          : "No privacy filters enabled."}{" "}
        Filters can miss sensitive information. Turning off access stops future
        requests. It does not remove previous results.
      </Notice>
    </>
  );
}
