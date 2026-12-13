// X offers a passkey this window can't answer and waits for it. Hiding WebAuthn from the page makes X ask for the
// password instead. This file runs before the page's own scripts, in the page's own world (contextIsolation is off).
delete window.PublicKeyCredential;
const refuse = () => Promise.reject(new DOMException("Passkeys are not available in this window.", "NotAllowedError"));
if (navigator.credentials) {
  Object.defineProperty(navigator.credentials, "get", { value: refuse });
  Object.defineProperty(navigator.credentials, "create", { value: refuse });
}
