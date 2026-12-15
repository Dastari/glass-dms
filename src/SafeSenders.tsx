import { useState } from "react";
import { defineActions } from "glass-ux/actions";
import { Badge } from "glass-ux/badge";
import { Button } from "glass-ux/button";
import { createDataTableColumns, DataTable } from "glass-ux/data-table";
import { Dialog } from "glass-ux/dialog";
import {
  Form,
  FormActions,
  FormStack,
  formBehaviour,
  useAppForm,
} from "glass-ux/form";
import { IconPlus, IconTrash } from "glass-ux/icons";
import { SearchField } from "glass-ux/input";
import { Notice } from "glass-ux/notice";
import { toast } from "glass-ux/toast";
import type { Session } from "./api";
import { useBehaviour, useChange } from "./Behaviour";
import "./safe-senders.css";

type Entry = { address: string; global: boolean };
const columns = createDataTableColumns<Entry>();
const scope = (entry: Entry) =>
  entry.global ? "All my mailboxes" : "This mailbox";
const label = (entry: Entry) => entry.address + " · " + scope(entry);
const normalize = (address: string) => address.trim().toLowerCase();

function AddSafeSender({
  session,
  entries,
  close,
}: {
  session: Session;
  entries: Entry[];
  close: (saved: boolean) => void;
}) {
  const change = useChange(session);
  const [error, setError] = useState("");
  const form = useAppForm({
    ...formBehaviour,
    defaultValues: { address: "", global: false },
    onSubmit: async ({ value }) => {
      setError("");
      const address = normalize(value.address);
      if (
        entries.some(
          (row) =>
            normalize(row.address) === address && row.global === value.global,
        )
      ) {
        throw new Error("This sender is already on the selected list.");
      }
      await change.mutateAsync({
        action: "trust",
        address,
        global: value.global,
      });
      close(true);
    },
  });
  return (
    <Dialog.Root
      open
      onOpenChange={(open) => {
        if (!open && !change.isPending) close(false);
      }}
    >
      <Dialog.Popup size="sm">
        <Dialog.Header title="Add safe sender" subtitle={session.email} close />
        <Dialog.Body>
          <Form form={form} onError={(e) => setError((e as Error).message)}>
            <FormStack>
              <form.AppField
                name="address"
                validators={{
                  onDynamic: ({ value }) => {
                    const address = normalize(value);
                    if (!address) return "Enter an email address or domain.";
                    if (
                      (!address.includes("@") &&
                        (/[\s*/]/.test(address) || !address.includes("."))) ||
                      address.startsWith("@") ||
                      address.endsWith("@") ||
                      address.split("@").length > 2
                    )
                      return "Use an email address or exact domain without wildcards.";
                  },
                }}
              >
                {(field) => (
                  <field.TextField
                    label="Email address or domain"
                    placeholder="sender@example.com or example.com"
                    maxLength={320}
                    required
                    autoComplete="off"
                    spellCheck={false}
                    hint="A domain covers every sender at that exact domain. Subdomains are separate."
                  />
                )}
              </form.AppField>
              <form.AppField name="global">
                {(field) => (
                  <field.CheckboxField label="Trust across all my mailboxes" />
                )}
              </form.AppField>
              {error && (
                <Notice tone="danger" role="alert">
                  {error}
                </Notice>
              )}
              <FormActions>
                <Button
                  type="button"
                  variant="ghost"
                  disabled={change.isPending}
                  onClick={() => close(false)}
                >
                  Cancel
                </Button>
                <form.SubmitButton>Add</form.SubmitButton>
              </FormActions>
            </FormStack>
          </Form>
        </Dialog.Body>
      </Dialog.Popup>
    </Dialog.Root>
  );
}

export default function SafeSenders({ session }: { session: Session }) {
  const { data, error, isLoading } = useBehaviour(session);
  const change = useChange(session);
  const [search, setSearch] = useState("");
  const [adding, setAdding] = useState(false);
  const entries = data?.safe ?? [];
  const term = normalize(search);
  const rows = entries.filter((entry) =>
    normalize(entry.address).includes(term),
  );
  function remove(entry: Entry) {
    if (change.isPending) return;
    change.mutate(
      { action: "untrust", address: entry.address, global: entry.global },
      {
        onSuccess: () =>
          toast.success("Removed " + entry.address + " from safe senders"),
      },
    );
  }
  const actions = defineActions<Entry>("safe-sender", [
    {
      id: "remove",
      group: "manage",
      label: "Remove from safe senders",
      icon: IconTrash,
      run: ([entry]) => remove(entry),
    },
  ]);
  if (error) return <Notice tone="danger">{error.message}</Notice>;
  return (
    <div className="safe-senders">
      <small>GlassAI skips automatic analysis for safe senders and VIPs.</small>
      <DataTable
        id="mailbox-safe-senders"
        label="Safe senders"
        height="fill"
        rows={rows}
        loading={isLoading}
        selectable={false}
        getRowId={(row) => JSON.stringify([row.address, row.global])}
        getRowLabel={label}
        actions={actions}
        emptyMessage={
          term ? "No safe senders match this search." : "No safe senders."
        }
        toolbar={
          <div className="block-controls">
            <SearchField
              aria-label="Search safe senders"
              placeholder="Search"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              onClear={() => setSearch("")}
            />
            <Button
              variant="primary"
              size="sm"
              icon={<IconPlus />}
              onClick={() => setAdding(true)}
            >
              Add safe sender
            </Button>
          </div>
        }
        columns={columns.columns([
          columns.accessor("address", {
            header: "Address or domain",
            priority: 1,
            cardRole: "title",
            width: 17,
          }),
          columns.display({
            id: "scope",
            header: "Applies to",
            priority: 1,
            cardRole: "status",
            width: 11,
            cell: ({ row }) => (
              <Badge tone={row.original.global ? "accent" : "neutral"}>
                {scope(row.original)}
              </Badge>
            ),
          }),
          columns.display({
            id: "manage",
            header: "Manage",
            priority: 1,
            width: 7,
            cell: ({ row }) => (
              <Button
                size="sm"
                variant="ghost"
                disabled={change.isPending}
                aria-label={"Remove " + label(row.original)}
                onClick={() => remove(row.original)}
              >
                Remove
              </Button>
            ),
          }),
        ])}
      />
      {adding && (
        <AddSafeSender
          session={session}
          entries={entries}
          close={(saved) => {
            setAdding(false);
            if (saved) setSearch("");
          }}
        />
      )}
    </div>
  );
}
