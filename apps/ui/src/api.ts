import { createClient } from "@myflix/api-client";

/** The shared API client. The UI is served by the server it talks to, so same origin. */
export const api = createClient();
