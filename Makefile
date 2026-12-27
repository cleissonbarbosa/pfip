# PFIP — Makefile
# Comandos úteis de desenvolvimento, verificação, build e operação local.

SHELL := /usr/bin/env bash
.DEFAULT_GOAL := help

GLEAM := $(shell command -v gleam 2>/dev/null || echo "$(HOME)/.local/bin/gleam")
BUN := $(shell command -v bun 2>/dev/null || echo "bun")
PFIP_BIN ?= $(HOME)/.cargo/bin/pfip
DEMO_DIR ?= /tmp/pfip-demo
DEMO_ENV := PFIP_HOME=$(DEMO_DIR) PFIP_KEY_BACKEND=file

.PHONY: help \
	check fmt fmt-check lint test test-rust test-web coverage audit check-docs \
	third-party-notices check-notices check-bundle check-version smoke-test \
	web-deps web-build build build-release install install-desktop \
	demo-seed demo-serve demo-open demo-doctor demo-clean \
	serve open doctor backup backup-verify plugin-install clean

help: ## Mostra esta lista de comandos
	@awk 'BEGIN {FS = ":.*##"; printf "\n\033[1mPFIP — comandos disponíveis\033[0m\n\n"} \
		/^##@/ { printf "\n\033[1;34m%s\033[0m\n", substr($$0, 5) } \
		/^[a-zA-Z0-9_-]+:.*?##/ { printf "  \033[36m%-18s\033[0m %s\n", $$1, $$2 } \
		END { printf "\n" }' $(MAKEFILE_LIST)

##@ Qualidade e testes

check: fmt-check lint test smoke-test check-docs check-notices check-bundle check-version ## Roda todas as verificações, as mesmas da integração contínua

fmt: ## Formata código Rust e Gleam
	cargo fmt --all
	cd web && $(GLEAM) format

fmt-check: ## Verifica formatação sem alterar arquivos
	cargo fmt --all -- --check
	cd web && $(GLEAM) format --check

lint: ## Executa clippy estrito em todo o workspace (avisos como erro)
	cargo clippy --workspace --all-targets -- -D warnings

test: test-rust test-web ## Executa todos os testes (Rust + Gleam)

test-rust: ## Executa a suíte completa de testes Rust
	cargo test --workspace

test-web: web-deps ## Executa os testes Gleam/Lustre (unidade, contraste WCAG 2.2 AA, decodificação e telas)
	cd web && $(GLEAM) test

smoke-test: ## Usa o programa compilado como uma pessoa usaria, só com dados fictícios
	cargo build -p pfip-cli
	python3 scripts/smoke-test.py target/debug/pfip

coverage: ## Mede cobertura do workspace Rust com cargo-llvm-cov
	cargo +nightly llvm-cov --workspace --summary-only

audit: ## Verifica vulnerabilidades conhecidas nas dependências (cargo-audit)
	cargo audit

define CHECK_DOCS_PY
import re, pathlib, sys
root = pathlib.Path(".")
broken = []
for md in [*root.glob("docs/**/*.md"), *root.glob("*.md"), *root.glob(".github/**/*.md")]:
    txt = md.read_text()
    for m in re.finditer(r"\[[^\]]+\]\(([^)]+)\)", txt):
        href = m.group(1).split("#")[0].strip()
        if not href or href.startswith(("http://", "https://", "mailto:", "pfip://")):
            continue
        if not (md.parent / href).resolve().exists():
            broken.append((str(md), href))
cpf_re = re.compile(r"\b\d{3}\.\d{3}\.\d{3}-\d{2}\b")
# PFIP client tokens are `pfip_` + 64 lowercase hex chars; the all-zero value is a synthetic test placeholder.
secret_re = re.compile(r"(BEGIN (RSA|OPENSSH|EC) PRIVATE KEY|gho_[A-Za-z0-9]{20,}|sk-[A-Za-z0-9]{20,}|pfip_(?!0{64})[0-9a-f]{64})")
hits = []
for p in root.rglob("*"):
    if any(part in {".git", "target", ".agents", "build", "dist", ".lustre", "node_modules"} for part in p.parts) or not p.is_file():
        continue
    t = p.read_text(errors="ignore")
    if cpf_re.search(t) or secret_re.search(t):
        hits.append(str(p))
print(f"Links quebrados: {len(broken)} | Segredos/CPF: {len(hits)}")
if broken:
    print("Links:", broken)
if hits:
    print("Hits:", hits)
sys.exit(1 if broken or hits else 0)
endef
export CHECK_DOCS_PY

check-docs: ## Valida links internos da documentação e varre segredos/CPF no repositório
	@python3 -c "$$CHECK_DOCS_PY"

third-party-notices: web-deps ## Gera THIRD-PARTY-NOTICES.md a partir das versões fixadas
	cargo fetch --locked
	python3 scripts/third-party-notices.py

