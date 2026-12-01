import type { ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Page } from "@/components/Page";

/** A page of the Server area: breadcrumb back to the area (the page list on phones). */
export function ServerPage({ title, actions, children }: { title: string; actions?: ReactNode; children: ReactNode }) {
  const { t } = useTranslation();
  return (
    <Page title={title} actions={actions} crumbs={[{ label: t("nav.server"), to: "/admin" }]}>
      {children}
    </Page>
  );
}
