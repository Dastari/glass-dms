import { createClient, createHttpNetwork } from "graphql-orm-client";
import { graphql } from "./graphql/generated";

export type SwipeAction = "read" | "flag" | "archive" | "trash" | "none";
export type SwipeSettings = Record<
  "left" | "right" | "leftExtra" | "rightExtra",
  SwipeAction
> & { full: boolean };
export const defaultSwipes: SwipeSettings = {
  left: "trash",
  leftExtra: "flag",
  right: "read",
  rightExtra: "none",
  full: true,
};
export interface Session {
  swipes?: SwipeSettings | null;
  snapshotKey?: number[];
  sendDelay?: number;
  confirmReactions?: boolean;
  identity: string;
  primaryEmail: string;
  settings: {
    displayName: string;
    replyTo: string;
    signature: string;
    myCard?: {
      fields: import("./organizerData").ContactField[];
      company?: string;
      notes?: string;
      photo?: string;
      sharePhoto?: boolean;
    };
  };
  native: boolean;
  advertisePop3?: boolean;
  host: string;
  sandbox: boolean;
  domains: string[];
  servers: string[];
  oauth?: ("google" | "microsoft")[];
  remote: boolean;
  mailboxes: {
    email: string;
    protocol: string;
    primary: boolean;
    server: string | null;
    username?: string | null;
    smtp?: string | null;
    oauth?: "google" | "microsoft" | null;
    disabled: boolean;
    canSend: boolean;
    sendingAliases?: string[];
  }[];
  admin: boolean;
  email: string;
  protocol: string;
  providers: string[];
}
export interface Summary {
  decisions?: readonly Decision[];
  preview?: string;
  id: string;
  subject: string;
  sender: string;
  brand?: string | null;
  to: string;
  seen: boolean;
  flagged: boolean;
  hasAttachments: boolean;
  date: number;
}
export interface Message extends Summary {
  reaction?: string | null;
  body: string;
  html: boolean;
  decisions: Decision[];
  replyTo: string;
  cc: string;
  bcc: string;
  inReplyTo: string;
  messageId: string;
  references: string;
  attachments: {
    name: string;
    index: number;
    cid?: string;
    size?: number;
    mime?: string | null;
  }[];
}
export interface Draft {
  originalFolder?: string;
  originalGeneration?: string;
  originalId?: string;
  updatedAt?: number;
  From?: string;
  fromProtocol?: string;
  sendAs?: string;
  insertedSignature?: string;
  markdown?: string;
  originalHtml?: string;
  html?: string;
  originalText?: string;
  inlineIds?: string[];
  id: string;
  To: string;
  Cc: string;
  Bcc: string;
  Subject: string;
  body: string;
  "In-Reply-To": string;
  References: string;
}
export interface Decision {
  provider: string;
  spam: number;
  phishing: number;
  urgent: number;
  category: string;
}
export class SessionExpired extends Error {}
let identity = "";

// The session query polls even when an open window has been left unattended.
let lastActivity = Date.now();
function noteActivity() {
  lastActivity = Date.now();
}
for (const event of ["pointerdown", "keydown", "wheel", "focus"]) {
  window.addEventListener(event, noteActivity, { passive: true });
}
document.addEventListener("visibilitychange", () => {
  if (!document.hidden) noteActivity();
});
export async function api<T>(
  path: string,
  body?: object,
  method = body ? "POST" : "GET",
): Promise<T> {
  const response = await fetch("/api/" + path, {
    method,
    headers: {
      "X-Glass-Mail": "1",
      ...(path === "session" &&
      (document.hidden || Date.now() - lastActivity > 5 * 60_000)
        ? { "X-Glass-Idle": "1" }
        : {}),
      ...(identity && path !== "login" ? { "X-Glass-Identity": identity } : {}),
      ...(body && !(body instanceof FormData)
        ? { "Content-Type": "application/json" }
        : {}),
    },
    body:
      body instanceof FormData ? body : body ? JSON.stringify(body) : undefined,
  });
  if (path === "session" && response.status === 401) {
    identity = "";
    throw new SessionExpired("Session expired");
  }
  const data = await response.json();
  if (!response.ok) {
    if (
      response.status === 401 &&
      path !== "login" &&
      path !== "session" &&
      path !== "mailboxes"
    )
      window.dispatchEvent(new Event("signed-out"));
    throw Object.assign(Error(data.error || "Request failed"), {
      status: response.status,
    });
  }
  if (path === "session") identity = data.identity;
  return data;
}
export const params = (fields: Record<string, string>) =>
  new URLSearchParams({ ...fields, identity }).toString();
export const newDraft = (): Draft => ({
  id: crypto.randomUUID(),
  To: "",
  Cc: "",
  Bcc: "",
  Subject: "",
  body: "",
  "In-Reply-To": "",
  References: "",
});

const folderQuery = graphql(`
  query MailFolders {
    folders {
      name
      role
      delimiter
      subscribed
      unread
      total
      canNest
    }
  }
`);
const draftQuery = graphql(`
  query SavedDrafts {
    drafts {
      id
      content
    }
  }
`);
const pageQuery = graphql(`
  query Mailbox(
    $folder: String!
    $q: String!
    $view: String!
    $page: Int!
    $sort: String
  ) {
    messages(folder: $folder, q: $q, view: $view, page: $page, sort: $sort) {
      generation
      total
      cached
      items {
        id
        subject
        sender
        brand
        to
        date
        preview
        hasAttachments
        seen
        flagged
        decisions {
          provider
          category
          spam
          phishing
          urgent
        }
      }
    }
  }
`);
const graph = createClient({
  network: createHttpNetwork({
    url: "/api/graphql",
    headers: () => ({ "X-Glass-Mail": "1", "X-Glass-Identity": identity }),
    fetch: async (input, init) => {
      const response = await fetch(input, init);
      if (response.status === 401)
        window.dispatchEvent(new Event("signed-out"));
      return response;
    },
  }),
});
const fresh = { policy: "network-only" } as const;
export async function getFolders() {
  const res = await graph.query(folderQuery, {}, fresh);
  if (!res.data) throw Error("Cannot load mailboxes");
  return res.data.folders;
}
export async function getDrafts() {
  const res = await graph.query(draftQuery, {}, fresh);
  if (!res.data) throw Error("Cannot load drafts");
  return res.data.drafts.map((d) => JSON.parse(d.content) as Draft);
}
export async function getPage(
  folder: string,
  q: string,
  view: string,
  page: number,
  sort: string,
) {
  const res = await graph.query(
    pageQuery,
    { folder, q, view, page, sort },
    fresh,
  );
  if (!res.data) throw Error("Cannot load messages");
  return res.data.messages;
}
