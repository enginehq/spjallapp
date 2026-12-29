// LiveKit's worker plays what the server says is not encrypted as it is. The server must have no
// say in that, so the worker is told that everything is encrypted, whatever comes in. What is not
// is then thrown away, because it cannot be decrypted.

interface Said {
  kind?: unknown;
  data?: Record<string, unknown>;
}

/** A message to the worker, with everything encrypted. */
export function sealed<T>(message: T): T {
  const { kind, data } = message as Said;
  if (!data) return message;
  switch (kind) {
    case "enable":
      return { ...message, data: { ...data, enabled: true } };
    case "decode":
    case "setEncrypted":
    case "updateCodec":
      return { ...message, data: { ...data, encrypted: true } };
    default:
      return message;
  }
}
