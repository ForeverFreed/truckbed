import "i18next";
import type { enAccount } from "./account";
import type { enAdmin } from "./admin";
import type { defaultNS, resources } from "./index";
import type { enLanguages } from "./languages";
import type { enMatch } from "./match";
import type { enThemes } from "./themes";

declare module "i18next" {
  interface CustomTypeOptions {
    defaultNS: typeof defaultNS;
    // The account, admin, theme, language and Fix match strings load with their pages (see `account.ts`,
    // `admin.ts`, `themes.ts`, `languages.ts`, `match.ts`) but
    // share the namespace, so the types accept their keys everywhere. The lint's
    // `scripts/check-i18n-bundles.mjs` fails a module that uses one without importing its bundle.
    resources: {
      translation: (typeof resources)["en"]["translation"] & typeof enAccount & typeof enAdmin & typeof enThemes & typeof enLanguages & typeof enMatch;
    };
  }
}
