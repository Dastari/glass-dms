import { useUpdates } from "./pwa";
import { restoreMail, forgetMail } from "./mailSnapshot";
import { useTabTitle } from "./tabTitle";
import { MailLogo } from "./MailLogo";
import { AppearanceProvider } from "glass-ux/appearance";
import { loadSession } from "./accountAppearance";
import { lazy, Suspense, useDeferredValue, useState, useEffect } from "react";
import { createRoot } from "react-dom/client";
import {
  useLocation,
  useNavigate,
  createRootRoute,
  createRoute,
  createRouter,
  RouterProvider,
} from "@tanstack/react-router";
import {
  onlineManager,
  QueryClient,
  QueryClientProvider,
  useQuery,
  type UseQueryResult,
} from "@tanstack/react-query";
import { LoginFlow } from "glass-ux/login-flow";
import { Surface } from "glass-ux/surface";
import { ConfirmHost } from "glass-ux/alert-dialog";
import { Toaster, toast } from "glass-ux/toast";
import { TooltipProvider } from "glass-ux/tooltip";
import { Button } from "glass-ux/button";
import { Mail, LockKeyhole, Cloud, Palette } from "lucide-react";
import { Notice } from "glass-ux/notice";
import { api, type Session, SessionExpired } from "./api";
import { Spinner } from "glass-ux/spinner";
const Appearance = lazy(() => import("./Appearance"));
const MailboxSetup = lazy(() =>
  import("./Mailboxes").then((m) => ({ default: m.MailboxSetup })),
);
const Admin = lazy(() => import("./Admin"));
const Workspace = lazy(() =>
  import("./Workspace").then((m) => ({ default: m.Workspace })),
);
import "./style.css";
import "./mobile.css";

