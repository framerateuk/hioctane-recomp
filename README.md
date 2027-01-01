# Hi-Octane Enhanced

**Hi-Octane like you've never seen it before: high res, widescreen and full GPU support, giving it
the 3DFX-style makeover it never had back in the day.**

<p align="center">
  <img src="assets/hioctane/windows-ultrawide-hud.jpg" width="100%" alt="Hi-Octane Enhanced on Windows at 3840 x 1600: a rival targeted ahead, explosions up the hill, the HUD spread out to the sides">
</p>
<p align="center"><em>On Windows at 3840 x 1600 (21:9 ultrawide).</em></p>

<p align="center">
  <img src="assets/hioctane/deck-pack.jpg" width="49%" alt="Hi-Octane Enhanced on the Steam Deck: lap 3 of 11, side by side with a rival, another craft overhead">
  <img src="assets/hioctane/deck-canyon.jpg" width="49%" alt="Hi-Octane Enhanced on the Steam Deck: a target locked ahead in the canyon, smoke over the track">
</p>
<p align="center"><em>On the Steam Deck (1280 x 800), the Modern Renderer at 60 fps.</em></p>

**Hi-Octane** (Bullfrog Productions, 1995) running natively on Windows 10 / 11 and on the Steam
Deck: no DOSBox, no emulator. The game's own code runs directly on your processor, with a modern
renderer, widescreen, high frame rates and controller support around it.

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

There is no official remake or remaster of this game that I know of. If one ever comes, please buy
it, and support the people keeping these games alive.

## What's new

### The picture

