# Reporting a vulnerability

Use GitHub’s [private vulnerability report](https://github.com/nethercore-systems/nethercore-ax/security/advisories/new), not a public issue or pull request. Include the affected commit, what crossed the trust boundary, the impact and the smallest safe example. Omit credentials and private data.

Relevant boundaries include cartridge parsing, decompression and execution; Luau sandbox escapes or unauthorized host capabilities; and malicious peer input that compromises a session or exhausts host resources.

Nethercore AX is in early development. There are no supported release branches or qualified sandbox guarantees. Report findings against the current development code; do not run untrusted cartridges on the assumption that the planned safeguards are in place.
