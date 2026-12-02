import "i18next";
import type { enAccount } from "./account";
import type { defaultNS, resources } from "./index";

declare module "i18next" {
  interface CustomTypeOptions {
    defaultNS: typeof defaultNS;
    // The account strings load with the account pages (see `account.ts`) but share the namespace.
    resources: { translation: (typeof resources)["en"]["translation"] & typeof enAccount };
  }
}
