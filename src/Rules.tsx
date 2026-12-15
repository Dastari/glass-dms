import { ByteSizeInput, formatBytes } from "glass-ux/byte-size-field";
import { PercentInput } from "glass-ux/percent-field";
import { Menu } from "glass-ux/menu";
import {
  Fragment,
  useMemo,
  useId,
  useLayoutEffect,
  useState,
  useRef,
} from "react";
import { TopologyCanvas, type TopologyNode } from "glass-ux/topology";
import { Badge } from "glass-ux/badge";
import { useRuleFolders } from "./RuleFolders";
import { Button } from "glass-ux/button";
import { Checkbox } from "glass-ux/checkbox";
import { Dialog } from "glass-ux/dialog";
import { EmptyState } from "glass-ux/empty-state";
import { Field } from "glass-ux/field";
import {
  IconSparkle,
  IconInbox,
  IconFolder,
  IconCopy,
  IconArchive,
  IconFlag,
  IconMinus,
  IconMail,
  IconMailOpen,
  IconBan,
  IconArrowDown,
  IconArrowUp,
  IconEdit,
  IconGitBranch,
  IconPlus,
  IconTrash,
  IconClose,
} from "glass-ux/icons";
import { Input } from "glass-ux/input";
import { Notice } from "glass-ux/notice";
import { Select } from "glass-ux/select";
import { SettingRow } from "glass-ux/setting-row";
import { Switch } from "glass-ux/switch";
import { confirm } from "glass-ux/alert-dialog";
import type { Session } from "./api";
import "./rules.css";

const fields = {
  from: "From",
  to: "To",
  cc: "Cc",
  replyTo: "Reply-To",
  subject: "Subject",
  body: "Message body",
  attachment: "Attachment name",
  size: "Message size",
};
const text = {
  contains: "contains",
  notContains: "doesn’t contain",
  equals: "is",
  notEquals: "isn’t",
  starts: "starts with",
  ends: "ends with",
  ai: "GlassAI evaluation",
};
const size = {
  greater: "greater than",
  less: "less than",
  equals: "is",
  notEquals: "isn’t",
};
const actions = {
  move: "Move to folder",
  copy: "Copy to folder",
  flag: "Flag",
  unflag: "Unflag",
  read: "Mark as read",
  unread: "Mark as unread",
  archive: "Archive",
  junk: "Move to Junk",
  trash: "Move to Trash",
  delete: "Delete permanently",
  stop: "Stop processing rules",
};
type Condition = {
  field: keyof typeof fields;
  op: keyof typeof text | keyof typeof size;
  threshold?: number;
  value: string;
};
type Action = {
  kind: keyof typeof actions;
  folder: string;
  mailbox?: string;
  protocol?: string;
};
type Branch = { answer: string; threshold: number; actions: Action[] };
type Rule = {
  name: string;
  enabled: boolean;
  match: "any" | "all";
  conditions: Condition[];
  question: string;
  branches: Branch[];
};
export type RuleSet = { rules: Rule[]; revision: number };
type Props = RuleSet & {
  ruleFolders: string[];
  session: Session;
  pending: boolean;
  save: (next: RuleSet) => Promise<void>;
};

const terminal = (a: Action) =>
  ["move", "archive", "junk", "trash", "delete", "stop"].includes(a.kind);
const hasFolder = (a: Action) => a.kind === "move" || a.kind === "copy";
const newBranch = (answer = "", threshold = 0): Branch => ({
  answer,
  threshold,
  actions: [],
});
const blank = (): Rule => ({
  name: "",
  enabled: true,
  match: "all",
  conditions: [],
  question: "",
  branches: [newBranch()],
});
const replace = <T,>(list: T[], i: number, value: T) =>
  list.map((v, j) => (i === j ? value : v));
const without = <T,>(list: T[], i: number) => list.filter((_, j) => j !== i);

