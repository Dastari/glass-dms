import {
  configureAppearance,
  normalizeAppearance,
  useAppearance,
  type Appearance,
} from "glass-ux/appearance";
import { useCallback, useEffect, useRef, useSyncExternalStore } from "react";
import { toast } from "glass-ux/toast";
import { api, type Session } from "./api";

const defaults = {
  style: "flat",
  mode: "light",
  palette: "ocean",
  fontSans: "inter",
} as const;
const loginKey = "glass-mail.appearance.v1";
configureAppearance({ storageKey: loginKey, defaults });

let owner: string | undefined;
const readerChange = "glass-mail-reader-change";
function subscribeReader(notify: () => void) {
  window.addEventListener(readerChange, notify);
  window.addEventListener("storage", notify);
  return () => {
    window.removeEventListener(readerChange, notify);
    window.removeEventListener("storage", notify);
  };
}
export function useDarkMail() {
  const key = loginKey + "." + owner + ".darkMail";
  const enabled = useSyncExternalStore(
    subscribeReader,
    () => localStorage.getItem(key) !== "false",
  );
  return [
    enabled,
    (next: boolean) => {
      localStorage.setItem(key, String(next));
      window.dispatchEvent(new Event(readerChange));
    },
  ] as const;
}
export async function loadSession() {
  const session = await api<Session>("session");
  const primary = session.primaryEmail;
  // A session refetch after editing the active mailbox must leave unsaved
  // changes alone. The primary account is shared across linked mailboxes.
  if (!primary || owner === primary) return session;
  const storageKey = loginKey + "." + primary;
  try {
    if (!session.native) return session;
    const { appearance, email } = await api<{
      appearance: (Appearance & { darkMail?: boolean }) | null;
      email: string;
    }>("preferences", { action: "get" });
    if (email !== primary || !appearance) return session;
    localStorage.setItem(
      storageKey + ".darkMail",
      String(appearance.darkMail !== false),
    );
    const local = normalizeAppearance(
      JSON.parse(localStorage.getItem(storageKey) ?? "null"),
    );
    const restored = normalizeAppearance({
      ...appearance,
      backgroundImage: local.backgroundImage,
      background:
        appearance.background === "image" && !local.backgroundImage
          ? normalizeAppearance(null).background
          : appearance.background,
    });
    localStorage.setItem(storageKey, JSON.stringify(restored));
  } catch {
    toast.danger(
      "Could not load your appearance. Using this device’s settings.",
    );
  } finally {
    configureAppearance({ storageKey, defaults });
    owner = primary;
  }
  return session;
}

// Never send personal pictures or URLs to the preference service.
function sharedAppearance({ backgroundImage: _, ...shared }: Appearance) {
  return shared;
}

export function useAppearanceSync(native: boolean) {
  const { appearance } = useAppearance();
  const [darkMail] = useDarkMail();
  const value = JSON.stringify({ ...sharedAppearance(appearance), darkMail });
  const saved = useRef(value);
  const pending = useRef<Promise<void> | null>(null);
  const flush = useCallback(async () => {
    if (!native) return;
    while (pending.current) await pending.current;
    if (saved.current === value) return;
    pending.current = api("preferences", {
      action: "save",
      appearance: JSON.parse(value),
    })
      .then(() => {
        saved.current = value;
      })
      .catch(() => {
        toast.danger(
          "Could not sync your appearance. Changes are saved on this device.",
        );
      })
      .finally(() => {
        pending.current = null;
      });
    await pending.current;
  }, [native, value]);
  useEffect(() => {
    if (!native) return;
    const timer = window.setTimeout(() => void flush(), 350);
    return () => clearTimeout(timer);
  }, [native, flush]);
  return flush;
}
