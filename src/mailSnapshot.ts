import type { QueryClient, QueryKey } from "@tanstack/react-query";

// One opaque, session-encrypted record. A new mailbox identity cannot unlock it.
type Entry = { key: QueryKey; data: unknown; time: number };
type Snapshot = { iv: Uint8Array<ArrayBuffer>; bytes: ArrayBuffer };
let active: string | undefined;
let stop: (() => void) | undefined;
let opening: Promise<IDBDatabase> | undefined;
function store() {
  return (opening ??= new Promise<IDBDatabase>((resolve, reject) => {
    const req = indexedDB.open("glass-mail", 1);
    req.onupgradeneeded = () => req.result.createObjectStore("snapshots");
    req.onerror = () => reject(req.error);
    req.onsuccess = () => resolve(req.result);
  }));
}
async function record(value?: Snapshot | null) {
  const db = await store();
  return new Promise<Snapshot | undefined>((resolve, reject) => {
    const tx = db.transaction(
      "snapshots",
      value === undefined ? "readonly" : "readwrite",
    );
    const s = tx.objectStore("snapshots");
    const req =
      value === undefined
        ? s.get("recent")
        : value
          ? s.put(value, "recent")
          : s.delete("recent");
    tx.oncomplete = () => resolve(value === undefined ? req.result : undefined);
    tx.onabort = () => reject(tx.error);
  });
}
export async function forgetMail() {
  stop?.();
  stop = undefined;
  active = undefined;
  await record(null).catch(() => {});
}
function allowed(k: QueryKey) {
  return (
    (k[0] === "folders" && (k.length === 1 || k[1] === "smart-counts")) ||
    (k[0] === "messages" &&
      k[2] === "" &&
      k[3] === 0 &&
      k[4] === "all" &&
      k[5] === "newest" &&
      !/draft/i.test(String(k[1])))
  );
}
export async function restoreMail(
  client: QueryClient,
  identity: string,
  secret?: number[],
) {
  if (!secret || !crypto.subtle || !identity || identity === active) return;
  if (active && active !== identity) {
    location.reload();
    return;
  }
  active = identity;
  const encryption = await crypto.subtle.importKey(
    "raw",
    Uint8Array.from(secret),
    "AES-GCM",
    false,
    ["encrypt", "decrypt"],
  );
  const entries = new Map<string, Entry>();
  const current = () => active === identity;
  const fresh = (t: number) => Date.now() - t < 86400000;
  try {
    const saved = await record();
    if (saved) {
      const plain = await crypto.subtle.decrypt(
        { name: "AES-GCM", iv: saved.iv },
        encryption,
        saved.bytes,
      );
      const data: Entry[] = JSON.parse(new TextDecoder().decode(plain));
      for (const entry of data) {
        if (!current()) return;
        if (!allowed(entry.key) || !fresh(entry.time)) continue;
        entries.set(JSON.stringify(entry.key), entry);
        // A restored list must revalidate immediately, even on a fast reload.
        if (!client.getQueryData(entry.key))
          client.setQueryData(entry.key, entry.data, { updatedAt: 1 });
      }
    }
  } catch {
    /* A different session, expired data or unavailable storage is a cold start. */
  }
  if (!current()) return;
  let version = 0;
  async function write(sequence: number) {
    const iv = crypto.getRandomValues(new Uint8Array(12));
    const data = new TextEncoder().encode(
      JSON.stringify([...entries.values()].filter((e) => fresh(e.time))),
    );
    if (data.length > 2 * 1024 * 1024) {
      await record(null);
      return;
    }
    const bytes = await crypto.subtle.encrypt(
      { name: "AES-GCM", iv },
      encryption,
      data,
    );
    if (current() && version === sequence) await record({ iv, bytes });
  }
  stop = client.getQueryCache().subscribe((event) => {
    if (
      !current() ||
      event.type !== "updated" ||
      event.action.type !== "success"
    )
      return;
    const { queryKey: key, state } = event.query;
    if (!allowed(key)) return;
    const id = JSON.stringify(key);
    entries.delete(id);
    entries.set(id, { key, time: state.dataUpdatedAt, data: state.data });
    const pages = [...entries].filter(([, e]) => e.key[0] === "messages");
    if (pages.length > 8) entries.delete(pages[0][0]);
    void write(++version).catch(() => {});
  });
}
