# AGENTS.md

Sideroad signs iOS apps with an Apple Account and installs them on iOS devices
from a Mac. It's a native macOS app (SwiftUI) on top of a Rust backend, called
through UniFFI.

## Layout

```
app/        Xcode project (Sideroad.xcodeproj), Swift sources (Sideroad/)
crates/     Rust crates; the app only links sideroad_ffi
3rdparty/   Vendored crates (MPL-2.0): apple-codesign-quick signs, macho
            edits Mach-O files
AGENTS.md  Cargo.toml  Makefile  README.md  LICENSE
```

## Build and check

- App (also builds the Rust library and the Swift bindings):
  ```
  xcodebuild -quiet -project app/Sideroad.xcodeproj -target Sideroad \
      -configuration Debug SYMROOT=$PWD/build/xcode \
      COMPILER_INDEX_STORE_ENABLE=NO build
  ```
  Without a scheme, xcodebuild has no index store directory: the package
  targets would write their index in a folder named `-Xcc` in the project.
- Release check before committing: `make clean && make PROFILE=release`. The
  release profile aborts on panic: a panic quits the app.
- Rust: `cargo check --workspace --all-targets`. Check the whole workspace:
  features are unified across crates, so a single-crate check can fail or pass
  wrongly. Format with `rustfmt --edition 2024`.
- `cargo` needs `$HOME/.cargo/bin` in `PATH` in Xcode scripts and non-login
  shells.

## Architecture

- The Rust backend is stateless: it stores no accounts, settings or UI choices.
  The app passes everything a call needs (account identifier and token, team ID,
  options).
- The app owns the state: accounts and settings in `UserDefaults`, caches in
  memory, and secrets in one Keychain item (service `fr.harrycow.Sideroad`,
  account `secrets`): a JSON with the Anisette identity of this Mac, the
  GrandSlam token of each account and its signing keys by team, and the
  remote pairing record of each device by UDID. The app is signed ad hoc, so
  macOS asks again for access to the item after each build.
- One binary: the app also works as a command-line tool when launched through
  its `sideroad` link, or with a first argument that doesn't start with a dash
  (the system passes its own, such as `-NSDocumentRevisionsDebugMode`). It uses
  the same FFI and models. Settings > Advanced creates the link in
  /usr/local/bin.

## Code style

- Lines of at most 80 columns where possible, in code and in docs.

### Rust

- No `unwrap()`, `expect()` or `panic!()` outside tests, except for real
  invariants with a comment.
- `thiserror` errors, one enum per operation or module, next to the code.
  Variants say which layer failed (`Network`, `Anisette`, `Parsing`,
  `Apple { code, message }`) and carry the source. Messages are sentences
  without a trailing period.
- Plain data has `pub` fields and is built with struct literals: no builders,
  getters or setters.
- Identifiers and tokens are newtypes. Types holding credentials don't derive
  `Debug`, and nothing logs credentials or decrypted server data.
- Libraries spawn nothing and pick no runtime: only `sideroad_ffi` does.
- Session layers wrap the layer below explicitly (no `Deref`, no generic service
  traits).
- Modules are `foo.rs` plus `foo/`, never `mod.rs`. Files of roughly 300–500
  lines.
- `///` docs on public items only. Comments explain Apple quirks and choices,
  never restate the code.
- Tests inline (`#[cfg(test)] mod tests`), aiming at 100% coverage of the new
  crates (`cargo llvm-cov`): network code is tested against fake local servers
  (`axum`), and gets examples reading credentials from environment variables.

### Swift

- SwiftUI, Swift 6 with approachable concurrency. Models are
  `@MainActor @Observable` classes, shared through the environment.
- Errors reach the user through `PresentedError` (title and message, with
  optional actions such as "Sign In Again…").
- All UI text goes through the String Catalog
  (`app/Sideroad/Resources/Localizable.xcstrings`): English source, French
  translation. Rust error messages are English and are mapped to localized text
  in Swift.
- The command-line mode (`CommandLine/`, swift-argument-parser) is in English
  only, like the help that swift-argument-parser writes: it forces English at
  launch, and its own texts are plain strings, outside the String Catalog. Its
  options and rules follow the editor of the app: `--device` is always a UDID,
  even for this Mac, and `--account` and `--team` are always required to sign
  with an Apple Account.

## UI text

- English: title case for buttons and menus, sentence case elsewhere. Field and
  button names in quotes: “Edit…”.
- French: « Veuillez … puis réessayer. » (no comma before « puis »). Guillemets
  « » with no-break spaces (U+00A0) inside, a narrow no-break space (U+202F)
  before `?`, `!`, `:` and `;`.
- "Anisette" is capitalized. App ID is « identifiant d'app » in French.

## Apple APIs

- **Developer API: always prefer v1**
  (`https://developerservices2.apple.com/services/v1/…`). Use the old QH65B2 API
  (`https://developerservices2.apple.com/services/QH65B2/…`) only when v1 lacks
  the information: the list of teams, and the expiration dates of the App IDs
  and devices of free teams.
- **Sign-in** goes through GrandSlam (`gsa.apple.com`, SRP), with Anisette
  headers (`X-Apple-I-MD`…) that identify the machine. They come from a remote
  anisette-v3 server: local ADI doesn't work (`adid` needs an entitlement since
  macOS 27, and Apple refuses Android's ADI with -29003).
- After sign-in, the account is identified by its `adsid` (stable, the same
  whatever was typed) and named by `acname` (canonical name, usually the primary
  email address). `appleId` is only what was typed.
- Apple binds a session to the Anisette identity: resetting the Anisette data
  expires every session (developer API error 1100), and accounts must sign in
  again.
- Known developer API errors: 1100 session expired, 9120 maximum of 10 App IDs
  in 7 days (free teams), 7460 certificate limit reached.
- Known GrandSlam errors: -22406 incorrect password, -20101 incorrect account
  or password, -20209 locked account, -21669 incorrect two-factor code; HTTP 503
  happens during the code check. Provisioning: -29003 refused. ADI error -45061:
  the server doesn't know the identity, provision again.
- Free teams: App IDs expire after 7 days, at most 3 apps installed per device.

## Rewrite status

The backend is rewritten in steps, each leaving the app working:

0. Foundations: `app/` layout, `AGENTS.md`, system trust store.
1. Accounts and settings stored by the app (Keychain); stateless FFI.
2. `sideroad_auth`: remote Anisette client, GrandSlam sign-in, two-factor codes,
   tokens.
3. `sideroad_developer`: typed developer API client.
4. `sideroad_signing`: bundle model, App ID and app group plan, signing, tweaks.
5. `sideroad_device`: installation and pairing.
6. Command-line mode in the app binary. ← current
7. Removal of the old crates (`sideroad_utils`, `sideroad_store`,
   `sideroad_gestalt`) and `apps/sideroad_cli`.

Until then, the old crates keep their original Impactor style. New code follows
this file.

## Workflow

- Never commit or push without the maintainer's approval of the exact content
  and message.
- One topic per branch. Commit messages: a short subject, then what changed and
  why.
- Calls against a real Apple Account must be read-only unless approved. Sign in
  as rarely as possible: too many sign-ins can lock the account.
