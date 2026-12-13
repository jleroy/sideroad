# Sideroad

Sign and sideload iOS apps on your iPhone, iPad and Apple Silicon Mac with your
Apple Account.

Sideroad is a fork of [Impactor](https://github.com/claration/Impactor) focused
on Apple Silicon Macs (no Windows or Linux version, and no universal macOS
binary).

![Demo of app](.github/demo.png)


## Features

- Sign and install apps on iOS devices, or on your Mac, with a free or paid
  Apple Account.
- Customize the app name, bundle identifier and version.
- Inject tweaks with [ElleKit](https://github.com/tealbathingsuit/ellekit)
  (`.deb` and `.dylib` files, `.framework`, `.bundle` and `.appex` bundles).
- Register app extensions (widgets, share extensions…) along with the main app.
- Enable the capabilities required by the app's entitlements.
- Install [SideStore](https://github.com/SideStore/SideStore) and
  [LiveContainer](https://github.com/LiveContainer/LiveContainer) properly, and
  generate the P12 they need.
- Refresh installed apps automatically before they expire (beta).
- Automatically install pairing files when needed. Supported apps:
  - [SideStore](https://github.com/SideStore/SideStore)
  - [LiveContainer + SideStore](https://github.com/LiveContainer/LiveContainer)
  - [Feather](https://github.com/khcrysalis/Feather)
  - [Ksign](https://github.com/Nyasami/Ksign)
  - [StikDebug](https://github.com/StephenDev0/StikDebug)
  - [ByeTunes](https://github.com/EduAlexxis/ByeTunes)
- A `sideroad` command line interface (CLI).


## Requirements

- A Mac with Apple Silicon, running macOS 26 or later.
- An Apple Account. With a free account, apps expire after 7 days and the
  number of app IDs you can register is limited.


## Building

Install the Xcode Command Line Tools with `xcode-select --install`.
Install [Rust](https://rustup.rs), then build the app:

```sh
make PROFILE=release BUNDLE=1
make install
```

`Sideroad.app` will be installed to `/Applications` and the `sideroad` CLI to
`/usr/local/bin` (you can change this behavior by setting the `APPDIR` and
`PREFIX` environment variables).


## License

Licensed under the MIT license, see
[LICENSE](https://github.com/jleroy/sideroad/blob/main/LICENSE). Some components
have their own license, see their directories.
