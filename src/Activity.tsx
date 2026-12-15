import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Badge } from "glass-ux/badge";
import { formatBytes } from "glass-ux/byte-size-field";
import {
  DataTable,
  createDataTableColumns,
  localPage,
} from "glass-ux/data-table";
import { IconActivity, IconHistory, IconDatabase } from "glass-ux/icons";
import { defineActions } from "glass-ux/actions";
import { IconCopy, IconSearch } from "glass-ux/icons";
import { Switch } from "glass-ux/switch";
import { Metric } from "glass-ux/metric";
import { Segmented } from "glass-ux/segmented";
import { Progress } from "glass-ux/progress";
import { api } from "./api";
import "./activity.css";

type Mailbox = {
  email: string;
  bytes: number;
  quota: number;
  messages: number;
  unread: number;
};
type EventRow = {
  id: number;
  at: number;
  repeats: number;
  firstAt: number;
  mailbox: string;
  event: string;
  detail: string;
  bytes: number;
};
type Count = { event: string; count: number; bytes: number };
type ActivityData = {
  mailboxes: Mailbox[];
  events: EventRow[];
  total: number;
  counts: Count[];
  queued: number;
};
type View = "events" | "daily" | "storage";

const events = createDataTableColumns<EventRow>();
const counts = createDataTableColumns<Count>();
const storage = createDataTableColumns<Mailbox>();
const eventColumns = events.columns([
  events.accessor("at", {
    header: "Time",
    width: 10,
    minWidth: 7,
    priority: 1,
    cardRole: "subtitle",
    cell: (c) => {
      const date = new Date(c.getValue() * 1000);
      return (
        <time dateTime={date.toISOString()} title={date.toLocaleString()}>
          {date.toLocaleString(undefined, {
            month: "short",
            day: "numeric",
            hour: "numeric",
            minute: "2-digit",
            second: "2-digit",
          })}
        </time>
      );
    },
  }),
  events.accessor("event", {
    header: "Event",
    cell: ({ row: { original: r } }) => (
      <>
        {r.event}{" "}
        {r.repeats > 1 && <Badge>×{r.repeats.toLocaleString()}</Badge>}
      </>
    ),
    priority: 1,
    cardRole: "title",
    width: 10,
    minWidth: 7,
  }),
  events.accessor("mailbox", {
    header: "Mailbox",
    priority: 1,
    width: 12,
    minWidth: 7,
    cell: (c) => c.getValue() || "Server",
  }),
  events.accessor("detail", {
    header: "Details",
    priority: 2,
    width: 12,
    minWidth: 6,
  }),
  events.accessor("bytes", {
    header: "Size",
    priority: 3,
    width: 6,
    minWidth: 4,
    cell: (c) => (c.getValue() ? formatBytes(c.getValue()) : "—"),
  }),
]);
const dailyColumns = counts.columns([
  counts.accessor("event", { header: "Event", priority: 1, cardRole: "title" }),
  counts.accessor("count", {
    header: "Last 24 hours",
    priority: 1,
    cell: (c) => c.getValue().toLocaleString(),
  }),
  counts.accessor("bytes", {
    header: "Recorded size",
    priority: 2,
    cell: (c) => (c.getValue() ? formatBytes(c.getValue()) : "—"),
  }),
]);
const storageColumns = storage.columns([
  storage.accessor("email", {
    header: "Hosted mailbox",
    width: 15,
    minWidth: 9,
    priority: 1,
    cardRole: "title",
    sortable: true,
  }),
  storage.accessor("bytes", {
    header: "Used",
    width: 6,
    minWidth: 4,
    priority: 1,
    sortable: true,
    cell: (c) => formatBytes(c.getValue()),
  }),
  storage.accessor("quota", {
    header: "Quota",
    priority: 1,
    width: 9,
    minWidth: 6,
    sortable: true,
    cell: ({ row: { original: m } }) =>
      m.quota > 0 ? (
        <div className="mail-quota">
          <Progress
            value={Math.min(m.bytes, m.quota)}
            max={m.quota}
            aria-label={"Storage used by " + m.email}
            showValue={false}
          />
          <span>{formatBytes(m.quota)}</span>
        </div>
      ) : (
        <Badge>Unlimited</Badge>
      ),
  }),
  storage.accessor("messages", {
    header: "Messages",
    width: 7,
    minWidth: 6,
    priority: 2,
    sortable: true,
    cell: (c) => c.getValue().toLocaleString(),
  }),
  storage.accessor("unread", {
    header: "Unread",
    width: 5,
    minWidth: 4,
    priority: 2,
    sortable: true,
    cell: (c) => c.getValue().toLocaleString(),
  }),
]);
const storageSearch = {
  fields: [{ field: "email", value: (row: Mailbox) => row.email }],
  placeholder: "Search hosted mailboxes",
};
const pageSize = 50;

