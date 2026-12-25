# Canyon Wing - run "make help" for the list of commands.
WINBIN := target/x86_64-pc-windows-gnullvm/release/canyonwing.exe
STRIP  := tools/cache/llvm-mingw/bin/llvm-strip
ARGS   ?=

.PHONY: help build run windows run-windows dist-windows test screenshots clean

help:
	@echo "make build         build the game for this system"
	@echo "make run           build and play on this system"
	@echo "make windows       build the Windows version (from Linux or WSL)"
	@echo "make run-windows   from WSL: build the Windows version and play it in Windows"
	@echo "make dist-windows  put a single canyonwing.exe into dist/ to copy anywhere"
	@echo "make test          run all tests"
	@echo "make screenshots   one picture of every level into screenshots/"
	@echo "make clean         remove build results"
	@echo "Options for the game: make run ARGS=\"--level 2 --fullscreen\""

build:
	cargo build --release

# Also works in Windows itself, where Rust and make are installed
run:
	cargo run --release -- $(ARGS)

windows:
	./tools/build_windows.sh

run-windows: windows
	./$(WINBIN) $(ARGS)

dist-windows: windows
	mkdir -p dist
	$(STRIP) $(WINBIN) -o dist/canyonwing.exe
	@ls -lh dist/canyonwing.exe

test:
	cargo test --release

screenshots: build
	@mkdir -p screenshots
	@for l in 1 2 3 4; do ./target/release/canyonwing --level $$l --at 1500 --screenshot screenshots/level$$l.png || exit 1; done

clean:
	cargo clean
