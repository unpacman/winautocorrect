# Security policy
Threat model: untrusted dictionary updates, import files, MCP clients, and other local processes. Controls: signed + hashed updates,
bounded parsers (fuzz/property tested), atomic writes, token-gated loopback MCP, protected agent tool surface, backups, zero telemetry.
Known gaps: Windows runtime unverified on real hardware; local processes can still connect to the loopback one-shot listener
(they cannot do anything without the session token). Report vulnerabilities privately to the maintainers (add contact before publishing).