export function Activity({ identity }: { identity: string }) {
  const [view, setView] = useState<View>("events");
  const [raw, setRaw] = useState(false);
  function search(value: string) {
    setQuery(value);
    setPage(0);
    setView("events");
  }
  const [q, setQuery] = useState("");
  const [page, setPage] = useState(0);
  const [usage, setUsage] = useState({
    search: "",
    pagination: { pageIndex: 0, pageSize },
    sorting: [{ id: "bytes", desc: true }],
  });
  const report = useQuery({
    queryKey: ["admin", "activity", identity, q, page, raw],
    queryFn: () =>
      api<ActivityData>("admin", {
        action: "activity",
        ...(raw ? { raw } : {}),
        q,
        offset: page * pageSize,
      }),
    refetchInterval: page === 0 ? 30000 : false,
    placeholderData: (old, previous) =>
      previous?.queryKey[2] === identity ? old : undefined,
  });
  const { data } = report;
  useEffect(() => {
    if (
      data &&
      !report.isPlaceholderData &&
      page > 0 &&
      page * pageSize >= data.total
    )
      setPage(Math.max(0, Math.ceil(data.total / pageSize) - 1));
  }, [data, page, report.isPlaceholderData]);
  const shared = {
    selectable: false,
    loading: report.isPending,
    error: report.error?.message,
    onRetry: () => void report.refetch(),
  };
  const boxes = localPage(
    data?.mailboxes ?? [],
    storageColumns,
    { ...usage, filters: [] },
    storageSearch,
  );
  return (
    <div className="mail-activity">
      <div className="activity-numbers">
        <Metric
          label="Events · 24h"
          value={data?.counts.reduce((sum, c) => sum + c.count, 0) ?? null}
        />
        <Metric label="Queued" value={data?.queued ?? null} />
        <Metric
          label="Storage"
          value={data?.mailboxes.reduce((sum, m) => sum + m.bytes, 0) ?? null}
          format={(v) => formatBytes(v)}
        />
      </div>
      <Segmented<View>
        aria-label="Activity view"
        value={view}
        onValueChange={setView}
        options={[
          { label: "Event log", value: "events", icon: <IconHistory /> },
          { label: "Last 24 hours", value: "daily", icon: <IconActivity /> },
          { label: "Storage", value: "storage", icon: <IconDatabase /> },
        ]}
      />
      <div className="activity-table">
        {view === "events" ? (
          <DataTable
            {...shared}
            id="server-events"
            toolbar={
              <label className="admin-actions">
                <Switch
                  aria-label="Show individual events"
                  checked={raw}
                  onCheckedChange={(v) => {
                    setRaw(v);
                    setPage(0);
                  }}
                />
                Show individual events
              </label>
            }
            actions={defineActions<EventRow>("event", [
              {
                group: "open",
                id: "mailbox",
                label: "Filter by mailbox",
                disabledReason: ([r]) =>
                  r.mailbox ? undefined : "Server event",
                icon: IconSearch,
                run: ([r]) => search(r.mailbox),
              },
              {
                group: "open",
                id: "event",
                label: "Filter by event",
                icon: IconSearch,
                run: ([r]) => search(r.event),
              },
              {
                group: "manage",
                id: "copy",
                label: "Copy event",
                icon: IconCopy,
                run: ([r]) => navigator.clipboard.writeText(JSON.stringify(r)),
              },
            ])}
            label="Server events"
            rows={data?.events ?? []}
            getRowId={(r) => String(r.id)}
            columns={eventColumns}
            rowCount={data?.total ?? 0}
            pageSizes={[pageSize]}
            state={{ search: q, pagination: { pageIndex: page, pageSize } }}
            onStateChange={(s, change) => {
              if (change === "search") {
                setQuery(s.search || "");
                setPage(0);
              } else if (change === "pagination")
                setPage(s.pagination.pageIndex);
            }}
            search={{
              fields: ["event", "detail", "mailbox"],
              placeholder: "Search events, mailboxes or details",
              toCondition: () => null,
            }}
            status={
              raw
                ? "Last 30 days"
                : "Last 30 days · Routine connections grouped every 5 minutes"
            }
            emptyMessage="No events in the last 30 days"
            renderRowDetail={(row) => (
              <div className="activity-detail">
                {row.repeats > 1 && (
                  <div>
                    {row.repeats} occurrences from{" "}
                    {new Date(row.firstAt * 1000).toLocaleString()} to{" "}
                    {new Date(row.at * 1000).toLocaleString()}
                  </div>
                )}
                {row.detail || row.event}
              </div>
            )}
          />
        ) : view === "daily" ? (
          <DataTable
            {...shared}
            id="daily-events"
            onRowOpen={(r) => search(r.event)}
            actions={defineActions<Count>("daily", [
              {
                id: "show",
                group: "open",
                label: "View matching events",
                icon: IconSearch,
                run: ([r]) => search(r.event),
              },
            ])}
            label="Events in the last 24 hours"
            rows={data?.counts ?? []}
            getRowId={(r) => r.event}
            columns={dailyColumns}
            emptyMessage="No events in the last 24 hours"
          />
        ) : (
          <DataTable
            {...shared}
            id="mailbox-usage"
            label="Hosted mailbox storage"
            rows={boxes.rows}
            rowCount={boxes.count}
            getRowId={(r) => r.email}
            actions={defineActions<Mailbox>("usage", [
              {
                id: "show",
                group: "open",
                label: "View mailbox events",
                icon: IconSearch,
                run: ([r]) => search(r.email),
              },
              {
                id: "copy",
                group: "manage",
                label: "Copy address",
                icon: IconCopy,
                run: ([r]) => navigator.clipboard.writeText(r.email),
              },
            ])}
            columns={storageColumns}
            search={storageSearch}
            state={usage}
            onStateChange={(s) =>
              setUsage({
                search: s.search ?? "",
                pagination: s.pagination,
                sorting: s.sorting,
              })
            }
            emptyMessage="No hosted mailboxes"
          />
        )}
      </div>
    </div>
  );
}
