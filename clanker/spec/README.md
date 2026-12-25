# Clanker Office Specification (Rust v2 / RIIR)

This directory is the complete visual, behavioral, protocol, and architectural
specification for **Clanker Office**, captured from the C/Raylib reference
implementation (`dynamic-linking`, commit `2b277fb`) so the Rust v2 rewrite
preserves the exact look, feel, and workflows while natively supporting
**Multi-Floor Live Offices**, **Wake-on-Demand / Auto-Sleep (`Zzz`)**, and
**Pluggable Machines** from day one.

## Documents

0. **[Interactive Visual Reference (HTML)](visual-reference.html)** (`screenshots/`):
   Browsable gallery of all 353 pixel-perfect reference screenshots across all
   screens, modals, tabs, lighting modes, and 3 CRT themes (with theme swatches,
   theme filter pills, search filter, and keyboard lightbox).
1. **[UI Visual Catalog & Screenshot Suite](ui-catalog.md)** (`screenshots/`):
   Exact appearance, layout, controls, colors/theme tokens, scrollbars,
   tooltips, focus rules, and keyboard shortcuts for every Office screen and
   modal, backed by verified screenshots.
2. **[Backend, 5 Harnesses, MCP Server & Persistence](backend-and-mcp.md)**:
   Exact CLI spawn arguments, wire protocols (`claude`, `pi`, `codex`, `agy`,
   `copilot`), MCP HTTP server schemas and field-specific validation errors,
   Away/failover team-lead mechanics, retention rules, browser review
   integration, voice capture, and on-disk JSON formats.
3. **[Room Layout, Simulation, Pixel-Art Assets, Themes & SFX](room-sim-assets.md)**:
   Exact 30x16 tile geometry, prop footprints/zones, sprite sheets and
   animation frame tables, employee simulation and pathfinding, day/night
   cycle, all 3 JSON CRT themes, and synthesized SFX cues.
4. **[Rust v2 Architecture Addendum](v2-architecture.md)**:
   Repository and Nix (`flake-parts` + `rust-flake`) requirements, crate
   structure, Multi-Floor Live Offices + Pixel-Art Elevator + Auto-Sleep
   (`Zzz`), and the tightened 30x16 room layout with 6 bottom-row Pluggable
   Machine bays.
5. **[Worker Implementation Prompt](prompt.txt)**:
   Copy-pasteable prompt for launching a Claude Opus worker to implement Rust
   v2 end-to-end with a mandatory Xvfb screenshot visual-parity verification
   loop against `screenshots/`.
