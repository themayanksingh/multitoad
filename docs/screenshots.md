# Screenshots

Press `Cmd` + `Shift` + `D`. The screen freezes, and you drag over the part you want.

## While you choose an area

- `Space` before you drag: pick a window. `Space` while you drag: move the area.
- `Shift`: keep it square.
- Arrow keys or `W` `A` `S` `D`: move the pointer by one point. With `Shift`, by ten. With `Cmd` held, the pointer moves slowly.
- `Enter`: start the area at the pointer, and finish it. With the arrow keys, no mouse is needed.
- `L`: a magnifying lens. Hold `Z`: zoom in.
- `Esc` or a right-click: cancel.

## Other kinds of capture

Find them in the menu bar, and give any of them a shortcut in Settings > Screenshots > More capture shortcuts.

- **Entire Screen**, **Active Window**, **Select Window**, **Repeat Last Area**
- **Capture After 3 Seconds:** time to open a menu first
- **Scrolling Capture:** scrolls down and makes one tall picture. **Scroll Up** does the same for chats. With **Manual Scrolling**, you scroll.
  If a part was missed, the picture is marked as partial.
- **Copy Text from Screen:** the text or QR code goes to the clipboard. It is read on your Mac.

## After a capture

A small picture shows in the corner.

- Click it to open the editor.
- Drag it into another app to put the file there.
- Use its buttons to copy, save, pin or close it.

Choose what happens by itself in Settings > Screenshots: copy, save to a folder, show the small picture, or open the editor. If a copy or a save
fails, the editor opens with the picture, so it is never lost.

## The editor

Drag on the picture to select a part of it. Then:

- `Enter`: crop to it. You can undo the crop later.
- `Delete`: erase it. `B`: blur it.
- `C`: copy its average colour.
- `[` and `]`: make it smaller or bigger. Arrow keys move it.
- `A`: tighten it around what is inside.

Drawing tools:

- `V` select, `A` arrow, `T` text, `R` rectangle, `O` oval, `L` line, `P` pen, `H` highlighter
- `B` blur, `S` spotlight, `N` numbers, `M` magnifier

`Shift` draws straight or square. `Cmd` + `Z` undoes, and `Cmd` + `Shift` + `Z` does it again.

Colours and measurements:

- `Tab`: copy the colour under the pointer. Choose the format in Settings: HEX, RGB, HSL or OKLCH.
- The ruler measures between edges. Sizes are in points (`pt`). Click the size to see pixels (`px`).

From the `…` menu you can also resize, rotate, and add a background with padding, corners and a shadow.

## Pins

A pinned picture floats above other windows. Drag it, scroll on it to change its size, and right-click it for more.

## Good to know

- **Blur and erase:** the picture you copy or save has them baked in. If screenshot history is on, the original is still kept on your Mac.
- Protected video shows as black. macOS does that.
- A tall picture can have up to 64 million pixels.

## From a script

```bash
/Applications/Multitoad.app/Contents/MacOS/multitoad --screenshot area
/Applications/Multitoad.app/Contents/MacOS/multitoad --edit-picture picture.png
```

The kinds are `area`, `screen`, `active_window`, `window`, `repeat`, `delayed`, `text`, `scroll`, `scroll_up` and `scroll_hand`.