function Choice<T extends string>({
  label,
  options,
  value,
  change,
  compact,
}: {
  compact?: boolean;
  label: string;
  options: Record<string, string>;
  value: T;
  change: (value: T) => void;
}) {
  return (
    <Select
      size={compact ? "sm" : "md"}
      aria-label={label}
      options={Object.entries(options).map(([value, label]) => ({
        value,
        label,
      }))}
      value={value}
      onValueChange={(v) => v && change(v as T)}
    />
  );
}
function Remove({ label, onClick }: { label: string; onClick: () => void }) {
  return (
    <Button
      type="button"
      variant="ghost"
      size="sm"
      aria-label={label}
      title={label}
      icon={<IconClose />}
      onClick={onClick}
    />
  );
}
function Conditions({
  rule,
  set,
}: {
  rule: Rule;
  set: (patch: Partial<Rule>) => void;
}) {
  const list = rule.conditions;
  return (
    <section className="rule-group">
      <div className="rule-line">
        <strong>Conditions</strong>
        <Button
          type="button"
          variant="ghost"
          size="sm"
          icon={<IconPlus />}
          disabled={list.length >= 12}
          onClick={() =>
            set({
              conditions: [
                ...list,
                { field: "subject", op: "contains", value: "" },
              ],
            })
          }
        >
          Add condition
        </Button>
      </div>
      {!list.length && <small>All new Inbox messages</small>}
      {list.length > 1 && (
        <Choice
          label="Match conditions"
          options={{ all: "Match all conditions", any: "Match any condition" }}
          value={rule.match}
          change={(match) => set({ match })}
        />
      )}
      {list.map((c, i) => {
        const update = (patch: Partial<Condition>) =>
          set({ conditions: replace(list, i, { ...c, ...patch }) });
        const numeric = c.field === "size";
        return (
          <div key={i} className="rule-condition fa-control">
            <div className="rule-parts">
              <Choice
                compact
                label={`Field ${i + 1}`}
                options={fields}
                value={c.field}
                change={(field) =>
                  update({
                    field,
                    ...((field === "size") !== numeric
                      ? {
                          op: numeric ? "contains" : "greater",
                          value: "",
                          threshold: undefined,
                        }
                      : {}),
                  })
                }
              />
              <Choice
                compact
                label={`Comparison ${i + 1}`}
                options={numeric ? size : text}
                value={c.op}
                change={(op) =>
                  update({
                    op,
                    threshold: op === "ai" ? (c.threshold ?? 80) : undefined,
                  })
                }
              />
            </div>
            {c.op === "ai" ? (
              <div className="rule-ai-condition">
                <Field label="Question about this field">
                  <Input
                    required
                    maxLength={500}
                    value={c.value}
                    onChange={(e) => update({ value: e.target.value })}
                    placeholder="Ask a yes/no question…"
                    aria-label={`Value ${i + 1}`}
                  />
                </Field>
                <Field label="Yes above">
                  <PercentInput
                    required
                    min={50}
                    max={99}
                    step={1}
                    value={
                      Number.isNaN(c.threshold) ? null : (c.threshold ?? 80)
                    }
                    onValueChange={(v) => update({ threshold: v ?? NaN })}
                  />
                </Field>
              </div>
            ) : numeric ? (
              <ByteSizeInput
                size="sm"
                className="rule-value"
                placeholder="10 MB"
                defaultUnit="B"
                aria-label={`Value ${i + 1}`}
                required
                value={c.value ? Number(c.value) : null}
                onValueChange={(bytes) =>
                  update({ value: bytes === null ? "" : String(bytes) })
                }
              />
            ) : (
              <Input
                size="sm"
                className="rule-value"
                placeholder="Enter text"
                aria-label={`Value ${i + 1}`}
                required
                maxLength={500}
                value={c.value}
                onChange={(e) => update({ value: e.target.value })}
              />
            )}
            <Remove
              label={`Remove condition ${i + 1}`}
              onClick={() => set({ conditions: without(list, i) })}
            />
          </div>
        );
      })}
    </section>
  );
}
function mailboxLabel(email: string, protocol: string) {
  return email + " · " + (protocol === "pop" ? "POP3" : "IMAP");
}