check-notices: web-deps ## Verifica se THIRD-PARTY-NOTICES.md está em dia com as dependências
	cargo fetch --locked
	python3 scripts/third-party-notices.py --check

check-bundle: web-deps ## Verifica se o dashboard compilado vem do código em web/src/
	cd web && $(GLEAM) build --target javascript
	cd web && $(BUN) build ./src/ffi/bootstrap.mjs --outfile=build/check/pfip_web.mjs --minify --target=browser
	cmp web/build/check/pfip_web.mjs web/priv/static/pfip_web.mjs
	cmp web/build/packages/gleass/priv/static/gleass.css web/priv/static/gleass.css

check-version: ## Confere as versões e testa a preparação e a publicação automática
	python3 scripts/release.py check
	python3 -B -m unittest discover -s scripts -p 'test_release_*.py'

##@ Frontend (Gleam + Lustre) e Build

web-deps: ## Baixa dependências Gleam e npm em web/
	cd web && $(GLEAM) deps download
	cd web && $(BUN) install --frozen-lockfile

web-build: web-deps ## Compila e minifica os arquivos do dashboard em web/priv/static/
	cd web && $(GLEAM) build --target javascript
	cd web && $(BUN) build ./src/ffi/bootstrap.mjs --outfile=./priv/static/pfip_web.mjs --minify --target=browser
	cp web/build/packages/gleass/priv/static/gleass.css web/priv/static/gleass.css
	node --check web/priv/static/pfip_web.mjs

build: web-build ## Compila o frontend e todo o workspace Rust (debug)
	cargo build --workspace

build-release: web-build ## Compila o frontend e o binário pfip otimizado (release)
	cargo build --release -p pfip-cli

install: web-build ## Instala o binário pfip localmente em ~/.cargo/bin/pfip
	cargo install --path crates/pfip-cli
	$(MAKE) install-desktop

install-desktop: ## Instala a janela desktop e o atalho Linux usando o binário PFIP_BIN
	/usr/bin/python3 desktop/install.py "$(PFIP_BIN)"

##@ Ambiente de demonstração (dados 100% fictícios em $(DEMO_DIR))

demo-seed: ## Cria/recria ambiente isolado de demonstração com carteira fictícia e retratos
	rm -rf $(DEMO_DIR)
	$(DEMO_ENV) cargo run -p pfip-cli -- dev seed --dir $(DEMO_DIR)

demo-serve: ## Sobe o pfip serve (MCP + HTTP + Dashboard + SSE + Agendador) no ambiente de demo
	$(DEMO_ENV) cargo run -p pfip-cli -- serve --verbose

demo-open: ## Abre o dashboard autenticado apontando para o ambiente de demo
	$(DEMO_ENV) cargo run -p pfip-cli -- open

demo-doctor: ## Roda pfip doctor no ambiente de demo
	$(DEMO_ENV) cargo run -p pfip-cli -- doctor

demo-clean: ## Remove o diretório temporário de demonstração
	rm -rf $(DEMO_DIR)

##@ Operação local (ambiente real do usuário)

serve: ## Inicia o serviço pfip serve no ambiente real (~/.local/share/pfip)
	cargo run -p pfip-cli -- serve

open: ## Abre o dashboard autenticado no ambiente real
	cargo run -p pfip-cli -- open

doctor: ## Executa diagnóstico no ambiente real
	cargo run -p pfip-cli -- doctor

backup: ## Gera um backup imediato no ambiente real
	cargo run -p pfip-cli -- backup now

backup-verify: ## Verifica a restauração do último backup no ambiente real
	cargo run -p pfip-cli -- backup verify

##@ Clientes de IA

PLUGIN_CLIENT ?= claude-code

plugin-install: export PLUGIN_CLIENT := $(PLUGIN_CLIENT)
plugin-install: export PFIP := $(PFIP)
plugin-install: export PLUGIN_TOKEN_NAME := $(PLUGIN_TOKEN_NAME)
plugin-install: export PLUGIN_NEW_TOKEN := $(PLUGIN_NEW_TOKEN)
plugin-install: ## Instala o plugin no Claude Code ou no Codex (PLUGIN_CLIENT=codex, PLUGIN_TOKEN_NAME, PLUGIN_NEW_TOKEN=1)
	@case "$$PLUGIN_CLIENT" in \
		claude-code) bash scripts/claude-plugin-install.sh ;; \
		codex) python3 scripts/codex-plugin-install.py ;; \
		*) printf 'Erro: use PLUGIN_CLIENT=claude-code ou PLUGIN_CLIENT=codex.\n' >&2; exit 1 ;; \
	esac

##@ Limpeza

clean: ## Remove artefatos de compilação Rust e Gleam
	cargo clean
	rm -rf web/build
