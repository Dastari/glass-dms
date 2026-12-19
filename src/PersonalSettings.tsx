import { DavSettings } from "./DavSettings";
import { CalendarDays } from "lucide-react";
import { AppPasswords } from "./AppPasswords";
import { NotificationSetting } from "./Notifications";
import { Select } from "glass-ux/select";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { SettingRow } from "glass-ux/setting-row";
import { Switch } from "glass-ux/switch";
import { behaviourSections } from "./Behaviour";
import { useState } from "react";
import { Button } from "glass-ux/button";
import { SettingsDialog, type SettingsSection } from "glass-ux/dialog";
import { AppearanceSettings } from "glass-ux/appearance-settings";
import { FactList } from "glass-ux/fact-list";
import {
  Form,
  FormActions,
  FormStack,
  formBehaviour,
  useAppForm,
} from "glass-ux/form";
import { currentPasswordSchema, passwordSchema } from "glass-ux/password-field";
import { Notice } from "glass-ux/notice";
import {
  ArrowRightLeft,
  Contact,
  Inbox,
  KeyRound,
  Mailbox,
  MonitorSmartphone,
  Palette,
  UserRound,
  Download,
} from "lucide-react";
import { Mailboxes, ConnectionDetails } from "./Mailboxes";
import { MailboxSettings } from "./MailboxSettings";
import { Sources } from "./Sources";
import {
  api,
  type Session,
  defaultSwipes,
  type SwipeSettings,
  type SwipeAction,
} from "./api";
import { useAppearanceSync, useDarkMail } from "./accountAppearance";

function SwipePreferences({ session }: { session: Session }) {
  const client = useQueryClient();
  const current = session.swipes ?? defaultSwipes;
  const save = useMutation({
    mutationFn: (swipes: SwipeSettings) =>
      api<{ swipes: SwipeSettings }>("preferences", {
        action: "swipes",
        swipes,
      }),
    onSuccess: async ({ swipes }) => {
      await client.cancelQueries({ queryKey: ["session"] });
      client.setQueryData<Session>(["session"], (s) =>
        s?.primaryEmail === session.primaryEmail ? { ...s, swipes } : s,
      );
    },
  });
  const choices: Record<SwipeAction, string> = {
    read: "Read / unread",
    flag: "Flag / unflag",
    archive: "Archive / inbox",
    trash: "Trash / delete",
    none: "None",
  };
  return (
    <>
      {(["left", "right"] as const).map((side) => {
        const extra = side === "left" ? "leftExtra" : "rightExtra";
        return (
          <div key={side}>
            {([side, extra] as const).map((key) => {
              const label =
                "Swipe " + side + (key === side ? "" : " · second action");
              return (
                <SettingRow
                  key={key}
                  label={label}
                  control={
                    <Select
                      aria-label={label}
                      value={current[key]}
                      disabled={
                        save.isPending ||
                        (key === extra && current[side] === "none")
                      }
                      options={Object.entries(choices)
                        .filter(
                          ([v]) =>
                            key === side || v === "none" || v !== current[side],
                        )
                        .map(([value, label]) => ({ value, label }))}
                      onValueChange={(v) => {
                        if (v)
                          save.mutate({
                            ...current,
                            [key]: v,
                            ...(key === side &&
                            (v === current[extra] || v === "none")
                              ? { [extra]: "none" }
                              : {}),
                          });
                      }}
                    />
                  }
                />
              );
            })}
          </div>
        );
      })}
      <SettingRow
        label="Full swipe"
        description="Run the first action immediately on a long swipe. Turn off to always reveal buttons."
        control={
          <Switch
            aria-label="Full swipe"
            checked={current.full}
            disabled={save.isPending}
            onCheckedChange={(full) => save.mutate({ ...current, full })}
          />
        }
      />
      {save.error && <Notice tone="danger">{save.error.message}</Notice>}
      <Button
        disabled={save.isPending}
        onClick={() => save.mutate(defaultSwipes)}
      >
        Restore default swipes
      </Button>
    </>
  );
}
function SendDelay({ session }: { session: Session }) {
  const client = useQueryClient();
  const save = useMutation({
    mutationFn: (sendDelay: number) =>
      api<{ sendDelay: number }>("preferences", {
        action: "send-delay",
        sendDelay,
      }),
    onSuccess: async ({ sendDelay }) => {
      await client.cancelQueries({ queryKey: ["session"] });
      client.setQueryData<Session>(["session"], (s) =>
        s?.primaryEmail === session.primaryEmail ? { ...s, sendDelay } : s,
      );
    },
  });
  return (
    <SettingRow
      label="Undo Send"
      description="Messages wait in Outbox before sending, even if you close Glass Mail. Signing out cancels waiting messages and keeps their drafts."
      status={save.status}
      error={save.error?.message}
      control={
        <Select
          aria-label="Undo Send delay"
          value={String(session.sendDelay ?? 10)}
          disabled={save.isPending}
          options={[0, 5, 10, 20, 30].map((n) => ({
            label: n ? n + " seconds" : "Off",
            value: String(n),
          }))}
          onValueChange={(v) => {
            if (v) save.mutate(Number(v));
          }}
        />
      }
    />
  );
}
function ReactionSetting({ session }: { session: Session }) {
  const cache = useQueryClient();
  const label = "Confirm before sending reactions";
  const save = useMutation({
    mutationFn: (confirmReactions: boolean) =>
      api<{ confirmReactions: boolean }>("preferences", {
        action: "reactions",
        confirmReactions,
      }),
    onSuccess: async ({ confirmReactions }) => {
      await cache.cancelQueries({ queryKey: ["session"] });
      cache.setQueryData<Session>(["session"], (current) =>
        current?.primaryEmail === session.primaryEmail
          ? { ...current, confirmReactions }
          : current,
      );
    },
  });
  return (
    <SettingRow
      label={label}
      description="Ask before emailing an emoji from the picker or quick reactions in any of your mailboxes."
      status={save.status}
      error={save.error?.message}
      control={
        <Switch
          aria-label={label}
          checked={session.confirmReactions !== false}
          disabled={save.isPending}
          onCheckedChange={(v) => save.mutate(v)}
        />
      }
    />
  );
}

