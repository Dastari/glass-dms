import { useQuery } from "@tanstack/react-query";
import { Button } from "glass-ux/button";
import { EmptyState } from "glass-ux/empty-state";
import { ListRow } from "glass-ux/list-row";
import { Notice } from "glass-ux/notice";
import { Spinner } from "glass-ux/spinner";
import { Clock, CircleAlert, SendHorizontal } from "lucide-react";
import { HtmlMessage } from "./HtmlMessage";
import { api, type Message } from "./api";
import type { Entry, useUndoSend } from "./useUndoSend";

export const queueKey = (row: Entry) =>
  (row.state === "delivery" ? "delivery/" : "draft/") + row.id;

function when(seconds: number) {
  const date = new Date(seconds * 1000);
  return date.toLocaleString(undefined, {
    ...(date.toDateString() === new Date().toDateString()
      ? {}
      : { month: "short", day: "numeric" }),
    hour: "numeric",
    minute: "2-digit",
    second: "2-digit",
  });
}
function status(r: NonNullable<Entry["recipients"]>[number]) {
  switch (r.state) {
    case "delivering":
      return "Delivering…";
    case "held":
      return "Delivery failed · Held for review";
    case "paused":
      return "External delivery paused";
    case "deferred":
      return "Retry scheduled for " + when(r.retry);
    default:
      return "Queued for delivery";
  }
}
function summary(row: Entry) {
  if (row.state === "attention")
    return row.note || "Check Sent before retrying";
  if (row.state === "sending") return "Sending…";
  if (row.state === "waiting") return "Sending at " + when(row.due);
  const recipients = row.recipients!;
  const held = recipients.filter((r) => r.state === "held").length;
  if (held && recipients.length > 1)
    return held + " of " + recipients.length + " deliveries held";
  const states = new Set(recipients.map(status));
  return states.size === 1
    ? status(recipients[0])
    : recipients.length + " deliveries pending";
}
export function OutboxRows({
  queue,
  rows,
  selected,
  open,
}: {
  queue: ReturnType<typeof useUndoSend>;
  rows: Entry[];
  selected?: Entry;
  open: (row: Entry) => void;
}) {
  return (
    <>
      {queue.query.error && (
        <Notice tone="danger">{queue.query.error.message}</Notice>
      )}
      {queue.query.isPending ? (
        <Spinner label="Loading Outbox" />
      ) : (
        !queue.query.error &&
        !rows.length && (
          <EmptyState icon={<SendHorizontal />}>
            {queue.rows.length
              ? "No matching messages"
              : "No messages waiting to send."}
          </EmptyState>
        )
      )}
      {rows.map((row) => {
        const alert =
          row.state === "attention" ||
          row.recipients?.some((r) => r.state === "held");
        return (
          <div className="mail-list-entry" key={queueKey(row)}>
            <ListRow
              className="mail-row"
              selected={row === selected}
              onClick={() => open(row)}
              icon={
                alert ? (
                  <CircleAlert />
                ) : row.state === "waiting" ? (
                  <Clock />
                ) : (
                  <SendHorizontal />
                )
              }
              title={
                <span className="row-head">
                  <strong>
                    To {row.to || "Undisclosed recipients"}
                    {(row.recipients?.length ?? 0) > 1
                      ? " +" + (row.recipients!.length - 1)
                      : ""}
                  </strong>
                </span>
              }
              meta={
                <>
                  <span className="subject">
                    {row.subject || "(No subject)"}
                  </span>
                  <span className="preview">{summary(row)}</span>
                </>
              }
            />
          </div>
        );
      })}
    </>
  );
}

export function OutboxMessage({
  row,
  identity,
  dark,
  remove,
}: {
  row: Entry;
  identity: string;
  dark: boolean;
  remove: ReturnType<typeof useUndoSend>["remove"];
}) {
  const detail = useQuery({
    queryKey: ["outbox-detail", identity, queueKey(row)],
    queryFn: () =>
      api<
        Pick<
          Message,
          "sender" | "to" | "cc" | "bcc" | "body" | "html" | "attachments"
        >
      >("outbox", {
        action: "detail",
        kind: row.state === "delivery" ? "delivery" : "draft",
        id: row.id,
      }),
    enabled: row.state !== "attention",
    retry: false,
    gcTime: 0,
  });
  const message = detail.data;
  return (
    <article className="outbox-message">
      <div className="outbox-meta">
        {row.state === "waiting" && (
          <div className="outbox-controls">
            <Button
              variant="primary"
              onClick={() => void remove(row.id, "cancel")}
            >
              Unsend
            </Button>
            <Button onClick={() => void remove(row.id, "now")}>Send now</Button>
          </div>
        )}
        {row.state === "attention" && (
          <Button onClick={() => void remove(row.id, "dismiss")}>
            Dismiss
          </Button>
        )}
        <strong>{summary(row)}</strong>
        {row.recipients?.map((r, i) => (
          <div key={i}>
            {r.address} · {status(r)}
          </div>
        ))}
        {message && <div>From {message.sender}</div>}
        <div>To {message?.to || row.to || "Undisclosed recipients"}</div>
        {message?.cc && <div>Cc {message.cc}</div>}
        {message?.bcc && <div>Bcc {message.bcc}</div>}
        {!!message?.attachments.length && (
          <div>
            Attachments · {message.attachments.map((a) => a.name).join(", ")}
          </div>
        )}
      </div>
      <h1>{row.subject || "(No subject)"}</h1>
      {detail.error ? (
        <Notice tone="danger">{detail.error.message}</Notice>
      ) : message ? (
        message.html ? (
          <HtmlMessage body={message.body} dark={dark} />
        ) : (
          <div className="body-text">{message.body}</div>
        )
      ) : (
        row.state !== "attention" && <Spinner label="Opening message" />
      )}
    </article>
  );
}
