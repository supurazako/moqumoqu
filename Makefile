.DEFAULT_GOAL := help

.PHONY: help web-setup web-build web-test web-demo web-share

help:
	@printf '%s\n' \
	  'make web-setup  Install the WASM target, wasm-bindgen CLI, and npm dependencies' \
	  'make web-build  Build the Web SDK' \
	  'make web-test   Build and test the Web SDK' \
	  'make web-demo   Build the SDK and start the local text and video demos' \
	  '                Override the web port with make web-demo WEB_PORT=18080' \
	  'make web-share  Build the static internet-sharing bundle in dist/share'

web-setup:
	rustup target add wasm32-unknown-unknown
	cargo install wasm-bindgen-cli --version 0.2.130 --locked
	npm --prefix bindings/web ci

web-build:
	npm --prefix bindings/web run build

web-test:
	npm --prefix bindings/web test

web-demo: web-build
	./tools/dev-personal-web.sh

web-share: web-build
	node tools/build-share.mjs
