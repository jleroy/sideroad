# Name of the app bundle (<APP_NAME>.app) and of its executable
APP_NAME := Sideroad
# Cargo binaries of the app and of the CLI
APP_BIN := sideroad_app
CLI_BIN := sideroad

PROFILE ?= debug
PREFIX ?= /usr/local
APPDIR ?= /Applications

BUNDLE ?= 0

APP_BUNDLE := dist/$(APP_NAME).app

# Cargo calls the debug profile "dev"
CARGO_PROFILE := $(if $(filter debug,$(PROFILE)),dev,$(PROFILE))
# Static library and Swift bindings used by the macOS app
FFI_CRATE := sideroad_ffi
FFI_LIB := target/$(PROFILE)/lib$(FFI_CRATE).a
FFI_BINDINGS := target/uniffi/swift

.DEFAULT_GOAL := build
.PHONY: build swift-bindings clean install

build:
	@mkdir -p dist
	@cargo build --bins --workspace --profile $(CARGO_PROFILE)
	@cp target/$(PROFILE)/$(APP_BIN) dist/$(APP_BIN)
	@cp target/$(PROFILE)/$(CLI_BIN) dist/$(CLI_BIN)
ifeq ($(BUNDLE),1)
	@cp -R package/macos/$(APP_NAME).app $(APP_BUNDLE)
	@cp dist/$(APP_BIN) $(APP_BUNDLE)/Contents/MacOS/$(APP_NAME)
	@chmod +x $(APP_BUNDLE)/Contents/MacOS/$(APP_NAME)
	@strip $(APP_BUNDLE)/Contents/MacOS/$(APP_NAME)
	@VERSION=$$(awk '/\[workspace.package\]/,/^$$/' Cargo.toml | sed -nE 's/version *= *"([^"]*)".*/\1/p'); \
		/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $$VERSION" $(APP_BUNDLE)/Contents/Info.plist; \
		/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $$VERSION" $(APP_BUNDLE)/Contents/Info.plist
endif

swift-bindings:
	@cargo build --package $(FFI_CRATE) --lib --profile $(CARGO_PROFILE)
	@rm -rf $(FFI_BINDINGS)
	@cargo run --quiet --package $(FFI_CRATE) --bin uniffi-bindgen-swift -- \
		--swift-sources --headers --modulemap --modulemap-filename module.modulemap \
		$(FFI_LIB) $(FFI_BINDINGS)

clean:
	@rm -rf ./dist
	@rm -rf ./build

install:
	@rm -rf $(APPDIR)/$(APP_NAME).app
	@cp -R $(APP_BUNDLE) $(APPDIR)/$(APP_NAME).app
	@mkdir -p $(PREFIX)/bin
	@install -m 755 ./dist/$(CLI_BIN) $(PREFIX)/bin/$(CLI_BIN)
