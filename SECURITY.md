# Security Policy

## Security Model & Core Guarantees

Because Span bridges local computing environments, MCP servers, and AI workflows, security is treated as a primary architectural constraint:

1. **Loopback-First Binding:** Supervised gateways and OAuth proxies bind strictly to `127.0.0.1` (never `0.0.0.0` by default).
2. **Authenticated Public Exposure:** Public tunnels (`cloudflared`) refuse to launch without OAuth enabled unless the user explicitly opts in via `allow_unauthenticated_tunnel`.
3. **OAuth 2.1 + PKCE (`S256`):** The built-in reverse proxy requires explicit user authorization, CSRF protection, strict redirect URI validation (rejecting CRLF / unsafe schemes), and PKCE code-challenge verification.
4. **Secret Hygiene:** Passcodes and internal keys are written with `0600` permissions on Unix and never logged to console/UI logs or CLI output. Migrating secrets to OS credential stores (Windows Credential Manager, macOS Keychain, Linux Secret Service) is tracked in the [Span roadmap](docs/brainstorming/2026-12-12-span-vision-and-handoff.md).
5. **No Silent System Changes:** Span does not silently install packages, modify global `PATH`, or alter shell profiles without user consent.

## Reporting a Vulnerability

Please **do not** open a public GitHub issue for suspected security vulnerabilities.

Instead, report vulnerabilities privately via GitHub Security Advisories on [`sandikodev/span`](https://github.com/sandikodev/span/security/advisories/new) with:

- A clear description of the vulnerability and affected component (`oauth`, `supervisor`, `platform`, `app`)
- OS / WSL2 / target environment details
- Minimal reproduction steps or proof of concept

We aim to acknowledge reports promptly and coordinate a fix before public disclosure.
