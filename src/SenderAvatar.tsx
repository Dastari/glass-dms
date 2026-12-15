import { Avatar } from "glass-ux/avatar";

export function SenderAvatar({
  name,
  size,
  brand,
}: {
  name: string;
  size: "lg" | "xl";
  brand?: string | null;
}) {
  const src =
    brand && /^iVBORw0KGgo[A-Za-z0-9+/]+=*$/.test(brand)
      ? `data:image/png;base64,${brand}`
      : undefined;
  return <Avatar name={name} size={size} src={src} decorative />;
}
