import {
  useEffectEvent,
  useEffect,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { useQuery } from "@tanstack/react-query";
import { Button } from "glass-ux/button";
import { Notice } from "glass-ux/notice";
import { SettingRow } from "glass-ux/setting-row";
import { Switch } from "glass-ux/switch";
import { toast } from "glass-ux/toast";
import { api, getPage, type Session, type Summary } from "./api";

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
const supportsPush = () =>
  window.isSecureContext &&
  "serviceWorker" in navigator &&
  "PushManager" in window;
function useBackground(session: Session) {
  return useSyncExternalStore(subscribe, () => {
    try {
      return (
        supportsPush() &&
        enabled(session) &&
        localStorage.getItem(key(session) + ".background") === "on"
      );
    } catch {
      return false;
    }
  });
}
function filters(session: Session) {
  return session.mailboxes.map(({ email, protocol }) => {
    let tags = ["spam", "phishing"];
    try {
      const saved = JSON.parse(
        localStorage.getItem(
          "glass-mail.cleanup." +
            JSON.stringify([session.primaryEmail, email, protocol]),
        ) ?? "null",
      );
      if (Array.isArray(saved) && saved.length) tags = saved;
    } catch {}
    return { email, protocol, tags };
  });
}
async function register(session: Session, subscription: PushSubscription) {
  const result = await api<{ count: number }>("push", {
    action: "subscribe",
    subscription: subscription.toJSON(),
    filters: filters(session),
  });
  if (result.count < session.mailboxes.filter((m) => !m.disabled).length)
    toast.info("Reconnect unavailable mailboxes to receive all alerts.");
}
async function disablePush(session: Session) {
  await api("push", { action: "unsubscribe" });
  localStorage.removeItem(key(session) + ".background");
  const registration = await navigator.serviceWorker.getRegistration();
  const sub = await registration?.pushManager.getSubscription();
  await sub?.unsubscribe();
}
async function subscribeDevice(
  registration: ServiceWorkerRegistration,
  applicationServerKey: Uint8Array<ArrayBuffer>,
) {
  const manager = registration.pushManager;
  try {
    // Keep the subscription request directly in the user gesture, including on iOS.
    return await manager.subscribe({
      userVisibleOnly: true,
      applicationServerKey,
    });
  } catch (error) {
    // Some browsers retain a working subscription even when a new registration fails.
    const existing = await manager.getSubscription().catch(() => null);
    const stored = existing?.options?.applicationServerKey;
    const expired =
      existing?.expirationTime != null && existing.expirationTime <= Date.now();
    if (existing && stored && !expired) {
      const bytes = new Uint8Array(stored);
      if (
        bytes.length === applicationServerKey.length &&
        bytes.every((v, i) => v === applicationServerKey[i])
      )
        return existing;
    }
    // Only replace an expired subscription or one bound to a previous server key.
    if (existing && (expired || stored) && (await existing.unsubscribe())) {
      return manager.subscribe({ userVisibleOnly: true, applicationServerKey });
    }
    throw error;
  }
}

function pushProblem(error: unknown) {
  if (permission() !== "granted")
    return "Allow notifications for this site in your browser, then try again.";
  const reason = error instanceof Error ? error.message : "";
  if (!navigator.onLine) return "Reconnect to the internet, then try again.";
  if (/push service error/i.test(reason)) {
    const edge =
      /Edg\//.test(navigator.userAgent) && /Windows/.test(navigator.userAgent);
    return (
      (edge
        ? "Edge couldn’t register this device for background alerts. Restart Edge, then retry. If that fails, try a phone hotspot to check whether the network is blocking push."
        : "Your browser couldn’t register with its push service. Restart the browser and try again, or try another network.") +
      " Alerts still work while Glass Mail is open."
    );
  }
  return "Browser registration failed. " + reason;
}

export function NotificationSetting({ session }: { session: Session }) {
  const on = useEnabled(session),
    background = useBackground(session);
  const access = useSyncExternalStore(subscribe, permission);
  const [busy, setBusy] = useState(false);
  const [diagnostic, setDiagnostic] = useState("");
  const [problem, setProblem] = useState("");
  const ready = useQuery({
    queryKey: ["push-key", session.primaryEmail],
    enabled: supportsPush() && on,
    retry: 1,
    queryFn: async () => {
      const { key } = await api<{ key: string }>("push", { action: "key" });
      const registration = await navigator.serviceWorker.getRegistration();
      if (!registration?.active)
        throw Error("Reload Glass Mail to activate background notifications.");
      return {
        registration,
        applicationServerKey: Uint8Array.from(
          atob(key.replaceAll("-", "+").replaceAll("_", "/")),
          (c) => c.charCodeAt(0),
        ),
      };
    },
  });
  async function toggle(next: boolean, push = false) {
    setProblem("");
    setDiagnostic("");
    setBusy(true);
    try {
      if (push && next && ready.data) {
        const { registration, applicationServerKey } = ready.data;
        let sub: PushSubscription;
        try {
          sub = await subscribeDevice(registration, applicationServerKey);
        } catch (error) {
          setProblem(pushProblem(error));
          setDiagnostic(
            [
              "PushManager.subscribe — " +
                (error instanceof Error
                  ? error.name + " · " + error.message
                  : String(error)),
              "Permission · " + permission(),
              "Worker · " + (registration.active?.state ?? "inactive"),
              "Network · " + (navigator.onLine ? "online" : "offline"),
              navigator.userAgent,
            ].join("\n"),
          );
          return;
        }
        try {
          await register(session, sub);
        } catch (error) {
          setProblem(
            "Glass Mail couldn’t save this device. " + (error as Error).message,
          );
          return;
        }
        localStorage.setItem(key(session) + ".background", "on");
      } else {
        if (!next && background) await disablePush(session);
        if (!push) {
          if (next && (await Notification.requestPermission()) !== "granted") {
            toast.info(
              "Allow notifications in your browser’s site settings to receive mail alerts.",
            );
            return;
          }
          localStorage.setItem(key(session), next ? "on" : "off");
        }
      }
    } catch (e) {
      toast.danger((e as Error).message || "Could not update notifications.");
    } finally {
      setBusy(false);
      window.dispatchEvent(new Event(changed));
    }
  }
  return (
    <>
      <SettingRow
        label="Browser notifications"
        description={
          access === "unsupported"
            ? "Use a supported browser over HTTPS. On iPhone or iPad, add Glass Mail to your Home Screen and open it there."
            : access === "denied"
              ? "Notifications are blocked in your browser’s site settings."
              : "Show the sender and subject for new unread Inbox mail. Skip Cleanup categories. By default this covers the active mailbox while Glass Mail is open."
        }
        control={
          <Switch
            aria-label="Browser notifications"
            checked={on}
            disabled={busy || access === "denied" || access === "unsupported"}
            onCheckedChange={(next) => void toggle(next)}
          />
        }
      />
      {on && (
        <SettingRow
          label="Background notifications"
          description={
            !supportsPush()
              ? "Web Push is unavailable in this browser."
              : !background && ready.isPending
                ? "Preparing background notifications…"
                : (ready.error?.message ??
                  "Check all mailboxes even when Glass Mail is closed. Glass DMS uses encrypted access to linked accounts until you sign out or your session expires.")
          }
          control={
            <Switch
              aria-label="Background notifications"
              checked={background}
              disabled={busy || (!background && !ready.data)}
              onCheckedChange={(next) => void toggle(next, true)}
            />
          }
        />
      )}
      {on && !background && (problem || ready.isError) && (
        <Notice tone="warning">
          <div role="alert">
            {problem || "Couldn’t prepare background notifications."}
          </div>
          {diagnostic && (
            <details>
              <summary>Registration details</summary>
              <div style={{ whiteSpace: "pre-wrap", overflowWrap: "anywhere" }}>
                {diagnostic}
              </div>
            </details>
          )}
          <Button
            size="sm"
            disabled={busy || ready.isFetching}
            onClick={() => {
              if (!ready.data) void ready.refetch();
              else void toggle(true, true);
            }}
          >
            Retry background notifications
          </Button>
        </Notice>
      )}
    </>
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
  const background = useBackground(session);
  const on =
    useEnabled(session) && !background && session.protocol !== "account";
  const syncKey = JSON.stringify([session.identity, session.mailboxes, tags]);
  const current = useRef(session);
  current.current = session;
  useEffect(() => {
    if (!background) return;
    let stopped = false;
    async function sync() {
      const s = current.current;
      try {
        const reg = await navigator.serviceWorker.getRegistration();
        const sub = await reg?.pushManager.getSubscription();
        if (stopped) return;
        if (!sub) {
          localStorage.removeItem(key(s) + ".background");
          window.dispatchEvent(new Event(changed));
          toast.info(
            "Re-enable background notifications in Settings to refresh your subscription.",
          );
          return;
        }
        await register(s, sub);
      } catch {
        if (!stopped)
          toast.danger("Could not sync background notifications.", {
            action: { label: "Retry", onClick: () => void sync() },
          });
      }
    }
    const timer = setTimeout(() => void sync(), 350);
    window.addEventListener("online", sync);
    return () => {
      stopped = true;
      clearTimeout(timer);
      window.removeEventListener("online", sync);
    };
  }, [background, syncKey]);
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

// Opaque mailbox hashes keep email addresses out of URLs, history and logs.
export function useNotificationInbox(
  session: Session,
  open: (m: Session["mailboxes"][number]) => void,
) {
  const receive = useEffectEvent(async (inbox: string) => {
    if (!/^[A-Za-z0-9_-]{43}$/.test(inbox)) return;
    for (const mailbox of session.mailboxes) {
      if (mailbox.disabled) continue;
      const bytes = new TextEncoder().encode(
        JSON.stringify([session.primaryEmail, mailbox.email, mailbox.protocol]),
      );
      const digest = new Uint8Array(
        await crypto.subtle.digest("SHA-256", bytes),
      );
      const hash = btoa(String.fromCharCode(...digest))
        .replaceAll("+", "-")
        .replaceAll("/", "_")
        .replaceAll("=", "");
      if (hash === inbox) {
        open(mailbox);
        return;
      }
    }
  });
  useEffect(() => {
    if (!supportsPush()) return;
    if (location.hash.startsWith("#inbox=")) {
      const target = location.hash.slice(7);
      history.replaceState(
        history.state,
        "",
        location.pathname + location.search,
      );
      void receive(target);
    }
    const handler = (event: MessageEvent) => {
      if (event.data?.type === "open-inbox") void receive(event.data.inbox);
    };
    navigator.serviceWorker.addEventListener("message", handler);
    return () =>
      navigator.serviceWorker.removeEventListener("message", handler);
  }, []);
}
