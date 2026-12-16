# Source archive import record

- Archive supplied in repository: `bluecall-afterfix.zip`
- Archive SHA-256: `38b36fd2e9d830c7e405daa31cc013e56d37fab7297ef5988313d1c72c2842b9`
- ZIP integrity check: passed (`testzip` returned no corrupt member)
- Archive entries: 185 total; source and screenshot files imported: 184 (inventory includes these files)
- Original project entries under `bluecall/` were extracted without changing their relative paths into this directory.
- Supplemental archive-root `shots/` entries were placed under `reference/gtk4-rust/shots/` so the screenshot tree is retained with the project.
- Excluded archive-root `bluecall-0.1.0-1.fc45.x86_64.rpm`: prebuilt RPM artifact, not source; the RPM spec and packaging sources are preserved.
- Generated build/cache/temp files: none were present in the archive.

The complete extracted file list and byte sizes are recorded in `SOURCE_FILE_INVENTORY.tsv`.
