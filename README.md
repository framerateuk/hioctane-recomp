# Hi-Octane Recomp

**Hi-Octane like you've never seen it before: high res, widescreen and full GPU support, giving it
the 3DFX-style makeover it never had back in the day.**

<p align="center">
  <img src="assets/hioctane/windows-ultrawide-hud.jpg" width="100%" alt="Hi-Octane Recomp on Windows at 3840 x 1600: a rival targeted ahead, explosions up the hill, the HUD spread out to the sides">
</p>
<p align="center"><em>On Windows at 3840 x 1600 (21:9 ultrawide).</em></p>

<p align="center">
  <img src="assets/hioctane/deck-pack.jpg" width="49%" alt="Hi-Octane Recomp on the Steam Deck: lap 3 of 11, side by side with a rival, another craft overhead">
  <img src="assets/hioctane/deck-canyon.jpg" width="49%" alt="Hi-Octane Recomp on the Steam Deck: a target locked ahead in the canyon, smoke over the track">
</p>
<p align="center"><em>On the Steam Deck (1280 x 800), the Modern Renderer at 60 fps.</em></p>

**Hi-Octane** (Bullfrog Productions, 1995) running natively on Windows 10 / 11 and on the Steam
Deck: no DOSBox, no emulator. The game's own code runs directly on your processor, with a modern
renderer, widescreen, 60 frames a second and controller support around it.

