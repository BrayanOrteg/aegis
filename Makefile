.PHONY: build check install uninstall install-meter meter-status privacy selfcost

build:
	cargo build --release

check: privacy test-prune test-prune-days3 test-oracle
	cargo fmt --check
	cargo clippy -- -D warnings
	cargo test

install: build
	install -D target/release/aegis $(HOME)/.local/bin/aegis
	install -D target/release/aegis-app $(HOME)/.local/bin/aegis-app
	@# Never overwrite a real tariff: it is the user's contract, not a default.
	@if [ -e $(HOME)/.config/aegis/tariff ]; then \
	  echo "tariff kept: $(HOME)/.config/aegis/tariff"; \
	else \
	  install -D -m 644 config/tariff.example $(HOME)/.config/aegis/tariff; \
	  echo "tariff installed (example rate - edit it): $(HOME)/.config/aegis/tariff"; \
	fi
	install -D systemd/aegis-ingest.service $(HOME)/.config/systemd/user/aegis-ingest.service
	install -D systemd/aegis-ingest.timer $(HOME)/.config/systemd/user/aegis-ingest.timer
	install -D systemd/aegis-app.service $(HOME)/.config/systemd/user/aegis-app.service
	systemctl --user daemon-reload
	loginctl enable-linger $$USER
	systemctl --user enable --now aegis-ingest.timer
	systemctl --user enable aegis-app.service
	@# Only inside a graphical session; the next login starts it otherwise.
	@! systemctl --user -q is-active graphical-session.target || systemctl --user restart aegis-app.service

uninstall:
	systemctl --user disable --now aegis-ingest.timer aegis-app.service || true
	rm -f $(addprefix $(HOME)/.config/systemd/user/,aegis-ingest.service aegis-ingest.timer aegis-app.service)
	systemctl --user daemon-reload
	rm -f $(HOME)/.local/bin/aegis $(HOME)/.local/bin/aegis-app
	@echo "NOTE: tariff kept at $(HOME)/.config/aegis/tariff; derived history kept at \$${XDG_DATA_HOME:-~/.local/share}/aegis/ — deleting it removes all folded history"

test-prune:
	bash tests/prune.sh

test-prune-days3:
	bash tests/prune_days3.sh

test-oracle:
	cargo build -q
	bash tests/oracle.sh

# No personal paths in tests or code (README "Privacy gate").
privacy:
	@! grep -rn '/home/brayan' tests/ src/ || { echo "FAIL: personal path in tests/ or src/"; exit 1; }

# Self-cost of the TUI (installed binary), ~2 min.
selfcost:
	bash tools/selfcost.sh

# meter/power-meter is the source of truth for the root sampler. It runs as
# root from /usr/local/bin, so deploying it needs sudo.
install-meter:
	sudo install -m 755 meter/power-meter /usr/local/bin/power-meter
	sudo install -m 644 meter/power-meter.service /etc/systemd/system/power-meter.service
	sudo systemctl daemon-reload
	sudo systemctl restart power-meter

# Does the deployed sampler match the repo?
meter-status:
	@cmp -s meter/power-meter /usr/local/bin/power-meter && echo "power-meter: deployed == repo" || echo "power-meter: DRIFT, run make install-meter"
