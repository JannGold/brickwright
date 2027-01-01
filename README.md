# Brickwright

![App Screenshot](Screenshot_2027-01-01_14-06-30.png)
An original engine in Rust that runs 2012-era place files and their Lua scripts.

    cargo run -- path/to/map.rbxl

## Sounds

Brickwright comes with no sounds and is silent until you add some. Make a
folder called `sounds` next to your map and put `.wav`, `.mp3` or `.ogg` files
in it. The file's name decides when it plays:

| Name | Plays when |
|---|---|
| `footsteps` | you walk |
| `jump` | you jump |
| `land` | you land |
| `uuhhh` | you die |
| `woodstone`, `metal`, `plasticgrass`, ... | things made of those materials hit each other |

Materials are `wood`, `stone`, `metal`, `grass`, `ice` and `plastic`. Add `2`
or `3` to the end for variety, as in `woodstone2`.

Maps also ask for sounds by name. When one is missing, the terminal says which
file to add. Only share sounds you made or have permission to share; git ignores
sound files in this folder.

## Disclaimer

Brickwright is an unofficial fan project. It is not affiliated with, endorsed
by or sponsored by Roblox Corporation. "Roblox" is a trademark of Roblox
Corporation, and is only used here to say which files Brickwright can open.

Brickwright has its own code and contains no Roblox code, images, sounds or
maps. It doesn't connect to Roblox's servers or work with Roblox accounts.

Maps, sounds and pictures belong to the people who made them. Only use and
share ones you have permission to.

It is provided as it is, without any warranty.

This was used as a test for AI conversion to Rust. Not to replace Roblox.
