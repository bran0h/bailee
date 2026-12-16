# Changelog

All notable changes to bailee. Generated from commit messages with [git-cliff](https://git-cliff.org).

## [0.2.0](https://github.com/bran0h/bailee/releases/tag/v0.2.0) - 2026-12-16

### Features

- **server:** Delete messages older than --max-age ([ec8d9a7](https://github.com/bran0h/bailee/commit/ec8d9a76bb0025f18bc160effc0393fba6c5ebed))
- **server:** Optional TLS for SMTP (STARTTLS and SMTPS) ([202d566](https://github.com/bran0h/bailee/commit/202d566ca63d432da0ca9ee740a7e947102b6481))
- **server:** Webhooks for new messages ([f3509c4](https://github.com/bran0h/bailee/commit/f3509c4daf9fd8570e3cb25a5fdd43fe660c98fb))
- DKIM verification and a spam score ([fe3b038](https://github.com/bran0h/bailee/commit/fe3b03839843ec93ca20fde5605489b7315baf91))
- Helm chart ([83bf164](https://github.com/bran0h/bailee/commit/83bf1643075e07f000360c52fbbd9618ae22b632))

### Bug fixes

- **server:** No ANSI colors in logs when output is not a terminal ([711684a](https://github.com/bran0h/bailee/commit/711684a23837c82175a3fb5268480df6148f82e1))
- **chart:** Move license to an annotation ([ec5b4bf](https://github.com/bran0h/bailee/commit/ec5b4bf0666e444dfd834f68e380ddb07fe25e97))

### Performance

- **server:** Index messages in one BTreeMap ordered by id ([02b196b](https://github.com/bran0h/bailee/commit/02b196b7fe26ab5c8da5993512c79041ef3bb4a4))
- **server:** Don't keep oversized buffers for stored messages ([d403243](https://github.com/bran0h/bailee/commit/d4032433a9c200fc10c4eedb1a67215fd3493bdc))
- **server:** Borrow message bodies when building MailHog JSON ([ae8e26f](https://github.com/bran0h/bailee/commit/ae8e26f064c494dff8e8d57f7c39367cda842688))
- Benchmark against MailHog ([65a5373](https://github.com/bran0h/bailee/commit/65a5373f4b0ca72d0539f1308e065bd4dabadee2))

### Documentation

- Add the brew trust step to the Homebrew instructions ([89f3332](https://github.com/bran0h/bailee/commit/89f333291643b915b75a37a3701f588e6c558c51))
- Testcontainers examples ([783eff7](https://github.com/bran0h/bailee/commit/783eff77d0af8d9a1edd66b4bcf30be92106e6ad))
- Screenshots, benchmark and the new features in the README ([8cac961](https://github.com/bran0h/bailee/commit/8cac961f5c5c36e168dba6df4c16e79c45482447))
- Update the changelog ([a4771aa](https://github.com/bran0h/bailee/commit/a4771aa5e3bfadeedfb57ee4b8c6fa52ba49241b))

### Build and CI

- Changelog and release notes with git-cliff ([e07a1ba](https://github.com/bran0h/bailee/commit/e07a1ba5fc30c187c1c09672d726dfbeefcb6377))

## [0.1.0](https://github.com/bran0h/bailee/releases/tag/v0.1.0) - 2026-12-16

### Features

- Initial bailee mail catcher ([073d78f](https://github.com/bran0h/bailee/commit/073d78f9d57a2c7ac166a9ded16342bd628a7e7d))
- **server:** Persist messages to disk with --storage ([e7c9b83](https://github.com/bran0h/bailee/commit/e7c9b8395d6b79e5292df5148bef49f86baf6e0e))
- **server:** Expose Prometheus metrics at /metrics ([2c87094](https://github.com/bran0h/bailee/commit/2c8709403fbedc8893d7c9033a496e5a38d61b16))
- **api:** Add MailHog-compatible v1/v2 API ([74391fa](https://github.com/bran0h/bailee/commit/74391fa2b11f115da1f3d39127beb51a299893a9))
- **api:** Add wait-for-message, link and code extraction endpoints ([d063c0a](https://github.com/bran0h/bailee/commit/d063c0aa78175d158072bad2a5736d71a68f1f64))
- **server:** Release messages to upstream SMTP relays ([3a615c6](https://github.com/bran0h/bailee/commit/3a615c6b5f517081b1f021a78bef23bd190ba87a))
- **api:** Add mailbox grouping and bulk actions ([89f03b1](https://github.com/bran0h/bailee/commit/89f03b12837ab7d5c8623e96ad4acc642930a8ad))
- **api:** Add link and image checker ([c128a91](https://github.com/bran0h/bailee/commit/c128a91e32a34b6244fef8b17642e8d0bc0ad04a))
- **api:** Add dark-mode preview, HTML source and attached-email import ([03d26ae](https://github.com/bran0h/bailee/commit/03d26ae01da29326e9cb440d9dc1807f2f3f6e64))
- **server:** Add optional basic auth and /healthz ([d3ec212](https://github.com/bran0h/bailee/commit/d3ec21220df604ae68b707a1e9f458b21e08ee4a))
- **ui:** Add mailbox sidebar and multi-select bulk actions ([fe44b48](https://github.com/bran0h/bailee/commit/fe44b483c6e9230c0b4960529a69c641662b48ad))
- **ui:** Add release popover, dark-mode preview and attached emails ([de42658](https://github.com/bran0h/bailee/commit/de426589594048a5b1aaf6a2055719951925adcf))
- **ui:** Add Check tab for email quality ([779e6f7](https://github.com/bran0h/bailee/commit/779e6f718c4b1629a410af3564d26a4bbbb87859))
- **server:** Warn at startup when the web UI is not embedded ([83ca649](https://github.com/bran0h/bailee/commit/83ca649084166e3403b7a5e4875c1e1101986229))
- **server:** Add MCP server at /mcp ([6041476](https://github.com/bran0h/bailee/commit/60414767c3e92acf2664466ab609bb8a7c748847))

### Bug fixes

- **api:** Accept ?download=1 on the raw message endpoint ([bc317c8](https://github.com/bran0h/bailee/commit/bc317c888afa66a2feab189e7d1362b875d8bec5))
- **server:** Report has_text only for real text/plain parts ([2db7bd7](https://github.com/bran0h/bailee/commit/2db7bd7263491c51029aa65a1b90e007f60e9cf5))

### Documentation

- Document installation, test helpers, MailHog compatibility and configuration ([5bd3279](https://github.com/bran0h/bailee/commit/5bd3279caebdcde96d368fe2ec12ac8ad3236b18))
- Document the MCP server ([0033753](https://github.com/bran0h/bailee/commit/00337539fed7632976c6aa6f4336ce3da122f3fa))

### Refactoring

- Address clippy lints ([ee60211](https://github.com/bran0h/bailee/commit/ee60211248ea8e54d219729fefdce72dba1c89b5))
- **server:** Share message lookup helpers ([3400f4a](https://github.com/bran0h/bailee/commit/3400f4aa3cc3324bf80b4cb1f08c39027334fc36))

### Build and CI

- Add CI workflow ([a4a3df0](https://github.com/bran0h/bailee/commit/a4a3df021be673932b318cf289b856be703aafd2))
- **docker:** Ship CA certificates and add a release Dockerfile ([aad2aeb](https://github.com/bran0h/bailee/commit/aad2aeb290bd7be012d523e2ac1c959db768104c))
- Add release workflow with binaries, Docker image and Homebrew formula ([4199096](https://github.com/bran0h/bailee/commit/41990969ea5f514042df9bfa33b091df1c30f5a8))
- Add check and smoke make targets ([458c47e](https://github.com/bran0h/bailee/commit/458c47e6ef817ee9a95da9f769540ca0d945bb7b))

