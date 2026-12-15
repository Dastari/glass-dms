import { useState, useMemo, useRef } from "react";
import { TopologyCanvas, type TopologyNode } from "glass-ux/topology";
import { Button } from "glass-ux/button";
import { Dialog } from "glass-ux/dialog";
import { IconMail, IconInbox, IconGitBranch, IconCopy } from "glass-ux/icons";
import { toast } from "glass-ux/toast";
import "./mailFlow.css";

function readTime(value: string) {
  if (value.length > 512) return;
  const date = value.replace(/\s*\([^()]*\)\s*$/, "").trim();
  if (!/\d:\d\d.*(?:[+-]\d{4}|[A-Z]{1,5})$/i.test(date)) return;
  const ms = Date.parse(date);
  return Number.isFinite(ms) ? new Date(ms) : undefined;
}

function trace(raw: string) {
  const fields = raw
    .trimEnd()
    .split(/\r?\n(?![ \t])/)
    .map((line) => {
      const i = line.indexOf(":");
      return {
        line,
        name: line.slice(0, i).toLowerCase(),
        value: line
          .slice(i + 1)
          .replace(/\r?\n[ \t]+/g, " ")
          .trim(),
      };
    });
  const sent = fields.find((f) => f.name === "date")?.value ?? "";
  const steps = [
    {
      label: "Sent",
      detail: fields.find((f) => f.name === "from")?.value || "Unknown sender",
      time: readTime(sent),
      lines: [sent ? "Date: " + sent : "No Date header"],
    },
  ];
  const indexes = fields.flatMap((f, i) => (f.name === "received" ? [i] : []));
  // Bound the graph for malformed messages. Keep all fields available in All headers.
  const truncated = indexes.length > 100;
  if (truncated) indexes.length = 100;
  for (let j = indexes.length - 1; j >= 0; j--) {
    const index = indexes[j],
      value = fields[index].value;
    const sep = value.lastIndexOf(";");
    const path = (sep < 0 ? value : value.slice(0, sep)).replace(
      /\([^()]*\)/g,
      " ",
    );
    const from = path.match(/(?:^|\s)from\s+(\S+)/i)?.[1];
    const by = path.match(/(?:^|\s)by\s+(\S+)/i)?.[1];
    const via = path.match(/(?:^|\s)with\s+(\S+)/i)?.[1];
    const nearby = fields.slice(j ? indexes[j - 1] + 1 : 0, index);
    steps.push({
      label: by || "Unknown server",
      detail:
        [from && "From " + from, via].filter(Boolean).join(" · ") || "Received",
      time: sep < 0 ? undefined : readTime(value.slice(sep + 1)),
      lines: [fields[index].line, ...nearby.map((f) => f.line)],
    });
  }
  return { steps, truncated };
}

export function MailFlow({ raw, close }: { raw: string; close: () => void }) {
  const { steps, truncated } = useMemo(() => trace(raw), [raw]);
  const [selected, select] = useState(String(steps.length - 1));
  const list = useRef<HTMLOListElement>(null);
  const nodes: TopologyNode<number>[] = useMemo(
    () =>
      steps.map((step, i) => ({
        id: String(i),
        label: step.label.slice(0, 128),
        detail: step.time?.toLocaleTimeString() ?? "Time unknown",
        data: i,
        parentId: i ? String(i - 1) : null,
        ...(i ? { link: { kind: "wired" as const } } : {}),
      })),
    [steps],
  );
  async function copy() {
    try {
      await navigator.clipboard.writeText(raw);
      toast.success("Headers copied");
    } catch {
      toast.danger(
        "Clipboard unavailable. Select the headers below to copy them.",
      );
      if (all.current) {
        all.current.open = true;
        all.current.scrollIntoView();
      }
    }
  }
  const all = useRef<HTMLDetailsElement>(null);
  return (
    <Dialog.Root
      open
      onOpenChange={(open) => {
        if (!open) close();
      }}
    >
      <Dialog.Popup size="xl" className="mail-flow">
        <Dialog.Header
          title="Mail flow"
          icon={<IconGitBranch />}
          subtitle={
            steps.length === 1
              ? "No Received headers"
              : [
                  steps.length - 1,
                  steps.length === 2 ? "hop" : "hops",
                  "· Local time",
                ].join(" ")
          }
          close
        />
        <Dialog.Body flush className="mail-flow-body">
          <div className="flow-grid">
            <div className="flow-map">
              <TopologyCanvas
                label="Delivery route"
                nodes={nodes}
                selectedId={selected}
                onSelectedIdChange={(id) => {
                  if (id) {
                    select(id);
                    list.current?.children[Number(id)]?.scrollIntoView({
                      block: "nearest",
                    });
                  }
                }}
                minimap={false}
                renderNode={(node) => (
                  <span>
                    {node.data ? (
                      <IconInbox size="lg" />
                    ) : (
                      <IconMail size="lg" />
                    )}
                  </span>
                )}
              />
            </div>
            <section aria-label="Mail activity" className="flow-events">
              <h3>Activity</h3>
              <p>
                Times come from the message headers and can be inaccurate.
                Headers grouped with a hop appear immediately above its Received
                line. Their origin isn’t verified.
              </p>
              {truncated && (
                <p>
                  Only the latest 100 hops are shown. All headers are available
                  below.
                </p>
              )}
              <ol ref={list}>
                {steps.map((step, i) => {
                  const prev =
                    truncated && i === 1 ? undefined : steps[i - 1]?.time;
                  const delta =
                    prev && step.time
                      ? Math.round((+step.time - +prev) / 1000)
                      : undefined;
                  return (
                    <li
                      key={i}
                      aria-current={selected === String(i) ? "step" : undefined}
                    >
                      <Button variant="ghost" onClick={() => select(String(i))}>
                        {i === 0
                          ? "Sent"
                          : i === steps.length - 1
                            ? "Last recorded arrival"
                            : "Hop " + i}
                      </Button>
                      <strong>
                        <bdi>{step.label}</bdi>
                      </strong>
                      <bdi>{step.detail}</bdi>
                      <small>
                        {step.time?.toLocaleString() ?? "Time unknown"}
                        {delta !== undefined &&
                          (delta < 0
                            ? " · Clock mismatch"
                            : " · +" + delta.toLocaleString() + " s")}
                      </small>
                      <details>
                        <summary>
                          {i ? "Received and nearby headers" : "Date header"}
                        </summary>
                        <pre>{step.lines.join("\n")}</pre>
                      </details>
                    </li>
                  );
                })}
              </ol>
              <details ref={all}>
                <summary>All headers</summary>
                <pre>{raw}</pre>
              </details>
            </section>
          </div>
        </Dialog.Body>
        <Dialog.Footer>
          <Button icon={<IconCopy />} onClick={() => void copy()}>
            Copy headers
          </Button>
          <Button onClick={close}>Done</Button>
        </Dialog.Footer>
      </Dialog.Popup>
    </Dialog.Root>
  );
}
