# AGENTS.md; argus

<!-- gen-agents-md v1 managed: begin (regenerate with scripts/gen-agents-md.py) -->
Generated 2026-12-09 from engineering-standards/estate.yml.

**What this is**: All-purpose intelligence platform: world surveillance (OSINT), markets/quant, private-equity back-office, in Rust, dogfooding the estate. Workspace of five members (alertkit, argus-mcp, argus-server, argus-tui, feedkit) at registration (2026-10-29); alertkit and feedkit have since been extracted and published (v0.1.0, 2026-11-09) as separate repos/crates, alongside graphkit, marketdata-kit, and ontokit (also extracted from argus, v0.1.0). The crates.io crate named argus remains an unrelated 0.0.0 placeholder owned by neither the account nor this repo.

| Registry | |
|---|---|
| area | obsv |
| status | support |
| crates.io | none published |
| docs tier | k |

**Canon**: validation ladder and invariants live in engineering-standards/
AGENTS.md; fleet rules in ~/.config/opencode/instructions/; key pattern
in the estate-keys skill. Dogfood before writing: `gh search code --owner WyattAu`.
<!-- gen-agents-md v1 managed: end -->

<!-- hand-authored: preserved on regeneration -->
## Hard rules

- (repo-specific rules; what would break if an agent ignored them?)

## Known traps

- (lessons that cost real debugging time)
<!-- end hand-authored -->
## Where the truth lives

| Concern | File |
|---|---|
| Workspace manifest | `Cargo.toml` |
| Platform config | `argus.toml` |
| Supply-chain policy | `deny.toml` |
| Pattern adoption record | `PATTERN_ADOPTION.md` |
| Member crates | `crates/` |
| Web UI | `web/` |
