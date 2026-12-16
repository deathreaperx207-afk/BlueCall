# GTK source archive import record

- Source archive: `bluecall-afterfix.zip` from `qt6-migration-prep`.
- SHA-256: `38b36fd2e9d830c7e405daa31cc013e56d37fab7297ef5988313d1c72c2842b9`
- Archive validation: `unzip -t` passed.
- Imported files: 184 (complete project tree plus screenshot assets).
- Inventory: [`IMPORT_FILE_INVENTORY.txt`](IMPORT_FILE_INVENTORY.txt).
- Project root: this directory, unpacked from the archive's `bluecall/` directory; the archive's `shots/` tree is preserved under `shots/`.
- Cargo manifests: `Cargo.toml` and `Cargo.lock` are present.
- Rust source, tests, docs, scripts, packaging configuration, icons and screenshots are present.
- Omitted: archive-root prebuilt `bluecall-0.1.0-1.fc45.x86_64.rpm` only; it is a generated binary package, not source. No source files or screenshots were omitted.
- Generated build directories/caches: none were included in the archive.

The source tree is preserved unchanged as a GTK reference. This import record and inventory are additional provenance files.