onlineManager.setOnline(navigator.onLine);
const client = new QueryClient({
  defaultOptions: { queries: { retry: false, refetchOnWindowFocus: false } },
});
function App() {
  useEffect(() => {
    const meta = document.querySelector<HTMLMetaElement>(
      'meta[name="theme-color"]',
    );
    if (!meta) return;
    const root = document.documentElement;
    const update = () => {
      meta.content = getComputedStyle(root).backgroundColor;
    };
    const observer = new MutationObserver(update);
    observer.observe(root, {
      attributes: true,
      attributeFilter: ["data-mode", "data-theme", "data-style", "style"],
    });
    update();
    return () => observer.disconnect();
  }, []);
  const session = useQuery({
    queryKey: ["session"],
    queryFn: async () => {
      try {
        const { snapshotKey, ...s } = await loadSession();
        if (s.protocol !== "account")
          await Promise.race([
            restoreMail(client, s.identity, snapshotKey).catch(() => {}),
            new Promise((resolve) => setTimeout(resolve, 150)),
          ]);
        return s;
      } catch (e) {
        if (e instanceof SessionExpired) {
          void forgetMail();
          if (client.getQueryData(["session"]))
            window.dispatchEvent(new Event("signed-out"));
        }
        throw e;
      }
    },
    refetchInterval: (q) => (q.state.data ? 60000 : false),
    refetchOnWindowFocus: (q) => Boolean(q.state.data),
    retry: (count, error) => !(error instanceof SessionExpired) && count < 2,
    retryDelay: (count) => 500 * (count + 1),
  });
  useUpdates(session.data?.primaryEmail);
  useTabTitle(
    session.data
      ? session.data.protocol === "account"
        ? "Set up mailbox"
        : null
      : session.isPending
        ? ""
        : session.isError && !(session.error instanceof SessionExpired)
          ? "Connection error"
          : "Sign in",
  );
  return (
    <AppearanceProvider key={session.data?.primaryEmail ?? "login"}>
      <TooltipProvider>
        <ConfirmHost />
        <Toaster />
        <div className="canvas-ambient mail-canvas">
          <div className="canvas-silk" aria-hidden="true" />
          <Screen session={session} />
        </div>
      </TooltipProvider>
    </AppearanceProvider>
  );
}
function Screen({ session }: { session: UseQueryResult<Session> }) {
  // Keep the last committed page visible while a new route's split bundle loads.
  const path = useDeferredValue(useLocation({ select: (l) => l.pathname }));
  const navigate = useNavigate();
  const [appearance, setAppearance] = useState(false);
  useEffect(() => {
    if (session.isPending) return;
    const url = new URL(location.href);
    const result = url.searchParams.get("oauth");
    if (!result) return;
    url.searchParams.delete("oauth");
    history.replaceState(history.state, "", url.href);
    const provider = sessionStorage.getItem("glass-oauth");
    sessionStorage.removeItem("glass-oauth");
    if (!provider) return;
    const current = session.data;
    if (
      result === "success" &&
      current?.mailboxes.some(
        (m) =>
          m.oauth === provider &&
          m.email === current.email &&
          m.protocol === current.protocol,
      )
    ) {
      requestAnimationFrame(() => toast.success("Connected " + current.email));
    } else {
      requestAnimationFrame(() =>
        toast.danger(
          "Mailbox connection failed. Check the address, provider permissions and selected protocol, then try again.",
        ),
      );
    }
  }, [session.isPending, session.data]);
  useEffect(() => {
    const reset = () => {
      void forgetMail();
      client.clear();
      location.reload();
    };
    const changed = (e: StorageEvent) => {
      if (e.key === "glass-session") reset();
    };
    window.addEventListener("storage", changed);
    window.addEventListener("signed-out", reset);
    return () => {
      window.removeEventListener("storage", changed);
      window.removeEventListener("signed-out", reset);
    };
  }, []);
  if (session.isPending && session.fetchStatus === "paused")
    return (
      <main className="splash">
        <Notice>Offline. Reconnect to unlock your mailbox.</Notice>
      </main>
    );
  if (session.isPending)
    return (
      <main className="splash">
        <Spinner label="Opening Glass Mail" />
      </main>
    );
  if (
    session.isError &&
    !(session.error instanceof SessionExpired) &&
    !session.data
  )
    return (
      <main className="splash">
        <Notice
          tone="warning"
          role="alert"
          action={
            <Button size="sm" onClick={() => void session.refetch()}>
              Retry
            </Button>
          }
        >
          Couldn’t connect to Glass Mail.
        </Notice>
      </main>
    );
  if (session.data) {
    const close = () => void navigate({ to: "/" });
    const logout = async () => {
      await api("logout", {});
      await forgetMail();
      localStorage.setItem("glass-session", crypto.randomUUID());
      client.clear();
      location.reload();
    };
    return (
      <Suspense
        fallback={
          <main className="splash">
            <Spinner label="Opening mailbox" />
          </main>
        }
      >
        {path === "/admin" ? (
          session.data.admin ? (
            <Admin session={session.data} close={close} />
          ) : (
            <main className="splash">
              <Notice>Administrator access required.</Notice>
              <Button onClick={close}>Back to Mail</Button>
            </main>
          )
        ) : session.data.protocol === "account" ? (
          <MailboxSetup session={session.data} logout={logout} />
        ) : (
          <Workspace
            session={session.data}
            logout={logout}
            tool={
              path === "/calendar"
                ? "event"
                : path === "/contacts"
                  ? "contact"
                  : undefined
            }
          />
        )}
      </Suspense>
    );
  }
  return (
    <main className="login">
      <div className="brand">
        <MailLogo />
        Glass Mail
      </div>
      <Button
        className="login-appearance"
        aria-label="Appearance"
        variant="ghost"
        icon={<Palette />}
        onClick={() => setAppearance(true)}
      />
      {appearance && (
        <Suspense fallback={<Spinner />}>
          <Appearance close={() => setAppearance(false)} />
        </Suspense>
      )}
      <Surface padding="dialog" className="login-card">
        <div className="login-art" aria-hidden="true">
          <Cloud className="cloud" />
          <div className="envelope">
            <Mail strokeWidth={1.25} />
          </div>
        </div>
        <h1>Welcome to Mail</h1>
        <p>Sign in to your account.</p>
        {/* Both email modes reject UTF-8 local parts. Let the mail server validate the address. */}
        <LoginFlow
          heading={false}
          surface={false}
          remember={false}
          identifier="username"
          labels={{
            usernameLabel: "Email address",
            identifierRequired: () => "Enter your email address",
          }}
          onSignIn={async ({ identifier, password }) => {
            try {
              await api("login", { email: identifier, password });
              localStorage.setItem("glass-session", crypto.randomUUID());
              await session.refetch();
            } catch (err) {
              return { status: "error", message: (err as Error).message };
            }
          }}
        />
        <small>
          <LockKeyhole size={13} /> Encrypted mailbox connection
        </small>
      </Surface>
    </main>
  );
}
// Keep the session and pending sends alive across app navigation.
const root = createRootRoute({ component: App });
const routes = (
  ["/", "/mail", "/calendar", "/contacts", "/admin"] as const
).map((path) => createRoute({ getParentRoute: () => root, path }));
const router = createRouter({ routeTree: root.addChildren(routes) });
createRoot(document.getElementById("root")!).render(
  <QueryClientProvider client={client}>
    <RouterProvider router={router} />
  </QueryClientProvider>,
);
