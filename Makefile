CARGO_TARGET_DIR ?= target
export CARGO_TARGET_DIR
BIN := $(CARGO_TARGET_DIR)/release/citation-loom
EVIDENCE ?= .local/evidence

.PHONY: bootstrap build demo test browser acceptance verify release

bootstrap:
	npm ci --no-audit --no-fund
	cargo fetch --locked

build:
	npm run build
	cargo build --release --locked

demo: build
	$(BIN) --db loom.db demo
	$(BIN) --db loom.db serve

test:
	python3 -m unittest discover -s tools -p test_corpus_report.py
	npm run build
	cargo fmt --check
	cargo clippy --locked --all-targets -- -D warnings
	cargo test --locked
	python3 study/temporal-path/acceptance.py

browser: build
	LOOM_BIN="$(abspath $(BIN))" npm run test:browser

acceptance: build
	mkdir -p "$(EVIDENCE)"
	python3 tools/acceptance.py capture "$(BIN)" "$(EVIDENCE)" --source "$$(git rev-parse HEAD)"

verify:
	python3 tools/acceptance.py verify "$(EVIDENCE)" --source "$$(git rev-parse HEAD)"

release: build
	bash tools/package.sh "$(BIN)" "$(EVIDENCE)"
