# Security Policy

This repository (`reallyme/buffa`) is maintained by **ReallyMe Technologies Limited** as an independent security-hardened fork of [Buffa](https://github.com/anthropics/buffa).

## Reporting Security Issues

Please report suspected vulnerabilities in `reallyme/buffa` privately through GitHub Private Vulnerability Reporting:

- <https://github.com/reallyme/buffa/security/advisories/new>

Please do **not** open public GitHub issues for undisclosed security vulnerabilities, and do **not** submit ReallyMe-fork-specific vulnerabilities to Anthropic's HackerOne program.

When reporting a vulnerability, please include:

- The affected crate(s) and version(s) (e.g., `reallyme-buffa 0.1.5`)
- The enabled Cargo features (e.g., `zeroize`, `json`, `text`, `views`, `reflect`)
- A minimal reproduction case or proof-of-concept input
- Impact assessment (e.g., secret retention in memory, redaction leak, DoS / stack overflow / unbounded allocation, code injection)

If a reported issue also affects upstream `anthropics/buffa`, ReallyMe will coordinate disclosure with upstream once the issue is triaged.

## Supported Versions

Security fixes are released on the latest `reallyme-buffa` minor/patch version on `main`. Consumers should upgrade all `reallyme-buffa*` runtime and codegen packages together and regenerate schemas when codegen changes are included.
