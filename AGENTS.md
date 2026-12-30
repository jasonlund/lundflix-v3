# Laravel for Rust Application

This is a full-stack Laravel for Rust application with an Inertia + React + TypeScript + Tailwind frontend.

## Project Layout

- `src/app.rs` — Application configuration (`Application::configure()`), migrations, auth, routing, and middleware.
- `src/routes/` — Route definitions (`web.rs`, `api.rs`, `channels.rs`).
- `src/http/handlers/` — Request handlers organized by resource.
- `src/http/middleware/` — Application middleware (including `HandleInertiaRequests`).
- `src/models/` — Database models and factories.
- `src/config/` — Application configuration structs.
- `src/console/` — Console commands.
- `src/events/` & `src/listeners/` — Application events and listeners.
- `database/migrations/` — Database migrations.
- `resources/js/pages/` — Inertia React page components.
- `tests/` — Feature and direct component tests (`#[laravel::test]`).

## Commands

- Run tests: `cargo test` (filter by name, e.g. `cargo test posts`)
- Run app commands: `laravel <command>` (e.g. `laravel route:list`, `laravel list`, `laravel migrate`), or `cargo run -- <command>` if the `laravel` CLI is not installed
- Lint Rust: `cargo clippy --all-targets`
- Format Rust: `cargo fmt`
- Typecheck frontend: `npm run types:check`
- Lint/format frontend: `npm run check` / `npm run check:fix`
- Build frontend assets: `npm run build` (or `npm run build:ssr` for SSR)

## Conventions

- Check the installed framework docs first. Never guess Laravel for Rust APIs from Laravel PHP or other Rust frameworks—use the `writing-laravel-rust-apps` skill to locate and read the exact Markdown docs for the installed `laravel-rust` version.
- Check sibling files before adding new code and match the application's existing patterns. Be disciplined about creating new folders—organize cleanly by domain, keep a model's factory and policy in the same file as the model, and group small sets of events or listeners together rather than splitting every type into its own file.
- Keep handlers lean and resource-oriented, using standard CRUD actions (`index`, `show`, `create`, `store`, `edit`, `update`, `destroy`). When an operation doesn't fit those verbs, create a focused sub-resource handler module rather than adding custom verb functions to an existing resource.
- Write expressive, direct, idiomatic Rust. Favor clear domain names, short cohesive functions, and shallow structure over layers of indirection (no speculative repositories or abstract wrappers). Use comments sparingly—only for a non-obvious *why*, never to narrate what the code does.
- Keep tests straightforward and focused on app behavior. Write HTTP feature tests (`app.get`, `app.post`, etc.) with subsystem fakes (`queue::fake`, `mail::fake`, etc.), and test jobs, listeners, and scheduled logic directly in their own test files. Verify changes with real tests rather than throwaway scripts, and do not test framework behavior itself.

## lundflix Conventions

These override the conventions above and the examples in `.agents/skills/`.

- Domain everything we can. Models, factories, services, commands, jobs, events and listeners live in `src/domain/<domain>/`, with a domain's console commands in `src/domain/<domain>/commands.rs`. `src/app.rs`, `src/routes/`, `src/http/middleware/` and the schedule in `src/console/mod.rs` hold only app-wide wiring.
- Store data from an external API as the API gives it, in columns prefixed with `_<source>_` and named after the API's own field in snake_case, such as `_imdb_primary_title` for IMDb's `primaryTitle`. Parse values into the column's type, but don't curate them there. Columns the app derives or owns, such as `kind` and `score`, and the external ID it matches on, such as `imdb_id`, stay unprefixed. Model fields keep the column's name.
- Describe the download source only with these words, in code, comments, logs, tests, branch names and pull requests. Its address and the ID of its results table each appear once, as `SOURCE_URL` and `RESULTS_TABLE_ID` in `src/domain/downloads/services/download_source/mod.rs`.
  - **download source**: the site lundflix reads downloads from.
  - **download**: one item the download source lists, and the file it offers for it.
  - **availability**: how many others can send the download now.
  - **demand**: how many others are fetching the download now.
  - **completed**: how many times the download has been fetched in full.
  - **free**: fetching the download doesn't count against our account.
  - **listed title**: a movie or TV show the download source has an entry for, which downloads are listed under.
- Mark every test's sections with bare `// Arrange`, `// Act`, and `// Assert` comments, once each and in that order. Omit them only when the whole test is a single request chained into its assertions, as in `tests/api.rs`.
- Group a domain's tests in `tests/<domain>/`, matching `src/domain/<domain>/`, with one file per thing under test, such as `tests/providers/plex.rs` for `PlexClient`. Declare each file as a module in that folder's `main.rs`, or its tests silently don't run. Tests outside a domain stay directly under `tests/`.
- Keep fakes that several domains' tests need in `tests/support/`, such as `tests/support/plex.rs`. Each `tests/<domain>/` folder is its own crate, so its `main.rs` includes the file with `#[path = "../support/plex.rs"]`.

## Skills

Load the relevant skill under `.agents/skills/` when working on these areas:

- `writing-laravel-rust-apps` — Locating version-matched framework docs, application structure, resource handlers, action functions, and Rust style.
- `database-and-models` — Models, typed queries, relationships, forward-only migrations, schema builder, and factories.
- `validation-and-input` — Typed request bodies (`Valid<T>`), query structs (`Query<T>`), authorization hooks, and custom rules.
- `auth-and-authorization` — Session/request authentication, auth pages, `#[policy]` structs, and permission checks.
- `queues-and-workflows` — Queued jobs, durable workflows, events, listeners, and scheduled tasks.
- `testing-laravel-rust-apps` — Writing feature tests, database/factory/seeder setup, faking subsystems, and testing jobs and scheduled code directly.
- `inertia-frontend` — Building Inertia v3 + React + TypeScript pages, forms, shared props, and Vite Plus assets.
- `upgrading-laravel-rust` — Upgrading `laravel-rust` to the latest release and applying applicable changes from the bundled `docs/upgrade.md`.

## Agent skills

### Issue tracker

Issues and specs live in this repo's GitHub Issues, managed with the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

The five default triage roles, each label named after its role. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: one `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
