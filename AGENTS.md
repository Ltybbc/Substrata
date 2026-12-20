# Substrata Development Guidelines

## Mandatory Localization Rule (100% i18n Coverage)

**All user-facing strings on all future development stages MUST be added exclusively through the centralized `i18n` modules simultaneously for both `en` and `ru`.**

Never hardcode visible text, menu labels, tooltips, `aria-label` attributes, placeholders, toast messages, preset/mode names, or UI-facing error messages directly in Rust handlers or `.svelte` / `.ts` files.

### Rust (`crates/shared-protocol/src/i18n.rs`)
1. Add a new variant to `pub enum TextKey` and register it in `ALL_TEXT_KEYS`.
2. Add both English and Russian translations in the exhaustive `match` inside `tr(locale: AppLocale, key: TextKey) -> &'static str`.
3. Use `tr(locale, TextKey::...)` or `tr_format(locale, TextKey::..., &[...])` everywhere (tray menu, `core-daemon`, `renderer-native`, `src-tauri`).
4. Run `cargo test --workspace` to verify exhaustive coverage and non-empty strings.

### Frontend (`apps/control-center/src/lib/i18n/`)
1. Add the key and English reference string to `apps/control-center/src/lib/i18n/en.ts`.
2. Add the matching Russian translation to `apps/control-center/src/lib/i18n/ru.ts` (strictly typed against `TranslationSchema = DeepStringify<typeof en>`).
3. Reference the string in Svelte/TS via `t('section.key', params?)`.
4. Run `npm run check` in `apps/control-center` (which executes `scripts/check-i18n.mjs` + `svelte-check`) to verify key parity, non-empty values, and placeholder consistency.

## Mandatory Isolated Crate Verification (No Feature Unification Surprises)

After every development stage, in addition to `cargo check --workspace`, you MUST run isolated `cargo check -p` for every workspace crate individually to catch missing crate-level Cargo/Windows features hidden by workspace feature unification:

```powershell
cargo check -p shared-protocol
cargo check -p audio-engine
cargo check -p renderer-native
cargo check -p core-daemon
```

Do not consider a stage complete until all 4 isolated checks and `cargo build --workspace` pass cleanly.
