import { confirm } from "glass-ux/alert-dialog";
import { IconGitBranch } from "glass-ux/icons";
import type { Receipt } from "./useMailHistory";
import { splitTarget } from "./smart";
import { useRef, useEffect, type ReactNode } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { Badge } from "glass-ux/badge";
import { toast } from "glass-ux/toast";
import { ContextMenu } from "glass-ux/context-menu";
import { Sparkles } from "lucide-react";
import { api, type Session, type Decision, type Message } from "./api";

export type Scope = {
  rules?: boolean;
  folder?: string;
  generation?: string;
  ids?: string[];
  box?: Session["mailboxes"][number];
};
type Group = { folder: string; generation: string; ids: string[] };
const signals = ["phishing", "spam", "urgent"] as const;
export function urgent(ds?: readonly Decision[]) {
  return ds?.some((d) => d.urgent >= 0.7);
}
export function Tags({
  decisions,
  compact = false,
}: {
  decisions?: readonly Decision[];
  compact?: boolean;
}) {
  if (!decisions?.length) return null;
  const tags = [
    ...new Set([
      ...signals.filter((k) => decisions.some((d) => d[k] >= 0.7)),
      ...decisions.map((d) => d.category),
    ]),
  ];
  const names = tags.map((t) => t[0].toUpperCase() + t.slice(1));
  return (
    <span className="decision-tags" title={names.join(", ")}>
      {tags.slice(0, compact ? 1 : tags.length).map((tag, i) => (
        <Badge
          key={tag}
          size="sm"
          tone={
            tag === "phishing" || tag === "spam"
              ? "danger"
              : tag === "urgent"
                ? "accent"
                : "neutral"
          }
        >
          {names[i]}
        </Badge>
      ))}
      {compact && tags.length > 1 && <small>+{tags.length - 1}</small>}
    </span>
  );
}
export function MailboxMenu({
  children,
  onProcess,
  onRules,
}: {
  children: ReactNode;
  onProcess: () => void;
  onRules?: () => void;
}) {
  return (
    <ContextMenu.Root>
      <ContextMenu.Trigger className="process-trigger">
        {children}
      </ContextMenu.Trigger>
      <ContextMenu.Popup>
        <ContextMenu.Item icon={<Sparkles />} onClick={onProcess}>
          Process
        </ContextMenu.Item>
        {onRules && (
          <ContextMenu.Item icon={<IconGitBranch />} onClick={onRules}>
            Run rules
          </ContextMenu.Item>
        )}
      </ContextMenu.Popup>
    </ContextMenu.Root>
  );
}
type Job = { stopped: boolean; toastId?: string };
export function useProcess(
  session: Session,
  onRules: (group: Group) => void,
  onMoved: (
    target: { folder: string; generation: string; id: string },
    dest: string,
    receipt: Receipt,
  ) => void,
) {
  const rulesHandler = useRef(onRules);
  useEffect(() => {
    rulesHandler.current = onRules;
  }, [onRules]);
  const movedHandler = useRef(onMoved);
  useEffect(() => {
    movedHandler.current = onMoved;
  }, [onMoved]);
  const qc = useQueryClient();
  const active = useRef<Job | null>(null);
  useEffect(
    () => () => {
      if (active.current?.toastId) toast.dismiss(active.current.toastId);
      active.current = null;
    },
    [],
  );
  return async function processMail(scope: Scope) {
    if (active.current) {
      toast.info("Another message job is running");
      return;
    }
    if (!scope.rules && !session.providers.length) {
      toast.info("AI processing is off or the provider needs configuration.");
      return;
    }
    const job: Job = { stopped: false };
    active.current = job;
    const provider = session.providers.includes("Jev")
      ? "Jev"
      : session.providers[0];
    const bulk = !scope.ids || scope.ids.length > 1;
    const From = scope.box?.email ?? session.email;
    const fromProtocol = scope.box?.protocol ?? session.protocol;
    const progress = (title: string) => {
      job.toastId = toast.info(title, {
        id: job.toastId,
        timeout: 0,
        action: {
          label: "Stop",
          onClick: () => {
            job.stopped = true;
          },
        },
      });
    };
    let skipped = 0;
    let done = 0,
      moved = 0,
      failedMoves = 0;
    try {
      let groups: Group[];
      const plan = scope.rules
        ? await api<{
            groups?: Group[];
            revision: string;
            count: number;
            ai: boolean;
          }>("process-plan", {
            mode: "rules",
            bulk,
            From,
            fromProtocol,
            folder: scope.folder,
            selection: !!scope.ids,
          })
        : undefined;
      if (active.current !== job || job.stopped) return;
      if (scope.ids && scope.folder && scope.generation) {
        groups = splitTarget({
          folder: scope.folder,
          generation: scope.generation,
          id: scope.ids[0],
          ids: scope.ids,
        }).map((t) => ({ ...t, ids: t.ids || [t.id] }));
      } else if (plan) groups = plan.groups ?? [];
      else {
        progress("Finding messages for GlassAI");
        groups = (
          await api<{ groups: Group[] }>("process-plan", {
            From,
            fromProtocol,
            provider,
            folder: scope.folder,
          })
        ).groups;
      }
      const total = groups.reduce((sum, group) => sum + group.ids.length, 0);
      if (!plan && bulk && total) {
        if (job.toastId) {
          toast.dismiss(job.toastId);
          job.toastId = undefined;
        }
        if (
          job.stopped ||
          !(await confirm({
            title:
              "Process " +
              total.toLocaleString() +
              (total === 1 ? " message?" : " messages?"),
            description:
              From +
              " · " +
              (scope.ids ? "Selection" : scope.folder || "Entire mailbox") +
              ". " +
              provider +
              " may receive sender details, subjects and permitted body text. Processing may incur charges. Messages marked as spam may move to Junk.",
            confirmLabel: "Process messages",
          }))
        )
          return;
      }
      if (plan) {
        if (!total) {
          toast.info("This folder is empty");
          return;
        }
        const label =
          total === 1 ? "1 message" : total.toLocaleString() + " messages";
        if (
          !(await confirm({
            title: "Run rules on " + label + "?",
            description:
              From +
              " · " +
              (scope.ids ? "Selection" : scope.folder) +
              ". Apply " +
              plan.count +
              " enabled " +
              (plan.count === 1 ? "rule" : "rules") +
              " in order. Actions may copy, move or permanently delete messages. Repeating a run can create duplicate copies." +
              (plan.ai ? " Matching messages may be sent to GlassAI." : ""),
            confirmLabel: "Run rules",
          }))
        )
          return;
        let matched = 0;
        outer: for (const { folder, generation, ids } of groups) {
          for (const id of ids) {
            if (active.current !== job || job.stopped) break outer;
            progress(
              "Running rules · " +
                (done + 1).toLocaleString() +
                " of " +
                total.toLocaleString(),
            );
            const result = await api<{ matched: boolean; skipped?: boolean }>(
              "process",
              {
                mode: "rules",
                bulk,
                From,
                fromProtocol,
                folder,
                generation,
                id,
                revision: plan.revision,
              },
            );
            if (active.current !== job) return;
            done++;
            if (result.skipped) skipped++;
            if (result.matched) {
              matched++;
              if (From === session.email && fromProtocol === session.protocol)
                rulesHandler.current({ folder, generation, ids: [id] });
            }
          }
        }
        if (active.current === job)
          toast.info(
            (done < total ? "Stopped · " : "Rules complete · ") +
              done +
              " checked, " +
              matched +
              " matched" +
              (skipped ? " · " + skipped + " skipped for privacy" : ""),
          );
        return;
      }
      batch: for (const { folder, generation, ids } of groups) {
        for (const id of ids) {
          if (active.current !== job || job.stopped) break batch;
          if (total > 1)
            progress(`GlassAI is processing message ${done + 1} of ${total}`);
          const {
            skipped: excluded,
            moved: transfer,
            moveFailed,
            ...decision
          } = await api<
            Decision & {
              skipped?: boolean;
              moved?: { dest: string; receipt: Receipt };
              moveFailed?: boolean;
            }
          >("process", {
            From,
            fromProtocol,
            provider,
            bulk,
            folder,
            generation,
            id,
          });
          if (active.current !== job) return;
          done++;
          if (excluded) {
            skipped++;
            continue;
          }
          if (moveFailed) failedMoves++;
          if (transfer) moved++;
          if (From === session.email && fromProtocol === session.protocol) {
            if (transfer) {
              movedHandler.current(
                { folder, generation, id },
                transfer.dest,
                transfer.receipt,
              );
              continue;
            }
            qc.setQueryData<Message>(
              ["message", { folder, generation, id }],
              (old) =>
                old
                  ? {
                      ...old,
                      decisions: [
                        ...old.decisions.filter(
                          (d) => d.provider !== decision.provider,
                        ),
                        decision,
                      ],
                    }
                  : old,
            );
          }
        }
      }
      if (active.current !== job) return;
      if (job.stopped && done < total)
        toast.info(`Stopped after ${done} of ${total} messages`);
      else if (skipped)
        toast.info(
          done - skipped + " processed · " + skipped + " skipped for privacy",
        );
      else if (!total) toast.info("No new messages to process");
      else
        toast.success(
          `GlassAI processed ${done} ${done === 1 ? "message" : "messages"}`,
        );
    } catch (e) {
      if (active.current === job)
        toast.danger((e as Error).message.replace(/\bJev\b/gi, "GlassAI"));
    } finally {
      if (active.current === job) {
        if (job.toastId) toast.dismiss(job.toastId);
        active.current = null;
        if (scope.rules) {
          for (const key of ["messages", "folders", "linked-folders", "drafts"])
            void qc.invalidateQueries({ queryKey: [key] });
        }
        if (moved) {
          toast.info(`Moved ${moved} to Junk`);
          void qc.invalidateQueries({ queryKey: ["folders"] });
          void qc.invalidateQueries({ queryKey: ["linked-folders"] });
        }
        if (failedMoves)
          toast.danger(
            "Some messages could not be moved. Check Junk before retrying.",
          );
        if (done && !scope.rules)
          void qc.invalidateQueries({ queryKey: ["messages"] });
      }
    }
  };
}
