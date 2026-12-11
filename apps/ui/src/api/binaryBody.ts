/**
 * Request options that send `file` as the body exactly as it is: an upload such as a picture or
 * a plugin. The contract marks such bodies `format: binary` with no JSON type, so the generated
 * body type accepts the `Blob`, and the serializer hands it to `fetch` untouched.
 */
export function binaryBody(file: Blob, contentType = file.type || "application/octet-stream") {
  return {
    body: file,
    bodySerializer: (body: unknown) => body,
    headers: { "Content-Type": contentType },
  };
}