function Destination({
  session,
  folders,
  action,
  index,
  edit,
}: {
  session: Session;
  folders: string[];
  action: Action;
  index: number;
  edit: (a: Action) => void;
}) {
  const boxes = session.mailboxes.filter(
    (m) =>
      !m.disabled &&
      (m.email !== session.email || m.protocol !== session.protocol),
  );
  const key = (email: string, protocol: string) =>
    JSON.stringify([email, protocol]);
  const selected = action.mailbox
    ? key(action.mailbox, action.protocol!)
    : "current";
  const options: Record<string, string> = { current: "This mailbox" };
  for (const m of boxes)
    options[key(m.email, m.protocol)] = mailboxLabel(m.email, m.protocol);
  if (!(selected in options))
    options[selected] = action.mailbox + " · Unavailable";
  const remote = session.remote && session.protocol === "imap";
  const linked = useRuleFolders(
    session,
    action.mailbox || (remote ? session.email : ""),
    action.protocol || (remote ? session.protocol : ""),
  );
  const names = action.mailbox
    ? Array.from(new Set(["INBOX", ...linked]))
    : (remote ? linked : folders).filter((n) => n.toLowerCase() !== "inbox");
  const list = useId();
  return (
    <div className="rule-destination">
      {(boxes.length > 0 || action.mailbox) && (
        <Choice
          compact
          label={`Destination mailbox ${index + 1}`}
          options={options}
          value={selected}
          change={(value) => {
            const box = boxes.find((m) => key(m.email, m.protocol) === value);
            if (value === "current") edit({ kind: action.kind, folder: "" });
            else if (box)
              edit({
                ...action,
                mailbox: box.email,
                protocol: box.protocol,
                folder: "INBOX",
              });
          }}
        />
      )}
      <Input
        size="sm"
        className="rule-value"
        aria-label={`Destination folder ${index + 1}`}
        list={list}
        placeholder="Existing folder name"
        maxLength={200}
        value={action.folder}
        onChange={(e) => edit({ ...action, folder: e.target.value })}
      />
      <datalist id={list}>
        {names.map((name) => (
          <option key={name} value={name} />
        ))}
      </datalist>
    </div>
  );
}

