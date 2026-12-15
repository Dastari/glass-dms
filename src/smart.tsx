import { Button } from "glass-ux/button";
import { useBehaviour, useChange } from "./Behaviour";
import { IconBan, IconUserCheck, IconCopy } from "glass-ux/icons";
import { ContextMenu } from "glass-ux/context-menu";
import { Menu } from "glass-ux/menu";
import type { Session } from "./api";
import { Star } from "lucide-react";
import { api, type getPage } from "./api";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { toast } from "glass-ux/toast";

export function smartPage(view: string, q: string, page: number, sort: string) {
  return api<Awaited<ReturnType<typeof getPage>>>(
    "smart?" +
      new URLSearchParams({
        view: view === "vip" ? "vip" : "flagged",
        q,
        page: String(page),
        sort,
      }),
  );
}
type Address = { folder: string; generation: string; id: string };
export function source(t: Address): Address {
  if (t.generation !== "smart" || !t.id) return t;
  const [folder, generation, id] = JSON.parse(t.id) as string[];
  return { folder, generation, id };
}
export function splitTarget(t: Address & { ids?: string[] }) {
  if (t.generation !== "smart") return [t];
  const groups = new Map<string, Address & { ids: string[] }>();
  for (const key of t.ids || [t.id]) {
    const target = source({ ...t, id: key });
    const prev = groups.get(target.folder);
    if (prev) prev.ids.push(target.id);
    else groups.set(target.folder, { ...target, ids: [target.id] });
  }
  return Array.from(groups.values());
}
const email = (s: string) =>
  (s.match(/<([^<>]+)>\s*$/)?.[1] || s).trim().toLowerCase();
const split = (text: string) => text.split(/,(?=(?:[^"]*"[^"]*")*[^"]*$)/);
export function useVIP(session: Session) {
  const rules = useBehaviour(session);
  const change = useChange(session);
  const blocked = new Set(rules.data?.blocked.map((b) => b.address));
  const blockedSender = (text: string) =>
    split(text).some((part) => blocked.has(email(part)));
  function blockActions(address: string, context: boolean) {
    if (!rules.data || !address.includes("@")) return null;
    const M = context ? ContextMenu : Menu;
    const addr = email(address);
    return [false, true].map((global) => {
      const exists = rules.data?.blocked.some(
        (b) => b.address === addr && b.global === global,
      );
      const label =
        (exists ? "Unblock" : "Block") +
        (global ? " across all my mailboxes" : " sender");
      return (
        <M.Item
          key={String(global)}
          disabled={change.isPending}
          icon={exists ? <IconUserCheck /> : <IconBan />}
          onClick={() =>
            change.mutate(
              { action: exists ? "unblock" : "block", address: addr, global },
              {
                onSuccess: () =>
                  toast.success(
                    (exists ? "Unblocked " : "Blocked ") +
                      addr +
                      (global
                        ? " across all my mailboxes"
                        : " in this mailbox"),
                  ),
              },
            )
          }
        >
          {label}
        </M.Item>
      );
    });
  }

  const qc = useQueryClient();
  const { data = [] } = useQuery({
    queryKey: ["vip"],
    queryFn: () => api<string[]>("vip"),
    staleTime: 30000,
  });
  const has = (s: string) => data.includes(email(s));
  async function toggle(raw: string) {
    const address = email(raw),
      enabled = !has(raw);
    try {
      qc.setQueryData(
        ["vip"],
        await api<string[]>("vip", { address, enabled }),
      );
      void qc.invalidateQueries({ queryKey: ["folders", "smart-counts"] });
      await qc.invalidateQueries({ queryKey: ["messages"] });
      toast.success(enabled ? "Added to VIP" : "Removed from VIP");
    } catch (e) {
      toast.danger((e as Error).message);
    }
  }
  function addresses(text: string, display?: string) {
    return split(text).map((s, i) => {
      const addr = email(s);
      if (!addr.includes("@")) return s;
      const vip = has(addr);
      const hint = (vip ? "Remove from VIP" : "Add to VIP") + " · " + addr;
      return (
        <ContextMenu.Root key={i}>
          <ContextMenu.Trigger render={<span />} className="vip-address">
            {blocked.has(addr) && (
              <IconBan className="blocked-icon" label="Blocked sender" />
            )}
            <span>
              {i ? ", " : ""}
              {display || s.trim()}
            </span>
            <Button
              className="vip-action"
              variant="ghost"
              size="sm"
              aria-label={hint}
              aria-pressed={vip}
              icon={<Star fill={vip ? "currentColor" : "none"} />}
              onClick={() => void toggle(addr)}
            />
          </ContextMenu.Trigger>
          <ContextMenu.Popup>
            <ContextMenu.Item
              icon={<IconCopy />}
              onClick={() =>
                void navigator.clipboard.writeText(addr).then(
                  () => toast.success("Address copied"),
                  () => toast.danger("Could not copy address"),
                )
              }
            >
              Copy email address
            </ContextMenu.Item>
            <ContextMenu.Item icon={<Star />} onClick={() => void toggle(addr)}>
              {vip ? "Remove from VIP" : "Add to VIP"}
            </ContextMenu.Item>
            {blockActions(addr, true)}
          </ContextMenu.Popup>
        </ContextMenu.Root>
      );
    });
  }
  return { addresses, has, toggle, blockedSender, blockActions };
}
