import { toast } from "glass-ux/toast";
import { useEffect } from "react";

let prepare: (() => Promise<boolean>) | undefined;
export function usePrepareUpdate(check: () => Promise<boolean>) {
  useEffect(() => {
    prepare = check;
    return () => {
      if (prepare === check) prepare = undefined;
    };
  }, [check]);
}

export function useUpdates(account?: string) {
  useEffect(() => {
    if (
      !("serviceWorker" in navigator) ||
      document.querySelector('script[src="/@vite/client"]')
    )
      return;
    let disposed = false,
      applying = false,
      notice: string | undefined;
    const sw = navigator.serviceWorker;
    let registration: ServiceWorkerRegistration | undefined;
    let installing: ServiceWorker | undefined;
    function reload() {
      if (applying) location.reload();
    }
    async function accept() {
      if (applying || disposed) return;
      notice = undefined;
      if (
        document.querySelector(
          ':is([role="dialog"],[role="alertdialog"]):not([data-closed])',
        )
      ) {
        toast.info("Close the dialog before updating Glass Mail.");
        setTimeout(offer, 2500);
        return;
      }
      if (prepare && !(await prepare())) {
        setTimeout(offer, 2500);
        return;
      }
      if (disposed) return;
      const worker = registration?.waiting;
      if (!worker) {
        location.reload();
        return;
      }
      applying = true;
      worker.postMessage("activate-update");
    }
    function offer() {
      if (
        disposed ||
        notice ||
        applying ||
        !sw.controller ||
        !registration?.waiting
      )
        return;
      notice = toast.info("A new version of Glass Mail is available.", {
        timeout: 0,
        action: { label: "Reload", onClick: () => void accept() },
      });
    }
    function watch() {
      installing?.removeEventListener("statechange", offer);
      installing = registration?.installing ?? undefined;
      installing?.addEventListener("statechange", offer);
      offer();
    }
    let last = Date.now();
    function check() {
      if (document.visibilityState === "hidden" || !navigator.onLine) return;
      offer();
      if (Date.now() - last < 60000) return;
      last = Date.now();
      void registration?.update().catch(() => {});
    }
    sw.addEventListener("controllerchange", reload);
    void sw
      .register("/sw.js", { updateViaCache: "none" })
      .then((reg) => {
        if (disposed) return;
        registration = reg;
        reg.addEventListener("updatefound", watch);
        watch();
      })
      .catch(() => {});
    const timer = setInterval(check, 15 * 60 * 1000);
    document.addEventListener("visibilitychange", check);
    window.addEventListener("online", check);
    return () => {
      disposed = true;
      clearInterval(timer);
      if (notice) toast.dismiss(notice);
      sw.removeEventListener("controllerchange", reload);
      registration?.removeEventListener("updatefound", watch);
      installing?.removeEventListener("statechange", offer);
      document.removeEventListener("visibilitychange", check);
      window.removeEventListener("online", check);
    };
  }, [account]);
}
