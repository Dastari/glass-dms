import { UrlInput } from "glass-ux/url-field";
import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Button } from "glass-ux/button";
import { CopyButton } from "glass-ux/copy-button";
import { Field } from "glass-ux/field";
import { DomainInput } from "glass-ux/hostname-field";
import { FileDrop } from "glass-ux/file-drop";
import { Notice } from "glass-ux/notice";
import { confirm } from "glass-ux/alert-dialog";
import { toast } from "glass-ux/toast";
import { api } from "./api";
import { SenderAvatar } from "./SenderAvatar";

function httpsUrl(value: string) {
  if (!/^https:\/\/[!-~]+$/.test(value) || /[;"\\#]/.test(value)) return false;
  try {
    const url = new URL(value);
    return !url.username && !url.password && !!url.hostname;
  } catch {
    return false;
  }
}

export function BimiRecord({ domain }: { domain: string }) {
  const [url, setUrl] = useState("");
  const [certificate, setCertificate] = useState("");
  const valid = httpsUrl(url) && (!certificate || httpsUrl(certificate));
  const value = `v=BIMI1; l=${url};${certificate ? " a=" + certificate + ";" : ""}`;
  const record =
    `default._bimi.${domain}. IN TXT ` +
    (value.match(/.{1,255}/g) ?? [])
      .map((chunk) => '"' + chunk + '"')
      .join(" ");
  return (
    <>
      <strong>BIMI sender logo</strong>
      <Notice>
        Host a square SVG Tiny PS logo over HTTPS. Enforce DMARC with quarantine
        or reject for all mail before publishing. Some providers require a
        verified or common mark certificate.
      </Notice>
      <Field label="Logo URL">
        <UrlInput
          value={url}
          placeholder={`https://${domain}/logo.svg`}
          onValueChange={setUrl}
        />
      </Field>
      <Field label="Certificate URL (optional)">
        <UrlInput
          value={certificate}
          placeholder={`https://${domain}/mark.pem`}
          onValueChange={setCertificate}
        />
      </Field>
      {valid ? (
        <>
          <div className="admin-line">
            <strong>Suggested TXT record</strong>
            <CopyButton value={record} label="Copy BIMI record" showLabel />
          </div>
          <pre className="admin-zone">{record}</pre>
        </>
      ) : (
        (url || certificate) && (
          <Notice tone="warning">
            Use HTTPS URLs without credentials, fragments, quotes, backslashes,
            spaces or semicolons.
          </Notice>
        )
      )}
    </>
  );
}

export function BrandSettings() {
  const cache = useQueryClient();
  const [domain, setDomain] = useState("");
  const [file, setFile] = useState<File>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const pins = useQuery({
    queryKey: ["admin", "brands"],
    queryFn: () => api<string[]>("admin", { action: "brand-list" }),
  });
  const name = domain.trim().toLowerCase();
  const exists = !!pins.data?.includes(name);
  const preview = useQuery({
    queryKey: ["admin", "brand", name],
    enabled: exists,
    queryFn: () => api<string>("admin", { action: "brand-get", domain: name }),
  });
  async function change(target: string, upload?: File) {
    if (
      !upload &&
      !(await confirm({
        title: `Remove the logo for ${target}?`,
        description: "All messages from this domain will use initials again.",
        tone: "danger",
        confirmLabel: "Remove logo",
      }))
    )
      return;
    setBusy(true);
    try {
      const data = new FormData();
      data.append("action", upload ? "brand-set" : "brand-remove");
      data.append("domain", target);
      if (upload) data.append("files", upload);
      await api("admin", data);
      setFile(undefined);
      setError("");
      await Promise.all(
        [
          ["admin", "brands"],
          ["admin", "brand", target],
          ["messages"],
          ["message"],
        ].map((queryKey) => cache.invalidateQueries({ queryKey })),
      );
      toast.success(upload ? "Sender logo saved" : "Sender logo removed");
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
    }
  }
  return (
    <div className="admin-stack">
      <Notice>
        Approve a logo for an exact sender domain. Use a PNG copy of its BIMI
        logo after verifying the brand. Glass Mail only shows it on
        authenticated deliveries to hosted mailboxes. No remote images are
        fetched.
      </Notice>
      <Field label="Sender domain">
        <DomainInput
          required
          value={domain}
          onValueChange={setDomain}
          disabled={busy}
          placeholder="example.org"
        />
      </Field>
      {exists && preview.data && (
        <div className="admin-line">
          <SenderAvatar name={name} size="xl" brand={preview.data} />
          Current logo for {name}
        </div>
      )}
      <FileDrop
        aria-label="Sender logo"
        accept=".png"
        disabled={busy}
        hint={file?.name || "Square PNG · 16–128 pixels · up to 64 KiB"}
        onFiles={(files, rejected) => {
          const image =
            !rejected.length && files.length === 1 && files[0].size <= 65536
              ? files[0]
              : undefined;
          setFile(image);
          setError(image ? "" : "Choose one PNG up to 64 KiB.");
        }}
      />
      {(error || pins.error || preview.error) && (
        <Notice tone="danger">
          {error || pins.error?.message || preview.error?.message}
        </Notice>
      )}
      <Button
        disabled={busy || !name || !file || !pins.data}
        onClick={() => file && void change(name, file)}
      >
        {exists ? "Replace logo" : "Save logo"}
      </Button>
      {!!pins.data?.length && <strong>Approved domains</strong>}
      {pins.data?.map((d) => (
        <div key={d} className="admin-line">
          <Button
            variant="ghost"
            disabled={busy}
            onClick={() => {
              setDomain(d);
              setFile(undefined);
              setError("");
            }}
          >
            {d}
          </Button>
          <Button
            variant="ghost"
            disabled={busy}
            aria-label={`Remove logo for ${d}`}
            onClick={() => void change(d)}
          >
            Remove
          </Button>
        </div>
      ))}
    </div>
  );
}
