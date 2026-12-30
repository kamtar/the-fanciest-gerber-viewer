<img src="crates/app/assets/icon.png" width="96" align="right" alt="">

# The fanciest gerber viewer

Opens PCB manufacturing packages (gerbers, drills, BOM and placement files; a zip, a folder or loose files), shows them, and tells you what is wrong with them. A desktop app for macOS, Windows and Linux, written in Rust with egui and wgpu. Everything stays on your computer.

![A finished board with solder mask, gold pads and print](docs/finished.png)

## Why not the viewer you already have?

The viewer in a CAD program or on an order page shows you layers. That is enough to see that there *is* a board. The questions before an order are harder:

| Question | How it is answered here |
| --- | --- |
| The manufacturer sent files back. What did they change? | Every change in a list, with its net, its size and how serious it is |
| Is everything still connected after the change? | Both packages are traced through copper and holes, and broken or shorted nets are named |
| Where does this track go? | Click it. The whole net lights up on every layer, even in files without net names |
| Do the BOM, the placement file and the copper agree? | They are checked against each other, part by part |
| What will it look like? | Solder mask, plating and print from both sides, in the colour you order |

## Compare what you sent with what came back

Open the original, drop the other package on the window, and step through the changes with `N`. The packages may lie elsewhere, be turned or mirrored, or be a panel with several boards: they are aligned by their holes first.

![Two packages compared: a net that lost a track, marked in red](docs/compare.png)

This is not a picture with a few red pixels in it. Above, the list says that a net is broken into two parts and which pin of the BGA is cut off. The entry before it is a ground pin that lost its only via: three missing holes among more than a thousand.

To see it for yourself, press `S` and drag the line across the board. The original is on its left, the changed package on its right. Here one track, next to the marked ball, always ends at the line: it is gone in the changed one.

![Dragging the line between the original and the changed package: a track disappears where the changed one begins](docs/swipe.gif)

It reads the tables too. Below, a chip was turned by 180° in the placement file while its pads stayed where they were. That would be an expensive mistake, and no gerber shows it.

![A part turned in the placement file, marked with the old direction in red and the new one in green](docs/turned.png)

Both packages can also be shown side by side or blinking. Accept or reject each change, add a note, and export everything as one web page to send back.

## Follow a net through the board

Press `Q` for the X-ray and click any piece of copper, or pick a net from the list. Tracks, zones and pads have a transparency each, so that planes do not hide what is below them.

![One clock net highlighted in yellow across all layers of a dense board](docs/net.png)

Names come from Gerber X2 files. Without them the copper is followed through plated holes, so it works with old files as well.

## Every layer at once

`Ctrl`+click layers in the list (`⌘` on a Mac), or `Shift`+click for all in between, and press `V`. Each gets a pane of its own, and all of them zoom and move together. Select more or fewer layers and the panes follow.

![Four copper layers in four panes, all at the same place](docs/multiview.png)

## Check the parts before the assembler does

The table joins the BOM, the placement file and the pads in the copper. Parts that are placed but not listed, listed but not on the board, or that sit beside their pads are pointed out. Click a part to go to it, or click it on the board to find it in the table. While you type in the filter, the only match is highlighted on the board, and `Enter` goes to it. The list of nets does the same.

![Parts table with one part selected, and all parts marked on the board](docs/parts.png)

## And also

- **Measure:** snaps to pad centres and edges.
- **Finished board:** press `L`. `X` turns it over.
- **Commands:** press `C` to write the commands over the holes. A table lists which commands the files use, which are outdated, and where. Slots drilled as a row of single hits instead of being cut come first.
- **Search:** `Ctrl+K` (`⌘K`) finds every command.
- **Shortcuts:** shown on the buttons, as they are printed on your keyboard.
- **Light and dark.** On Windows and Mac it follows the system until you choose one.
- **Settings:** the gear in the top right corner, or `Ctrl+,` (`⌘,`). Appearance, units and zoom speed.

The pictures show a board with 4 layers and a BGA with 532 balls. For the comparison, a copy of it was changed on purpose.

## Build

The pictures and icons are in [Git LFS](https://git-lfs.com). Run `git lfs install` before cloning, or `git lfs pull` afterwards. Binary files outside LFS are refused; `cp .githooks/pre-commit .git/hooks/` checks that before each commit.

```
cargo build --release -p gerber-viewer
target/release/gerber-viewer [original] [changed]
```

`fab-cli` contains the comparison as a command line program.

### On Windows

```
windows\bundle.bat
```

makes `target\windows\gerber-viewer.exe` and a zip of it to pass on. It is a single file that needs no installation.

### On a Mac

```
macos/bundle.sh
```

makes `target/macos/Gerber Viewer.app`, to be moved to the Applications folder. It opens gerber and drill files from Finder, and folders, zips and tables with *Open With* or by dropping them on its icon. `macos/bundle.sh dmg` also makes a disk image.

Two fingers on the trackpad move the board, pinching zooms. *View › Zoom by Scrolling on the Trackpad* or the settings change that. A mouse wheel always zooms.

### On Linux

```
linux/bundle.sh
```

makes `target/linux/gerber-viewer-<version>-<machine>.tar.gz`. Unpack it with `tar -xzf` into `~/.local`, and the viewer is in the application menu and in *Open With*. It runs on Wayland and X11 and needs a graphics driver with Vulkan or OpenGL. File dialogs come from the desktop through `xdg-desktop-portal`.

## Good to know

Gerber files do not mark what is a zone. Filled regions count as zones and drawn lines as tracks, so zones that an old program filled with lines show up as tracks.
