import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Button } from "glass-ux/button";
import { Dialog } from "glass-ux/dialog";
import { SettingRow } from "glass-ux/setting-row";
import { Switch } from "glass-ux/switch";
import { Field } from "glass-ux/field";
import { Input } from "glass-ux/input";
import { PasswordInput } from "glass-ux/password-field";
import { Select } from "glass-ux/select";
import { CopyButton } from "glass-ux/copy-button";
import { DataTable, createDataTableColumns } from "glass-ux/data-table";
import { defineActions } from "glass-ux/actions";
import { IconTrash } from "glass-ux/icons";
import { confirm } from "glass-ux/alert-dialog";
import { Notice } from "glass-ux/notice";
import { api } from "./api";

type Device = {
  id: string;
  label: string;
  email: string;
  protocols: string;
  created: number;
  lastUsed: number | null;
  lastProtocol: string | null;
};
const columns = createDataTableColumns<Device>();
const services = {
  IMAP: "Sync mail and folders",
  POP3: "Download inbox mail",
  SMTP: "Send mail",
  CalDAV: "Sync your Glass Mail calendar",
  CardDAV: "Sync your Glass Mail contacts",
};
function CreateDevice({
  mailboxes,
  close,
  refresh,
}: {
  mailboxes: string[];
  close: () => void;
  refresh: () => void;
}) {
  const [email, setEmail] = useState(mailboxes[0]);
  const [label, setLabel] = useState("");
  const [password, setPassword] = useState("");
  const [scope, setScope] = useState({
    IMAP: true,
    POP3: false,
    SMTP: false,
    CalDAV: false,
    CardDAV: false,
  });
  const [secret, setSecret] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  async function generate() {
    setBusy(true);
    try {
      const result = await api<{ secret: string }>("preferences", {
        action: "app-password-create",
        email,
        label,
        ...scope,
        currentPassword: password,
      });
      setSecret(result.secret);
      refresh();
    } catch (e) {
      setError((e as Error).message);
    } finally {
      setBusy(false);
      setPassword("");
    }
  }
  return (
    <Dialog.Root
      open
      onOpenChange={(v) => {
        if (!v && !busy) close();
      }}
    >
      <Dialog.Popup size="md">
        <Dialog.Header
          title={secret ? label : "New app password"}
          close={!busy}
        />
        <Dialog.Body>
          <div style={{ display: "grid", gap: 16 }}>
            {secret ? (
              <>
                <Notice>
                  Use {email} as the username. This password is shown only once.
                </Notice>
                <code style={{ overflowWrap: "anywhere", userSelect: "all" }}>
                  {secret}
                </code>
                {(scope.CalDAV || scope.CardDAV) && (
                  <>
                    <strong>DAV server</strong>
                    <CopyButton
                      value={location.origin + "/dav/"}
                      label={location.origin + "/dav/"}
                      showLabel
                    />
                  </>
                )}
                <CopyButton value={secret} showLabel label="Copy password" />
              </>
            ) : (
              <>
                <Field label="Mailbox">
                  <Select
                    aria-label="Mailbox"
                    value={email}
                    options={mailboxes.map((value) => ({
                      value,
                      label: value,
                    }))}
                    onValueChange={(v) => v && setEmail(v)}
                  />
                </Field>
                <Field label="Device name">
                  <Input
                    placeholder="Work phone"
                    maxLength={64}
                    value={label}
                    onChange={(e) => setLabel(e.target.value)}
                  />
                </Field>
                <div>
                  {(Object.keys(scope) as (keyof typeof scope)[]).map((k) => (
                    <SettingRow
                      key={k}
                      label={k}
                      description={services[k]}
                      control={
                        <Switch
                          aria-label={k}
                          checked={scope[k]}
                          onCheckedChange={(v) =>
                            setScope({ ...scope, [k]: v })
                          }
                        />
                      }
                    />
                  ))}
                </div>
                <Field label="Current Glass Mail password">
                  <PasswordInput value={password} onValueChange={setPassword} />
                </Field>
                {error && <div role="alert">{error}</div>}
              </>
            )}
          </div>
        </Dialog.Body>
        <Dialog.Footer>
          <Button disabled={busy} onClick={close}>
            {secret ? "Done" : "Cancel"}
          </Button>
          {!secret && (
            <Button
              variant="primary"
              disabled={
                busy ||
                !label.trim() ||
                !password ||
                !Object.values(scope).some(Boolean)
              }
              onClick={generate}
            >
              Generate password
            </Button>
          )}
        </Dialog.Footer>
      </Dialog.Popup>
    </Dialog.Root>
  );
}
export function AppPasswords({ owner }: { owner: string }) {
  const [adding, setAdding] = useState(false);
  const [problem, setProblem] = useState("");
  const { data, error, refetch } = useQuery({
    queryKey: ["app-passwords", owner],
    queryFn: () =>
      api<{ devices: Device[]; mailboxes: string[] }>("preferences", {
        action: "app-passwords",
      }),
  });
  return (
    <>
      <SettingRow
        label="App passwords"
        description="Give each mail, calendar or contacts app its own password. Changing your account password revokes all device passwords."
        control={
          <Button
            disabled={!data?.mailboxes.length}
            onClick={() => setAdding(true)}
          >
            New password
          </Button>
        }
      />
      {data && !data.mailboxes.length && (
        <Notice>
          You need an active hosted mailbox to create an app password.
        </Notice>
      )}
      {(problem || error) && (
        <div role="alert">{problem || error?.message}</div>
      )}
      {data && (
        <div style={{ height: "clamp(15rem, 42dvh, 30rem)" }}>
          <DataTable
            id="app-passwords"
            label="Mail devices"
            rows={data.devices}
            selectable={false}
            getRowId={(d) => d.id}
            columns={columns.columns([
              columns.accessor("label", {
                header: "Device",
                cardRole: "title",
                priority: 1,
              }),
              columns.accessor("email", { header: "Mailbox", priority: 1 }),
              columns.accessor("protocols", {
                header: "Services",
                cell: (c) => c.getValue().split(",").join(", "),
              }),
              columns.accessor("lastUsed", {
                header: "Last used",
                cell: (c) =>
                  c.getValue()
                    ? new Date(c.getValue()! * 1000).toLocaleString() +
                      " · " +
                      c.row.original.lastProtocol
                    : "Never",
              }),
              columns.accessor("created", {
                header: "Created",
                cell: (c) => new Date(c.getValue() * 1000).toLocaleDateString(),
              }),
            ])}
            actions={defineActions<Device>("device", [
              {
                id: "revoke",
                group: "danger",
                label: "Revoke password",
                icon: IconTrash,
                run: async ([device]) => {
                  if (
                    !(await confirm({
                      title: "Revoke access for " + device.label + "?",
                      description: device.email,
                      confirmLabel: "Revoke",
                      tone: "danger",
                    }))
                  )
                    return;
                  try {
                    await api("preferences", {
                      action: "app-password-revoke",
                      id: device.id,
                    });
                    setProblem("");
                    await refetch();
                  } catch (e) {
                    setProblem((e as Error).message);
                  }
                },
              },
            ])}
          />
        </div>
      )}
      {adding && data && (
        <CreateDevice
          mailboxes={data.mailboxes}
          close={() => setAdding(false)}
          refresh={() => void refetch()}
        />
      )}
    </>
  );
}
