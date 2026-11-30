// Typed client for the MyFlix API. Types come from src/schema.d.ts, which is generated
// from openapi.json by `dev/mf codegen`; CI fails if either is stale.
import createFetchClient, { type ClientOptions } from "openapi-fetch";
import type { components, paths } from "./schema";

export type { components, paths };
export type ServerInfo = components["schemas"]["ServerInfo"];
export type ApiErrorBody = components["schemas"]["ApiErrorBody"];

/** Create a client. `baseUrl` is the server origin, e.g. `https://media.example.com`; omit it in the browser to talk to the origin that served the UI. */
export function createClient(options: ClientOptions = {}) {
  return createFetchClient<paths>(options);
}

export type MyFlixClient = ReturnType<typeof createClient>;
