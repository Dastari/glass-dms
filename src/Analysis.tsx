import { useState, type ReactNode } from "react";
import { useQuery, useQueryClient, useMutation } from "@tanstack/react-query";
import { Badge } from "glass-ux/badge";
import { Button } from "glass-ux/button";
import { DataTable, createDataTableColumns } from "glass-ux/data-table";
import { Metric } from "glass-ux/metric";
import { NumberField } from "glass-ux/number-field";
import { Select } from "glass-ux/select";
import { Segmented } from "glass-ux/segmented";
import { SettingRow } from "glass-ux/setting-row";
import { Spinner } from "glass-ux/spinner";
import { Switch } from "glass-ux/switch";
import { Notice } from "glass-ux/notice";
import { toast } from "glass-ux/toast";
import { confirm } from "glass-ux/alert-dialog";
import { api } from "./api";

type Policy = {
  provider: string;
  usOnly: boolean;
  automatic: boolean;
  bulk: boolean;
  excludeSensitive: boolean;
  redactCodes: boolean;
  redactFinance: boolean;
  redactLinks: boolean;
  bodyLimit: number;
  monthlyLimit: number;
  jevRate: number;
  zdr: boolean;
};
type Entry = {
  day: string;
  provider: string;
  region: string;
  kind: string;
  requests: number;
  completed: number;
  failed: number;
  cached: number;
  limited: number;
  excluded: number;
  input: number;
  output: number;
  unknown: number;
  usd: number;
  failure: string | null;
  failedAt: number | null;
};
type Report = {
  today: string;
  ready: boolean;
  model: string;
  policy: Policy;
  localModel: string | null;
  consent: number;
  usage: Entry[];
};
type Tab = "usage" | "policy" | "keys";
const price = (n: number) =>
  n > 0 && n < 0.00000001
    ? "<$0.00000001"
    : n.toLocaleString("en-US", {
        style: "currency",
        currency: "USD",
        maximumFractionDigits: 8,
      });
const c = createDataTableColumns<Entry>();
const columns = c.columns([
  c.accessor("day", { header: "Date (UTC)", priority: 1, cardRole: "title" }),
  c.accessor("provider", {
    header: "Provider",
    cell: ({ row: { original: r } }) => r.provider + " · " + r.region,
    cardRole: "subtitle",
  }),
  c.accessor("kind", { header: "Source", priority: 1 }),
  c.accessor("requests", { header: "Requests", priority: 1 }),
  c.accessor("failed", { header: "Failed" }),
  c.accessor("input", {
    header: "Input tokens",
    cell: (ctx) => ctx.getValue().toLocaleString(),
  }),
  c.accessor("usd", {
    header: "Est. USD",
    priority: 1,
    cell: ({ row: { original: r } }) =>
      r.provider === "Jev"
        ? r.unknown === r.requests && r.requests > 0
          ? "—"
          : price(r.usd)
        : "—",
  }),
]);

