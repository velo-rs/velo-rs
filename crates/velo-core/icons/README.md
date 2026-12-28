# Icons

One plain SVG for each icon and size. To see all of them on one picture, run this in the top folder of the project, and once more with `--night`:

```sh
cargo run --release -p sim -- icons out/icons.png
```

| Folder | Where it is used |
| --- | --- |
| `20/` | The status bar, and the signs on the map |
| `24/` | Lists, tiles and keys. Every icon has this size. |
| `40/` | What you read at a glance while riding: the next turn, the control centre, messages and who sent them, the keys of the music player |

## Changing an icon

1. Put the new SVG into each size folder that the icon has. It needs a square `viewBox` and filled paths only. Strokes, circles and transforms are refused.
2. If the file name is new, write it beside the icon in [icons.rs](../src/icons.rs).
3. In the top folder of the project, run:

   ```sh
   cargo run --release -p mapc -- icons crates/velo-core/icons crates/velo-core/fonts
   ```

4. Look at the picture of all icons again, in light and dark.

Give each icon one meaning, and keep straight edges on whole pixels.

## Where they come from

- **Most icons** are from Google's [Material Symbols](https://fonts.google.com/icons), under the Apache License 2.0 ([LICENSE-Material-Symbols.txt](LICENSE-Material-Symbols.txt)): style Sharp, filled, weight 700, in the optical size of the folder, from commit `10ecc14` of [material-design-icons](https://github.com/google/material-design-icons). Each file has the name of its symbol there. `pedal_bike` is the outlined version, because filled wheels look like a motorbike.
- **Our own** are the files that begin with `velo_`, and in `20/` also `do_not_disturb_on`, `ecg_heart`, `lock`, `near_me` and `wifi`, which are a little smaller to fit the status bar.
- **Signs of apps** are the files that begin with `app_`. They are from [Simple Icons](https://simpleicons.org) 16.41.0 (CC0 1.0), in a box with a little margin. An iPhone passes on the messages of these apps, and the sign only says which one it is. The signs are trademarks of their owners. Which app has which sign is written in [phone.rs](../src/phone.rs).
