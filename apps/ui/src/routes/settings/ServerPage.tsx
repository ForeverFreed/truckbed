import type { ReactNode } from "react";
import { Page } from "@/components/Page";

/** A page of the Server area. On phones, SettingsArea adds the way back to the page list. */
export function ServerPage({ title, actions, children }: { title: string; actions?: ReactNode; children: ReactNode }) {
  return (
    <Page title={title} actions={actions}>
      {children}
    </Page>
  );
}
