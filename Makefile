# Actions courantes du dépôt. `make` seul affiche la liste.

CARGO ?= cargo
PLUGIN := extensions/jetbrains
GRADLE := sh ./gradlew --console=plain
# Arguments de lazyshell pour `make run` : make run ARGS="status demo/blog"
ARGS ?=
# Une seule tape pour `make demo` : make demo TAPE=hero
TAPE ?=
PORT ?= 8000

.DEFAULT_GOAL := help

##@ Développement

.PHONY: build release run install
build: ## Compile en debug
	$(CARGO) build

release: ## Compile en release (target/release/lazyshell)
	$(CARGO) build --release

run: ## Lance lazyshell depuis les sources (ARGS="…")
	$(CARGO) run -- $(ARGS)

install: ## Installe le binaire local avec cargo
	$(CARGO) install --path . --locked

##@ Qualité

.PHONY: test fmt fmt-check lint check ci
test: ## Lance les tests Rust
	$(CARGO) test --locked

fmt: ## Formate le code Rust
	$(CARGO) fmt --all

fmt-check: ## Vérifie le formatage sans rien modifier
	$(CARGO) fmt --all -- --check

lint: ## Clippy, avertissements refusés
	$(CARGO) clippy --all-targets --locked -- -D warnings

check: fmt-check lint test ## Vérifications Rust de la CI

ci: check plugin-test plugin ## Toute la CI : Rust et plugin JetBrains

##@ Plugin JetBrains

.PHONY: plugin plugin-test plugin-run
plugin: ## Construit le zip (extensions/jetbrains/build/distributions)
	cd $(PLUGIN) && $(GRADLE) buildPlugin

plugin-test: ## Tests unitaires du plugin
	cd $(PLUGIN) && $(GRADLE) test

plugin-run: ## Ouvre un IDE bac à sable avec le plugin
	cd $(PLUGIN) && $(GRADLE) runIde

##@ Documentation et publication

.PHONY: docs demo next-version
docs: ## Sert docs/ sur http://localhost:8000 (PORT=…)
	python3 -m http.server --directory docs --bind 127.0.0.1 $(PORT)

demo: ## Régénère les GIF avec vhs (TAPE=hero|logs|panels)
	demo/record.sh $(TAPE)

next-version: ## Affiche le prochain tag calculé par la CI (rien si aucun)
	bash .github/scripts/next-version.sh

##@ Divers

.PHONY: clean help
clean: ## Supprime les produits de compilation
	$(CARGO) clean
	cd $(PLUGIN) && $(GRADLE) clean

help: ## Affiche cette aide
	@awk 'BEGIN { FS = ":.*## " } \
		/^##@ / { printf "\n%s\n", substr($$0, 5) } \
		/^[a-z-]+:.*## / { printf "  make %-14s %s\n", $$1, $$2 }' $(MAKEFILE_LIST)
