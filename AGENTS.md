# AGENTS.md

Guidance for AI agents working in this repository.

Seelen UI is a customizable Windows desktop environment built with:

- Rust + Tauri (backend)
- TypeScript + React/Preact (frontend)
- A monorepo layout with shared libs under `libs/`

## Read First (Non-Negotiable)

Build speed / safety:

- DO NOT use `cargo build --release` for testing, type-checking, or local iteration.
- Prefer `cargo check` for fast Rust validation.
- Use `cargo build` (debug) only when you need a binary.

Translations:

- DO NOT run `just translate` during active development.
- Add translations manually while iterating; run the translate command only right before a final commit.
- NEVER touch non-English i18n files (no adding, editing, translating or deleting keys). Only edit `en` entries /
  `en.yml`; every other language is handled exclusively by `just translate`.

Backward compatibility:

- NEVER introduce nor recommend breaking changes to the app's API: serialized types (`libs/core` types, TS bindings),
  commands, events, settings/resource files and stored state (e.g. renaming or removing fields, changing a field type in
  an incompatible way). Prefer compatible alternatives: keep the field name, `#[serde(alias)]`, or accept the old format
  on deserialization and upgrade it on the next save.
- If a breaking change is truly unavoidable, keep it minimal and document it under `### breaking changes` in
  `changelog.md`.

Rust locking order (avoid deadlocks):

1. CLI locks
2. DATA locks
3. EVENT locks

Rust mutexes:

- ALWAYS use `TracedMutex` (`src/background/utils/lock_free/traced_mutex.rs`, imported as
  `crate::utils::lock_free::TracedMutex`) in the main binary. Never use `parking_lot::Mutex` or `std::sync::Mutex`. It
  panics with the full chain on deadlocks (same-thread relock or cross-thread cycles) and after a hard timeout on hangs,
  instead of freezing the app.
- Never hold a guard across an unbounded wait (dialogs, user input, network): copy what you need, release it, and lock
  again afterwards; the hard timeout would crash the app. Serialize such waits with a queue/channel instead.
- Never hold a `TracedMutex` guard across an `.await`.

Backend architecture rules:

- System modules in `src/background/system_modules/` MUST follow the OS-agnostic pattern documented in
  `src/background/system_modules/mod.rs` (lazy init + lazy tauri registration, OS code only behind the module trait).
- Business logic must NOT call `emit_to_webviews` directly.
- Never write `#[tauri::command]` by hand. Commands are declared once in `libs/core/src/handlers/commands.rs`
  (`slu_commands_declaration!`) and their Tauri wrappers are generated at compile time; implement the handler body as a
  plain `impl crate::tauri_handlers::Handlers { pub fn your_command(...) { ... } }` block.
- User over system: when the same resource exists both per-user and system-wide (start menu shortcuts, folders, registry
  keys `HKCU` vs `HKLM`, settings, etc.), always prefer the user one; the system one is only a fallback.

WinRT / COM safety:

- For WinRT objects with event subscriptions, use wrapper structs with `Drop` for automatic unregistration.
- Windows-rs clones `TypedEventHandler` internally: store tokens, not handlers.

Design (see `documentation/design-system.md` before touching any UI/styles):

- Simple as possible: flat design, standard `data-skin` components, tokens only (`--slu-std-*`, `--color-*`,
  `--system-accent-*`, `--spacing-*`, `--shadow-*`, `--radius-*`), automatic light/dark via tokens. Nested rounded
  corners must be concentric (inner radius = outer radius - padding).
- Accent ALWAYS = the user's Windows accent (`--system-accent-*` / `--slu-std-ui-*`). The color hue scales (red, green,
  blue…) are only for indicators that convey meaning (error, warning, success, info), never for accent or decoration.
- Widget visuals live in the default theme (`src/static/themes/default/`), not in components, so users can mod them.
- No framing `border` (flat): separate with spacing and surface tone; dividers only when needed, 1px in
  `--slu-std-fg-muted-color`. `outline` is reserved for focus and state indicators (focus ring, active/selected item,
  drag & drop target, field error), never decoration.