function Usage({ report: r }: { report: Report }) {
  const current = r.today.slice(0, 7);
  const [filter, setFilter] = useState("");
  const month = filter || current;
  const rows = r.usage.filter((e) => e.day.startsWith(month));
  const months = Array.from(
    new Set([current, ...r.usage.map((e) => e.day.slice(0, 7))]),
  );
  const days = Array.from(
    {
      length:
        month === current
          ? Number(r.today.slice(-2))
          : new Date(
              Date.UTC(Number(month.slice(0, 4)), Number(month.slice(5)), 0),
            ).getUTCDate(),
    },
    (_, i) => month + "-" + String(i + 1).padStart(2, "0"),
  );
  const sum = (
    field:
      | "requests"
      | "input"
      | "output"
      | "usd"
      | "cached"
      | "failed"
      | "completed"
      | "limited"
      | "excluded"
      | "unknown",
    list = rows,
  ) => list.reduce((a, e) => a + e[field], 0);
  const requests = sum("requests");
  const failed = sum("failed");
  const pending = requests - sum("completed") - failed;
  const limit = r.policy.monthlyLimit;
  const last = rows
    .filter((row) => row.failedAt)
    .sort((a, b) => b.failedAt! - a.failedAt!)[0];
  const unpriced = rows
    .filter((e) => e.provider === "OpenAI Decisions")
    .reduce((a, e) => a + e.requests, 0);
  const jev = rows.filter((e) => e.provider === "Jev");
  const series = (field: "requests" | "input" | "usd") =>
    days.map((day) =>
      sum(
        field,
        rows.filter((e) => e.day === day),
      ),
    );
  return (
    <>
      <div className="admin-line">
        <Select
          aria-label="Usage month"
          value={month}
          options={months.map((value) => ({
            value,
            label: new Date(value + "-01").toLocaleDateString(undefined, {
              month: "long",
              year: "numeric",
              timeZone: "UTC",
            }),
          }))}
          onValueChange={(v) => setFilter(v || "")}
        />
        <small>UTC · Updated every 30 seconds</small>
      </div>
      <div className="ai-metrics">
        <Metric
          label="Requests"
          value={requests}
          times={days}
          data={series("requests")}
        />
        <Metric
          label="Input tokens"
          value={sum("input")}
          times={days}
          data={series("input")}
        />
        <Metric
          label="Estimated Jev cost · USD"
          value={
            sum("requests", jev) > 0 &&
            sum("requests", jev) === sum("unknown", jev)
              ? null
              : sum("usd")
          }
          format={price}
          times={days}
          data={series("usd")}
        />
      </div>
      {month === current && limit > 0 && (
        <div className="admin-line">
          <progress
            aria-label="Monthly requests used"
            max={limit}
            value={requests}
          />
          <span>
            {Math.max(0, limit - requests).toLocaleString()} of{" "}
            {limit.toLocaleString()} requests left
          </span>
        </div>
      )}
      <div className="admin-line">
        <span>
          {sum("completed")} completed · {failed} failed · {sum("cached")} cache
          hits · {sum("excluded")} sensitive skips · {sum("limited")} over limit
        </span>
        <span>{sum("output").toLocaleString()} output tokens</span>
      </div>
      {last && (
        <Notice tone="warning">
          Last failure · {last.provider} · {last.failure} ·{" "}
          {new Date(last.failedAt! * 1000).toLocaleString()}
        </Notice>
      )}
      {(pending > 0 || sum("unknown") > 0 || unpriced > 0) && (
        <Notice tone="warning">
          Totals may be incomplete. {pending} unfinished requests,{" "}
          {sum("unknown")} missing input counts and {unpriced} unpriced OpenAI
          requests.
        </Notice>
      )}
      <small>
        Estimates use reported input tokens and the Jev rate at request time.
        Local infrastructure and other providers are excluded.{" "}
        <a href="https://console.typesafe.ai" rel="noreferrer" target="_blank">
          Check balance and billing at TypeSafe
        </a>
      </small>
      <div className="ai-table">
        <DataTable
          key={month}
          id="ai-usage"
          label="Daily AI usage"
          rows={rows}
          columns={columns}
          selectable={false}
          getRowId={(e) => [e.day, e.kind, e.provider, e.region].join("/")}
          emptyMessage="No activity recorded for this month"
          renderRowDetail={(e) => (
            <div className="activity-detail">
              {e.completed} completed · {e.cached} cache hits · {e.excluded}{" "}
              sensitive skips · {e.limited} over limit · {e.output} output
              tokens · {e.unknown} missing input counts
              {e.failure && <div>Last failure · {e.failure}</div>}
            </div>
          )}
        />
      </div>
      <small>
        Recording starts with this update. Daily totals cover this server only
        and contain no message text, prompts or addresses.
      </small>
    </>
  );
}

