# Name of the app bundle (<APP_NAME>.app), of its executable and Xcode target
APP_NAME := Sideroad

PROFILE ?= debug
APPDIR ?= /Applications

APP_BUNDLE := dist/$(APP_NAME).app
VERSION := $(shell awk '/\[workspace.package\]/,/^$$/' Cargo.toml | sed -nE 's/version *= *"([^"]*)".*/\1/p')

# Cargo calls the debug profile "dev"
CARGO_PROFILE := $(if $(filter debug,$(PROFILE)),dev,$(PROFILE))
# Static library and Swift bindings used by the macOS app
FFI_CRATE := sideroad_ffi
FFI_LIB := target/$(PROFILE)/lib$(FFI_CRATE).a
FFI_BINDINGS := target/uniffi/swift

XCODE_PROJECT := app/$(APP_NAME).xcodeproj
XCODE_CONFIGURATION := $(if $(filter release,$(PROFILE)),Release,Debug)
XCODE_BUILD_DIR := build/xcode
# Only warnings and errors: empty it to see every build command, as in CI
XCODEBUILD_FLAGS ?= -quiet

.DEFAULT_GOAL := build
.PHONY: build swift-bindings clean install

# Without a scheme, xcodebuild has no index store directory: the package
# targets would write their index in a folder named "-Xcc" in the project.
build:
	@mkdir -p dist
	@xcodebuild $(XCODEBUILD_FLAGS) -project $(XCODE_PROJECT) -target $(APP_NAME) \
		-configuration $(XCODE_CONFIGURATION) SYMROOT="$(CURDIR)/$(XCODE_BUILD_DIR)" \
		COMPILER_INDEX_STORE_ENABLE=NO \
		MARKETING_VERSION=$(VERSION) CURRENT_PROJECT_VERSION=$(VERSION) build
	@rm -rf $(APP_BUNDLE)
	@cp -R $(XCODE_BUILD_DIR)/$(XCODE_CONFIGURATION)/$(APP_NAME).app $(APP_BUNDLE)

swift-bindings:
	@cargo build --package $(FFI_CRATE) --lib --profile $(CARGO_PROFILE)
	@rm -rf $(FFI_BINDINGS)
	@cargo run --quiet --package $(FFI_CRATE) --bin uniffi-bindgen-swift -- \
		--swift-sources --headers --modulemap \
		--module-name $(FFI_CRATE)FFI --modulemap-filename module.modulemap \
		$(FFI_LIB) $(FFI_BINDINGS)

clean:
	@rm -rf ./dist
	@rm -rf ./build

install:
	@rm -rf $(APPDIR)/$(APP_NAME).app
	@cp -R $(APP_BUNDLE) $(APPDIR)/$(APP_NAME).app
