import { UrlInput } from "glass-ux/url-field";
import { useState, useEffect } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Button } from "glass-ux/button";
import { CopyButton } from "glass-ux/copy-button";
import { Field } from "glass-ux/field";
import { DomainInput } from "glass-ux/hostname-field";
import { FileDrop } from "glass-ux/file-drop";
import { Notice } from "glass-ux/notice";
import { confirm } from "glass-ux/alert-dialog";
import { toast } from "glass-ux/toast";
import { api, type Session } from "./api";
import "./admin.css";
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

type Logo = { file: File; src: string; size: number };
async function readLogo(file: File): Promise<Logo> {
  const bytes = new Uint8Array(await file.arrayBuffer());
  const header = new DataView(bytes.buffer);
  if (
    bytes.length < 33 ||
    header.getUint32(0) !== 0x89504e47 ||
    header.getUint32(4) !== 0x0d0a1a0a ||
    header.getUint32(12) !== 0x49484452
  )
    throw Error(
      "This file isn’t a readable PNG. Export it as a static PNG and try again.",
    );
  const width = header.getUint32(16),
    height = header.getUint32(20);
  if (width !== height || width < 16 || width > 128)
    throw Error(
      `This image is ${width} × ${height} pixels. Choose a square PNG between 16 × 16 and 128 × 128 pixels.`,
    );
  for (let i = 8; i + 12 <= bytes.length; i += 12 + header.getUint32(i)) {
    if (header.getUint32(i + 4) === 0x6163544c)
      throw Error("Animated images aren’t supported. Choose a static PNG.");
  }
  const src = await new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () =>
      reject(Error("Couldn’t read this file. Select it again."));
    reader.readAsDataURL(new Blob([bytes], { type: "image/png" }));
  });
  const image = new Image();
  image.src = src;
  try {
    await image.decode();
  } catch {
    throw Error("Couldn’t decode this PNG. Choose another image.");
  }
  return { file, src, size: width };
}

export function BrandSettings({ session }: { session: Session }) {
  const targetMailbox = {
    mailboxEmail: session.email,
    mailboxProtocol: session.protocol,
  };
  const key = [
    "sender-logos",
    session.identity,
    session.email,
    session.protocol,
  ];
  const cache = useQueryClient();
  const [domain, setDomain] = useState("");
  const [file, setFile] = useState<File>();
  const [logo, setLogo] = useState<Logo>();
  useEffect(() => {
    if (!file) return;
    let active = true;
    readLogo(file).then(
      (result) => {
        if (active) setLogo(result);
      },
      (e) => {
        if (active) setError(e.message);
      },
    );
    return () => {
      active = false;
    };
  }, [file]);
  const selected = logo?.file === file ? logo : undefined;
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const pins = useQuery({
    queryKey: [...key, "list"],
    queryFn: () =>
      api<string[]>("mailbox-settings", {
        ...targetMailbox,
        action: "brand-list",
      }),
  });
  const name = domain.trim().toLowerCase();
  const validDomain =
    name.length <= 253 &&
    name.includes(".") &&
    name
      .split(".")
      .every((part) => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(part));
  const exists = !!pins.data?.includes(name);
  const preview = useQuery({
    queryKey: [...key, "preview", name],
    enabled: exists,
    queryFn: () =>
      api<string | null>("mailbox-settings", {
        ...targetMailbox,
        action: "brand-get",
        domain: name,
      }),
  });
  async function change(target: string, upload?: File) {
    if (
      !upload &&
      !(await confirm({
        title: `Remove the logo for ${target}?`,
        description: `Messages from this domain in ${session.email} will use initials again.`,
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
      for (const [field, value] of Object.entries(targetMailbox))
        data.append(field, value);
      await api("mailbox-settings", data);
      setFile(undefined);
      setLogo(undefined);
      setError("");
      await Promise.all(
        [
          [...key, "list"],
          [...key, "preview", target],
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
        Logos apply only to authenticated messages in{" "}
        <strong>{session.email}</strong>. Verify the sender’s domain and logo
        before uploading. Glass Mail stores the image locally.
      </Notice>
      <Field
        label="Sender domain"
        hint="Required. For mail from hello@example.org, enter example.org."
      >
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
        hint="Square, static PNG · 16–128 pixels · up to 64 KiB"
        onFiles={(files, rejected) => {
          const image =
            !rejected.length && files.length === 1 && files[0].size <= 65536
              ? files[0]
              : undefined;
          setLogo(undefined);
          setFile(image);
          setError(image ? "" : "Choose one PNG up to 64 KiB.");
        }}
      />
      {file && (
        <div className="admin-line">
          {selected && (
            <img
              alt="Selected sender logo"
              src={selected.src}
              width={56}
              height={56}
              style={{ borderRadius: "22%" }}
            />
          )}
          <div style={{ minWidth: 0, overflowWrap: "anywhere" }}>
            <strong>{file.name}</strong>
            <br />
            <small>
              {selected
                ? `${selected.size} × ${selected.size} · Unsaved preview`
                : error
                  ? "Not saved"
                  : "Checking image…"}
            </small>
          </div>
          <Button
            variant="ghost"
            disabled={busy}
            onClick={() => {
              setLogo(undefined);
              setFile(undefined);
              setError("");
            }}
          >
            Clear selection
          </Button>
        </div>
      )}
      {file && !validDomain && (
        <div role="status">
          <Notice tone="warning">
            {name
              ? "Enter a valid domain without an email address or URL."
              : "Enter the sender domain above to save this logo."}
          </Notice>
        </div>
      )}
      {(error || pins.error || preview.error) && (
        <Notice tone="danger">
          {error || pins.error?.message || preview.error?.message}
        </Notice>
      )}
      <Button
        disabled={busy || !validDomain || !selected || !pins.data}
        onClick={() => selected && void change(name, selected.file)}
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
              setLogo(undefined);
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