- Never redesign, add decorative effects, or invent one-off control styles unless the maintainers explicitly ask.
- Colors are never hardcoded and never derived with ad-hoc alphas (use the `--slu-std-ui-*-overlay` vars). Status hues:
  error = red, warning = yellow, success = green, info = blue. The font is always the system font (no monospace).
  De-emphasize text with `--slu-std-fg-*` tokens, never `opacity`. Text on accent backgrounds uses
  `--slu-std-ui-fg-color`.
- UX comes first: rules may only be broken for a functional need (legibility, state feedback, affordance), never for
  looks. Translucency is only allowed on the toolbar, dock (and its preview) and the window manager stack bar.

## Common Commands

Project commands are run with [just](https://github.com/casey/just) (`justfile`, `just` lists every recipe).
`package.json` only keeps the JS-specific scripts (`build:ui`, `build:lib`, `test`, `type-check`).

Initial setup:

```bash
npm install && just dev
```

Dev / build:

- `just dev` - Build the background and run the app in dev mode (UI with hot reload)
- `npm run build:ui` - Build UI bundles
- `cargo check` - Fast Rust type check
- `cargo build` - Debug build

Quality:

- `just fmt` - Format with dprint (`dprint.json`) + rustfmt (`just fmt-check` to verify)
- `just lint` - oxlint (`.oxlintrc.json`) + clippy
- `just check` - TS/Svelte type check (`npm run type-check`) + `cargo check`
- `just test` - JS tests (`npm test`) + `cargo test`

Other:

- `just translate` - Translate i18n files (see Translations above)
- `just version-start <version>` / `just version-finish` - Release flow
- `just tauri-update` - Update the tauri dependencies (npm + cargo)

Core library (`libs/core`):

- `npm run build` - Regenerate bindings + build the JS package (`dist/`)
- `npm run build:rs` - Regenerate Rust -> TypeScript bindings
- `npm run build:js` - Build the JS package (ESM + CJS + declarations into `dist/`)
- `npm test` / `npm run type-check`

## Repo Map (Where Things Live)

Shared libraries:

- `libs/core/` - Core library + Rust-generated TypeScript bindings
- `libs/widgets-shared/` - Cross-widget state utilities (includes LazySignal)
- `libs/slu-ipc/`, `libs/positioning/`, `libs/widgets-integrity/`

Main app:

- `src/background/` - Rust backend (modules, native integrations)
- `src/service/` - System service components
- `src/ui/` - Frontend apps (each subdirectory is an independent app)
  - examples: `src/ui/settings/`, `src/ui/toolbar/`, `src/ui/launcher/`, `src/ui/window_manager/`

## Frontend Conventions

App architecture:

- UI apps use a hexagonal-ish layering: `infra/`, `app/`, `domain/`, `shared/`.
- Keep boundaries clean: `domain/` is pure logic; `infra/` is UI + integration.

Styling:

- CSS Modules are the default.
- Naming: kebab-case for CSS, camelCase for TS.

Internationalization:

- All user-visible strings must be i18n.
- Translation files live under `i18n/translations/` (YAML).

## Backend: System Modules (Modern Pattern)

All modules in `src/background/system_modules/` follow this pattern (full rules in
`src/background/system_modules/mod.rs`, reference module: `focus_assist`):

- `mod.rs` is the infrastructure: Tauri handlers + bridge of internal events -> webviews. OS-agnostic.
- `domain.rs` holds pure types and the `<Module>System` trait (the OS contract).
- `application/mod.rs` owns the singleton manager and emits internal events; it only talks to the OS through the trait
  (`type Platform = windows::Windows<Module>`).
- `application/windows.rs` (or `windows/`) implements the trait; it owns the OS resources and releases them on `Drop`.
- Tauri event registration happens lazily on first command access (via `Once`).

Layout:

```
src/background/system_modules/<module>/
  mod.rs               # infrastructure
  domain.rs
  application/
    mod.rs             # manager
    windows.rs         # #[cfg(windows)] native impl
```

Minimal pattern (infrastructure side):

```rust
use std::sync::Once;
use seelen_core::handlers::SeelenEvent;
use crate::{app::emit_to_webviews, error::Result};
use super::{YourEvent, YourManager};

fn get_manager() -> &'static YourManager {
    static REGISTER: Once = Once::new();
    REGISTER.call_once(|| {
        YourManager::subscribe(|_event: YourEvent| {
            // Keep this small and side-effect focused.
            if let Ok(data) = crate::tauri_handlers::Handlers::get_your_data() {
                emit_to_webviews(SeelenEvent::YourDataChanged, data);
            }
        });
    });
    YourManager::instance()
}

impl crate::tauri_handlers::Handlers {
    pub fn get_your_data() -> Result<Vec<YourType>> {
        let manager = get_manager();
        Ok(manager.get_data())
    }
}
```

Handler methods are plain functions, not Tauri commands — no `#[tauri::command]` attribute, no manual
`async`/return-type plumbing. The wrapper that Tauri actually invokes is generated from the declaration in
`libs/core/src/handlers/commands.rs` (see below) and calls `Handlers::your_command(...)` for you.

Minimal pattern (domain side, the OS contract):

```rust
use crate::error::Result;

pub trait YourSystem: Sized + Send + Sync {
    /// Never fails: no OS calls here, resources are acquired in `init`.
    fn create() -> Self;

    /// Acquires the OS resources and starts listening, reporting changes through `on_event`.
    fn init<F>(&mut self, on_event: F) -> Result<()>
    where
        F: Fn(YourEvent) + Send + Sync + 'static;

    fn get_data(&self) -> Result<Vec<YourType>>;
}

#[derive(Debug, Clone)]
pub enum YourEvent {
    DataChanged,
}
```

Minimal pattern (application side, the manager):

```rust
#[cfg(windows)]
mod windows;

use std::sync::LazyLock;

use crate::{error::{Result, ResultLogExt}, event_manager};
use super::domain::{YourEvent, YourSystem};

#[cfg(windows)]
type Platform = windows::WindowsYour;

pub struct YourManager {
    platform: Platform,
}

event_manager!(YourManager, YourEvent);

impl YourManager {
    pub fn instance() -> &'static Self {
        static MANAGER: LazyLock<YourManager> = LazyLock::new(|| {
            let mut m = YourManager::create();
            m.init().log_error(); // never panic: a failed init leaves a degraded manager
            m
        });
        &MANAGER
    }

    fn create() -> Self {
        Self { platform: Platform::create() }
    }

    fn init(&mut self) -> Result<()> {
        // The OS layer never knows about the manager: it reports through the callback.
        self.platform.init(Self::send)
    }

    pub fn get_data(&self) -> Vec<YourType> {
        self.platform.get_data().unwrap_or_default()
    }
}
```

`application/windows.rs` implements `YourSystem for WindowsYour`: Win32/WinRT/COM calls and Win32 -> domain conversions
only. Native resources acquired in `init` are stored as `Option<_>` (queries return `Err` while `None`) and released on
`Drop`, which must handle a partially initialized struct. Mutable manager state goes in fields behind a `TracedMutex`,
never the whole manager. Only `windows*` files may use `windows`, `windows_api` or `unsafe`.

OS primitives shared by several modules/widgets (windows of other apps, monitors, processes, paths, startup, global
hook) live in `src/background/platform/<primitive>/`: an OS-agnostic `mod.rs` that forwards to a `#[cfg(windows)]`
`windows.rs` (no traits, newtypes over the native handle, Windows-only extras through `Windows*Ext` traits). `platform/`
must not depend on its consumers.

When adding a new backend feature exposed to the UI, update `libs/core`:

1. Declare the command in `libs/core/src/handlers/commands.rs`. The macro generates the `#[tauri::command]` wrapper, the
   TS binding, and the `tauri::generate_handler![]` entry — do not write any of that by hand.

```rust
slu_commands_declaration! {
    GetYourData = get_your_data() -> Vec<YourType>,
}
```

Add modifiers before the fn name as needed (order doesn't matter, all are optional):

- `@fallible()` — the handler returns `crate::Result<T>` (fails); omit it when the handler can never fail and just
  returns `T` directly. Mirror the return type in the declaration either way (write `-> T`, not `-> Result<T>`).
- `@async()` — the handler is an `async fn` and gets `.await`ed by the generated wrapper.
- `@webview()` — the generated wrapper injects a `tauri::WebviewWindow` as the first argument (e.g. for
  `request_widget_permission` checks).

```rust
slu_commands_declaration! {
    SetYourData =
        @async()
        @fallible()
        set_your_data(value: YourType),
    OpenYourFile =
        @webview()
        @fallible()
        open_your_file(path: String),
}
```

Then implement each handler as a plain method on `Handlers` in the owning module's `mod.rs` (its infrastructure layer)
(see the "Backend: System Modules" pattern above) — never annotate it with `#[tauri::command]` yourself.

2. `libs/core/src/handlers/events.rs`

```rust
slu_events_declaration! {
    YourDataChanged(Vec<YourType>) as "your-module::data-changed",
}
```

3. Regenerate bindings + rebuild the lib: `npm install` (its `postinstall` runs `build:lib`)

## WinRT Wrapper Pattern (Automatic Cleanup)

Use wrappers for WinRT objects that register events.

Rules:

- Store event tokens (WinRT tokens are often `i64`).
- Do NOT store `TypedEventHandler` values in struct fields.
- Implement `Drop` to unregister events.

Example:

```rust
pub struct WinRtWrapper {
    pub object: SomeWinRtObject,
    token: i64,
}

impl WinRtWrapper {
    pub fn create(object: SomeWinRtObject) -> Result<Self> {
        let token = object.SomeEvent(&TypedEventHandler::new(Self::on_event))?;
        Ok(Self { object, token })
    }

    fn on_event(
        _sender: &Option<SomeWinRtObject>,
        _args: &Option<SomeArgs>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
}

impl Drop for WinRtWrapper {
    fn drop(&mut self) {
        self.object.RemoveSomeEvent(self.token).log_error();
    }
}
```

## Shared State: LazySignal (Cross-Widget)

Use `LazySignal` (in `libs/widgets-shared/`) when state is:

- fetched asynchronously (invoke/system APIs)
- updated by async events
- shared across widgets/webviews

Critical usage pattern:

1. Create lazy signal with async initializer.
2. Register event listeners first (they may fire immediately).
3. Call `.init()` last; it must not overwrite a value set by an event.

Example:

```ts
import { lazySignal } from "libs/widgets-shared/LazySignal";
import { invoke, SeelenCommand, SeelenEvent, subscribe } from "@seelen-ui/lib";

const $data = lazySignal(async () => {
  return await invoke(SeelenCommand.GetYourData);
});

subscribe(SeelenEvent.YourDataChanged, (event) => {
  $data.value = event.payload;
});

await $data.init();
```

## Svelte: State Encapsulation (Non-Negotiable)

Never export `$state` variables directly from a module. Always wrap them in a class with getters and export a single
instance of that class. This applies to both raw `$state` and reactive wrappers like `lazyRune`.

**Bad:**

```ts
export let count = $state(0);
export const items = lazyRune(() => invoke(SomeCommand));
```

**Good:**

```ts
const items = lazyRune<Item[]>(() => invoke(SomeCommand));
let count = $state(0);

class MyState {
  get items() {
    return items;
  }
  get count() {
    return count;
  }
}
export const myState = new MyState();
```

State and reactive values live at module scope; the class only exposes getters (and setters when mutation is needed).

## Svelte: Only Svelte 5+ APIs (Non-Negotiable)

All Svelte code in this repo targets **Svelte 5**. Never write Svelte 4 / legacy patterns:

| Forbidden (legacy)              | Required (Svelte 5+)                  |
| ------------------------------- | ------------------------------------- |
| `use:action` for DOM attachment | `{@attach fn}`                        |
| `export let prop`               | `let { prop } = $props()`             |
| `$:` reactive statements        | `$derived` / `$effect`                |
| `createEventDispatcher`         | callback props                        |
| `<slot>`                        | `{@render children()}` with `Snippet` |

When attaching imperative DOM integrations (e.g. `@dnd-kit/svelte` sortable), always use `{@attach sortable.attach}`
directly — never wrap it in a `use:action` helper.

## Creating Svelte Widgets (High-Level)

Seelen UI supports standalone Svelte widgets. Prefer following existing widget patterns; do not invent new build
plumbing.

Typical pieces:

1. Static widget definition: `src/static/widgets/<widget-name>/`
2. Svelte app: `src/ui/svelte/<widget-name>/`
3. Theme styles: `src/static/themes/default/styles/<widget-name>.scss`
4. i18n: translations (and keep the translation workflow rule)
5. Optional Rust backend integration (use the modern module pattern)

Widget checklist:

- Static metadata and HTML exist under `src/static/widgets/<widget-name>/`
- Svelte entry mounts into `#root` and calls `Widget.getCurrent().init(...)`
- Shared, event-driven state uses LazySignal
- Styling uses existing CSS variables; avoid global class conflicts

Shared styling for widgets:

- Use `data-skin` attributes for common control styling (buttons, inputs) to avoid class collisions.

## Rust File Layout (Item Order)

Rust files must always declare their items in this order (after the `use` imports):

1. Constants (`const` / `static`)
2. Main struct, together with the events it emits (event enum + `event_manager!`)
3. Main struct / events `impl` blocks
4. Sub structs/enums used by the main struct, top-down (a type goes before the types it uses). Every `impl` goes
   immediately after its type, and only then the next type: `struct A` > `impl A` > `struct B` > `impl B`.
5. Utility (free) functions
6. `#[cfg(test)] mod tests`

Reference: `src/background/windows_api/wpn_service.rs`.

## Rust Types: Option Fields (Serde)

Never add `#[serde(default)]` to `Option<T>` fields: it is redundant, serde already deserializes a missing `Option`
field as `None`.

## Rust Types: Tagged Enums (Serde)

Avoid tuple variants for internally tagged enums.

Bad:

```rust
#[serde(tag = "type")]
pub enum Action {
    WithData(String),
}
```

Good:

```rust
#[serde(tag = "type")]
pub enum Action {
    WithData { data: String },
}
```

## Testing Expectations

- Prefer quick feedback loops (`cargo check`, `npm run type-check`, `just lint`).
- Keep changes scoped; add tests when behavior changes.
- Automated tests must never require the system GUI: no real windows, DWM, focus/foreground, Z-order, input, monitors or
  an interactive desktop (no `CreateWindowExW` fixtures, no `#[ignore]`d "interactive desktop" tests). Test only the
  pure logic (extract it from the OS calls if needed). Anything that needs the system GUI is verified manually by
  QA/testers: list those scenarios in the PR description instead of writing a test.
- Runtime logs can be read directly (no need to ask the user for them): `%LOCALAPPDATA%\com.seelen.seelen-ui\logs\Seelen
  UI.log` (service: `SLU Service.log` in the same folder; previous session in `*.log.bak`).

## Commits on External Contributors' PRs

When maintainers push changes to a PR opened by an external contributor (e.g. review fixes on their branch), each commit
uses the message `chore(pr): revision N`, where `N` is the revision number on that PR (`revision 1` for the first,
`revision 2` for the next, and so on). Merge commits (e.g. merging `master` into the PR branch) keep their default
message.

## Documentation & Custom Resources

User/developer-facing docs live under `documentation/`. Always check there before asking how something works:

- `FEATURES.md` — Full feature reference: every widget, setting, shortcut, and system capability
- `design-system.md` — Design manifesto and contract: flat design, tokens, light/dark, `data-skin` components, rules for
  widget markup and theme styles
- `resource-guidelines.md` — Shared concepts: resource IDs, YAML `!include`/`!extend`, i18n, `slu` CLI
- `widget-guidelines.md` / `widget-js-api.md` — How to build a custom widget: the resource guideline plus the runtime JS
  API (`init`/`ready`, `invoke`/`subscribe`)
- `theme-guidelines.md` — How to create a theme
- `plugin-guidelines.md`, `toolbar-plugins.md`, `dock-plugins.md`, `wm-layouts.md` — Plugins: flat per-widget extension
  files, with the shared guideline plus per-target-widget schemas (toolbar, dock, window manager layouts)

The three external resource types and their required files:

| Type   | Minimum files                                           |
| ------ | ------------------------------------------------------- |
| Widget | `metadata.yml`, `i18n/`                                 |
| Theme  | `metadata.yml`, `styles/<widget-id>.scss`               |
| Plugin | `metadata.yml`, payload files referenced via `!include` |

All resource IDs follow `@username/resource-name`.

Dev workflow with the `slu` CLI (Seelen UI must be running):

```bash
slu resource load theme ./my-theme     # live-load without bundling
slu resource load widget ./my-widget
slu resource unload theme ./my-theme
slu resource bundle theme ./my-theme   # produce .yaml for marketplace
```

Built-in resources (used as reference implementations):

- `src/static/widgets/` — built-in widget definitions
- `src/static/themes/` — built-in themes
- `src/static/plugins/` — built-in toolbar plugins