const actionIcon = {
  flag: IconFlag,
  unflag: IconFlag,
  read: IconMailOpen,
  unread: IconMail,
  move: IconFolder,
  copy: IconCopy,
  delete: IconTrash,
  trash: IconTrash,
  junk: IconBan,
  archive: IconArchive,
  stop: IconClose,
};
function actionName(a: Action) {
  if (!hasFolder(a)) return actions[a.kind];
  const box = a.mailbox ? mailboxLabel(a.mailbox, a.protocol!) + " / " : "";
  return (
    (a.kind === "move" ? "Move to " : "Copy to ") + box + (a.folder || "…")
  );
}
function phrase(c: Condition) {
  const field = {
    from: "sender",
    to: "To address",
    cc: "Cc address",
    replyTo: "Reply-To address",
    subject: "subject",
    body: "message body",
    attachment: "attachment name",
    size: "message size",
  }[c.field];
  if (c.op === "ai")
    return `GlassAI answers “Yes” to “${c.value || "…"}” about the ${field} with over ${Number.isInteger(c.threshold) ? c.threshold : "…"}% confidence`;
  const op = { ...text, greater: "is greater than", less: "is less than" }[
    c.op
  ];
  return (
    "the " +
    field +
    " " +
    op +
    " " +
    (c.field === "size"
      ? c.value && Number.isSafeInteger(Number(c.value))
        ? formatBytes(Number(c.value))
        : "…"
      : "“" + (c.value || "…") + "”")
  );
}
function RulePreview({
  rule,
  ai,
  step,
}: {
  rule: Rule;
  ai: boolean;
  step: string;
}) {
  const preview = useRef<HTMLElement>(null);
  const active = useRef<HTMLSpanElement>(null);
  useLayoutEffect(() => {
    const viewport = preview.current,
      line = active.current;
    if (!viewport) return;
    if (!line) {
      viewport.scrollTop = 0;
      return;
    }
    const outer = viewport.getBoundingClientRect(),
      contents = line.getBoundingClientRect();
    if (contents.bottom > outer.bottom)
      viewport.scrollTop += contents.bottom - outer.bottom;
    if (contents.top < outer.top)
      viewport.scrollTop += contents.top - outer.top;
  }, [step, rule]);
  return (
    <section
      ref={preview}
      className="rule-preview"
      aria-label="Rule preview"
      tabIndex={0}
    >
      <strong>Preview</strong>
      <div>
        <span>
          {rule.conditions.length
            ? "When " +
              rule.conditions
                .map(phrase)
                .join(rule.match === "all" ? " and " : " or ")
            : "When any message arrives"}
          {ai ? ", ask GlassAI “" + (rule.question || "…") + "”" : ","}{" "}
        </span>
        {rule.branches.map((branch, i) => (
          <span
            ref={step === String(i) ? active : null}
            aria-current={step === String(i) ? "step" : undefined}
            className={ai ? "rule-summary-answer" : undefined}
            key={i}
          >
            {ai && (
              <>
                If the answer is <b>{branch.answer || "…"}</b>
                {branch.threshold > 0
                  ? ` with confidence above ${branch.threshold}%`
                  : ""}
                ,{" "}
              </>
            )}
            {branch.actions.length
              ? branch.actions.map((a, j) => {
                  const Icon = actionIcon[a.kind];
                  return (
                    <Fragment key={j}>
                      {j > 0 ? " then " : ""}
                      <Badge
                        tone={a.kind === "delete" ? "danger" : "accent"}
                        icon={<Icon />}
                      >
                        {actionName(a)}
                      </Badge>
                    </Fragment>
                  );
                })
              : "do nothing."}
          </span>
        ))}
      </div>
    </section>
  );
}
type Step = TopologyNode<keyof typeof actionIcon | "arrival" | "ai" | "empty">;
function renderStep(node: Step) {
  const Icon =
    node.data === "arrival"
      ? IconInbox
      : node.data === "ai"
        ? IconSparkle
        : node.data === "empty"
          ? IconMinus
          : actionIcon[node.data];
  return (
    <span className="rule-step">
      <Icon size="lg" />
    </span>
  );
}
function steps(rule: Rule, ai: boolean) {
  const nodes: Step[] = [
    {
      id: "conditions",
      label: "Mail arrives",
      detail:
        rule.conditions.length === 0
          ? "All messages"
          : rule.conditions.length === 1
            ? phrase(rule.conditions[0])
            : `Match ${rule.match} · ${rule.conditions.length} conditions`,
      data: rule.conditions.some((c) => c.op === "ai") ? "ai" : "arrival",
      parentId: null,
    },
  ];
  if (ai)
    nodes.push({
      id: "question",
      label: "GlassAI",
      detail: rule.question || "Add question",
      data: "ai",
      parentId: "conditions",
      link: { kind: "wired" },
    });
  rule.branches.forEach((b, i) => {
    const a = b.actions[0];
    const detail = a
      ? (hasFolder(a)
          ? (a.kind === "move" ? "Move to " : "Copy to ") + (a.folder || "…")
          : actions[a.kind]) +
        (b.actions.length > 1 ? ` +${b.actions.length - 1}` : "")
      : "Do nothing";
    nodes.push({
      id: String(i),
      parentId: ai ? "question" : "conditions",
      link: { kind: "wired" },
      label: ai
        ? (b.answer || "Answer " + (i + 1)) +
          (b.threshold > 0 ? " > " + b.threshold + "%" : "")
        : "Actions",
      detail,
      data: a?.kind || "empty",
    });
  });
  return nodes;
}
function Outcome({
  ask,
  session,
  folders,
  branch,
  index,
  ai,
  update,
  remove,
}: {
  session: Session;
  folders: string[];
  ask?: (actions: Action[]) => void;
  branch: Branch;
  index: number;
  ai: boolean;
  update: (patch: Partial<Branch>) => void;
  remove?: () => void;
}) {
  const list = branch.actions;
  const number = index + 1;
  const last = list.at(-1);
  return (
    <section
      className="rule-group"
      aria-label={ai ? `Outcome ${number}` : "Actions"}
    >
      {ai ? (
        <div className="rule-answer">
          <Field label="If GlassAI answers">
            <Input
              required
              maxLength={100}
              value={branch.answer}
              onChange={(e) => update({ answer: e.target.value })}
            />
          </Field>
          <Field label="Confidence above">
            <PercentInput
              required
              min={0}
              max={99}
              step={1}
              value={Number.isNaN(branch.threshold) ? null : branch.threshold}
              onValueChange={(v) => update({ threshold: v ?? NaN })}
            />
          </Field>
          {remove && (
            <Remove label={`Remove answer ${number}`} onClick={remove} />
          )}
        </div>
      ) : (
        <strong>Then</strong>
      )}
      {list.map((a, i) => {
        const edit = (action: Action) =>
          update({ actions: replace(list, i, action) });
        const available = Object.fromEntries(
          Object.entries(actions).filter(
            ([kind]) =>
              i === list.length - 1 ||
              !terminal({ kind: kind as Action["kind"], folder: "" }),
          ),
        );
        return (
          <div className="rule-action fa-control" key={i}>
            <Choice<Action["kind"] | "ask">
              compact
              label={`Action ${i + 1}`}
              value={a.kind}
              options={ask ? { ask: "Ask GlassAI", ...available } : available}
              change={(kind) =>
                kind === "ask"
                  ? ask?.(without(list, i))
                  : edit(
                      kind === "move" || kind === "copy"
                        ? { ...a, kind }
                        : { kind, folder: "" },
                    )
              }
            />
            {hasFolder(a) && (
              <Destination
                session={session}
                folders={folders}
                action={a}
                index={i}
                edit={edit}
              />
            )}
            <Remove
              label={`Remove action ${i + 1}`}
              onClick={() => update({ actions: without(list, i) })}
            />
          </div>
        );
      })}
      <div className="rule-line">
        <small>
          {!last
            ? "Do nothing"
            : terminal(last)
              ? "Stops further rules"
              : "Continue to the next rule"}
        </small>
        {list.length < 12 && (
          <Menu.Root>
            <Menu.Trigger
              render={
                <Button
                  size="sm"
                  type="button"
                  variant="ghost"
                  icon={<IconPlus />}
                >
                  Add action
                </Button>
              }
            />
            <Menu.Popup align="end">
              {ask && (
                <Menu.Item icon={<IconSparkle />} onClick={() => ask(list)}>
                  Ask GlassAI
                </Menu.Item>
              )}
              {(Object.keys(actions) as Action["kind"][]).map((kind) => {
                const action = { kind, folder: "" };
                if (last && terminal(last) && terminal(action)) return null;
                const Icon = actionIcon[kind];
                return (
                  <Menu.Item
                    key={kind}
                    icon={<Icon />}
                    onClick={() => {
                      const next = list.slice();
                      next.splice(
                        last && terminal(last) ? list.length - 1 : list.length,
                        0,
                        action,
                      );
                      update({ actions: next });
                    }}
                  >
                    {actions[kind]}
                  </Menu.Item>
                );
              })}
            </Menu.Popup>
          </Menu.Root>
        )}
      </div>
    </section>
  );
}