export function Analysis({
  children,
  identity,
}: {
  children: ReactNode;
  identity: string;
}) {
  const client = useQueryClient();
  const [tab, setTab] = useState<Tab>("usage");
  const [draft, setDraft] = useState<Policy>();
  const query = useQuery({
    queryKey: ["ai-report", identity],
    queryFn: () => api<Report>("admin", { action: "ai-report" }),
    refetchInterval: 30000,
    retry: false,
  });
  const save = useMutation({
    mutationFn: (policy: Policy) => api("admin", { action: "ai-save", policy }),
    onSuccess: async () => {
      await Promise.all(
        ["session", "ai-mailbox", "ai-report", "admin"].map((k) =>
          client.invalidateQueries({ queryKey: [k] }),
        ),
      );
      setDraft(undefined);
      toast.success("AI settings saved");
    },
    onError: (e) => toast.danger(e.message),
  });
  const r = query.data;
  if (!r)
    return query.error ? (
      <Notice tone="danger">{query.error.message}</Notice>
    ) : (
      <Spinner label="Loading AI usage" />
    );
  const p = draft ?? r.policy;
  function update(patch: Partial<Policy>) {
    setDraft({ ...p, ...patch });
  }
  const toggle = (
    key:
      | "automatic"
      | "bulk"
      | "excludeSensitive"
      | "redactFinance"
      | "redactCodes"
      | "redactLinks"
      | "zdr",
    label: string,
    description: string,
  ) => (
    <SettingRow
      label={label}
      description={description}
      control={
        <Switch
          checked={p[key]}
          aria-label={label}
          onCheckedChange={(v) => update({ [key]: v })}
        />
      }
    />
  );
  const numeric = (
    key: "bodyLimit" | "monthlyLimit" | "jevRate",
    label: string,
    description: string,
    max: number,
  ) => (
    <SettingRow
      label={label}
      description={description}
      control={
        <NumberField
          aria-label={label}
          min={0}
          max={max}
          step={key === "jevRate" ? 0.001 : 1}
          format={{ maximumFractionDigits: key === "jevRate" ? 6 : 0 }}
          value={p[key]}
          onValueChange={(v) => update({ [key]: v ?? 0 })}
        />
      }
    />
  );
  const privacyChange = Object.keys(r.policy).some(
    (k) =>
      !["jevRate", "monthlyLimit", "zdr"].includes(k) &&
      p[k as keyof Policy] !== r.policy[k as keyof Policy],
  );
  return (
    <div className="admin-stack ai-console">
      <div className="admin-line">
        <div className="admin-actions">
          <Badge marker="dot" tone={r.ready ? "success" : "neutral"}>
            {r.policy.provider === "Off"
              ? "Off"
              : r.ready
                ? r.policy.provider
                : "Setup required"}
          </Badge>
          <span>
            {r.model} · {r.consent} opted-in{" "}
            {r.consent === 1 ? "mailbox" : "mailboxes"}
          </span>
        </div>
        <Button
          variant="ghost"
          disabled={query.isFetching}
          onClick={() => void query.refetch()}
        >
          Refresh
        </Button>
      </div>
      <Segmented<Tab>
        aria-label="Message analysis"
        value={tab}
        onValueChange={setTab}
        options={[
          { value: "usage", label: "Usage" },
          { value: "policy", label: "Processing" },
          { value: "keys", label: "API keys" },
        ]}
      />
      {query.error && (
        <Notice tone="warning">
          Couldn’t refresh usage. Showing the last successful report.
        </Notice>
      )}
      {tab === "usage" ? (
        <>
          {!r.ready && (
            <Notice tone="info">
              Choose a provider under Processing, then enable AI in the settings
              of each mailbox.
            </Notice>
          )}
          <Usage report={r} />
        </>
      ) : tab === "keys" ? (
        <>
          <Notice tone="info">
            Replacing or clearing a provider key resets its mailbox permissions.
            A Jev key change also clears the retention confirmation.
          </Notice>
          {children}
        </>
      ) : (
        <>
          <div>
            <SettingRow
              label="AI provider"
              description="Only the selected provider receives requests. Each mailbox must opt in."
              control={
                <Select
                  aria-label="AI provider"
                  value={p.provider}
                  options={["Off", "Jev", "Ollama", "OpenAI Decisions"].map(
                    (value) => ({
                      value,
                      label: value === "Ollama" ? "Ollama · Local" : value,
                    }),
                  )}
                  onValueChange={(v) => v && update({ provider: v })}
                />
              }
            />
            {p.provider === "Ollama" && (
              <Notice tone="info">
                {r.localModel
                  ? "Using " + r.localModel
                  : "Set GLASS_OLLAMA_MODEL to a locally installed model."}{" "}
                Use an isolated Ollama service named ollama on port 11434 with
                cloud features disabled.
              </Notice>
            )}
            {p.provider === "OpenAI Decisions" && (
              <Notice tone="info">
                Manual processing only. Jev region, pricing and retention
                settings do not apply.
              </Notice>
            )}
            {p.provider === "Jev" && (
              <>
                <SettingRow
                  label="Processing region"
                  description="Automatic routing may use the US, EU or Asia Pacific. US-only applies to API inputs and outputs and costs 10% more."
                  control={
                    <Select
                      aria-label="Processing region"
                      value={p.usOnly ? "us" : "auto"}
                      options={[
                        { value: "auto", label: "Automatic" },
                        { value: "us", label: "US only · +10%" },
                      ]}
                      onValueChange={(v) => update({ usOnly: v === "us" })}
                    />
                  }
                />
                {numeric(
                  "jevRate",
                  "Jev rate per million input tokens",
                  "Base rate in USD before regional pricing. Change this for contracted rates. Output tokens are free.",
                  1000,
                )}
                <SettingRow
                  label="Effective Jev rate"
                  description="Current estimate per million input tokens before any promotional discount."
                  control={
                    <strong>
                      {price(p.jevRate * (p.usOnly ? 1.1 : 1))} USD
                    </strong>
                  }
                />
                {toggle(
                  "zdr",
                  "Zero data retention confirmed",
                  "Record confirmation from TypeSafe for the current account. This does not change provider settings.",
                )}
                <div className="admin-line">
                  <Badge tone={p.zdr ? "success" : "warning"}>
                    {p.zdr ? "Administrator confirmed" : "Retention unverified"}
                  </Badge>
                  <a href="mailto:support@typesafe.ai?subject=Zero%20data%20retention%20request&body=Please%20confirm%20whether%20zero%20data%20retention%20is%20enabled%20for%20our%20API%20account%20and%20advise%20on%20eligibility%2C%20exceptions%20and%20any%20costs.">
                    Request confirmation from TypeSafe
                  </a>
                </div>
              </>
            )}
          </div>
          <div>
            <h3>Processing limits</h3>
            {numeric(
              "monthlyLimit",
              "Monthly request limit",
              "Across all mailboxes and providers. Zero means unlimited. Resets on the first day of each month (UTC).",
              100000000,
            )}
            {toggle(
              "bulk",
              "Bulk processing",
              "Allow confirmed selections, folder and mailbox runs.",
            )}
            {p.provider !== "OpenAI Decisions" &&
              toggle(
                "automatic",
                "Automatic AI rules",
                "Allow AI evaluations on arrival. Trusted senders and VIPs bypass AI rules.",
              )}
          </div>
          <div>
            <h3>Privacy</h3>
            {numeric(
              "bodyLimit",
              "Maximum body characters",
              "Zero omits body text. Headers and rule questions may still be sent.",
              12000,
            )}
            {toggle(
              "excludeSensitive",
              "Skip sensitive messages",
              "Skip likely sign-in, password reset, verification and confidential mail.",
            )}
            {toggle(
              "redactCodes",
              "Mask verification codes",
              "Remove likely one-time codes and PINs.",
            )}
            {toggle(
              "redactLinks",
              "Remove web links",
              "Mask web addresses, including password reset links.",
            )}
            {toggle(
              "redactFinance",
              "Mask financial identifiers",
              "Mask likely card, account and bank routing numbers.",
            )}
            <Notice tone="info">
              Filters can miss sensitive information. Avoid including personal
              information in rule questions or answer labels. Attachment
              contents are excluded.
            </Notice>
          </div>
          <div className="admin-actions">
            <span>
              {privacyChange && r.consent > 0
                ? "Mailboxes will need to opt in again."
                : ""}
            </span>
            <Button
              variant="ghost"
              disabled={!draft || save.isPending}
              onClick={() => setDraft(undefined)}
            >
              Cancel
            </Button>
            <Button
              variant="primary"
              disabled={!draft || save.isPending}
              onClick={async () => {
                if (
                  privacyChange &&
                  r.consent > 0 &&
                  !(await confirm({
                    title: "Reset mailbox consent?",
                    description:
                      "This change pauses AI processing until each mailbox opts in again.",
                    confirmLabel: "Save and reset",
                  }))
                )
                  return;
                save.mutate(p);
              }}
            >
              Save processing settings
            </Button>
          </div>
        </>
      )}
    </div>
  );
}
