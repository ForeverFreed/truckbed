import "i18next";
import type { enAccount } from "./account";
import type { enAdmin } from "./admin";
import type { defaultNS, resources } from "./index";

declare module "i18next" {
  interface CustomTypeOptions {
    defaultNS: typeof defaultNS;
    // The account and admin strings load with their pages (see `account.ts`, `admin.ts`) but
    // share the namespace.
    resources: { translation: (typeof resources)["en"]["translation"] & typeof enAccount & typeof enAdmin };
  }
}