function valid(rule: Rule, ai: boolean, session: Session) {
  if (!rule.name.trim()) return "Name this rule.";
  if (
    rule.conditions.some(
      (c) =>
        c.op === "ai" &&
        (!Number.isInteger(c.threshold) ||
          c.threshold! < 50 ||
          c.threshold! > 99),
    )
  )
    return "Choose a whole number from 50 to 99 for GlassAI confidence.";
  if (rule.conditions.some((c) => !c.value.trim()))
    return "Enter a value for each condition.";
  if (
    rule.conditions.some(
      (c) =>
        c.field === "size" &&
        (!Number.isSafeInteger(Number(c.value)) || Number(c.value) < 0),
    )
  )
    return "Enter a valid message size.";
  if (ai) {
    if (!rule.question.trim()) return "Enter a question for GlassAI.";
    const labels = rule.branches.map((b) => b.answer.trim().toLowerCase());
    if (labels.includes("") || new Set(labels).size !== labels.length)
      return "Give each answer a distinct name.";
  }
  if (!rule.branches.some((b) => b.actions.length))
    return "Add at least one action.";
  for (const branch of rule.branches) {
    if (
      !Number.isInteger(branch.threshold) ||
      branch.threshold < 0 ||
      branch.threshold > 99
    )
      return "Confidence must be a whole number from 0 to 99.";
    for (const a of branch.actions) {
      if (
        a.mailbox &&
        !session.mailboxes.some(
          (m) =>
            m.email === a.mailbox && m.protocol === a.protocol && !m.disabled,
        )
      )
        return "Choose an available destination mailbox.";
      if (
        hasFolder(a) &&
        (!a.folder.trim() ||
          (!a.mailbox && a.folder.trim().toLowerCase() === "inbox") ||
          new TextEncoder().encode(a.folder.trim()).length > 200)
      )
        return "Choose an existing folder up to 200 bytes. Inbox is available in other mailboxes.";
    }
  }
}
async function allowDelete(rule: Rule, session: Session) {
  if (
    !rule.enabled ||
    !rule.branches.some((b) => b.actions.some((a) => a.kind === "delete"))
  )
    return true;
  return confirm({
    title: "Allow permanent deletion?",
    description: `“${rule.name}” can permanently delete matching messages for ${session.email} without sending them to Trash. ${session.protocol === "pop" ? "This affects the local POP3 copy." : session.remote ? "This also deletes mail at the IMAP provider." : ""} This cannot be undone.`,
    tone: "danger",
    confirmLabel: "Allow permanent deletion",
  });
}

