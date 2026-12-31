# Office room, simulation, and assets

Rust v2 parity reference for C commit `2b277fb656e94fc64b594f5ac1bd97830ac43046`
in `/home/alex/personal/dynamic-linking`. Paths in this document refer to that
checkout. Ship its PNG, TTF, JSON, and WAV files as the reference data. Retain
the corresponding asset licenses. Use the same coordinates, crop rectangles,
clock inputs, and event order with the Rust renderer.

## Room geometry and drawing

Sources: `modules/office/office_map.{h,c}`, `modules/office/office.c`,
`src/ui.h`.

The tiles in this chapter are the room of version 1. Version 2 has five rooms, see
[v2-architecture.md](v2-architecture.md#31-five-floor-layouts).

The native room is 960 x 512 pixels, or 30 x 16 tiles of 32 x 32.
Coordinates are zero-based, with x right and y down. With window width W and
usable height H, use `s = max(1, min(W / 960, H / 512))` with integer
division. The room origin is `((W - 960*s) / 2, (H - 512*s) / 2)`, with
division truncated toward zero. H is the full height in standalone mode and
window height minus 28 in the loader. At 1x, a smaller viewport crops the
center. Room rectangles scale after adding their local pixel offsets. For
hit tests, subtract the origin, divide by s, reject points outside the
half-open room rectangle, then divide by 32 for the tile. The loader's
status bar never accepts a room click.

Tile rows 0 and 1 are the upper and lower wall. The floor uses frame 1
where `(x+y)%2 == 1` and frame 0 elsewhere. Work rugs cover tile rectangles
`(0,4,20,4)` and `(0,9,20,4)`. The lounge rug covers `(23,8,6,5)`.
Choose each rug's left/middle/right column and top/middle/bottom row from a
3 x 3 sheet. Repeat the middle slices as needed. Rugs do not block walking.

The prop table is in draw order. Tuples are `(x,y,width,height)`, in tiles.
The base blocks walking. The whole sprite rectangle is clickable, including
transparent pixels. Search props in reverse draw order for the hit.
Only rows 2 through 15 are walkable. Reject floor bases and out-of-bounds
tiles. The map permits seat tiles, but the pathfinder uses them as endpoints
only. Other employees are not dynamic path blockers.

| Prop | Sprite | Base |
| --- | --- | --- |
| Clock | `(13,0,1,1)` | Empty |
| Window | `(2,0,2,2)` | Empty |
| Window | `(5,0,2,2)` | Empty |
| Whiteboard | `(8,0,4,2)` | Empty |
| Door | `(15,0,2,2)` | Empty |
| Window | `(18,0,2,2)` | Empty |
| Window | `(24,0,2,2)` | Empty |
| Plant | `(0,1,1,2)` | `(0,2,1,1)` |
| Printer | `(21,1,2,2)` | `(21,2,2,1)` |
| Server rack | `(27,1,2,2)` | `(27,2,2,1)` |
| Desk 1 | `(1,4,3,2)` | `(1,5,3,1)` |
| Desk 2 | `(6,4,3,2)` | `(6,5,3,1)` |
| Desk 3 | `(11,4,3,2)` | `(11,5,3,1)` |
| Desk 4 | `(16,4,3,2)` | `(16,5,3,1)` |
| Water dispenser | `(22,6,1,2)` | `(22,7,1,1)` |
| Sofa | `(24,6,3,2)` | `(24,7,3,1)` |
| Lamp | `(28,6,1,2)` | `(28,7,1,1)` |
| Desk 5 | `(1,9,3,2)` | `(1,10,3,1)` |
| Desk 6 | `(6,9,3,2)` | `(6,10,3,1)` |
| Desk 7 | `(11,9,3,2)` | `(11,10,3,1)` |
| Desk 8 | `(16,9,3,2)` | `(16,10,3,1)` |
| Coffee table | `(25,10,2,1)` | `(25,10,2,1)` |
| Lamp | `(0,13,1,2)` | `(0,14,1,1)` |
| Plant | `(20,13,1,2)` | `(20,14,1,1)` |
| Plant | `(29,13,1,2)` | `(29,14,1,1)` |

### Standing and sitting spots

Each list uses selection order. Desks and lounge use desk number minus 1.
Coffee seats are claimed in array order. Entrance uses desk index modulo 2.
A packing position is one tile right of the employee's seat.

| Zone | Ordered tile and facing |
| --- | --- |
| `OFFICE_ZONE_DESKS` | `(2,6)` Up, `(7,6)` Up, `(12,6)` Up, `(17,6)` Up, `(2,11)` Up, `(7,11)` Up, `(12,11)` Up, `(17,11)` Up |
| `OFFICE_ZONE_WHITEBOARD` | `(9,2)` Up, `(10,2)` Up, `(8,2)` Up, `(11,2)` Up |
| `OFFICE_ZONE_SERVER_RACK` | `(27,3)` Up, `(28,3)` Up |
| `OFFICE_ZONE_PRINTER` | `(21,3)` Up, `(22,3)` Up |
| `OFFICE_ZONE_LOUNGE` | `(22,8)` Up, `(23,10)` Right, `(28,10)` Left, `(25,12)` Up, `(26,8)` Down, `(24,8)` Down, `(28,8)` Left, `(27,12)` Up |
| `OFFICE_ZONE_COFFEE_TABLE` | `(25,9)` Down, `(26,11)` Up, `(24,10)` Right, `(27,10)` Left, `(26,9)` Down, `(25,11)` Up, `(24,11)` Right, `(27,11)` Left |
| `OFFICE_ZONE_ENTRANCE` | `(15,2)` Down, `(16,2)` Down |

### Draw order and input

1. Draw wall, floor, and rugs, then the light pool sprites.
2. Walk native foot y from 1 through 512. At each y, draw the props whose
   sprite bottoms have been reached, unoccupied chairs at seat bottom,
   active employees in desk order, and leavers in storage order. A nonseated
   sprite uses its rendered y plus 32 as the sort key. A seated sprite uses
   the seat tile bottom, then draws its chair over the body. Each chair
   starts 2 pixels above its seat tile. A desk number starts at its base
   origin plus `(10,9)`. New in v2: a machine that employees use from
   behind is drawn in two rows. An employee that stands at the machine is between them. One that walks
   past on the same tile is behind both.
3. Multiply the room by the light layer. Draw nameplates and mouse highlights
   at full brightness, then badges, short popups, and UI panels. Draw the
   tooltip and room chooser last, in that order.
4. Employee hits use the whole 32 x 32 rendered rectangle. Of overlapping
   employees, use the greatest rendered y and then the higher desk index.
   An Away sign or popup gets priority. The Away sign and popup open the
   employee's computer. Other employee hits open that employee's speech
   bubble, and clicking the same employee again closes it. A click that
   closes a bubble does not also open the prop beneath it. Ordinary prop
   hits are below employee hits. Modal panels and the loader status bar
   suppress room input.

Room texture sampling is nearest neighbor. The regular nameplate is one
text row up to 16 columns. The Away plate is three rows up to 24 columns
and shows `<name>: Away`, the reason, and the return instruction or time.
Both plates are centered on the desk sprite, with the bottom at sprite top
plus `6*s`. New in v2: a plate is not higher than the feet of the employee at
the desk above. Horizontal padding is `4 + border` on each side.

## Pixel-art assets

Sources: `modules/office/gen_assets.py`, `assets/office/`,
`office.c` (sheet declarations and draw code), `office_tool.h`,
`office_ui_window.h`. The loader checks both dimensions of every image.
The PNGs contain 8-bit RGBA with straight alpha. Empty pixels are
`#00000000`. Except for rugs and employees, take frames left to right with
no gap or margin. Dimensions are width x height.

| Filename | Image px | Cell px | Cells | Order / contents |
| --- | --- | --- | --- | --- |
| `room.png` | 128 x 32 | 32 x 32 | 4 | Floor, alternate floor, upper wall, lower wall |
| `rug_work.png` | 96 x 96 | 32 x 32 | 9 | 3 x 3 slices in row-major order. Blue work rug |
| `rug_lounge.png` | 96 x 96 | 32 x 32 | 9 | 3 x 3 slices in row-major order. Rust lounge rug |
| `rug_mail.png` | 96 x 96 | 32 x 32 | 9 | New in v2.1. Slices as above. Green rug for the tickets and the mail |
| `rug_machines.png` | 96 x 96 | 32 x 32 | 9 | New in v2.1. Slices as above. Purple rug for machines |
| `rug_kitchen.png` | 96 x 96 | 32 x 32 | 9 | New in v2.1. Slices as above. Sand rug of the kitchen |
| `light.png` | 96 x 96 | 96 x 96 | 1 | Lamp pool, translucent bands |
| `glow_lamp.png` | 300 x 260 | 300 x 260 | 1 | Lamp glow |
| `glow_screen.png` | 112 x 84 | 112 x 84 | 1 | Cool screen glow |
| `glow_rack.png` | 90 x 80 | 90 x 80 | 1 | Green rack glow |
| `chair.png` | 32 x 32 | 32 x 32 | 1 | Chair |
| `desk_numbers.png` | 128 x 16 | 16 x 16 | 8 | Numbers 1 through 8 |
| `badges.png` | 288 x 32 | 32 x 32 | 9 | Question, error, speech with 1/2/3 dots, hourglass sand stages 1/2/3 and lying on its side |
| `box.png` | 32 x 32 | 32 x 32 | 1 | Moving box |
| `tool_icons.png` | 192 x 16 | 16 x 16 | 12 | Read, write, terminal, search, whiteboard, server rack, printer, network, gear, memo, aside, directory |
| `file_icons.png` | 176 x 16 | 16 x 16 | 11 | Other, web, image, video, audio, text, PDF, data, code, archive, folder (new in v2) |
| `desk.png` | 288 x 64 | 96 x 64 | 3 | Dark monitor, scrolling code A, scrolling code B |
| `whiteboard.png` | 128 x 64 | 128 x 64 | 1 | Wall whiteboard |
| `server_rack.png` | 256 x 64 | 64 x 64 | 4 | LED patterns 0-3. Lamp pattern uses `(row*3 + frame + bay)%4`, bays x=7 and 34 |
| `printer.png` | 192 x 64 | 64 x 64 | 3 | Idle, page partway out, page extended. Paper lengths 3/7/12 px |
| `tickets.png` | 192 x 64 | 64 x 64 | 3 | New in v2. Ticket machine: no waiting ticket, waiting tickets with the lamp off, with the lamp on |
| `ticket.png` | 22 x 13 | 22 x 13 | 1 | New in v2. The ticket that comes out of the slot and falls |
| `ticket_pile.png` | 196 x 12 | 28 x 12 | 7 | New in v2. The tray with 0 to 6 tickets |
| `mailbox.png` | 128 x 64 | 64 x 64 | 2 | New in v2. Mailbox: flag down, flag up for unread mail |
| `letter.png` | 24 x 16 | 24 x 16 | 1 | New in v2. The letter in the hands of an employee |
| `letter_small.png` | 16 x 12 | 16 x 12 | 1 | New in v2. The letter that goes into the slot |
| `folder_small.png` | 16 x 12 | 16 x 12 | 1 | New in v2. The folder with work for review in the hands of an employee |
| `letter_pile.png` | 192 x 11 | 32 x 11 | 6 | New in v2. The box with 0 to 5 letters |
| `water_dispenser.png` | 64 x 64 | 32 x 64 | 2 | Two bubble patterns |
| `door.png` | 64 x 64 | 64 x 64 | 1 | Door |
| `sofa.png` | 96 x 64 | 96 x 64 | 1 | Sofa |
| `sofa_back.png` | 96 x 64 | 96 x 64 | 1 | New in v2.1. Sofa before a TV, from behind |
| `sofa_back_wide.png` | 128 x 64 | 128 x 64 | 1 | New in v2.1. The same, 4 tiles wide |
| `tv.png` | 192 x 96 | 96 x 96 | 2 | New in v2.1. TV on the wall, with its cabinet and a console. Two charts |
| `tv_wide.png` | 256 x 96 | 128 x 96 | 2 | New in v2.1. The same, 4 tiles wide |
| `git_station.png` | 128 x 64 | 64 x 64 | 2 | New in v2.1. Git station. Two graphs |
| `beanbag.png` | 64 x 32 | 32 x 32 | 2 | New in v2.1. Blue, yellow |
| `small_table.png` | 32 x 32 | 32 x 32 | 1 | New in v2.1. Table of the kitchen |
| `coffee_table.png` | 64 x 32 | 64 x 32 | 1 | Coffee table |
| `plant.png` | 32 x 64 | 32 x 64 | 1 | Plant |
| `lamp.png` | 64 x 64 | 32 x 64 | 2 | Off, on |
| `fridge.png` | 96 x 64 | 32 x 64 | 3 | New in v2.1. Fridge: closed, ajar, open |
| `kitchenette.png` | 192 x 64 | 96 x 64 | 2 | New in v2.1. Kitchenette with, without cupboards on the wall |
| `snack_machine.png` | 128 x 64 | 32 x 64 | 4 | New in v2.1. Snack machine: at rest, its button is lit, a can falls, the can is in the tray |
| `counter.png` | 128 x 64 | 64 x 64 | 2 | New in v2.1. Counter with trays, with a bell |
| `bookshelf.png` | 192 x 64 | 64 x 64 | 3 | New in v2.1. Bookshelf: at rest, a book in two steps out of its row |
| `planter.png` | 64 x 64 | 64 x 64 | 1 | New in v2.1. Planter |
| `dartboard.png` | 32 x 32 | 32 x 32 | 1 | New in v2.1. Dartboard |
| `dart.png` | 24 x 12 | 12 x 12 | 2 | New in v2.1. Dart: in the board, on its way |
| `steam.png` | 64 x 14 | 16 x 14 | 4 | New in v2.1. Steam of the coffee machine |
| `picture.png` | 128 x 64 | 32 x 64 | 4 | New in v2.1. Planet, mountain, cat, rocket |
| `pictures.png` | 128 x 64 | 128 x 64 | 1 | New in v2.1. Three pictures and a small shelf |
| `partition.png` | 96 x 64 | 32 x 64 | 3 | New in v2.1. Wall in the room: left end, middle, right end |
| `window.png` | 256 x 64 | 64 x 64 | 4 | Morning, day, evening, night |
| `clock.png` | 32 x 32 | 32 x 32 | 1 | Analog clock face without hands |
| `employee_1.png` | 128 x 416 | 32 x 32 | 52 | 4 columns x 13 rows. Walk, idle, talk, and type, as below |
| `employee_2.png` | 128 x 416 | 32 x 32 | 52 | 4 columns x 13 rows. Walk, idle, talk, and type, as below |
| `employee_3.png` | 128 x 416 | 32 x 32 | 52 | 4 columns x 13 rows. Walk, idle, talk, and type, as below |
| `employee_4.png` | 128 x 416 | 32 x 32 | 52 | 4 columns x 13 rows. Walk, idle, talk, and type, as below |
| `employee_5.png` | 128 x 416 | 32 x 32 | 52 | 4 columns x 13 rows. Walk, idle, talk, and type, as below |
| `employee_6.png` | 128 x 416 | 32 x 32 | 52 | 4 columns x 13 rows. Walk, idle, talk, and type, as below |
| `employee_7.png` | 128 x 416 | 32 x 32 | 52 | 4 columns x 13 rows. Walk, idle, talk, and type, as below |
| `employee_8.png` | 128 x 416 | 32 x 32 | 52 | 4 columns x 13 rows. Walk, idle, talk, and type, as below |
| `employee_9.png` | 128 x 416 | 32 x 32 | 52 | 4 columns x 13 rows. Walk, idle, talk, and type, as below |
| `employee_10.png` | 128 x 416 | 32 x 32 | 52 | 4 columns x 13 rows. Walk, idle, talk, and type, as below |
| `employee_11.png` | 128 x 416 | 32 x 32 | 52 | 4 columns x 13 rows. Walk, idle, talk, and type, as below |
| `employee_12.png` | 128 x 416 | 32 x 32 | 52 | 4 columns x 13 rows. Walk, idle, talk, and type, as below |
| `employee_13.png` | 128 x 416 | 32 x 32 | 52 | 4 columns x 13 rows. Walk, idle, talk, and type, as below |
| `employee_14.png` | 128 x 416 | 32 x 32 | 52 | 4 columns x 13 rows. Walk, idle, talk, and type, as below |
| `employee_15.png` | 128 x 416 | 32 x 32 | 52 | 4 columns x 13 rows. Walk, idle, talk, and type, as below |
| `employee_16.png` | 128 x 416 | 32 x 32 | 52 | 4 columns x 13 rows. Walk, idle, talk, and type, as below |

### Avatar poses and animation

Each employee image is 4 columns by 13 rows of 32 x 32 cells. The C loader
treats a column as one 32 x 416 strip. Rows 0-3 walk, 4-7 idle, 8-11 talk or
write, and 12 types facing up. Each direction group is down, left, right,
up. Left mirrors right. Frame 0 is the neutral walk step, 1 lifts one foot,
2 is neutral again, and 3 lifts the other. Idle lowers the head in frames
1 and 2, then blinks in frame 3 where eyes are visible. Talk raises the
arm in frames 1 and 2 and alternates mouth height each frame on visible
faces. Type alternates the hands each frame. The portrait uses cell
(column 0, row 4), the front idle pose.

For an animated sheet, `frame = (floor(elapsed_seconds * rate) + phase) %
frame_count`. Elapsed time is shared by the room. Normal employees use
desk number minus 1 as phase. Box carriers, leavers and desk monitor
animation use the one-based desk number. The other animated props and
badges use phase 0.

| Element | Frames/s | Selection |
| --- | ---: | --- |
| Walking | 8 | Four walk cells in the current direction |
| Standing | 2 | Four idle cells in the current direction |
| Typing | 6 | Four cells in row 12 |
| Talking or writing | 5 | Four talk cells in facing direction. Used at a peer, at the whiteboard, during a coffee-table turn, and while packing or unpacking |
| Desk monitor | 3 | Frame 0 when empty. Cycle 1-2 when a worker is seated |
| Server rack | 3 | Frame 0 when idle. Cycle 0-3 while any background job is active or a worker is at the rack |
| Printer | 3 | Frame 0 when idle. Cycle 1-2 while any worker is at the printer |
| Water dispenser | 3 | Cycle 0-1 continuously |
| Speech badge | 3 | Cycle badge cells 2-4 |
| Hourglass badge | 2 | Cycle badge cells 5-8 |

Box carriers use walk or idle poses. The box on a desk rises 48 pixels
above the worker origin. While carrying it, add x offset -7 facing left,
+7 facing right, or 0 facing up/down. Raise it 12 pixels when facing up
and draw it behind the body. Otherwise raise it 3 and draw it in front.
Add `frame % 2` to carrying rise.

### Palette and font

The exact color inventory below is read from the decoded PNG pixels.
Within a row each token represents one distinct RGBA color, including
opacity in its last byte. These entries are a palette inventory. The PNG
still supplies pixel placement, crop boundaries, and the shapes of the
painted frames. The generator uses hard-edged rectangles, ellipses, and
one-pixel four-neighbor outlines. Its shared outline is `#222034ff` and
the default ground shadow is `#14122446`. Its shade helper adds a fixed
amount to each RGB channel with 0-255 clamping.

| Avatar | Skin | Hair | Hair style | Shirt | Trousers | Accessory |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | `#f6cca4` | `#623e2c` | short | `#4a7ace` | `#3a4060` | tie |
| 2 | `#dea87c` | `#2c2636` | long | `#d45460` | `#3e3854` | None |
| 3 | `#966246` | `#241e2a` | curly | `#f2ba48` | `#4a5474` | glasses |
| 4 | `#fad6b4` | `#e4803a` | spiky | `#52a464` | `#5c4a3e` | None |
| 5 | `#f0c49c` | `#eccc70` | bun | `#9868c4` | `#363a58` | None |
| 6 | `#c68c62` | `#3e2e2c` | beard | `#e0e0d8` | `#545c6e` | tie |
| 7 | `#704838` | `#2e283a` | cap | `#40acac` | `#30344e` | None |
| 8 | `#f8d2b2` | `#785cbc` | long | `#464a62` | `#70465a` | headphones |
| 9 | `#f8d0b0` | `#ac3e2e` | ponytail | `#30427a` | `#ac926e` | scarf |
| 10 | `#684232` | `#282028` | afro | `#ea7c36` | `#384c78` | earrings |
| 11 | `#e8ba8c` | `#3e76c0` | bob | `#ee92b0` | `#5c3a68` | None |
| 12 | `#fad8ba` | `#deb460` | beanie | `#965c3c` | `#46608a` | None |
| 13 | `#b07854` | `#c8ccd6` | short | `#882e44` | `#626470` | glasses |
| 14 | `#f4ceb0` | `#f270a8` | mohawk | `#30303e` | `#96363e` | None |
| 15 | `#8a5a40` | `#b092dc` | headscarf | `#96d6b4` | `#323c64` | None |
| 16 | `#e2b088` | `#ce6830` | bald | `#70b4e8` | `#46424a` | hood |

<details>
<summary>Exact RGBA by PNG</summary>

```text
room.png
  #222034ff #343648ff #545c70ff #5c6e82ff #6c8092ff #747e92ff #8094a4ff
  #96a0b0ff #b0babaff #c19b6dff #c2ccccff #c6a072ff #ccd6d6ff #cda779ff
  #d2ac7eff #d5af81ff #dab486ff #dfb98bff #e4be90ff #f4f4ecff
rug_work.png
  #00000000 #527092ff #6280a2ff #708eb0ff #809ec0ff #9ab4ccff
rug_lounge.png
  #00000000 #a0564aff #b0665aff #be7468ff #ce8478ff #e8bc84ff
light.png
  #00000000 #ffec960e #ffec961a #ffec9628
glow_lamp.png
  #000000ff #1a150dff #33291aff #4f4029ff #6e5939ff #8f734aff #b2905cff
  #dbb172ff
glow_screen.png
  #000000ff #111824ff #1d293dff #2b3d5cff
glow_rack.png
  #000000ff #0b1a14ff #122c22ff #1b4233ff
chair.png
  #00000000 #14122446 #222034ff #262838ff #323c5eff #485274ff #667084ff
  #667092ff
desk_numbers.png
  #00000000 #222034ff #c69e26ff #f8d058ff
badges.png
  #00000000 #222034ff #343648ff #4c7eceff #805034ff #c43038ff #cee2eeff
  #ecaa3cff #f4f4ecff #f8d058ff
box.png
  #00000000 #222034ff #2a6c4aff #4a9c54ff #4c7eceff #7cc660ff #82521cff
  #8cc8f0ff #a67640ff #c89862ff #d04848ff #e2e2d6ff #e4b47eff #f4c48eff
  #f4f4ecff
tool_icons.png
  #00000000 #222034ff #262838ff #343648ff #4a9c54ff #4c7eceff #667084ff
  #68e0d0ff #7cc660ff #805034ff #8cc8f0ff #96a0b0ff #b07648ff #c2ccd6ff
  #d04848ff #e2e2d6ff #f4f4ecff #f8d058ff
file_icons.png
  #00000000 #222034ff #262838ff #2a6c4aff #343648ff #4a9c54ff #4c7eceff
  #68e0d0ff #7cc660ff #8cc8f0ff #96a0b0ff #b07648ff #c2ccd6ff #d04848ff
  #ecaa3cff #f4f4ecff #f8d058ff
desk.png
  #00000000 #14122446 #1e304cff #222034ff #262838ff #4a9c54ff #4c7eceff
  #5a322cff #667084ff #68381cff #68e0d0ff #7cc660ff #805034ff #8cc8f0ff
  #96a0b0ff #b07648ff #c2ccd6ff #ce9660ff #d04848ff #e2e2d6ff #eab27cff
  #f4f4ecff #f8d058ff
whiteboard.png
  #00000000 #222034ff #343648ff #4a9c54ff #4c7eceff #667084ff #76b0c8ff
  #96a0b0ff #9ad4ecff #c2ccd6ff #d04848ff #d2868eff #d6bc52ff #e2e2d6ff
  #f4f4ecff #f6aab2ff #f8d058ff #fae076ff
server_rack.png
  #00000000 #14122446 #222034ff #262838ff #2a6c4aff #343648ff #4a5068ff
  #4c7eceff #525466ff #646c86ff #7cc660ff #f8d058ff
printer.png
  #00000000 #14122446 #222034ff #343648ff #667084ff #7cc660ff #8cc8f0ff
  #96a0b0ff #c2ccd6ff #e2e2d6ff #f4f4ecff #f8d058ff
water_dispenser.png
  #00000000 #14122446 #222034ff #343648ff #4c7eceff #667084ff #78bce8ff
  #96a0b0ff #bae0f4ff #c2ccd6ff #c4e8f8ff #d04848ff #f4f4ecff
door.png
  #00000000 #222034ff #805034ff #8cc8f0ff #9e6436ff #b07648ff #ce9660ff
  #f4f4ecff #f8d058ff
sofa.png
  #00000000 #14122446 #222034ff #a23430ff #a63834ff #bc4e4aff #ce605cff
  #d66864ff #e67874ff #ee807cff #f48682ff #f8d058ff #ffee76ff
coffee_table.png
  #00000000 #14122446 #222034ff #4c7eceff #6e422eff #805034ff #b07648ff
  #ce9660ff #eab27cff #f4f4ecff
plant.png
  #00000000 #14122446 #222034ff #2a6c4aff #4a9c54ff #7cc660ff #805034ff
  #c46446ff #de8058ff
lamp.png
  #00000000 #14122446 #222034ff #343648ff #667084ff #968c70ff #c69e26ff
  #cec4a4ff #ded6baff #f8d058ff #ffe896ff
window.png
  #00000000 #14162cff #181c3eff #222034ff #262c58ff #4e3e6aff #648eb2ff
  #745496ff #84c8ecff #96809eff #a8dceeff #b26e7fff #c2ccd6ff #de96a0ff
  #e2e6ffff #f08868ff #f4b296ff #f4f0d0ff #f4f4ecff #f8c49fff #f8d058ff
  #fcd6a8ff #ffce70ff #ffecdcff #fff0b0ff
clock.png
  #00000000 #222034ff #667084ff #f4f4ecff
employee_1.png
  #00000000 #14122446 #222034ff #262838ff #282e4eff #2c5cb0ff #2e3454ff
  #3a4060ff #4a7aceff #4c2816ff #623e2cff #7c5846ff #8e303cff #d04848ff
  #d4aa82ff #e4ba92ff #f4f4ecff #f6cca4ff
employee_2.png
  #00000000 #14122446 #161020ff #222034ff #262838ff #2c2636ff #2c2642ff
  #322c48ff #3e3854ff #464050ff #8e303cff #b63642ff #bc865aff #cc966aff
  #d45460ff #dea87cff #f4f4ecff
employee_3.png
  #00000000 #0e0814ff #14122446 #222034ff #241e2aff #262838ff #343648ff
  #384262ff #3e3844ff #3e4868ff #4a5474ff #744024ff #845034ff #8e303cff
  #966246ff #d49c2aff #f2ba48ff #f4f4ecff
employee_4.png
  #00000000 #14122446 #222034ff #262838ff #348646ff #4a382cff #503e32ff
  #52a464ff #5c4a3eff #8e303cff #ce6a24ff #d8b492ff #e4803aff #e8c4a2ff
  #f4f4ecff #fad6b4ff #fe9a54ff
employee_5.png
  #00000000 #14122446 #222034ff #242846ff #262838ff #2a2e4cff #363a58ff
  #7a4aa6ff #8e303cff #9868c4ff #cea27aff #d6b65aff #deb28aff #eccc70ff
  #f0c49cff #f4f4ecff #ffe68aff
employee_6.png
  #00000000 #14122446 #222034ff #262838ff #281816ff #3e2e2cff #424a5cff
  #485062ff #545c6eff #584846ff #8e303cff #a46a40ff #c2c2baff #c68c62ff
  #d04848ff #e0e0d8ff #f4f4ecff
employee_7.png
  #00000000 #14122446 #181224ff #1e223cff #222034ff #228e8eff #242842ff
  #262838ff #2e283aff #30344eff #40acacff #4e2616ff #5e3626ff #704838ff
  #8e303cff #a41c1cff #d04848ff #f46c6cff #f4f4ecff
employee_8.png
  #00000000 #14122446 #222034ff #262838ff #282c44ff #464a62ff #5e3448ff
  #6246a6ff #643a4eff #68e0d0ff #70465aff #785cbcff #8e303cff #9276d6ff
  #d6b090ff #e6c0a0ff #f4f4ecff #f8d2b2ff
employee_9.png
  #00000000 #12245cff #14122446 #222034ff #262838ff #30427aff #8e303cff
  #962818ff #9a805cff #9e2e38ff #a08662ff #ac3e2eff #ac926eff #c65848ff
  #d04848ff #d6ae8eff #e6be9eff #f4f4ecff #f8d058ff #f8d0b0ff
employee_10.png
  #00000000 #120a12ff #14122446 #222034ff #262838ff #263a66ff #282028ff
  #2c406cff #384c78ff #423a42ff #462010ff #563020ff #684232ff #8e303cff
  #cc5e18ff #ea7c36ff #f4f4ecff #f8d058ff
employee_11.png
  #00000000 #14122446 #222034ff #262838ff #2860aaff #3e76c0ff #4a2856ff
  #502e5cff #5890daff #5c3a68ff #8e303cff #c6986aff #d07492ff #d6a87aff
  #e8ba8cff #ee92b0ff #f4f4ecff
employee_12.png
  #00000000 #14122446 #222034ff #262838ff #2a6c4aff #344e78ff #3a547eff
  #46608aff #4a9c54ff #783e1eff #8e303cff #965c3cff #c89e4aff #d8b698ff
  #deb460ff #e8c6a8ff #f4f4ecff #fad8baff
employee_13.png
  #00000000 #14122446 #222034ff #262838ff #343648ff #50525eff #565864ff
  #626470ff #6a1026ff #882e44ff #8e303cff #8e5632ff #9e6642ff #b07854ff
  #b2b6c0ff #c8ccd6ff #e2e6f0ff #f4f4ecff
employee_14.png
  #00000000 #121220ff #14122446 #222034ff #262838ff #30303eff #84242cff
  #8a2a32ff #8e303cff #96363eff #d2ac8eff #e2bc9eff #f270a8ff #f4ceb0ff
  #f4f4ecff #ff8ac2ff
employee_15.png
  #00000000 #14122446 #202a52ff #222034ff #262838ff #263058ff #323c64ff
  #68381eff #78482eff #78b896ff #8a5a40ff #8e303cff #96d6b4ff #9a7cc6ff
  #b092dcff #caacf6ff #f4f4ecff
employee_16.png
  #00000000 #14122446 #222034ff #262838ff #343038ff #3a363eff #46424aff
  #5296caff #70b4e8ff #8e303cff #c08e66ff #ce6830ff #e2b088ff #f4f4ecff
```

</details>

The font is the vendored Iosevka Term Regular, `assets/Iosevka-Term.ttf`.
SHA-256 `eed158c7508169da5005e925f5237ff4238649cbede29f5869bdf67670ae606b`.
The accompanying license is `assets/Iosevka-LICENSE.md`. Office text sizes
are 16, 20, 24, then 28 px at room scale 1, 2, 3, and 4 or above. Line
height is size plus 5 px and cell width is the measured width of M at that
size. Use bilinear filtering for the font. Request the inclusive code point
ranges U+0020-U+024F, U+2000-U+206F, U+2190-U+21FF, and U+2500-U+259F.
The loader status font uses a 36 px atlas. The room number sprite uses local
3 x 5 bitmaps, separate from the text font.

## Employee simulation

Sources: `modules/office/office_sim.{h,c}`, `office.c`,
`office_ui_{bubble,paper,toast,coffee}.c`.

Each open room holds eight worker slots indexed by desk number minus 1,
eight leaver slots, and a first-sync flag. Every frame the Office ticks the
agent manager, snapshots the summaries, syncs worker slots, consumes queued
events in order (16 per read, repeated until drained), and advances the
simulation. It then draws and samples the audio transitions. Agent state
drives simulation. The character location does not delay a provider turn.

### Movement and standing

- Run a four-neighbor breadth-first search for the first step of a shortest
  path to any goal tile. Try neighbors in down/left/right/up order rotated so
  the worker's current facing comes first. This order applies at each BFS node.
  Do not traverse a chair except when it is a goal. Replan at tile boundaries.
- Set tile to the next destination when a step starts. Set remaining distance
  to 32 px and facing to the step direction. Spend `128 * dt` pixels each
  update, clipping dt to 0.1 s. The nominal tile time is 0.25 s. Reuse any
  movement budget left after arriving at a tile.
- Render at `tile*32 - direction*ceil(remaining_pixels)`. Shift the sprite
  up 10 px if seated. Chairs do not move. A worker is seated only when
  available, arrived, and currently using the desk.
- A peer visit targets any walkable, nonseat neighbor of the peer that
  does not contain another arrived, available worker. Face the recipient
  when arriving. A worker being addressed stops before starting its next
  step and faces the speaker unless seated. Facing gives horizontal
  differences precedence if both axes differ.

### Hire, fire, and Away

- On the first sync, an existing employee appears at its assigned lounge
  position. A later hire spawns one tile into the wall above the entrance
  tile, facing down and carrying a box. Alpha is `1 - offset/32` during that
  first step. Walk to the packing tile, face up, and unpack for 0.8 s with
  the box at the desk. Other errands wait until unpacking completes.
- Removing an available employee creates a leaver in its last pose and
  position. It reaches the packing tile, faces up, and packs for 1.5 s.
  A hire still carrying its box skips this. Carry the box to the assigned
  entrance, take one upward step into the wall, and fade by `offset/32`.
  Remove after the exit step or when age exceeds 60 s. If all leaver slots
  are occupied, replace the oldest. Leavers reserve no desk or spot.
- Away keeps the roster slot at the desk, clears the physical activity on
  entry, hides the worker, and leaves the chair empty and monitor dark.
  The nameplate remains visible and clickable. Toast time still advances.
  Removing an Away employee creates no leaver. Return resumes normal place
  selection from the desk position.

### Work, idling, and errands

A worker starts in the lounge. A short busy turn can think while standing
still at its current lounge position, facing down toward the user when
nobody is speaking to it. A question, a work tool, or a busy turn of at
least 6 s calls the worker to its desk. A busy employee already on desk
duty stays there. This sets or refreshes a 60 s desk timer. The timer
counts down only when the worker is at the desk and is neither busy nor
waiting. The first 2.5 s of seated idle time still shows typing. A worker
with no work or errands returns to its own fixed lounge position. There
is no random walking route.

The queue holds four visits, including the current one. Identical
consecutive place/target events extend the last visit to 2.5 s rather
than adding another. On overflow, retain the active visit and remove the
oldest pending one. Claim the first free spot, counting only claimed
spots of current visits. A full zone leaves the worker at its usual
desk/lounge goal until a spot opens. A short visit stays 2.5 s after
arrival. Its age cap is 30 s from becoming the current visit, even while
waiting or walking. After a non-check visit, a worker with a live turn
heads to its desk. An idle one goes to the lounge.

| Manager event | Room effect |
| --- | --- |
| To-do tool | Visit the Whiteboard and play the writing pose after arrival |
| Background job tool | Visit the Server Rack |
| File attached for preview | Visit the Printer |
| Ticket given to an agent (v2) | Visit the ticket machine, and show "Reading ticket #N" for 3 s after arrival |
| Mail of an agent, also a declined ticket (v2) | Visit the mailbox with a letter in the hands, and drop it after arrival |
| Work handed in (v2) | Bring a folder to the desk of the team lead, also if nobody sits there, and hand it over after arrival. Nothing without a lead, or if the lead hands in |
| Work approved (v2) | Play the stamp sound. The employee does nothing, and can be away or gone |
| Peer message | Visit the recipient and show a popup prefixed with `-> <name>: ` when the recipient is in the room |
| Work tool | Refresh desk duty to 60 s |
| Reply | Show the reply popup for a direct turn, or for an agent with no effective parent |
| Ask user | Use the waiting summary for the badge and desk duty |
| Away, temporary lead, or returned | Show the event text as a popup, including while Away. Do not schedule a visit |

An idle worker waits for a job if its background-job count is nonzero and
it is neither busy, waiting for the user, nor failed. While arrived in the
lounge with no errands, it checks the rack after
`15 + 0.7*(desk-1)` s. Stay 4.5 s at the rack unless the waiting state
ends. Repeat after returning to the lounge. These periodic checks skip
the normal rack-arrival sound and do not call the employee to the desk.

Coffee calls put a coffee visit at the front of the queue. Remove a
current job check first. Keep the existing spot if already on a coffee
visit. Otherwise interrupt the current visit, releasing its spot, and drop
the newest pending item if the queue is full. A coffee break is only for
employees who are neither busy nor waiting. It clears desk duty, lasts
30 s after arrival, and ends when work or a question starts. A meeting
can call any available employee and stays 10 s after arrival and after
that employee's active turn. Both visits have a 120 s total age cap from
the front of the queue. Away employees skip all coffee visits.

### Badges and speech

Badge priority is question, error, then suppression if a popup is active,
then speech, then hourglass. Speech covers thinking in the lounge, a peer
visit, or a busy employee at the table. Hourglass is for an idle employee
waiting for a job. Show no badge on an Away or vacant desk. The base
badge rise is 24 px above the sprite origin. Question/error add
`round(2*sin(elapsed*5))` px of rise. Speech and hourglass have the frame
rates above.

A new short paper popup replaces the previous one. It lasts 7 s, with
alpha equal to `min(1,remaining/0.8)`. Hover pauses its timer. If the
worker moves while it is held and the size is unchanged, leave the popup
under the pointer and hide its tail. A popup has up to 32 columns and
two text rows, with word wrap and ellipsis on the last row. Hit order is
higher desk first. The anchor includes 10 extra room pixels above the
head. Prefer above the anchor if it fits or has more room, else below.
Clamp each edge to the 8 px UI margin. The paper block is twice the UI
border and the tail is four blocks. Opening the employee's speech bubble
or computer clears that employee's popup.

The paper uses fixed fill `#fffdf7`, shade `#e7e0d0`, and ink `#1c1917` in
all themes. The outline tapers by 4, 2, 1, and 1 blocks at the top and
bottom rows. The fill and shade use insets of 3, 1, and 1 blocks. The
ground shadow is black at 0.22 alpha times popup alpha, offset down by one
block plus one UI border.

The interactive speech bubble stays open until dismissed. It follows
the worker, opens on an employee or popup click, and closes on the close
button, Escape, an outside click, or removal of the worker. Use
`min(66*cell_width, viewport_width - 16)` as its width. History uses the
space around the anchor, with the whole panel normally limited to 60% of
the usable height. Reserve up to three lines of history where the window
permits it, so a long question can exceed the normal height budget.

### Ticket machine

New in v2. The machine is a prop of Bay 1. The room draws the parts that change:

- The display has the number of `new` tickets: green 0, else yellow, 99 at most.
- The lamp is on while a ticket waits. The machine has no glow at night.
- The tray has one ticket for each waiting one, 6 at most.

Times of a new ticket, in seconds from its start:

| Time | What the user sees |
| --- | --- |
| 0 to 0.8 | The ticket comes out of the slot. The sound plays at 0 |
| 0.95 to 1.25 | It falls into the tray |
| 0 to 1.5 | The lamp blinks |
| 0 to 4 | A bubble shows `+ #13 <title>` |
| 1.8 | The next ticket of the queue starts, and its bubble replaces this one |

Tickets that come at the same time wait in a queue. A ticket that the user deleted
before its start does not come out. A floor that the user does not see shows nothing
and keeps no queue. The logic never waits for the picture. While the room is quiet,
the machine needs no new frame.

### Mailbox

New in v2. The mailbox is a prop of Bay 2. The room draws the parts that change:

- The display has the number of unread mails: green 0, else yellow, 99 at most.
- The flag is up while a mail is unread.
- The box shows one letter for each unread mail, 5 at most.

A letter that an employee still carries does not count. Another message for a mail in
the box changes nothing.

Times of a new letter, in seconds from the arrival of the employee:

| Time | What the user sees |
| --- | --- |
| 0 to 0.7 | The letter goes into the slot. The sound plays at 0 |
| 0 to 4 | A bubble shows `Mail <subject>` |
| 1.8 | The next letter of the queue starts, and its bubble replaces this one |

The mail is in the window at once. The logic never waits for the employee. A floor that
the user does not see shows nothing and keeps no queue. While the room is quiet, the
mailbox needs no new frame.


## Day, night, and CRT themes

Sources: `modules/office/office_light.{h,c}`, `office.c`,
`office_ui.c`, `office_theme.{h,c}`, `office_ui_clock.c`,
`assets/office/themes/*.json`.

Read local wall-clock seconds after midnight, refreshing cached local
time and time zone when the Unix second changes. At each boundary,
blend from the previous row to the new row over 90 minutes. Wrap across
midnight. With elapsed seconds since the boundary modulo 86400, blend
weight is `min(1, elapsed / 5400)`. For ambient channels and lamp
intensity use `floor(from + (to-from)*weight + 0.5)`.
Window frames use the same weight over the previous frame at full opacity.

| Start (local) | Look / window frame | Ambient RGB | Lamps |
| --- | --- | --- | ---: |
| 06:00 | Morning / 0 | `#fff0e2` | 0 |
| 09:00 | Day / 1 | `#ffffff` | 0 |
| 17:00 | Evening / 2 | `#eec8ba` | 255 |
| 21:00 | Night / 3 | `#7676a2` | 255 |

The window art contains four fixed pixel skies, from morning warm peach
through blue day and purple evening to dark night. The exact generator
input is below. Every Lit-th window pixel in the building grid is yellow.

| Look | High sky | Low sky | Cloud | Building | Lit |
| --- | --- | --- | --- | --- | --- |
| Morning | `#f4b296` | `#fcd6a8` | `#ffecdc` | `#96809e` | 3 |
| Day | `#84c8ec` | `#a8dcee` | `#f4f4ec` | `#648eb2` | 1 |
| Evening | `#745496` | `#f08868` | `#de96a0` | `#4e3e6a` | 2 |
| Night | `#181c3e` | `#262c58` | None | `#14162c` | 2 |

Draw the lamp's off frame opaque, and the on frame on top with lamp
intensity as alpha. Center the 96 x 96 warm light pool on each lamp's
base tile. Its three concentric ellipses have insets 0, 10, and 22 px
and color RGB `#ffec96` with alpha 14, 26, and 40, multiplied by lamp
intensity. Put the pools below the props and workers. The user can switch
each lamp (see "Things that play").

Clear the 960 x 512 multiply layer to the ambient RGB. When adding light,
use source factor `ONE_MINUS_DST_COLOR`, destination factor `ONE`,
and operation add. Composite that layer over the room with multiply.
Cache by ambient, lamp intensity, and the eight seated-screen bits.
Skip the layer when ambient is white and lamps are 0. A lamp that the
user switched on by day has its pool and its on frame. Apply these masks
and glows at sprite-relative pixel coordinates:

| Prop | Glow / detail mask |
| --- | --- |
| Window | White rectangle `(7,14,50,32)` |
| Clock | Lamp-strength circle centered at `(15,16)`, radius 10 |
| Lamp | 300 x 260 glow centered at `(16,34)`. Lamp-strength rectangle `(7,9,18,16)` |
| Open fridge | White rectangle `(5,10,19,47)` |
| Server rack | 90 x 80 glow centered at `(32,40)`, with lamp strength |
| Seated desk | 112 x 84 glow centered at `(48,28)`, with lamp strength. White rectangle `(32,8,32,19)` |

The wall clock face has fixed art and two 1 px sample lines. Both start
at sprite-local `(15,16)`. Angles are clockwise from 12. Hour angle is
`(whole_minutes%720)*0.5` degrees. Minute angle is
`(whole_minutes%60)*6` degrees. Draw red `#d04848` minute hand of
length 8 before dark `#343648` hour hand of length 5. Sample i from 0
through length with `x+round(i*sin(angle)), y-round(i*cos(angle))`.
No seconds hand. The hands move once each minute.

### CRT rendering and theme storage

The CRT uses drawn bevels, trim, and scanline rectangles. There is no
CRT shader or geometric screen distortion. The UI border is `2*s`,
the outer casing rim is six borders, and the chin is one text line plus
two borders. Dim the room behind a CRT with black at 0.6 alpha. The
casing uses distinct top/left and bottom/right colors. The chin has three
vents and a power LED with a 0.35 alpha halo. Draw scanlines across the
screen at `screen.y + n*3*s`, thickness s, with the theme's unmodified
`scanline` RGBA. UI and nameplates are independent of room ambient light.

Load at most 16 nonrecursive JSON files. The filename stem is the ID,
and the display name and ID fit in 63 UTF-8 bytes. Sort IDs
lexicographically. Require a `name` string and all known `colors` keys in
the parsed map. Unknown color keys, missing colors,
invalid hex values, and missing `warm-amber` are errors. Accept six hex
digits as opaque and eight as RGBA, never as ARGB. A load error leaves no
themes available and the program shows a diagnostic. Restore the selected
ID from the `theme` file in the state folder of the app. No saved value selects `warm-amber`.
An unknown saved ID shows an error with the default selected. The theme
setting is for all floors and the start screen, independent of the CRT's live draw state.

| Color token | Phosphor Green CRT (`phosphor-green`) | 90s Cozy Pixel OS (`retro-90s`) | Warm Amber CRT (`warm-amber`) |
| --- | --- | --- | --- |
| `casing` | `#c9bfa7` | `#d2c8b4` | `#cfc3ab` |
| `casing_light` | `#e5ddc8` | `#ede6d6` | `#eae1ce` |
| `casing_dark` | `#8d8470` | `#948b78` | `#8f846d` |
| `casing_shadow` | `#4a4438` | `#4a453a` | `#494235` |
| `bezel` | `#252724` | `#3a3731` | `#2a241f` |
| `bezel_inner` | `#111613` | `#1d1c19` | `#16110c` |
| `screen` | `#0c1711` | `#e7e1d3` | `#17110a` |
| `panel` | `#112118` | `#f4efe4` | `#22190f` |
| `input` | `#08110c` | `#fffdf8` | `#100b06` |
| `border` | `#2a543c` | `#8b8373` | `#634824` |
| `border_active` | `#4ade80` | `#2563eb` | `#fbbf24` |
| `text` | `#c8f7d6` | `#1f242b` | `#ffebc2` |
| `muted` | `#6ca582` | `#5c574d` | `#b58d52` |
| `heading` | `#fde047` | `#1e3a5f` | `#fcd34d` |
| `accent` | `#1a3d29` | `#dbeafe` | `#3f2b11` |
| `accent_border` | `#4ade80` | `#2563eb` | `#fbbf24` |
| `accent_text` | `#ecfdf5` | `#1e3a8a` | `#fffbeb` |
| `button` | `#163022` | `#dcd5c5` | `#2c2012` |
| `button_border` | `#3a7553` | `#6e675a` | `#7d5b2d` |
| `primary` | `#22543d` | `#254b6e` | `#543813` |
| `primary_border` | `#4ade80` | `#16324c` | `#fbbf24` |
| `primary_text` | `#ffffff` | `#ffffff` | `#ffffff` |
| `danger` | `#3b1214` | `#fee2e2` | `#3d1414` |
| `danger_border` | `#ef4444` | `#dc2626` | `#f87171` |
| `danger_text` | `#fca5a5` | `#991b1b` | `#fecaca` |
| `danger_solid` | `#b91c1c` | `#dc2626` | `#b91c1c` |
| `led` | `#4ade80` | `#22c55e` | `#fbbf24` |
| `scanline` | `#00000038` | `#0000000a` | `#00000038` |
| `term` | `#050c08` | `#1e242b` | `#0c0804` |
| `term_text` | `#c8f7d6` | `#e2e8f0` | `#ffebc2` |
| `term_strong` | `#4ade80` | `#fcd34d` | `#fbbf24` |
| `term_bar` | `#12301e` | `#35404c` | `#2f200e` |
| `diff_added` | `#22c55e2e` | `#22c55e2e` | `#22c55e29` |
| `diff_added_text` | `#86efac` | `#86efac` | `#6ee7b7` |
| `diff_removed` | `#ef444433` | `#ef444433` | `#ef44442e` |
| `diff_removed_text` | `#fca5a5` | `#fca5a5` | `#fca5a5` |
| `diff_hunk` | `#93c5fd` | `#93c5fd` | `#93c5fd` |
| `tool` | `#102017` | `#ece6d8` | `#1f170d` |
| `tool_hover` | `#172e21` | `#e2dac9` | `#2b2012` |
| `tool_border` | `#28523a` | `#9b927f` | `#5e4422` |
| `tool_accent` | `#4ade80` | `#254b6e` | `#f59e0b` |
| `ok` | `#11301e` | `#dcfce7` | `#122b1a` |
| `ok_border` | `#4ade80` | `#4ade80` | `#34d399` |
| `ok_text` | `#86efac` | `#166534` | `#6ee7b7` |
| `run` | `#2f2a0f` | `#fef3c7` | `#3b280b` |
| `run_border` | `#facc15` | `#f59e0b` | `#fbbf24` |
| `run_text` | `#fde047` | `#92400e` | `#fde047` |
| `err` | `#361214` | `#fee2e2` | `#3b1214` |
| `err_border` | `#f87171` | `#f87171` | `#f87171` |
| `err_text` | `#fca5a5` | `#991b1b` | `#fca5a5` |
| `memo_in` | `#122923` | `#f0fdf4` | `#14221a` |
| `memo_in_border` | `#2dd4bf` | `#15803d` | `#34d399` |
| `memo_in_head` | `#163830` | `#dcfce7` | `#183024` |
| `memo_in_text` | `#5eead4` | `#166534` | `#6ee7b7` |
| `memo_out` | `#1c2b18` | `#eef2ff` | `#261c11` |
| `memo_out_border` | `#a3e635` | `#4338ca` | `#fbbf24` |
| `memo_out_head` | `#24381e` | `#e0e7ff` | `#362714` |
| `memo_out_text` | `#bef264` | `#3730a3` | `#fde68a` |

## Things that play

A click on these things moves them for a moment, or switches a lamp. They
open no window, and nothing of this is saved. Each floor has its own
state. A thing that moves finishes before the next click counts, but a
click on a picture starts its sway again. Without sounds, only the
pictures move.

| Thing | Click |
| --- | --- |
| Fridge | The door opens, and it closes after 1 s. Its inside is bright at night |
| Kitchenette | Steam above the coffee machine for 2 s, 5 frames per second |
| Snack machine | The button blinks, a can falls after 0.32 s, and it stays in the tray until 1.6 s |
| Bookshelf | A book comes out of its row, and it is back after 0.7 s |
| Dartboard | A dart flies for 0.22 s. Its sound comes with the hit. Three darts stay in the board, and the next one starts a new round |
| Lamp | On or off, only this lamp. It follows the time of the day again as soon as that wants the same |
| Picture | It swings on its nail for 1.6 s, up to 3 px at its lower edge |

A picture also moves when the pointer comes to it, up to 1.4 px and
without a sound. Other things do not move below the pointer.

## Audio and sound effects

Sources: `modules/office/gen_sfx.py`, `office_sfx.{h,c}`,
`office_cues.c`, `office_ui_clock.c`, `office.c`,
`assets/office/sfx/`.

Use the 34 shipped WAVs. The first 22 come from C. The generator emits RIFF PCM, mono, signed
16-bit little-endian at 44100 Hz. All cues are finite one-shots. The
generator adds layers at sample-rounded offsets. It uses sine, triangle,
square, saw, and seeded xorshift32 noise, exponential pitch and filter
sweeps, optional vibrato and phase modulation, and low-pass or
band-pass biquads. The xorshift32 seed is the one-based layer index
times 2654435761 modulo 2^32. The filter coefficients update every
32 samples. The envelope multiplies a linear attack, exponential decay,
and a linear tail fade of the smaller of 5 ms and one-quarter layer
length. Sum the layers, normalize by the loudest 30 ms RMS window up
to the cue's target RMS and a peak cap of 0.95, multiply by 32767, and
round with `floor(x+0.5)`. The generator's check allows one PCM step
of rounding difference across math libraries.

| File | Samples | Target RMS | Cooldown ms | Trigger | Sound |
| --- | --- | --- | --- | --- | --- |
| `ui_hover.wav` | 1986 | 0.035 | 80 | Moving pointer enters a different control | Downward triangle |
| `ui_click.wav` | 3089 | 0.1 | 80 | Mouse down on a reported control | Downward triangle with noise |
| `ui_open.wav` | 19846 | 0.11 | 120 | Desk/bubble changes to a nonzero ID or prop panel opens | Power-on rise and whine |
| `ui_close.wav` | 8821 | 0.1 | 120 | Watched panel closes, unless a higher-priority cue wins | Falling electrical whine and low tail |
| `ui_send.wav` | 11908 | 0.12 | 120 | UI reports a sent prompt, answer, or at least one sent coffee-table question | Two rising triangle tones |
| `ui_error.wav` | 9262 | 0.13 | 150 | Nonempty UI error text differs from preceding frame | Two low filtered square pulses |
| `alert_question.wav` | 28666 | 0.16 | 150 | Question flag changes false to true | Two ascending FM bell tones |
| `alert_error.wav` | 11467 | 0.18 | 150 | Failure flag changes false to true | Three filtered square pulses |
| `alert_hourglass.wav` | 10365 | 0.09 | 150 | Changes to idle waiting for a background job | Filtered-noise tick and lower tock |
| `alert_job_done.wav` | 19846 | 0.14 | 150 | Active background-job count decreases | Bell ring with higher partial |
| `speech_pop.wav` | 5293 | 0.07 | 100 | New popup timer exceeds previous value | Two sine sweeps |
| `door_open.wav` | 7057 | 0.13 | 150 | Folder chooser opens or leaver starts final exit step | Wood thump and filtered latch noise |
| `desk_type.wav` | 8116 | 0.055 | 80 | Employee types and shared pause expired | Three filtered-noise key taps |
| `whiteboard_write.wav` | 13011 | 0.075 | 150 | Employee arrives at the Whiteboard | Three swept-noise strokes |
| `printer_print.wav` | 18435 | 0.1 | 150 | Employee arrives at the Printer | Two print-head passes and two stops |
| `server_beep.wav` | 11908 | 0.075 | 150 | Employee arrives at the Server Rack on an ordinary errand | Two equal beeps plus a higher one |
| `water_glug.wav` | 9483 | 0.1 | 150 | Water dispenser receives an unobstructed room click | Four short sine sweeps |
| `coffee_gather.wav` | 36163 | 0.12 | 150 | Office consumes a coffee break or meeting call | Triangle notes and low sine tail |
| `clock_tick.wav` | 795 | 0.07 | 150 | Clock panel opens or five-minute bucket changes | Band-passed click and short sine |
| `agent_hire.wav` | 29989 | 0.17 | 150 | Desk changes to a new nonzero agent ID | Rising filtered saw tones |
| `agent_unpack.wav` | 5734 | 0.12 | 150 | Unpack timer changes from zero to active | Downward thump with low noise |
| `agent_fire.wav` | 52921 | 0.16 | 150 | Desk loses its previous nonzero ID | Falling filtered saw tones with vibrato |
| `ticket_print.wav` | 54244 | 0.11 | 150 | A new ticket starts to come out of the machine | Small bell, four steps of the paper and its fall |
| `mail_drop.wav` | 42778 | 0.1 | 150 | A letter goes into the slot of the mailbox | Paper in a slot, its fall on metal, and the flag |
| `work_stamp.wav` | 7498 | 0.15 | 150 | Work is approved, by the user or by the team lead | Thud of a rubber stamp and the click of its handle |
| `fridge_door.wav` | 47629 | 0.09 | 150 | Click on the fridge | Soft seal, a low hum, and the door that falls shut |
| `coffee_pour.wav` | 57331 | 0.075 | 150 | Click on the kitchenette | Steam, then coffee that fills a cup |
| `snack_drop.wav` | 29548 | 0.11 | 150 | Click on the snack machine | Two beeps, the turn of the spiral, and the fall of a can |
| `dart_hit.wav` | 5734 | 0.12 | 80 | A dart hits the dartboard | Short thud and a low rattle |
| `book_slide.wav` | 31312 | 0.07 | 150 | Click on a bookshelf | Paper that slides out and back, with a soft knock |
| `lamp_switch.wav` | 2383 | 0.08 | 80 | Click on a lamp | Two short clicks |
| `picture_tap.wav` | 10365 | 0.05 | 80 | Click on a picture | Two soft wooden taps |

Window sounds choose at most one cue per frame in this priority order:
new error text, send, folder opened, clock opened, other panel opened
or switched, panel closed, mouse down on a reported control, then hover.
Hover requires actual pointer movement onto a different control.
A control sliding beneath a stationary pointer produces no sound. The
first window snapshot emits no change cue. The room compares per-desk
snapshots and can produce several cues in a frame. It establishes a
baseline on room entry, so existing employees do not play hire sounds.
A rack visit for a periodic job check does not trigger rack audio. Typing
uses a single room-wide 20 s pause. The clock uses changes to the Unix
time bucket `floor(seconds/300)` for normal positive Unix times, as
well as the clock window action.

Each cue has its own cooldown in wall-independent playback time. It
starts only if its file loaded and its cooldown expired. Pick a pitch
uniformly from the discrete values `1 + k/1000`, `k=-40..40`. The
volume of each cue is fixed at 0.49. A sound file in the printer plays at
its own volume. The Clock's Office tab persists
`on` or `off` in the `sounds` file, for all floors. Theme and sound files are
written via temporary files `theme.tmp` and `sounds.tmp` in the
state folder of the app. Without a saved value, the sounds are on. Startup device or
file failures log a diagnostic, leave the setting enabled, and skip
unavailable audio. Turning sounds off unloads all sounds and closes the
device. There is no user volume level to persist.

## Parity checks

- Verify room order, hit regions, and walking against
  `tests/test_office_room.py`, `tests/fixtures/office_map.c`, and
  `tests/test_office_sim.py`. Use fixed dt for simulation comparisons.
- Check lighting at each transition start and end, after midnight, and
  with combinations of lamps and seated workers. Reference
  `tests/test_office_light.py`. Check the three CRT palettes separately
  against `tests/test_office_theme.py`.
- Check sound attempts with `tests/test_office_cues.py` and loading and
  persistence with `tests/test_office_sfx.py`. Compare PNG pixels and PCM
  frames with `python3 -B modules/office/gen_assets.py --check` and
  `python3 -B modules/office/gen_sfx.py --check`.
