.PHONY: build check install uninstall

build:
	cargo build --release

check: test-prune test-prune-days3
	cargo fmt --check
	cargo clippy -- -D warnings
	cargo test

install: build
	install -D target/release/aegis $(HOME)/.local/bin/aegis
	@# Never overwrite a real tariff: it is the user's contract, not a default.
	@if [ -e $(HOME)/.config/aegis/tariff ]; then \
	  echo "tariff kept: $(HOME)/.config/aegis/tariff"; \
	else \
	  install -D -m 644 config/tariff.example $(HOME)/.config/aegis/tariff; \
	  echo "tariff installed (example rate - edit it): $(HOME)/.config/aegis/tariff"; \
	fi
	install -D systemd/aegis-ingest.service $(HOME)/.config/systemd/user/aegis-ingest.service
	install -D systemd/aegis-ingest.timer $(HOME)/.config/systemd/user/aegis-ingest.timer
	systemctl --user daemon-reload
	loginctl enable-linger $$USER
	systemctl --user enable --now aegis-ingest.timer

uninstall:
	systemctl --user disable --now aegis-ingest.timer || true
	rm -f $(HOME)/.config/systemd/user/aegis-ingest.{service,timer}
	systemctl --user daemon-reload
	rm -f $(HOME)/.local/bin/aegis
	@echo "NOTE: tariff kept at $(HOME)/.config/aegis/tariff; derived history kept at \$${XDG_DATA_HOME:-~/.local/share}/aegis/ — deleting it removes all folded history"

test-prune:
	bash tests/prune.sh

test-prune-days3:
	bash tests/prune_days3.sh