function PasswordChange({ email }: { email: string }) {
  const [error, setError] = useState("");
  const form = useAppForm({
    ...formBehaviour,
    defaultValues: { currentPassword: "", password: "" },
    onSubmit: async ({ value }) => {
      setError("");
      await api("preferences", { action: "password", ...value });
      localStorage.setItem("glass-session", crypto.randomUUID());
      window.dispatchEvent(new Event("signed-out"));
    },
  });
  return (
    <Form form={form} onError={(e) => setError((e as Error).message)}>
      <FormStack>
        <Notice>
          Changing the password for {email} signs you out on all devices.
        </Notice>
        <form.AppField
          name="currentPassword"
          validators={{ onDynamic: currentPasswordSchema() }}
        >
          {(field) => (
            <field.PasswordField label="Current password" purpose="current" />
          )}
        </form.AppField>
        <form.AppField
          name="password"
          validators={{
            onDynamic: passwordSchema({ minLength: 12, minScore: 0 }),
          }}
        >
          {(field) => (
            <field.PasswordField
              label="New password"
              purpose="new"
              generate
              userInputs={[email]}
              hint="At least 12 characters"
            />
          )}
        </form.AppField>
        {error && (
          <Notice tone="danger" role="alert">
            {error}
          </Notice>
        )}
        <FormActions>
          <form.SubmitButton>Change password</form.SubmitButton>
        </FormActions>
      </FormStack>
    </Form>
  );
}

export type SettingsPage =
  "calendar" | "contacts" | "user" | "appearance" | "mailbox" | "mailboxes";

