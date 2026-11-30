# Synthetic vault template (QA fixture)

A stand-in for `resources/vault-template/` (staged from the owner's vault by
`scripts/rust/build-installer.ps1`, never committed). Same layout and the three vault
markers (`VAULT_MARKERS`), invented `[демо]` contents, a Cyrillic folder and a
`.ps1` with a UTF-8 BOM. Used by `desk-app/tests/vault_create_task.rs`, which
also adds the template's empty folders (git keeps no empty folders).
