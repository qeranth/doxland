SHELL := /bin/bash
.SHELLFLAGS := -eu -o pipefail -c
.DEFAULT_GOAL := check

QA ?= $(HOME)/.local/share/doxland-qa
PHP := $(QA)/bin/php
COMPOSER := $(QA)/bin/composer
CARGO ?= $(HOME)/.cargo/bin/cargo
GO ?= /usr/bin/go
UV ?= uv
NPM ?= npm
PYTHON ?= /usr/bin/python3
NICE := nice -n 10
FUZZTIME ?= 20s
CORE_FUZZ_SECONDS ?= 20
CORE_FUZZ_TOOLCHAIN ?= nightly
PLAN_FILTER ?= plans::
STATICCHECK := honnef.co/go/tools/cmd/staticcheck@v0.8.2
GOVULNCHECK := golang.org/x/vuln/cmd/govulncheck@v1.9.0
SHELLCHECK := $(UV) tool run --from shellcheck-py==0.11.0.1 shellcheck
PIP_AUDIT := $(UV) tool run --from pip-audit==2.10.1 pip-audit
CARGO_AUDIT_VERSION := 0.22.2
INFRA_PY := infra/dev/smoke.py infra/dev/smoke_prod.py infra/dev/canary.py infra/dev/seed/content.py infra/dev/seed/totp.py infra/dev/pay/provision.py infra/ci/check_observability.py \
	infra/ci/messages_gate.py infra/ci/tests/test_messages_gate.py $(wildcard infra/ci/api/*.py) $(wildcard infra/ci/tests/test_api_*.py) \
	infra/prod/scripts/onion-probe.py infra/prod/scripts/onion-key-check.py infra/ci/tests/test_onion_probe.py
API_TOOL = $(UV) run --frozen --project scanner python -I infra/ci/api
API_RECORD ?= $(QA)/tmp/api-record
API_RECORD_CORE_FILTER ?=
API_RECORD_WEB_FILTER ?=
CONTRACTS_FILTER ?= contract::
CLIENT_API := clients/typescript
EDGE_API_TABLE := edge/internal/gateway/apiroutes_gen.go
I18N_MODE ?=
BENCH_ARGS ?=
EDGE_FUZZ := clientip:FuzzResolve framing:FuzzParseHead gateway:FuzzSanitizeRequestHeaders gateway:FuzzValidateRequest \
	gateway:FuzzNormalizeAcceptEncoding gateway:FuzzEmbeddable gateway:FuzzAPIMatch trace:FuzzParseTraceparent trace:FuzzParseTracestate
CLI_FUZZ := config:FuzzParse pow:FuzzParse e2e:FuzzParseEnvelope e2e:FuzzOpenText e2e:FuzzFragment e2e:FuzzReviewTokenAndV1 qr:FuzzEncode \
	app:FuzzRenderings app:FuzzRankRendering e2e:FuzzPhotoAndManifest media:FuzzParseResponses
E2E := core/crates/doxland-e2e
E2E_TARGET := $(CURDIR)/core/target/e2e
E2E_FUZZ := envelope text review roundtrip dxp1_parse dxm1_parse
MESSAGES := core/crates/doxland-messages
MESSAGES_TARGET := $(CURDIR)/core/target/messages
MESSAGES_GATE := docs/crypto/records/messages-gate.json
SQLITE_ADVISORY := RUSTSEC-2026-0459
INDEPENDENT := docs/vectors/independent
INTEL := crates/doxland-intel
INTEL_CORPUS := $(INTEL)/corpus
INTEL_EVAL := target/release/doxland-intel-eval
INTEL_MODELS := lang.bin code.bin
INTEL_BENCH_FACTOR ?= 1
WASM_TARGET := wasm32-unknown-unknown
WASM_BINDGEN_VERSION := 0.2.130
RUSTUP ?= $(HOME)/.cargo/bin/rustup
WASM_BINDGEN ?= wasm-bindgen
export CARGO_BUILD_JOBS ?= 6
export PHPSTAN_RESTART := skip
PHPSTAN_APP_KEY := base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=
with_env = set -a; . $(QA)/secrets/$(1); set +a;

.PHONY: build test lint check audit fmt deps vectors vectors-check release fuzz \
	stack-start stack-stop stack-status stack-doctor seed smoke \
	core-build core-lint core-test core-plans core-fuzz core-audit web-deps web-build web-lint web-i18n web-test web-audit \
	e2e-lint e2e-test e2e-fuzz e2e-vectors-check text-wasm-lint wasm-toolchain messages-lint messages-test messages-vectors messages-vectors-check icons-check \
	messages-gate messages-vectors-independent messages-olm-interop messages-wasm-vectors infra-test kek-drill group-removal-drill \
	intel-lint intel-test intel-eval intel-bench intel-model-check \
	client-deps client-build client-lint client-test client-audit client-reproduce \
	edge-build edge-lint edge-test edge-fuzz edge-audit \
	pay-build pay-lint pay-test pay-scenarios pay-audit pay-vectors pay-vectors-check tg-build tg-lint tg-test tg-audit tg-catalog tg-catalog-check \
	cli-build cli-docs cli-lint cli-test cli-fuzz cli-audit cli-media cli-media-check loadgen sealpaste accountproof \
	cards-build cards-lint cards-test cards-audit cards-fonts cards-fonts-check seal-canary storage-bench \
	scanner-deps scanner-build scanner-lint scanner-test scanner-bench scanner-audit \
	infra-lint infra-observability \
	api-bundle api-bundle-check api-lint api-codegen api-codegen-check api-record api-contract api-check \
	client-api-deps client-api-test client-api-audit contracts-record contracts-check web-test-prod smoke-prod stack-prod

build: core-build web-build client-build edge-build pay-build tg-build cards-build cli-build cli-docs scanner-build
lint: core-lint e2e-lint messages-lint messages-gate text-wasm-lint intel-lint web-lint web-i18n icons-check client-lint edge-lint pay-lint tg-lint tg-catalog-check cards-lint cards-fonts-check cli-lint cli-media-check scanner-lint infra-lint vectors-check e2e-vectors-check messages-vectors-check pay-vectors-check api-bundle-check api-lint api-codegen-check
test: core-test core-plans e2e-test messages-test intel-test intel-model-check intel-eval web-test web-test-prod client-test messages-wasm-vectors edge-test pay-test tg-test cards-test cli-test scanner-test infra-test client-api-test
fuzz: edge-fuzz cli-fuzz core-fuzz e2e-fuzz
audit: core-audit web-audit client-audit client-api-audit edge-audit pay-audit tg-audit cards-audit cli-audit scanner-audit
check: lint test fuzz build audit intel-bench client-reproduce

deps: web-deps client-deps scanner-deps
	cd core && $(CARGO) fetch --locked
	cd edge && $(GO) mod download
	cd pay && $(GO) mod download
	cd tgbot && $(GO) mod download
	cd cards && $(GO) mod download
	cd cli && $(GO) mod download

fmt:
	cd core && $(CARGO) fmt --all
	cd web && $(PHP) vendor/bin/pint
	cd edge && gofmt -w .
	cd pay && gofmt -w .
	cd tgbot && gofmt -w .
	cd cards && gofmt -w .
	cd cli && gofmt -w .
	cd scanner && $(UV) run --frozen ruff format .
	$(UV) run --frozen --project scanner ruff format --config infra/ruff.toml infra

core-build:
	cd core && $(NICE) $(CARGO) build --locked --all-targets

core-lint:
	cd core && $(CARGO) fmt --all -- --check
	cd core && $(NICE) $(CARGO) clippy --locked --all-targets -- -D warnings
	cd core/fuzz && $(CARGO) fmt --all -- --check
	cd core/fuzz && $(NICE) $(CARGO) clippy --locked --bins -- -D warnings

core-test:
	cd core && $(call with_env,core-test.env) $(NICE) $(CARGO) test --locked --all-targets

core-plans:
	cd core && $(call with_env,core-test.env) out=$$($(NICE) $(CARGO) test --locked -p doxland-store --lib $(PLAN_FILTER) -- --include-ignored 2>&1) || { printf '%s\n' "$$out"; exit 1; }; \
	printf '%s\n' "$$out" | grep -E '^test result: ' ; \
	printf '%s\n' "$$out" | grep -qE '^test result: ok\. [1-9][0-9]* passed' || { echo "core-plans: no test matching '$(PLAN_FILTER)' ran in doxland-store"; exit 1; }

core-fuzz:
	@test -f core/fuzz/Cargo.toml || { echo "core-fuzz: core/fuzz is missing"; exit 1; }
	@$(CARGO) +$(CORE_FUZZ_TOOLCHAIN) fuzz --version > /dev/null 2>&1 || { echo "core-fuzz: needs cargo-fuzz and the $(CORE_FUZZ_TOOLCHAIN) toolchain (rustup toolchain install $(CORE_FUZZ_TOOLCHAIN); cargo install cargo-fuzz --version 0.13.2 --locked)"; exit 1; }
	cd core/fuzz && tmp=$$(mktemp -d); trap 'rm -rf "$$tmp"' EXIT; \
	for t in $$($(CARGO) +$(CORE_FUZZ_TOOLCHAIN) fuzz list); do \
		mkdir -p "$$tmp/$$t" "$$tmp/artifacts/$$t"; seeds=""; test -d "corpus/$$t" && seeds="corpus/$$t"; \
		CARGO_BUILD_JOBS=$(CARGO_BUILD_JOBS) $(NICE) $(CARGO) +$(CORE_FUZZ_TOOLCHAIN) fuzz run "$$t" "$$tmp/$$t" $$seeds -- \
			-max_total_time=$(CORE_FUZZ_SECONDS) -rss_limit_mb=1024 -artifact_prefix="$$tmp/artifacts/$$t/" -print_final_stats=1 \
			|| { echo "core-fuzz: $$t failed; crashing input under core/fuzz/artifacts/$$t"; mkdir -p "artifacts/$$t"; cp "$$tmp/artifacts/$$t/"* "artifacts/$$t/" 2> /dev/null; exit 1; }; \
	done

core-audit:
	@$(CARGO) audit --version > /dev/null 2>&1 || { echo "cargo-audit missing: $(CARGO) install cargo-audit --version $(CARGO_AUDIT_VERSION) --locked"; exit 1; }
	cd core && test -z "$$($(CARGO) tree --locked --all-features --target all -e all -i libsqlite3-sys 2> /dev/null)" || { echo "core-audit: libsqlite3-sys is part of a build; $(SQLITE_ADVISORY) can no longer be ignored"; exit 1; }
	cd core && $(CARGO) audit --file Cargo.lock --ignore $(SQLITE_ADVISORY)
	cd core/fuzz && $(CARGO) audit --file Cargo.lock --ignore $(SQLITE_ADVISORY)
	cd $(E2E) && $(CARGO) audit --file Cargo.lock
	cd $(E2E)/fuzz && $(CARGO) audit --file Cargo.lock
	cd $(MESSAGES) && $(CARGO) audit --file Cargo.lock

wasm-toolchain:
	@$(RUSTUP) target list --installed | grep -qx $(WASM_TARGET) || { echo "the Rust target $(WASM_TARGET) is missing: $(RUSTUP) target add $(WASM_TARGET)"; exit 1; }
	@test "$$($(WASM_BINDGEN) --version 2> /dev/null)" = "wasm-bindgen $(WASM_BINDGEN_VERSION)" || { echo "wasm-bindgen $(WASM_BINDGEN_VERSION) is required: $(CARGO) install wasm-bindgen-cli --version $(WASM_BINDGEN_VERSION) --locked"; exit 1; }

e2e-lint: wasm-toolchain
	cd $(E2E) && $(CARGO) fmt --all -- --check
	cd $(E2E) && CARGO_TARGET_DIR=$(E2E_TARGET) $(NICE) $(CARGO) clippy --locked --all-targets -- -D warnings
	cd $(E2E) && CARGO_TARGET_DIR=$(E2E_TARGET) $(NICE) $(CARGO) clippy --locked --all-targets --features vectors -- -D warnings
	cd $(E2E) && CARGO_TARGET_DIR=$(E2E_TARGET) $(NICE) $(CARGO) clippy --locked --all-targets --all-features -- -D warnings
	cd $(E2E) && CARGO_TARGET_DIR=$(E2E_TARGET) $(NICE) $(CARGO) clippy --locked --lib --target $(WASM_TARGET) --no-default-features --features wasm -- -D warnings
	cd $(E2E)/fuzz && $(CARGO) fmt --all -- --check
	cd $(E2E)/fuzz && CARGO_TARGET_DIR=$(E2E_TARGET)/fuzz $(NICE) $(CARGO) clippy --locked --bins -- -D warnings

messages-lint: wasm-toolchain
	cd $(MESSAGES) && $(CARGO) fmt --all -- --check
	cd $(MESSAGES) && CARGO_TARGET_DIR=$(MESSAGES_TARGET) $(NICE) $(CARGO) clippy --locked --all-targets --features vectors -- -D warnings
	cd $(MESSAGES) && CARGO_TARGET_DIR=$(MESSAGES_TARGET) $(NICE) $(CARGO) clippy --locked --all-targets --no-default-features --features server -- -D warnings
	cd $(MESSAGES) && CARGO_TARGET_DIR=$(MESSAGES_TARGET) $(NICE) $(CARGO) clippy --locked --lib --target $(WASM_TARGET) --no-default-features --features wasm -- -D warnings

messages-test:
	cd $(MESSAGES) && CARGO_TARGET_DIR=$(MESSAGES_TARGET) $(NICE) $(CARGO) test --locked --release --all-targets --features vectors

messages-vectors:
	cd $(MESSAGES) && CARGO_TARGET_DIR=$(MESSAGES_TARGET) $(NICE) $(CARGO) run --locked --release --features vectors --example messages_vectors

messages-vectors-check:
	tmp=$$(mktemp -d); trap 'rm -rf "$$tmp"' EXIT; cp docs/vectors/messages-v1.json "$$tmp/"; \
	(cd $(MESSAGES) && CARGO_TARGET_DIR=$(MESSAGES_TARGET) $(NICE) $(CARGO) run --locked --release --features vectors --example messages_vectors -- "$$tmp" > /dev/null); \
	cmp -s "$$tmp/messages-v1.json" docs/vectors/messages-v1.json || { echo "docs/vectors/messages-v1.json is stale (make messages-vectors)"; exit 1; }

messages-gate: messages-vectors-check
	python3 -I infra/ci/messages_gate.py $(MESSAGES_GATE) $(MESSAGES)/Cargo.lock docs/vectors/messages-v1.json

messages-vectors-independent:
	venv="$(QA)/tmp/independent-venv"; rm -rf "$$venv"; $(PYTHON) -I -m venv "$$venv"; \
	"$$venv/bin/python" -I -m pip install --quiet --disable-pip-version-check --no-deps --require-hashes --only-binary :all: \
		-r $(INDEPENDENT)/requirements.txt; \
	"$$venv/bin/python" -I $(INDEPENDENT)/rederive.py docs/vectors/messages-v1.json

messages-olm-interop:
	cd $(MESSAGES) && CARGO_TARGET_DIR=$(MESSAGES_TARGET) $(NICE) $(CARGO) build --locked --release --example messages_interop
	venv="$(QA)/tmp/olm-venv"; scratch=$$(mktemp -d "$(QA)/tmp/olm-interop.XXXXXX"); trap 'rm -rf "$$scratch"' EXIT; \
	rm -rf "$$venv"; $(PYTHON) -I -m venv "$$venv"; \
	"$$venv/bin/python" -I -m pip install --quiet --disable-pip-version-check --no-deps --require-hashes -r $(INDEPENDENT)/olm-requirements.txt; \
	"$$venv/bin/python" -I $(INDEPENDENT)/olm_interop.py $(MESSAGES_TARGET)/release/examples/messages_interop "$$scratch"

icons-check:
	python3 -I web/resources/icons/make_icons.py --check

text-wasm-lint: wasm-toolchain
	cd core && $(NICE) $(CARGO) clippy --locked -p doxland-text --lib --target $(WASM_TARGET) --no-default-features --features wasm -- -D warnings

e2e-test:
	cd $(E2E) && CARGO_TARGET_DIR=$(E2E_TARGET) $(NICE) $(CARGO) test --locked --release --all-targets --all-features

intel-lint: wasm-toolchain
	cd core && $(CARGO) fmt -p doxland-intel -p doxland-intel-eval -- --check
	cd core && $(NICE) $(CARGO) clippy --locked -p doxland-intel -p doxland-intel-eval --all-targets -- -D warnings
	cd core && $(NICE) $(CARGO) clippy --locked -p doxland-intel --all-targets --features highlight -- -D warnings
	cd core && $(NICE) $(CARGO) clippy --locked -p doxland-intel --lib --target $(WASM_TARGET) --no-default-features --features wasm -- -D warnings

intel-test:
	cd core && $(NICE) $(CARGO) test --locked --release -p doxland-intel -p doxland-intel-eval --all-targets
	cd core && $(NICE) $(CARGO) test --locked --release -p doxland-intel --all-targets --features highlight

intel-model-check:
	cd core && tmp=$$(mktemp -d); trap 'rm -rf "$$tmp"' EXIT; \
	$(NICE) $(CARGO) run --locked --release -p doxland-intel --example train -- --out "$$tmp" > /dev/null; \
	for f in $(INTEL_MODELS); do cmp -s "$$tmp/$$f" "$(INTEL)/src/model/data/$$f" || { echo "core/$(INTEL)/src/model/data/$$f is stale (cd core && cargo run --release -p doxland-intel --example train)"; exit 1; }; done

intel-eval:
	cd core && $(NICE) $(CARGO) build --locked --release -p doxland-intel-eval
	cd core && $(INTEL_EVAL) --corpus $(INTEL_CORPUS)/dev --gate
	cd core && $(INTEL_EVAL) --corpus $(INTEL_CORPUS)/held-out --gate
	cd core && $(INTEL_EVAL) --corpus $(INTEL_CORPUS)/adversarial --gate

intel-bench:
	cd core && $(NICE) $(CARGO) build --locked --release -p doxland-intel-eval
	cd core && INTEL_BENCH_FACTOR=$(INTEL_BENCH_FACTOR) $(INTEL_EVAL) --corpus $(INTEL_CORPUS)/dev --bench --gate

e2e-vectors-check:
	tmp=$$(mktemp -d); trap 'rm -rf "$$tmp"' EXIT; cp docs/vectors/e2e.json "$$tmp/"; \
	(cd $(E2E) && CARGO_TARGET_DIR=$(E2E_TARGET) $(NICE) $(CARGO) run --locked --release --features vectors --example vectors -- "$$tmp" > /dev/null); \
	for f in e2e-v2.json e2e-v2-large.json; do cmp -s "$$tmp/$$f" "docs/vectors/$$f" || { echo "docs/vectors/$$f is stale (cd $(E2E) && cargo run --release --features vectors --example vectors)"; exit 1; }; done

e2e-fuzz:
	@$(CARGO) +$(CORE_FUZZ_TOOLCHAIN) fuzz --version > /dev/null 2>&1 || { echo "e2e-fuzz: needs cargo-fuzz and the $(CORE_FUZZ_TOOLCHAIN) toolchain (rustup toolchain install $(CORE_FUZZ_TOOLCHAIN); cargo install cargo-fuzz --version 0.13.2 --locked)"; exit 1; }
	cd $(E2E)/fuzz && tmp=$$(mktemp -d); trap 'rm -rf "$$tmp"' EXIT; \
	for t in $(E2E_FUZZ); do \
		mkdir -p "$$tmp/$$t" "$$tmp/artifacts/$$t"; seeds=""; test -d "corpus/$$t" && seeds="corpus/$$t"; dict=""; test "$$t" = envelope && dict="-dict=envelope.dict"; \
		CARGO_BUILD_JOBS=$(CARGO_BUILD_JOBS) $(NICE) $(CARGO) +$(CORE_FUZZ_TOOLCHAIN) fuzz run "$$t" "$$tmp/$$t" $$seeds -- \
			-max_total_time=$(CORE_FUZZ_SECONDS) -rss_limit_mb=1024 $$dict -artifact_prefix="$$tmp/artifacts/$$t/" -print_final_stats=1 \
			|| { echo "e2e-fuzz: $$t failed; crashing input under $(E2E)/fuzz/artifacts/$$t"; mkdir -p "artifacts/$$t"; cp "$$tmp/artifacts/$$t/"* "artifacts/$$t/" 2> /dev/null; exit 1; }; \
	done

web-deps:
	cd web && $(COMPOSER) install --no-interaction --no-progress --prefer-dist

web-build: web-deps

web-lint:
	cd web && $(PHP) vendor/bin/pint --test
	cd web && APP_KEY=$(PHPSTAN_APP_KEY) $(NICE) $(PHP) vendor/bin/phpstan analyse --no-progress --memory-limit=1G

web-i18n:
	cd web && $(PHP) artisan doxland:i18n-check $(I18N_MODE)

web-test:
	cd web && $(call with_env,web-test.env) $(NICE) $(PHP) vendor/bin/phpunit

web-test-prod:
	cd web && $(call with_env,web-test.env) $(NICE) $(PHP) vendor/bin/phpunit --fail-on-empty-test-suite --filter ProductionModeTest

web-audit:
	cd web && $(COMPOSER) audit --locked --no-interaction --abandoned=report

client-deps:
	cd web && $(NPM) ci --no-fund --ignore-scripts

client-build: wasm-toolchain
	cd web && $(NPM) run build

client-lint: wasm-toolchain
	cd web && $(NPM) run typecheck

client-test: wasm-toolchain
	cd web && $(NPM) test

messages-wasm-vectors: client-test
	bash $(MESSAGES)/tests/wasm/run.sh

client-reproduce: wasm-toolchain
	infra/ci/client-reproduce.sh

client-audit:
	cd web && $(NPM) audit --audit-level=low

edge-build:
	cd edge && $(GO) build -trimpath -o bin/doxland-edge ./cmd/doxland-edge
	cd edge && $(GO) build -trimpath -o bin/doxland-qa-front ./cmd/doxland-qa-front

edge-lint:
	cd edge && test -z "$$(gofmt -l .)" && $(GO) vet ./...
	cd edge && $(GO) run $(STATICCHECK) ./...

edge-test:
	cd edge && $(call with_env,edge-test.env) $(GO) test -race -count=1 ./...

edge-fuzz:
	cd edge && for item in $(EDGE_FUZZ); do \
		pkg=$${item%%:*}; fn=$${item#*:}; \
		$(NICE) $(GO) test -run '^$$' -fuzz "^$$fn\$$" -fuzztime $(FUZZTIME) -parallel 4 ./internal/$$pkg/; \
	done

edge-audit:
	cd edge && $(GO) run $(GOVULNCHECK) ./...

pay-build:
	cd pay && $(GO) build -trimpath -o bin/doxland-pay ./cmd/doxland-pay
	cd pay && $(GO) build -trimpath -o bin/doxland-pay-fakes ./cmd/doxland-pay-fakes

pay-lint:
	cd pay && test -z "$$(gofmt -l .)" && $(GO) vet ./...
	cd pay && $(GO) run $(STATICCHECK) ./...
	grep -qx 'toolchain go1.26.11' pay/go.mod || { echo "pay/go.mod must pin toolchain go1.26.11 like edge and cli"; exit 1; }

pay-test:
	cd pay && $(call with_env,pay-test.env) DOXLAND_PAY_TEST_REQUIRED=1 $(NICE) $(GO) test -race -count=1 ./...

pay-scenarios:
	cd pay && $(call with_env,pay-test.env) DOXLAND_PAY_TEST_REQUIRED=1 $(NICE) $(GO) test -race -count=1 -v ./internal/scenarios/

pay-audit:
	cd pay && $(GO) run $(GOVULNCHECK) ./...

pay-vectors:
	cd pay && $(GO) run ./cmd/doxland-pay vectors $(CURDIR)/docs/vectors/internal-hmac-v2.json

pay-vectors-check:
	tmp=$$(mktemp -d); trap 'rm -rf "$$tmp"' EXIT; \
	(cd pay && $(GO) run ./cmd/doxland-pay vectors "$$tmp/internal-hmac-v2.json"); \
	cmp -s "$$tmp/internal-hmac-v2.json" docs/vectors/internal-hmac-v2.json || { echo "docs/vectors/internal-hmac-v2.json is stale (make pay-vectors)"; exit 1; }

tg-build:
	cd tgbot && $(GO) build -trimpath -o bin/doxland-tgbot ./cmd/doxland-tgbot
	cd tgbot && $(GO) build -trimpath -o bin/doxland-tg-fakeapi ./cmd/doxland-tg-fakeapi

tg-lint:
	cd tgbot && test -z "$$(gofmt -l .)" && $(GO) vet ./...
	cd tgbot && $(GO) run $(STATICCHECK) ./...
	grep -qx 'toolchain go1.26.11' tgbot/go.mod || { echo "tgbot/go.mod must pin toolchain go1.26.11 like edge and cli"; exit 1; }

tg-test:
	cd tgbot && $(call with_env,tgbot-test.env) $(NICE) $(GO) test -race -count=1 ./...

tg-audit:
	cd tgbot && $(GO) run $(GOVULNCHECK) ./...

tg-catalog:
	cd web && APP_ENV=testing APP_KEY=$(PHPSTAN_APP_KEY) $(PHP) artisan doxland:bot-catalog --out=$(CURDIR)/tgbot/internal/i18n/catalog.json

tg-catalog-check:
	tmp=$$(mktemp -d); trap 'rm -rf "$$tmp"' EXIT; \
	(cd web && APP_ENV=testing APP_KEY=$(PHPSTAN_APP_KEY) $(PHP) artisan doxland:bot-catalog --out="$$tmp/catalog.json" > /dev/null); \
	cmp -s "$$tmp/catalog.json" tgbot/internal/i18n/catalog.json || { echo "tgbot/internal/i18n/catalog.json is stale (make tg-catalog)"; exit 1; }

cards-build:
	cd cards && $(GO) build -trimpath -o bin/doxland-cards ./cmd/doxland-cards

cards-lint:
	cd cards && test -z "$$(gofmt -l .)" && $(GO) vet ./...
	cd cards && $(GO) run $(STATICCHECK) ./...
	grep -qx 'toolchain go1.26.11' cards/go.mod || { echo "cards/go.mod must pin toolchain go1.26.11 like edge and cli"; exit 1; }

cards-test:
	cd cards && $(NICE) $(GO) test -race -count=1 ./...

cards-audit:
	cd cards && $(GO) run $(GOVULNCHECK) ./...

cards-fonts:
	cp web/resources/data/banner-fonts.json cards/internal/fonts/banner-fonts.json

cards-fonts-check:
	cmp -s web/resources/data/banner-fonts.json cards/internal/fonts/banner-fonts.json || { echo "cards/internal/fonts/banner-fonts.json differs from the client's fonts (make cards-fonts)"; exit 1; }

storage-bench:
	cd tgbot && $(NICE) $(GO) test -run '^$$' -bench '^BenchmarkOpen' -benchtime 2s ./internal/seal/
	test -S $(QA)/run/keyd/tgbot.sock || { echo "the QA key service is not running (infra/dev/stack.sh start keyd)"; exit 1; }
	cd tgbot && DOXLAND_KEYD_BENCH_SOCKET=$(QA)/run/keyd/tgbot.sock $(GO) test -count=1 -run '^TestStorageBudgetAgainstRunningKeyd$$' -v ./internal/keyd/

seal-canary:
	infra/dev/stack.sh seal-canary

cli-build:
	cd cli && $(GO) build -trimpath -o bin/doxland ./cmd/doxland

sealpaste:
	cd cli && $(GO) build -trimpath -o bin/sealpaste ./tools/sealpaste

loadgen:
	cd cli && $(GO) build -trimpath -o bin/loadgen ./tools/loadgen

accountproof:
	cd cli && $(GO) build -trimpath -o bin/accountproof ./tools/accountproof

cli-docs: cli-build
	mkdir -p cli/bin/share/man/man1 cli/bin/share/completions
	cli/bin/doxland man > cli/bin/share/man/man1/doxland.1
	cli/bin/doxland completion bash > cli/bin/share/completions/doxland.bash
	cli/bin/doxland completion zsh > cli/bin/share/completions/_doxland
	cli/bin/doxland completion fish > cli/bin/share/completions/doxland.fish

cli-lint:
	cd cli && test -z "$$(gofmt -l .)" && $(GO) vet ./...
	cd cli && $(GO) run $(STATICCHECK) ./...

cli-test:
	cd cli && $(NICE) $(GO) test -race -count=1 ./...

cli-media:
	$(NICE) core/crates/doxland-media/build-wasm.sh $(CURDIR)/cli/internal/media
	chmod 0644 cli/internal/media/doxland_media.wasm
	printf 'package media\n\nconst ModuleSHA256 = "%s"\n' "$$(sha256sum cli/internal/media/doxland_media.wasm | cut -d' ' -f1)" > cli/internal/media/pin.go

cli-media-check:
	tmp="$$(mktemp -d)"; trap 'rm -rf "$$tmp"' EXIT; \
	$(NICE) core/crates/doxland-media/build-wasm.sh "$$tmp" > /dev/null; \
	cmp -s "$$tmp/doxland_media.wasm" cli/internal/media/doxland_media.wasm || { echo "cli/internal/media/doxland_media.wasm differs from the reproducible media build (make cli-media)"; exit 1; }; \
	grep -q "$$(sha256sum cli/internal/media/doxland_media.wasm | cut -d' ' -f1)" cli/internal/media/pin.go || { echo "cli/internal/media/pin.go does not pin the embedded module (make cli-media)"; exit 1; }

cli-fuzz:
	cd cli && for item in $(CLI_FUZZ); do \
		pkg=$${item%%:*}; fn=$${item#*:}; \
		$(NICE) $(GO) test -run '^$$' -fuzz "^$$fn\$$" -fuzztime $(FUZZTIME) -parallel 4 ./internal/$$pkg/; \
	done

cli-audit:
	cd cli && $(GO) run $(GOVULNCHECK) ./...

scanner-deps:
	cd scanner && $(UV) sync --frozen --python $(PYTHON)

scanner-build: scanner-deps

scanner-lint:
	cd scanner && $(UV) run --frozen ruff check .
	cd scanner && $(UV) run --frozen ruff format --check .
	cd scanner && $(UV) run --frozen mypy

scanner-test:
	cd scanner && $(call with_env,scanner-test.env) $(UV) run --frozen pytest -q

scanner-bench:
	cd scanner && $(NICE) $(UV) run --frozen python -I -m doxland_scanner.bench $(BENCH_ARGS)

scanner-audit:
	tmp=$$(mktemp -d); trap 'rm -rf "$$tmp"' EXIT; \
	cd scanner && $(UV) export --frozen --format requirements-txt --no-emit-project --all-groups -o "$$tmp/requirements.txt" > /dev/null; \
	$(PIP_AUDIT) --strict --disable-pip --require-hashes -r "$$tmp/requirements.txt"

infra-lint:
	$(SHELLCHECK) -x $$(find infra -name '*.sh' -type f -not -path '*/seed/pastes/*' | sort)
	$(UV) run --frozen --project scanner ruff check --config infra/ruff.toml infra
	$(UV) run --frozen --project scanner ruff format --config infra/ruff.toml --check infra
	$(UV) run --frozen --project scanner mypy --strict --python-version 3.14 --no-incremental $(INFRA_PY)
	for f in $$(find infra -name '*.php' -type f | sort); do $(PHP) -l "$$f" > /dev/null; done
	python3 -I infra/dev/pay/provision.py check infra/dev/pay/addresses.txt > /dev/null
	infra/ci/check-hosts.sh
	infra/ci/check-configs.sh

infra-observability:
	infra/ci/check-observability.sh

infra-test:
	$(UV) run --frozen --project scanner pytest -q -p no:cacheprovider -o "pythonpath=infra/ci infra/ci/api" \
		-o asyncio_default_fixture_loop_scope=function infra/ci/tests

api-bundle:
	$(API_TOOL) bundle

api-bundle-check:
	$(API_TOOL) bundle --check

api-lint:
	$(API_TOOL) lint docs/openapi.yaml

client-api-deps:
	cd $(CLIENT_API) && $(NPM) ci --no-fund --no-audit --ignore-scripts > /dev/null

api-codegen: client-api-deps
	$(API_TOOL) codegen
	test -z "$$(gofmt -l $(EDGE_API_TABLE))" || { echo "api-codegen: $(EDGE_API_TABLE) is not gofmt-clean"; exit 1; }
	cd $(CLIENT_API) && node scripts/generate.mjs ../../docs/openapi.yaml src/schema.ts

api-codegen-check: client-api-deps
	$(API_TOOL) codegen --check
	test -z "$$(gofmt -l $(EDGE_API_TABLE))" || { echo "api-codegen: $(EDGE_API_TABLE) is not gofmt-clean"; exit 1; }
	cd $(CLIENT_API) && tmp=$$(mktemp -d); trap 'rm -rf "$$tmp"' EXIT; \
		node scripts/generate.mjs ../../docs/openapi.yaml "$$tmp/schema.ts"; \
		cmp -s "$$tmp/schema.ts" src/schema.ts || { echo "$(CLIENT_API)/src/schema.ts differs from a fresh openapi-typescript run (make api-codegen)"; exit 1; }

api-record:
	rm -rf $(API_RECORD); mkdir -p $(API_RECORD)/core $(API_RECORD)/web
	cd core && $(call with_env,core-test.env) DOXLAND_API_RECORD=$(API_RECORD)/core $(NICE) $(CARGO) test --locked --test core $(API_RECORD_CORE_FILTER)
	cd web && $(call with_env,web-test.env) DOXLAND_API_RECORD=$(API_RECORD)/web $(NICE) $(PHP) vendor/bin/phpunit $(if $(API_RECORD_WEB_FILTER),--filter $(API_RECORD_WEB_FILTER))

api-contract:
	$(API_TOOL) contract docs/openapi.yaml $(API_RECORD)/core $(API_RECORD)/web

api-check: api-bundle-check api-lint api-codegen-check api-record api-contract client-api-test

client-api-test: client-api-deps
	cd $(CLIENT_API) && $(NPM) run --silent check

client-api-audit:
	cd $(CLIENT_API) && $(NPM) audit --audit-level=low

contracts-record:
	cd core && $(call with_env,core-test.env) DOXLAND_CONTRACTS_RECORD=$(CURDIR)/docs/contracts/internal $(NICE) $(CARGO) test --locked --test core $(CONTRACTS_FILTER)

contracts-check:
	tmp=$$(mktemp -d); trap 'rm -rf "$$tmp"' EXIT; \
	(cd core && $(call with_env,core-test.env) DOXLAND_CONTRACTS_RECORD="$$tmp" $(NICE) $(CARGO) test --locked --test core $(CONTRACTS_FILTER) > /dev/null); \
	diff -r "$$tmp" docs/contracts/internal > /dev/null || { echo "docs/contracts/internal differs from the payloads core records (make contracts-record)"; exit 1; }

kek-drill:
	infra/dev/stack.sh drill kek-restart

group-removal-drill:
	infra/dev/stack.sh drill group-removal

vectors:
	node docs/vectors/generate.mjs

vectors-check:
	tmp=$$(mktemp -d); node docs/vectors/generate.mjs "$$tmp"; \
	for f in hmac.json pow.json e2e.json; do cmp -s "$$tmp/$$f" "docs/vectors/$$f" || { echo "docs/vectors/$$f is stale"; rm -rf "$$tmp"; exit 1; }; done; \
	rm -rf "$$tmp"

stack-start:
	infra/dev/stack.sh start

stack-stop:
	infra/dev/stack.sh stop

stack-status:
	infra/dev/stack.sh status

stack-doctor:
	infra/dev/stack.sh doctor

seed:
	infra/dev/stack.sh seed

release:
	infra/release/build.sh

smoke:
	infra/dev/stack.sh smoke

stack-prod:
	infra/dev/stack.sh start web-prod edge-prod front

smoke-prod:
	infra/dev/stack.sh smoke --prod