- **The Modern Renderer**: the original drew everything in software and never had a 3D card version.
  Here the track, the craft (the game's own polygon models), sprites and shadows are drawn on the GPU
  (Direct3D 11) at your display's resolution, with bilinear filtering and render scaling.
- **Widescreen**, at any aspect ratio up to ultrawide: you see more at the sides (Hor+), nothing is
  stretched.
- **A longer view**: the track and the craft on it are drawn up to three times as far as in 1995,
  the fog moved out with them.
- **The HUD spread out** to the sides of a wide screen, or centred as in 1995.
- **60 frames a second, or your display's refresh rate**: extra frames are drawn between the game's
  steps, for smooth motion.

### CRT emulation

Miss the old monitor? The CRT tab in the settings turns the picture into that of a cathode-ray tube,
scanlines, curved glass and all:

- **108 RetroArch CRT shaders** (crt-royale, crt-geom, crt-guest-advanced, crt-lottes, newpixie and
  many more), through a built-in port of [ShaderGlass](https://github.com/mausimus/ShaderGlass).
- Works with the new renderer and with the original picture.
- Every shader's own settings can be changed, with search, favourites and saved profiles.

### The controls

- **Controllers as they should be**: analogue steering and throttle, guns, missiles and boost on the
  face buttons, and the menus on the D-pad. Set up from the first start.
- **A pause menu**: press Menu (Start) or Esc in a race for *Resume*, *Settings*, *Quit race* and
  *Quit game*. In the original, that key threw you out of the race at once.
- **A settings menu** in the game (F12, or View), which stops the race while it is open.

### The rest

- **The game's speed, your choice**: the game had no clock of its own and ran as fast as the PC
  could. Here it runs 22 steps a second by default (a fast 1995 PC); 15 to 30 in the settings.
- **It installs the game for you**, straight from your CD image, and puts Bullfrog's patch in place.
  No DOS, no setup program.
- **The original sound**: the Sound Blaster FM music and the sound effects, played by the game's
  own sound code, and the intro film.
- **The original look** is still there: set the renderer to *Original (software)*.

## Setting up

1. Make a new folder and unzip this program into it.
2. Put your Hi-Octane CD in the same folder, as a CD image (`.cue` and `.bin`, or `.iso`).
3. Put Bullfrog's `hioctanepatch.zip` in the same folder (as it is, no need to unzip it).
4. Run `HiOctaneEnhanced.exe`.

```
HiOctaneEnhanced.exe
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

To update, put the new `HiOctaneEnhanced.exe` in place of the old one (up to version 0.2.0 it was
called `HiOctaneRecomp.exe`: delete that, and point your Steam shortcut at the new name). Your
settings and championships stay.

### Steam Deck

1. Set up the folder as above, anywhere on the Deck.
2. In Desktop Mode, open Steam: *Games > Add a Non-Steam Game to My Library*, browse to
   `HiOctaneEnhanced.exe` and add it.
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
| Pause menu: resume, settings, quit race, quit game | Menu | Esc |
| The game's own pause | Left stick click | P |
| **In the menus** | | |
| Move | D-pad | Arrow keys |
| Confirm | A | Enter |
| Back | B or Menu | Esc |
| **Settings** | | |
| Open / close the settings | View | F12 |
| Previous / next tab | LB / RB | Page Up / Page Down |

Plug the controller in before you start the program.

**Controllers: XInput only** (Xbox controllers and pads that act as one). A PlayStation controller
(DS4 / DualSense) or other DirectInput pad is not seen as it is: add the game to Steam as a
non-Steam game with Steam Input on, or use DS4Windows, so that it appears as an Xbox controller.

## Settings

**F12** (controller: View) opens the settings: display and aspect ratio, render scale, texture
filtering, frame rate, VSync, the renderer, volumes, controller dead zones and response, the game
speed and CRT shaders. The race stops while they are open. They are kept in `data\settings.ini`
beside the program. If the game does not start, `logs\runtime.log` says why.

- **Draw distance** (Graphics): 300% by default, three times as far as in 1995. 100% is the original view.
- **Race HUD** (Graphics): spread out on a wide screen by default, with the shield, position and time on the left, the
  weapon, kills and map on the right and the rest in the middle. *Original (centred)* keeps all of it in the middle.
- **Game speed** (Gameplay): 22 steps a second by default. Higher is faster, as on a faster PC in 1995.

## Known limits

- The menus are the game's 640 x 480 pictures: black bars at the sides on a wide screen.
- The original's network game is not supported.

If something looks wrong, see [Issues and Pull Requests](#issues-and-pull-requests).

## Issues and Pull Requests

**Found a bug? Please report it.** Real problems get looked at, and a good report is what gets them fixed. I need to be able to make it
happen here, so please include:

- what you did, step by step, from starting the game to the moment it went wrong,
- what happened, and what you expected instead,
- where in the game it was (which track and where on it, which craft, which view, or which menu), and whether it happens every time,
- your version of HiOctaneEnhanced, your system (Windows version or Steam Deck, graphics card, screen resolution) and your controller,
- screenshots or a short video, if it is something you can see,
- the file `logs\runtime.log` from straight after it happened.

It also helps to know whether the original picture (Graphics, Renderer: *Original (software)*) has the same problem.

**Issues made without effort will just be closed.** "It doesn't work" on its own gives me nothing to go on.

**Issues are for bugs, not for feature requests** outside the scope of the original game or the spirit of this enhancement (see
[What this project is](#what-this-project-is-and-what-it-isnt)). Requests for things like new models, new content or new game modes will be closed.

**Want to do something new? Send a pull request**, and I can have a look. Fixes for real bugs are very welcome that way too. Please say
what it changes and how you tested it, and don't include any game files.

And feel free to fork: the code is GPL v3, so you can take it in your own direction.

## How it works

The game's original 32-bit DOS program is loaded unchanged and its code runs directly on your
processor. What it expects around it is written anew in Rust: DOS and its memory, the PC's timers,
the graphics card, the sound drivers and the joystick. Nothing of the game itself is in this
repository.

This is a fork of [ScreamerRally-Recomp](https://github.com/Rick-Barber/ScreamerRally-Recomp)
([its own description](docs/README-ScreamerRally-Recomp.md)), which does the same for Screamer Rally
(1997). Hi-Octane's engine has nothing in common with that game's, so the main parts here are its own:

- **Its own profile** (`crates/sr-runtime/src/profile/hioctane.rs`): the game's clock, keyboard,
  gameport, pause and retrace wait, and its speed and frame pacing.
- **A VGA / VESA screen** (`crates/sr-runtime/src/vga.rs`) for a game that draws in software,
  with VGA and DOS memory at their true addresses inside the program's own image
  (`apps/hioctane/src/dosmem.rs`).
- **Miles Sound System 3** (`crates/sr-runtime/src/miles.rs`): the library's functions
  replaced, the music's FM driver run on an emulated OPL3.
- **The Modern Renderer for Hi-Octane** (`crates/sr-runtime/src/profile/hioctane_scene.rs`):
  the track, sky, craft, sprites and shadows read from the game's memory and drawn on the GPU.
  The game draws its HUD over them as before.
- **The install done for the player** (`apps/hioctane/src/hio_patch.rs`): the CD image unpacked
  and the Revised Edition patch put in place from the player's own files, as the DOS installers
  did.

## Building from source

With Rust (stable) and [cargo-xwin](https://github.com/rust-cross/cargo-xwin) (or Visual Studio
2022's C++ build tools on Windows):

```
rustup target add i686-pc-windows-msvc
cargo build --release          # on Windows
cargo xwin build --release     # on Linux or a Mac
```

The program is `target/i686-pc-windows-msvc/release/HiOctaneEnhanced.exe`. The CRT shader library
(`crt-shaders.pak`) is in the release zip: put it next to the program for the CRT tab.

## Legal

This project contains **no part of the original game**: no game data, no executables, and not
Bullfrog's patch. It runs the copy you provide.

*Hi-Octane* is © 1995 Bullfrog Productions / Electronic Arts. This project is not affiliated
with or endorsed by them.

The code is released under the **GNU General Public License v3.0** ([LICENSE](LICENSE)).

## Credits

- **Bullfrog Productions**, for the original game and its revision.
- **Rick-Barber**, for [ScreamerRally-Recomp](https://github.com/Rick-Barber/ScreamerRally-Recomp),
  the runtime this project is a fork of, and **Cyberbonzo** for its Proton fixes.
- **Nuke.YKT**, for [Nuked OPL3](https://github.com/nukeykt/Nuked-OPL3), the FM chip the music
  plays on.
- **The Syndicate Wars port** ([swfans/swars](https://github.com/swfans/swars)), whose rewrite of
  Miles' XMIDI sequencer is the base of the runtime's.
- **raincz**, for [mgcarpet](https://github.com/raincz/mgcarpet), whose RNC unpacker is the base
  of the runtime's.
- **mausimus**, for ShaderGlass, and the libretro shader authors (CRT emulation).
- Developed with [Claude Code](https://claude.com/claude-code).
