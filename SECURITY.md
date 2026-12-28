# Reporting a security issue

Use [GitHub private vulnerability reporting](https://github.com/somethingxdev/Ferry/security/advisories/new).
Include the affected release, platform, impact and steps to reproduce with synthetic data.
If private reporting is unavailable, contact the maintainer privately before sharing details.

Never send passwords, verification codes, developer tokens, signing keys, provisioning profiles, Apple IDs, device identifiers, pairing records, vault files, IPA files or raw logs.

Only the latest beta is maintained. Check the SHA-256 of your download against the release notes. The Windows build is unsigned and the macOS build is ad hoc signed. Neither build contains CoreADI. Ferry asks before downloading it from the third-party host `sharebin.eu` and verifies the pinned SHA-256 before saving it.
