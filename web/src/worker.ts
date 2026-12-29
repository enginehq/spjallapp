// Encrypts and decrypts, away from the page. This is LiveKit's worker with one rule put before it:
// see sealed.ts.
import "livekit-client/e2ee-worker";
import { sealed } from "./sealed.ts";

interface Scope {
  onmessage: ((event: { data: unknown }) => void) | null;
  onrtctransform?: ((event: { transformer: object }) => void) | null;
}

const scope = self as unknown as Scope;

const message = scope.onmessage;
if (!message) throw new Error("the worker has changed");
scope.onmessage = (event) => message({ data: sealed(event.data) });

// Firefox and Safari hand over the pictures and the sound this way.
const transform = scope.onrtctransform;
if (transform) {
  scope.onrtctransform = (event) => {
    const { readable, writable, options } = event.transformer as Record<string, object>;
    transform({ transformer: { readable, writable, options: { ...options, encrypted: true } } });
  };
}
