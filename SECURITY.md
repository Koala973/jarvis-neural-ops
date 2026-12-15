# Security policy

## Reporting a vulnerability

Use [GitHub private vulnerability reporting](https://github.com/Koala973/jarvis-neural-ops/security/advisories/new) for this repository. If the private form is unavailable, open a public issue asking the maintainer to enable a private channel. Keep the technical details private until coordinated disclosure.

Include the affected tag or commit, OS and architecture, privileges required, impact, minimal reproduction with synthetic data and any suggested fix. Remove credentials, account names, local paths, boot links, cookies, transcripts and memory dumps. Revoke exposed credentials promptly. Report against the latest available release when possible and identify older affected builds.

## Trust boundaries

The cockpit handles user interaction. The daemon can perform privileged system operations. Use a standard account for routine checks, review elevation requests and decline unexpected changes. An attacker already controlling your account or an administrator can interfere with local processes and data.

### Four SOUL safeguards

1. **Scope checks.** Local checks evaluate input length, task scope, prohibited instructions and relevant conversation history before a model call.
2. **Instruction priority.** The built-in system prompt defines the PC operations role. A filtered style preference has lower priority. Treat model output and tool data as untrusted.
3. **Data and request limits.** Redaction filters known secrets from prompts, tool summaries and responses. The cloud call budget is 15 requests in a rolling 60-second window per process. Redaction can miss personal data. Review provider policies before sending diagnostics or audio.
4. **Execution controls.** Model proposals go through typed tools. Writes requiring approval wait for a user decision. Review the target and expected change, especially for cleanup and elevation. Prompt filtering alone cannot authorize an action.

### Computer Use

Windows desktop operations are restricted to allowlisted targets and actions. Inspect the approval card after the read-only probe. The executor rechecks target identity and relevant control state for drift. If the window or state changes, request a fresh probe and approval. A rollback entry covers only the operations it records. Keep backups before deleting files.

### Local UI and storage

- A loopback UI exchanges a single-use **Boot Nonce** for an HttpOnly, SameSite=Strict cookie. The cookie name includes the listening port to distinguish concurrent sessions. Browsers can send cookies across ports on the same host. Session validation, origin checks and the RPC token provide additional protection. Never share launch URLs or expose the UI through a public proxy.
- Windows uses **DPAPI** to bind stored credentials and integrity keys to a user. On Unix, require owner-only permissions (`0o600`) for secret files and restrict their parent directory. File permissions alone provide no encryption. Verify permissions on each platform before storing live credentials.
- Ledger state and AI history each use a single-file envelope containing the payload and an **HMAC-SHA256** signature. Atomic replacement keeps the payload and signature together. Authentication can detect modification when the key is protected. It does not conceal the contents or prevent replay of an older valid file. Preserve untrusted files for private investigation and avoid restoring from unverifiable state.

### Solution D · Optional relay gateway

Keep upstream provider credentials and the administrative key on the gateway host. Issue a distinct revocable client token per user. Use HTTPS for remote access, restrict administrative routes and configure a model allowlist, per-client request limits and daily quotas. Accounting happens after completion, so the final request can exceed a quota. Revocation blocks new requests. In-flight traffic may still complete.

The relay and upstream provider can process submitted content. Only use services you trust. See the [deployment guide](gateway/README.md) for server configuration.

## Release integrity

Download assets and `SHA256SUMS.txt` from the [official releases](https://github.com/Koala973/jarvis-neural-ops/releases). Compare the full digest before opening. A checksum from the same channel cannot establish publisher identity if that channel is compromised. macOS packages use ad-hoc code signing without Developer ID or Apple notarization.
