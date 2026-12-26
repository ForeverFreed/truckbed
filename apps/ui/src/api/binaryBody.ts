/**
 * Request options that send `body` exactly as it is: an upload such as a picture or a plugin, or
 * what a plugin's page sends to its own routes. The contract marks such bodies `format: binary`
 * with no JSON type, so the generated body type accepts each of these, and the serializer hands
 * it to `fetch` untouched.
 */
export function binaryBody(body: Blob | ArrayBuffer | string, contentType = typeOf(body)) {
  return {
    body,
    bodySerializer: (body: unknown) => body,
    headers: { "Content-Type": contentType },
  };
}

/** The content type of a body whose sender doesn't name one. */
function typeOf(body: Blob | ArrayBuffer | string): string {
  if (typeof body === "string") return "text/plain;charset=utf-8";
  return (body instanceof Blob && body.type) || "application/octet-stream";
}
