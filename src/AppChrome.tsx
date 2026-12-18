import type { ReactNode } from "react";
import { SearchField } from "glass-ux/input";
import { Button } from "glass-ux/button";
import {
  CalendarDays,
  ChevronLeft,
  ContactRound,
  Mail,
  Palette,
  PanelLeft,
  Settings,
} from "lucide-react";
import { MailLogo } from "./MailLogo";
import type { Kind } from "./organizerData";

const apps = {
  mail: { name: "Mail", Icon: Mail },
  event: { name: "Calendar", Icon: CalendarDays },
  contact: { name: "Contacts", Icon: ContactRound },
};
type App = keyof typeof apps;

export function IconButton({
  name,
  onClick,
  children,
  disabled,
}: {
  name: string;
  onClick: () => void;
  children: ReactNode;
  disabled?: boolean;
}) {
  return (
    <Button
      className="icon"
      variant="ghost"
      size="sm"
      aria-label={name}
      disabled={disabled}
      onClick={onClick}
      icon={children}
    />
  );
}

export function AppBar({
  app,
  account,
  appearance,
  children,
}: {
  app: App;
  account: ReactNode;
  appearance: () => void;
  children?: ReactNode;
}) {
  const { name, Icon } = apps[app];
  return (
    <header className="mail-top">
      <div className="brand">
        {app === "mail" ? (
          <MailLogo />
        ) : (
          <Icon className="mail-logo app-mark" aria-hidden />
        )}
        <span>
          Glass <b>{name}</b>
        </span>
      </div>
      <div className="top-tools">
        {children}
        <IconButton name="Appearance" onClick={appearance}>
          <Palette />
        </IconButton>
        {account}
      </div>
    </header>
  );
}

export function DrawerTools({
  app,
  hide,
  desktop,
  phone,
  open,
  settings,
  children,
}: {
  app: App;
  hide: () => void;
  desktop: boolean;
  phone: boolean;
  open: (tool?: Kind) => void;
  settings: () => void;
  children?: ReactNode;
}) {
  const label =
    app === "mail" ? "Mailboxes" : app === "event" ? "Upcoming" : "Lists";
  return (
    <div className="nav-tools">
      <IconButton
        name={desktop ? "Hide sidebar" : "Close " + label.toLowerCase()}
        onClick={hide}
      >
        {phone ? <ChevronLeft /> : <PanelLeft />}
      </IconButton>
      {phone && <strong>{label}</strong>}
      <div className="top-tools">
        {children}
        {(["mail", "event", "contact"] as const).map((key) => {
          if (key === app) return null;
          const { name, Icon } = apps[key];
          return (
            <IconButton
              key={key}
              name={name}
              onClick={() => open(key === "mail" ? undefined : key)}
            >
              <Icon />
            </IconButton>
          );
        })}
        <IconButton
          name={(app === "mail" ? "User" : apps[app].name) + " settings"}
          onClick={settings}
        >
          <Settings />
        </IconButton>
      </div>
    </div>
  );
}

export function ListSearch({
  label,
  value,
  change,
  submit,
  leading,
  trailing,
}: {
  label: string;
  value: string;
  change: (value: string) => void;
  submit?: () => void;
  leading?: ReactNode;
  trailing?: ReactNode;
}) {
  return (
    <div className="search-line">
      {leading}
      <form
        className="search"
        onSubmit={(e) => {
          e.preventDefault();
          submit?.();
        }}
      >
        <SearchField
          aria-label={label}
          placeholder="Search"
          value={value}
          onClear={() => change("")}
          onChange={(e) => change(e.target.value)}
        />
      </form>
      {trailing}
    </div>
  );
}