function RuleEditor({
  session,
  initial,
  create,
  pending,
  onClose,
  onSave,
  folders,
}: {
  session: Session;
  initial: Rule;
  create: boolean;
  pending: boolean;
  onClose: () => void;
  onSave: (rule: Rule) => Promise<void>;
  folders: string[];
}) {
  const [rule, update] = useState(initial);
  const [error, setError] = useState("");
  const issue = useRef<HTMLDivElement>(null);
  function showError(message: string) {
    setError(message);
    requestAnimationFrame(() => issue.current?.focus());
  }
  const [ai, setAI] = useState(!!initial.question);
  const [step, select] = useState("conditions");
  const inspector = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const panel = inspector.current;
    if (!panel) return;
    if (!ai && step === "0") panel.scrollTop = panel.scrollHeight;
    else panel.scrollTop = 0;
  }, [step, ai]);
  const nodes = useMemo(() => steps(rule, ai), [rule, ai]);
  const branch = rule.branches[Number(step)];
  function addAnswer() {
    patch({ branches: [...rule.branches, newBranch()] });
    select(String(rule.branches.length));
  }
  const patch = (changes: Partial<Rule>) => {
    setError("");
    update({ ...rule, ...changes });
  };
  async function close() {
    if (
      !pending &&
      (JSON.stringify(rule) === JSON.stringify(initial) ||
        (await confirm({
          title: "Discard rule changes?",
          description: "Your changes to this rule will be lost.",
          tone: "danger",
          confirmLabel: "Discard",
        })))
    )
      onClose();
  }
  async function submit() {
    if (pending) return;
    const message = valid(rule, ai, session);
    if (message) {
      showError(message);
      return;
    }
    const next = {
      ...rule,
      name: rule.name.trim(),
      question: rule.question.trim(),
      branches: rule.branches.map((b) => ({
        ...b,
        answer: b.answer.trim(),
        actions: b.actions.map((a) => ({ ...a, folder: a.folder.trim() })),
      })),
    };
    if (!(await allowDelete(next, session))) return;
    try {
      await onSave(next);
      onClose();
    } catch (e) {
      showError((e as Error).message);
    }
  }
  async function toggleAI(value: boolean, yes?: Action[]) {
    const first = rule.branches[0];
    if (
      !value &&
      (rule.question || rule.branches.slice(1).some((b) => b.actions.length)) &&
      !(await confirm({
        title: "Remove the GlassAI question?",
        description:
          "Only the first answer’s actions will remain. They will apply to every message matching the conditions.",
        tone: "danger",
        confirmLabel: "Remove question",
      }))
    )
      return;
    setAI(value);
    select(value ? "question" : "0");
    patch({
      question: "",
      branches: value
        ? [
            { ...newBranch("Yes", 80), actions: yes ?? first.actions },
            newBranch("No"),
          ]
        : [{ ...newBranch(), actions: first.actions }],
    });
  }
  return (
    <Dialog.Root
      open
      onOpenChange={(open) => {
        if (!open) void close();
      }}
    >
      <Dialog.Popup size="xl" className="rule-dialog">
        <Dialog.Header
          icon={<IconGitBranch />}
          title={create ? "New rule" : "Edit rule"}
          subtitle={session.email}
          close
        />
        <Dialog.Body flush className="rule-body">
          <form
            id="mail-rule"
            className="rule-editor"
            noValidate
            onSubmit={(e) => {
              e.preventDefault();
              void submit();
            }}
          >
            <div className="rule-heading">
              <Input
                aria-label="Rule name"
                placeholder="Rule name"
                required
                maxLength={100}
                value={rule.name}
                onChange={(e) => patch({ name: e.target.value })}
              />
              <Checkbox
                label="Enable rule"
                checked={rule.enabled}
                onCheckedChange={(enabled) => patch({ enabled })}
              />
            </div>
            <div className="rule-workspace">
              <div className="rule-map">
                <TopologyCanvas
                  nodes={nodes}
                  frameKey={nodes.length}
                  selectedId={step}
                  onSelectedIdChange={(id) => {
                    if (id) select(id);
                  }}
                  renderNode={renderStep}
                  label="Rule decision tree"
                  minimap={false}
                />
              </div>
              <div ref={inspector} className="rule-inspector">
                {ai && (
                  <Choice
                    label="Edit step"
                    options={Object.fromEntries(
                      nodes.map((n) => [
                        n.id === "conditions"
                          ? "conditions"
                          : n.id === "question"
                            ? "question"
                            : "branch" + n.id,
                        n.id === "conditions"
                          ? "When mail arrives"
                          : n.id === "question"
                            ? "GlassAI question"
                            : ai
                              ? "Answer " +
                                (Number(n.id) + 1) +
                                " · " +
                                (rule.branches[Number(n.id)].answer ||
                                  "Untitled")
                              : "Actions",
                      ]),
                    )}
                    value={branch ? "branch" + step : step}
                    change={(key) => select(key.replace(/^branch/, ""))}
                  />
                )}
                <div
                  key={ai ? step : "simple"}
                  className="rule-inspector-fields"
                >
                  {(!ai || step === "conditions") && (
                    <>
                      <Conditions rule={rule} set={patch} />
                      {rule.conditions.some((c) => c.op === "ai") &&
                        !session.providers.includes("Jev") && (
                          <Notice>
                            Ask an administrator to enable GlassAI before
                            activating this rule.
                          </Notice>
                        )}
                      {ai ? (
                        <Button
                          type="button"
                          variant="secondary"
                          onClick={() => select("question")}
                        >
                          Edit GlassAI question
                        </Button>
                      ) : (
                        <Outcome
                          session={session}
                          folders={folders}
                          ask={(list) => void toggleAI(true, list)}
                          ai={false}
                          branch={rule.branches[0]}
                          index={0}
                          update={(change) =>
                            patch({
                              branches: [{ ...rule.branches[0], ...change }],
                            })
                          }
                        />
                      )}
                    </>
                  )}
                  {step === "question" && (
                    <>
                      <div className="rule-line">
                        <strong>Then · Ask GlassAI</strong>
                        <Remove
                          label="Remove question"
                          onClick={() => void toggleAI(false)}
                        />
                      </div>
                      <Field label="Question">
                        <Input
                          required
                          value={rule.question}
                          maxLength={2000}
                          placeholder="Is this email about computer games?"
                          onChange={(e) => patch({ question: e.target.value })}
                        />
                      </Field>
                      {!session.providers.includes("Jev") && (
                        <Notice tone="warning">
                          GlassAI is unavailable. Ask an administrator to enable
                          it.
                        </Notice>
                      )}
                      <div className="rule-line">
                        <strong>Answers</strong>
                        {rule.branches.length < 12 && (
                          <Button
                            type="button"
                            variant="ghost"
                            size="sm"
                            icon={<IconPlus />}
                            onClick={addAnswer}
                          >
                            Add answer
                          </Button>
                        )}
                      </div>
                      {rule.branches.map((b, i) => (
                        <Button
                          key={i}
                          variant="secondary"
                          type="button"
                          icon={<IconEdit />}
                          onClick={() => select(String(i))}
                        >
                          {b.answer || "Answer " + (i + 1)}
                        </Button>
                      ))}
                    </>
                  )}
                  {ai && branch && (
                    <>
                      <Outcome
                        session={session}
                        folders={folders}
                        ai={ai}
                        branch={branch}
                        index={Number(step)}
                        update={(change) =>
                          patch({
                            branches: replace(rule.branches, Number(step), {
                              ...branch,
                              ...change,
                            }),
                          })
                        }
                        remove={
                          rule.branches.length > 2
                            ? () => {
                                patch({
                                  branches: without(
                                    rule.branches,
                                    Number(step),
                                  ),
                                });
                                select("question");
                              }
                            : undefined
                        }
                      />
                      {ai && rule.branches.length < 12 && (
                        <Button
                          type="button"
                          variant="secondary"
                          icon={<IconPlus />}
                          onClick={addAnswer}
                        >
                          Add answer
                        </Button>
                      )}
                    </>
                  )}
                </div>
              </div>
            </div>
          </form>
        </Dialog.Body>
        {error && (
          <div className="rule-error" tabIndex={-1} ref={issue}>
            <Notice tone="danger">{error}</Notice>
          </div>
        )}
        <RulePreview step={step} ai={ai} rule={rule} />
        <Dialog.Footer>
          <Button
            variant="ghost"
            disabled={pending}
            onClick={() => void close()}
          >
            Cancel
          </Button>
          <Button
            type="submit"
            variant="primary"
            form="mail-rule"
            disabled={pending}
          >
            Save rule
          </Button>
        </Dialog.Footer>
      </Dialog.Popup>
    </Dialog.Root>
  );
}

