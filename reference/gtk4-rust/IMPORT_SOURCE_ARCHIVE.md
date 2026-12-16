# GTK source archive import

The user supplied the current GTK4/Rust source as `finalprompt(1).zip` in the ChatGPT handoff. The full archive has not been verified as committed to this branch.

Before implementation, attach that ZIP to Arena AI and extract it here as a read-only reference. Preserve its existing directory structure. Do not substitute the older `latest-2026-12-16` prototype for the supplied archive.

Once the archive is extracted, update this file with:
- Source archive SHA-256.
- Extraction commit.
- Number of files imported.
- List of omitted files, if any.
- Verification that Cargo manifests, Rust source, packaging scripts, tests, and documentation are present.

The migration brief is at repository root: `QT6_MIGRATION_BRIEF.md`.