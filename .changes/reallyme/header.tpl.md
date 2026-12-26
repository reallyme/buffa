# ReallyMe Buffa changelog

This is the release history of the fork maintained by ReallyMe Technologies Limited.
Upstream release history remains in [CHANGELOG.md](CHANGELOG.md).

Versioning is independent of upstream. Compatible updates increment the patch version; breaking changes increment the minor version while the major version is zero.

Release 0.1.3 is an explicit exception to patch compatibility: it raises the MSRV to Rust 1.100, changes external integration lines, and removes ordinary owned-view wrappers for messages that opt into cleanup. Its Breaking changes section records the required migration.

Releases 0.1.6 and 0.1.7 also include compatibility exceptions. Review their migration notes before updating generated code.