export function MailRules({
  session,
  rules = [],
  revision,
  ruleFolders = [],
  pending,
  save,
}: Props) {
  // Keep the version that the person opened, even across background refetches.
  const [edit, setEdit] = useState<
    RuleSet & { index: number; initial: Rule }
  >();
  const open = (index: number) =>
    setEdit({ index, revision, rules, initial: rules[index] ?? blank() });
  const commit = (next: Rule[]) =>
    save({ rules: next, revision }).catch(() => {
      /* useChange presents the server error */
    });
  const move = (i: number, direction: number) => {
    const next = rules.slice();
    next.splice(i + direction, 0, ...next.splice(i, 1));
    void commit(next);
  };
  async function toggle(i: number, enabled: boolean) {
    const changed = { ...rules[i], enabled };
    if (await allowDelete(changed, session))
      await commit(replace(rules, i, changed));
  }
  async function remove(i: number) {
    if (
      await confirm({
        title: "Delete rule?",
        description: `Remove “${rules[i].name}” from ${session.email}?`,
        tone: "danger",
        confirmLabel: "Delete rule",
      })
    )
      await commit(without(rules, i));
  }
  return (
    <div className="mail-rules">
      <div className="rule-line">
        <small>
          {rules.length === 50
            ? "50 rule limit reached"
            : "New mail follows these rules in order."}
        </small>
        <Button
          variant="primary"
          icon={<IconPlus />}
          disabled={pending || rules.length >= 50}
          onClick={() => open(rules.length)}
        >
          New rule
        </Button>
      </div>
      {!rules.length && (
        <div className="rule-empty">
          <EmptyState icon={<IconGitBranch />}>
            No incoming mail rules.
          </EmptyState>
        </div>
      )}
      {rules.map((r, i) => (
        <SettingRow
          key={i}
          label={r.name}
          description={
            r.question || r.branches[0].actions.map(actionName).join(", ")
          }
          control={
            <div className="rule-controls">
              <Button
                variant="ghost"
                size="sm"
                aria-label={"Move up " + r.name}
                title="Move up"
                disabled={pending || i === 0}
                icon={<IconArrowUp />}
                onClick={() => move(i, -1)}
              />
              <Button
                variant="ghost"
                size="sm"
                aria-label={"Move down " + r.name}
                title="Move down"
                disabled={pending || i === rules.length - 1}
                icon={<IconArrowDown />}
                onClick={() => move(i, 1)}
              />
              <Button
                variant="ghost"
                size="sm"
                aria-label={"Edit " + r.name}
                title="Edit"
                icon={<IconEdit />}
                disabled={pending}
                onClick={() => open(i)}
              />
              <Button
                variant="ghost"
                size="sm"
                aria-label={"Delete " + r.name}
                title="Delete rule"
                icon={<IconTrash />}
                disabled={pending}
                onClick={() => void remove(i)}
              />
              <Switch
                aria-label={"Enable " + r.name}
                checked={r.enabled}
                disabled={pending}
                onCheckedChange={(v) => void toggle(i, v)}
              />
            </div>
          }
        />
      ))}
      {edit && (
        <RuleEditor
          session={session}
          initial={edit.initial}
          create={edit.index === edit.rules.length}
          pending={pending}
          folders={ruleFolders}
          onClose={() => setEdit(undefined)}
          onSave={(rule) =>
            save({
              rules:
                edit.index === edit.rules.length
                  ? [...edit.rules, rule]
                  : replace(edit.rules, edit.index, rule),
              revision: edit.revision,
            })
          }
        />
      )}
    </div>
  );
}
