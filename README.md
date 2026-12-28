# Canyon Wing

An arcade flight game in Rust and wgpu. You fly a space fighter towards the horizon,
through canyons, over rivers and seas, past forests and space cities, to the gate at the
end of the level. The look is a colourful 3D cartoon with real shadows.

![A battleship has found the fighter with its search light](docs/battleship.jpg)

| Emerald Valley | Sunset Archipelago |
| --- | --- |
| ![Waterfall in a canyon of Emerald Valley](docs/emerald-valley.jpg) | ![Waterfall and a city behind the canyon in Sunset Archipelago](docs/sunset-archipelago.jpg) |

| Red Canyon | Neon Frost |
| --- | --- |
| ![Lava comes down a wall of the Red Canyon](docs/red-canyon.jpg) | ![Lightning lights up a neon city in Neon Frost](docs/neon-frost.jpg) |

## Play

```bash
make run-windows   # from WSL: build and play directly in Windows (fastest graphics)
make run           # build and play on this system
make dist-windows  # one canyonwing.exe in dist/, needs nothing else
```

`make help` lists the rest. Options go through `ARGS`, for example
`make run-windows ARGS="--level 3 --seed 42"`; `--help` lists them.

| Key | What |
| --- | --- |
| Up, Down or W, S | climb, dive; to swap them choose "Up/down" in the menu or press I |
| Left, Right or A, D | turn |
| Space, left mouse button | gun |
| X, F, right Ctrl, right mouse button | missile; follows the enemy marked LOCK |
| E, C, middle mouse button | pulse: burns all missiles, shots and mines near you; ready again after 9 s |
| Shift / Q | boost / brake |
| Esc, P | pause; again to go on |
| Arrows, then Enter or Space | select and choose in every menu |
| F3, M, F11 | quality, sound, full screen |

## Building

You need **Rust 1.95 or newer**. The one in your Linux distribution is often too old; get the
current one from [rustup.rs](https://rustup.rs). `cargo --version` shows what you have.

On Linux the sound also needs the ALSA development files:

```bash
sudo dnf install gcc make pkgconf-pkg-config alsa-lib-devel              # Fedora
sudo apt install build-essential pkg-config libasound2-dev               # Debian, Ubuntu
sudo pacman -S --needed base-devel alsa-lib                              # Arch
sudo zypper install gcc make pkg-config alsa-devel                       # openSUSE
```

Without them the build stops with `failed to run custom build command for alsa-sys`.
Then `make run` builds and starts the game.

## Rules

- Left and right turn the fighter. When you release the keys it levels out and keeps its
  direction.
- The fighter always flies forward. It cannot go higher than 240 m, and many mountains
  are taller, so the way leads through the canyons.
- Ground, water, trees and buildings destroy the fighter. You have three.
- Flying through a rock arch or under a high bridge gives 300 points, once for each. The
  small map shows them as yellow lines.
- Shots and collisions with enemies cost shield. It recovers after six quiet seconds.
- Rings: green repairs the shield, blue gives missiles, gold gives points.
- Enemies: drones, turrets, fighters and floating mines.
- Launchers guard the way in and out of every city with homing missiles. Four ways to
  survive: the pulse (E), shooting the missile, a sharp turn, or destroying the launcher
  first with a missile of your own. On the easy level the pulse goes off by itself.
- Lava comes down some walls of the Red Canyon. It only lights the way. Villages, bridges,
  boats and birds are not enemies; houses, bridges and boats are solid.
- Battleships, 435 m long, slowly cross the route over the sea and wide valleys. There is
  always room to fly below them. They take many hits and are worth 1500 points. Their search
  light looks for you: when it turns red, all guns fire at you much faster. A sharp turn or a
  mountain in between shakes it off.
- A battleship has four parts to shoot off, 300 points each: without its search light it shoots
  blindly, without bow gun and belly guns it does not shoot, without engines it burns out and
  sinks. Missiles go for the marked part.

## Levels

| | Level | Difficulty |
| --- | --- | --- |
| 1 | Emerald Valley | easy |
| 2 | Sunset Archipelago | medium |
| 3 | Red Canyon | hard |
| 4 | Neon Frost | extreme |

The map is generated before each start and shown in the briefing; N makes another one.
The canyon is laid out first and the mountains are raised around it. Every new map is
checked for an open way before you fly it.

## Where things are

| File | What |
| --- | --- |
| `src/level.rs` | the four levels: colours, size, speed, enemies; tune the game here |
| `src/map.rs` | map generation and the check for an open way |
| `src/game.rs` | flight, weapons, enemies, damage, effects, camera |
| `src/mesh.rs` | all models, built in code |
| `src/render.rs`, `src/shaders/` | drawing |
| `src/ui.rs` | menus and flight display |
| `src/sound.rs` | sound effects and music, computed in code |
| `src/app.rs` | window, keys, saved scores |

Best scores and settings are kept in `%APPDATA%\canyonwing\saved.txt` on Windows and in
`~/.local/share/canyonwing/saved.txt` on Linux.

Pictures without a window, for checking changes:

```bash
./target/release/canyonwing --level 4 --at 5000 --after 2 --screenshot out.png
```

## Licence

[MIT](LICENSE)
