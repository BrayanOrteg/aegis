.PHONY: build check install uninstall

build:
	cargo build --release

check: test-prune
	cargo fmt --check
	cargo clippy -- -D warnings
	cargo test

install: build
	install -D target/release/aegis $(HOME)/.local/bin/aegis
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
	@echo "NOTE: derived history kept at \$${XDG_DATA_HOME:-~/.local/share}/aegis/ — deleting it removes all folded history"

test-prune:
	bash tests/prune.sh