export default function PersonalSettings({
  session,
  page,
  close,
}: {
  session: Session;
  page: SettingsPage;
  close: () => void;
}) {
  const [section, setSection] = useState<string>(
    page === "mailbox" ? "profile" : page,
  );
  const flush = useAppearanceSync(session.native);
  const [darkMail, setDarkMail] = useDarkMail();
  const primary = session.primaryEmail;
  const account = page !== "mailbox";
  const done = async () => {
    await flush();
    close();
  };
  function davSection(kind: "event" | "contact"): SettingsSection {
    const calendar = kind === "event";
    return {
      value: calendar ? "calendar" : "contacts",
      label: calendar ? "Calendar" : "Contacts",
      icon: calendar ? <CalendarDays /> : <Contact />,
      content: (
        <div className="linked-mail">
          <DavSettings
            key={kind}
            only={kind}
            email={session.primaryEmail}
            protocol={session.protocol}
          />
        </div>
      ),
    };
  }
  const transfer: SettingsSection = {
    value: "transfer",
    label: "Import and export",
    icon: <ArrowRightLeft />,
    content: (
      <div className="linked-mail">
        {account && (
          <FactList
            variant="rows"
            facts={[{ label: "Active mailbox", value: session.email }]}
          />
        )}
        <MailboxSettings session={session} section="transfer" />
      </div>
    ),
  };
  const sections: SettingsSection[] = account
    ? [
        {
          value: "user",
          label: "Account",
          icon: <UserRound />,
          content: (
            <div className="linked-mail">
              <FactList
                variant="rows"
                facts={[
                  { label: "Primary account", value: primary },
                  { label: "Active mailbox", value: session.email },
                  {
                    label: "Incoming protocol",
                    value: session.protocol === "pop" ? "POP3" : "IMAP",
                  },
                ]}
              />
              {session.native && (
                <>
                  <NotificationSetting session={session} />
                  <SendDelay session={session} />
                  <ReactionSetting session={session} />
                  <SettingRow
                    label="Swipe actions"
                    description="Choose the buttons shown when swiping left or right on a phone."
                    control={
                      <Button size="sm" onClick={() => setSection("swipes")}>
                        Customize swipes
                      </Button>
                    }
                  />
                </>
              )}
              <Button
                icon={<Mailbox />}
                onClick={() => setSection("mailboxes")}
              >
                Manage mailboxes
              </Button>
              {session.native && (
                <Button
                  icon={<KeyRound />}
                  onClick={() => setSection("password")}
                >
                  Change password
                </Button>
              )}
            </div>
          ),
        },
        {
          value: "mailboxes",
          label: "Linked mailboxes",
          layout: "fill",
          icon: <Mailbox />,
          content: <Mailboxes session={session} />,
        },
        davSection("event"),
        davSection("contact"),
        {
          value: "appearance",
          label: "Appearance",
          icon: <Palette />,
          layout: "wide",
          content: (
            <>
              <SettingRow
                label="Dark mode for email"
                description="Adapt HTML messages to your dark theme while reading. This won’t change the content you send."
                control={
                  <Switch
                    aria-label="Dark mode for email"
                    checked={darkMail}
                    onCheckedChange={setDarkMail}
                  />
                }
              />
              <AppearanceSettings
                sections={[
                  "style",
                  "theme",
                  "colours",
                  "background",
                  "display",
                  "size",
                  "shape",
                  "fonts",
                ]}
              />
            </>
          ),
        },
        ...(session.native
          ? [
              {
                value: "swipes",
                label: "Swipe actions",
                icon: <MonitorSmartphone />,
                content: <SwipePreferences session={session} />,
              },
              {
                value: "password",
                label: "Password",
                icon: <KeyRound />,
                content: <PasswordChange email={primary} />,
              },
              {
                value: "app-passwords",
                label: "App passwords",
                icon: <MonitorSmartphone />,
                content: <AppPasswords owner={primary} />,
              },
              ...(session.remote ? [] : [transfer]),
            ]
          : []),
      ]
    : [
        ...(session.native || session.remote
          ? [
              {
                value: "profile",
                label: "Sender details",
                icon: <Contact />,
                content: (
                  <MailboxSettings session={session} section="profile" />
                ),
              },
              ...behaviourSections(session),
              ...(session.remote
                ? []
                : [
                    {
                      value: "sources",
                      label: "Mail retrieval",
                      icon: <Download />,
                      content: <Sources email={session.email} />,
                    },
                  ]),
            ]
          : []),
        ...(!session.native && !session.remote
          ? behaviourSections(session)
          : []),
        ...(session.remote
          ? []
          : [
              {
                value: "connection",
                label: "Connection details",
                icon: <MonitorSmartphone />,
                content: <ConnectionDetails session={session} />,
              },
            ]),
        {
          value: "dav",
          label: "Calendars and contacts",
          icon: <CalendarDays />,
          content: (
            <DavSettings
              external={session.remote}
              email={session.remote ? session.email : session.primaryEmail}
              protocol={session.protocol}
            />
          ),
        },
        ...(session.native && !session.remote ? [transfer] : []),
      ];
  return (
    <SettingsDialog
      open
      title={account ? "User settings" : "Mailbox settings"}
      subtitle={account ? primary : session.email}
      icon={account ? <UserRound /> : <Inbox />}
      sections={sections}
      section={
        section === "profile" && !session.native && !session.remote
          ? "connection"
          : section
      }
      onSectionChange={(next) => {
        if (section === "appearance") void flush();
        setSection(next);
      }}
      onOpenChange={(open) => {
        if (!open) void done();
      }}
      footer={<Button onClick={() => void done()}>Done</Button>}
    />
  );
}
