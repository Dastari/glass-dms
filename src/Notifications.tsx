import { useEffect, useRef, useSyncExternalStore } from "react";
import { useQuery } from "@tanstack/react-query";
import { SettingRow } from "glass-ux/setting-row";
import { Switch } from "glass-ux/switch";
import { toast } from "glass-ux/toast";
import { getPage, type Session, type Summary } from "./api";

const changed = "glass-mail-notifications";
function subscribe(refresh: () => void) {
  window.addEventListener(changed, refresh);
  window.addEventListener("storage", refresh);
  window.addEventListener("focus", refresh);
  return () => {
    window.removeEventListener(changed, refresh);
    window.removeEventListener("storage", refresh);
    window.removeEventListener("focus", refresh);
  };
}
function key(session: Session) {
  return "glass-mail.notify." + session.primaryEmail;
}
function permission() {
  return window.isSecureContext && "Notification" in window
    ? Notification.permission
    : "unsupported";
}
function enabled(s: Session) {
  try {
    return permission() === "granted" && localStorage.getItem(key(s)) === "on";
  } catch {
    return false;
  }
}
function useEnabled(s: Session) {
  return useSyncExternalStore(subscribe, () => enabled(s));
}
export function NotificationSetting({ session }: { session: Session }) {
  const on = useEnabled(session);
  const access = useSyncExternalStore(subscribe, permission);
  async function toggle(next: boolean) {
    try {
      if (next && (await Notification.requestPermission()) !== "granted") {
        toast.info(
          "Allow notifications in your browser’s site settings to receive mail alerts.",
        );
        return;
      }
      localStorage.setItem(key(session), next ? "on" : "off");
    } catch {
      toast.danger("Could not update browser notifications.");
    } finally {
      window.dispatchEvent(new Event(changed));
    }
  }
  return (
    <SettingRow
      label="Browser notifications"
      description={
        access === "unsupported"
          ? "Notifications require a supported browser and a secure connection."
          : access === "denied"
            ? "Notifications are blocked in your browser’s site settings."
            : "Show the sender and subject of new unread Inbox mail in the active mailbox while Glass Mail is open on this device. Skip Cleanup categories."
      }
      control={
        <Switch
          aria-label="Browser notifications"
          checked={on}
          disabled={access === "denied" || access === "unsupported"}
          onCheckedChange={(next) => void toggle(next)}
        />
      }
    />
  );
}

// Mirrors cleanup_matches in server/src/mail/folders.rs across all provider results.
function matchesCleanup(message: Summary, tags: string[]) {
  return message.decisions?.some(
    (d) =>
      tags.includes(d.category) ||
      (tags.includes("spam") && d.spam >= 0.7) ||
      (tags.includes("phishing") && d.phishing >= 0.7),
  );
}

async function show(session: Session, items: Summary[], generation: string) {
  const registration =
    "serviceWorker" in navigator
      ? await navigator.serviceWorker.getRegistration()
      : undefined;
  if (!enabled(session)) return;
  const title =
    items.length === 1
      ? items[0].sender || "New mail"
      : items.length + " new messages";
  const options = {
    icon: "/mail-192.png",
    body:
      items.length === 1 ? items[0].subject || "(No subject)" : session.email,
    tag: JSON.stringify([
      session.primaryEmail,
      session.email,
      session.protocol,
      generation,
      items[0].id,
    ]),
  };
  if (registration?.active) await registration.showNotification(title, options);
  else {
    const notice = new Notification(title, options);
    notice.onclick = () => {
      window.focus();
      notice.close();
    };
  }
}
export function useInboxNotifications(session: Session, tags: string[]) {
  const on = useEnabled(session) && session.protocol !== "account";
  const { data, isFetchedAfterMount } = useQuery({
    queryKey: ["messages", "INBOX", "", "all", 0, "newest"],
    queryFn: () => getPage("INBOX", "", "all", 0, "newest"),
    enabled: on,
    refetchOnMount: "always",
    refetchInterval: 30000,
    refetchIntervalInBackground: true,
    gcTime: 30000,
  });
  const state = useRef<{
    scope: string;
    high: number;
    ids: Set<string>;
  } | null>(null);
  useEffect(() => {
    if (!on) {
      state.current = null;
      return;
    }
    if (!data || data.cached || !isFetchedAfterMount) return;
    const scope = JSON.stringify([
      session.identity,
      session.email,
      session.protocol,
      data.generation,
    ]);
    const prev = state.current;
    const same = prev?.scope === scope;
    const high = Math.max(
      same ? prev.high : 0,
      ...data.items.map((i) => Number(i.id) || 0),
    );
    // An IMAP UID never decreases within UIDVALIDITY. POP UIDLs are opaque.
    const ids = new Set(same ? prev.ids : []);
    for (const item of data.items) ids.add(item.id);
    while (ids.size > 500) ids.delete(ids.values().next().value!);
    state.current = { scope, high, ids };
    if (!same) return;
    const fresh = data.items.filter(
      (item) =>
        !item.seen &&
        (session.protocol === "imap"
          ? Number(item.id) > prev.high
          : !prev.ids.has(item.id)) &&
        !matchesCleanup(item, tags),
    );
    if (fresh.length)
      void show(session, fresh, data.generation).catch(() =>
        toast.danger("Your browser could not display a mail notification."),
      );
  }, [data, isFetchedAfterMount, on, session, tags]);
}
