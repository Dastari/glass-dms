import { AppearanceSettings } from "glass-ux/appearance-settings";
import { Dialog } from "glass-ux/dialog";
import { Button } from "glass-ux/button";

export default function Appearance({ close }: { close: () => void }) {
  return (
    <Dialog.Root
      open
      onOpenChange={(open) => {
        if (!open) close();
      }}
    >
      <Dialog.Popup size="lg">
        <Dialog.Header title="Appearance" close />
        <Dialog.Body>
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
        </Dialog.Body>
        <Dialog.Footer>
          <Button onClick={close}>Done</Button>
        </Dialog.Footer>
      </Dialog.Popup>
    </Dialog.Root>
  );
}