This is a fork of [ScreamerRally-Recomp](https://github.com/Rick-Barber/ScreamerRally-Recomp),
which does the same for Screamer Rally (1997). Hi-Octane's engine has nothing in common with
Screamer's, so it has its own profile in the runtime, and the Modern Renderer draws its world from
the game's own track data.

> [!IMPORTANT]
> No game files are included. You need your own copy of Hi-Octane (the CD) and Bullfrog's
> Revised Edition patch (`hioctanepatch.zip`, October 1995).

## What this project is (and what it isn't)

This project is about keeping an old game going. Hi-Octane asked a lot of the computers of its
time: it struggled on most of them in 1995, and even the console versions ran quite slowly. The
aim is to let it run the way it always deserved to: smoothly, on modern systems, in a way that
suits modern screens and modern controllers and does what players expect today, so that people can
keep playing the games they own.

It **isn't** a remaster. There are no new models, no hi-res textures and no attempt to make
everything HD or 4K. The craft, the tracks and the sound are the ones from the 1995 CD. They are
drawn sharply, smoothly and at the shape of your screen, and the game underneath is still the
original.

## What you get

- **The Modern Renderer**: the track, the craft (the game's own polygon models), sprites and
  shadows drawn in sharp, high-resolution 3D on the GPU (Direct3D 11), with bilinear filtering.
  The game's own HUD is laid over it, spread out to the sides of a wide screen (or centred, as in 1995).
- **Widescreen** that shows more at the sides (Hor+), at any aspect ratio.
- **A longer view**: the track and the craft on it are drawn up to three times as far as in 1995,
  the fog moved out with them. "Draw distance" in the settings; 100% is the original view.
- **60 frames a second**: extra frames drawn between the game's steps, for smooth motion.
- **The game's speed, your choice**: the game had no clock of its own and ran as fast as the PC
  could. Here it runs 22 steps a second by default (a fast 1995 PC); 15 to 30 in the settings.
- **The original sound**: the Sound Blaster FM music and the sound effects, played by the game's
  own sound code, and the intro film.
- **Controllers** (XInput: Xbox and compatible pads), keyboard, or both.
- **The original look** if you want it: set the renderer to "Original (software)" in the
  settings, the game's own drawing at 640 x 480 as in 1995.

## Setting up

1. Make a new folder and unzip this program into it.
2. Put your Hi-Octane CD in the same folder, as a CD image (`.cue` and `.bin`, or `.iso`).
3. Put Bullfrog's `hioctanepatch.zip` in the same folder (as it is, no need to unzip it).
4. Run `HiOctaneRecomp.exe`.

```
HiOctaneRecomp.exe
HiOctane.cue
HiOctane.bin
hioctanepatch.zip
```

The first time it runs, the program does the installing for you, with no DOS needed: it unpacks the
CD image into a folder named `HIOCTANE` and puts the patch in place as Bullfrog's own `INSTALL.EXE`
did (the files it replaces are kept in `HIOCTANE\PRE-REVISION`). After that the image and the zip
are no longer needed.

The CD image and the zip may also be in a `HIOCTANE` folder beside the program, and a `HIOCTANE`
folder with the CD's files copied into it works too (patched already, or with the zip).

### Steam Deck

1. Set up the folder as above, anywhere on the Deck.
2. In Desktop Mode, open Steam: *Games > Add a Non-Steam Game to My Library*, browse to
   `HiOctaneRecomp.exe` and add it.
3. In the shortcut's *Properties*:
   - *Compatibility*: force **Proton 11**.
   - *Launch options*: `PROTON_USE_WOW64=1 %command%`
   - *Controller*: the **Gamepad** layout (the pad as itself, nothing on the trackpads).
4. Back in Gaming Mode, play.

## Controls

| Action | Controller | Keyboard |
|---|---|---|
| Steer | Left stick or D-pad | Left / Right |
| Accelerate | Right trigger | Up |
| Brake / reverse | Left trigger | Down |
| Fire guns | X | Z |
| Fire missiles | B | X |
| Boost | A | C |
| Next view (cockpit, then the chase cameras near to far) | Y | |
| Pick a view | Right stick: up cockpit, right near, down medium, left far | 1 / 2 / 3 / 4 |
| Pause | Left stick click | P |
| Leave the race | Menu | Esc |
| **In the menus** | | |
| Move | D-pad | Arrow keys |
| Confirm | A | Enter |
| Back | B or Menu | Esc |
| **Settings** | | |
| Open / close the settings | View | F12 |
| Previous / next tab | LB / RB | Page Up / Page Down |

The controls can be changed in the settings (*Controls*).

**Controllers: XInput only** (Xbox controllers and pads that act as one). A PlayStation controller
(DS4 / DualSense) or other DirectInput pad is not seen as it is: add the game to Steam as a
non-Steam game with Steam Input on, or use DS4Windows, so that it appears as an Xbox controller.

## Settings

**F12** (controller: View) opens the Hi-Octane settings: display and aspect ratio, render scale,
texture filtering, 60 frames a second, VSync, the renderer, volumes, controller dead zones and
response, the game speed and CRT shaders. They are kept in `data\settings.ini` beside the
program. If the game does not start, `logs\runtime.log` says why.

- **Draw distance** (Graphics): 300% by default, three times as far as in 1995. 100% is the original view.
- **Race HUD** (Graphics): spread out on a wide screen by default, with the shield, position and time on the left, the
  weapon, kills and map on the right and the rest in the middle. *Original* keeps all of it in the middle.

## Known limits

- The menus are the game's 640 x 480 pictures: black bars at the sides on a wide screen.
- The original's network game is not supported.

## How it works

Everything in the [upstream project's description](docs/README-ScreamerRally-Recomp.md) applies:
the original 32-bit DOS program is loaded unchanged and runs on the processor, while DOS, DOS/4GW
and the PC's timers are reimplemented in Rust. Hi-Octane adds:

- **Its own profile** (`crates/sr-runtime/src/profile/hioctane.rs`): the game's clock, keyboard,
  gameport and retrace wait, and its speed and 60 fps pacing.
- **A VGA / VESA screen** (`crates/sr-runtime/src/vga.rs`) for a game that draws in software,
  with VGA and DOS memory at their true addresses inside the program's own image
  (`apps/screamer/src/dosmem.rs`).
- **Miles Sound System 3** (`crates/sr-runtime/src/miles.rs`): the library's functions
  replaced, the music's FM driver run on an emulated OPL3.
- **The Modern Renderer for Hi-Octane** (`crates/sr-runtime/src/profile/hioctane_scene.rs`):
  the track, sky, craft, sprites and shadows read from the game's memory and drawn on the GPU.
  The game draws its HUD over them as before.
- **The install done for the player** (`apps/screamer/src/hio_patch.rs`): the CD image unpacked
  and the Revised Edition patch put in place from the player's own files, as the DOS installers
  did.

## Building from source

With Rust (stable) and [cargo-xwin](https://github.com/rust-cross/cargo-xwin) (or Visual Studio
2022's C++ build tools on Windows):

```
rustup target add i686-pc-windows-msvc
SR_GAME=hioctane SR_ICON=hioctane.ico cargo xwin build --release --target i686-pc-windows-msvc -p screamer --no-default-features
```

The program is `target/i686-pc-windows-msvc/release/ScreamerRecomp.exe`: rename it
`HiOctaneRecomp.exe`. The CRT shader library (`crt-shaders.pak`) is the upstream release's.

## Legal

This project contains **no part of the original game**: no game data, no executables, and not
Bullfrog's patch. It runs the copy you provide.

*Hi-Octane* is © 1995 Bullfrog Productions / Electronic Arts. This project is not affiliated
with or endorsed by them.

The code is released under the **GNU General Public License v3.0** ([LICENSE](LICENSE)).

## Credits

- **Bullfrog Productions**, for the original game and its revision.
- **Rick-Barber**, for [ScreamerRally-Recomp](https://github.com/Rick-Barber/ScreamerRally-Recomp),
  on which all of this runs.
- **Nuke.YKT**, for [Nuked OPL3](https://github.com/nukeykt/Nuked-OPL3), the FM chip the music
  plays on.
- **The Syndicate Wars port** ([swfans/swars](https://github.com/swfans/swars)), whose rewrite of
  Miles' XMIDI sequencer is the base of the runtime's.
- **raincz**, for [mgcarpet](https://github.com/raincz/mgcarpet), whose RNC unpacker is the base
  of the runtime's.
- **mausimus**, for ShaderGlass, and the libretro shader authors (CRT emulation).
- Developed with [Claude Code](https://claude.com/claude-code).
