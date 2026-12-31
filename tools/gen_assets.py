#!/usr/bin/env python3
"""Generate the Office pixel art. The output has no random or time-dependent input.

Usage: gen_assets.py [--check] [DIRECTORY]
Sizes and frame order must match crates/office-app/src/assets.rs.
"""

import argparse
from pathlib import Path
import struct
import sys
import zlib


TILE = 32
DEFAULT_DIRECTORY = Path(__file__).resolve().parents[1] / "assets" / "office"
PNG_SIGNATURE = b"\x89PNG\r\n\x1a\n"

OUTLINE = (34, 32, 52)
SHADOW = (20, 18, 36, 70)
WHITE = (244, 244, 236)
PAPER = (226, 226, 214)
STEEL = (150, 160, 176)
STEEL_DARK = (102, 112, 132)
STEEL_LIGHT = (194, 204, 214)
DARK = (52, 54, 72)
DARKER = (38, 40, 56)
WOOD = (176, 118, 72)
WOOD_LIGHT = (206, 150, 96)
WOOD_DARK = (128, 80, 52)
GREEN = (74, 156, 84)
GREEN_LIGHT = (124, 198, 96)
GREEN_DARK = (42, 108, 74)
RED = (208, 72, 72)
RED_LIGHT = (232, 104, 98)
RED_DARK = (158, 46, 56)
BLUE = (76, 126, 206)
BLUE_LIGHT = (140, 200, 240)
YELLOW = (248, 208, 88)
YELLOW_LIGHT = (255, 226, 130)
YELLOW_DARK = (214, 166, 58)
CYAN = (104, 224, 208)


def shade(color, amount):
    return tuple(max(0, min(255, channel + amount)) for channel in color[:3])


class Canvas:
    def __init__(self, width, height):
        self.width, self.height = width, height
        self.pixels = [(0, 0, 0, 0)] * (width * height)

    def get(self, x, y):
        if 0 <= x < self.width and 0 <= y < self.height:
            return self.pixels[y * self.width + x]
        return (0, 0, 0, 0)

    def dot(self, x, y, color):
        if 0 <= x < self.width and 0 <= y < self.height:
            self.pixels[y * self.width + x] = color if len(color) == 4 else (*color, 255)

    def rect(self, x, y, width, height, color):
        for row in range(y, y + height):
            for column in range(x, x + width):
                self.dot(column, row, color)

    def rounded(self, x, y, width, height, color):
        """Fill a rectangle without its four corner pixels."""
        self.rect(x + 1, y, width - 2, height, color)
        self.rect(x, y + 1, width, height - 2, color)

    def ellipse(self, x, y, width, height, color):
        for row in range(height):
            for column in range(width):
                dx = (2 * column + 1 - width) / width
                dy = (2 * row + 1 - height) / height
                if dx * dx + dy * dy <= 1:
                    self.dot(x + column, y + row, color)

    def paste(self, other, x, y):
        for row in range(other.height):
            for column in range(other.width):
                color = other.get(column, row)
                if color[3]:
                    self.dot(x + column, y + row, color)

    def flipped(self):
        result = Canvas(self.width, self.height)
        for y in range(self.height):
            for x in range(self.width):
                result.dot(self.width - 1 - x, y, self.get(x, y))
        return result

    def outline(self, color=OUTLINE):
        """Draw a one-pixel outline in the empty pixels around the shape."""
        edge = [(x, y) for y in range(self.height) for x in range(self.width)
                if not self.get(x, y)[3] and any(
                    self.get(x + dx, y + dy)[3] for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)))]
        for x, y in edge:
            self.dot(x, y, color)

    def under(self, x, y, width, height, color=SHADOW):
        """Draw a ground shadow behind the shape."""
        shadow = Canvas(self.width, self.height)
        shadow.ellipse(x, y, width, height, color)
        for index, pixel in enumerate(shadow.pixels):
            if pixel[3] and not self.pixels[index][3]:
                self.pixels[index] = pixel

    def raw(self):
        rows = bytearray()
        for y in range(self.height):
            rows.append(0)
            for pixel in self.pixels[y * self.width:(y + 1) * self.width]:
                rows.extend(pixel)
        return bytes(rows)

    def png(self):
        def chunk(kind, data):
            return (struct.pack(">I", len(data)) + kind + data +
                    struct.pack(">I", zlib.crc32(kind + data)))
        header = struct.pack(">IIBBBBB", self.width, self.height, 8, 6, 0, 0, 0)
        return (PNG_SIGNATURE + chunk(b"IHDR", header) +
                chunk(b"IDAT", zlib.compress(self.raw(), 9)) + chunk(b"IEND", b""))


def sheet(frames):
    result = Canvas(sum(frame.width for frame in frames), frames[0].height)
    x = 0
    for frame in frames:
        result.paste(frame, x, 0)
        x += frame.width
    return result


# Characters -----------------------------------------------------------------

DOWN, LEFT, RIGHT, UP = range(4)
WALK, IDLE, TALK, TYPE = "walk", "idle", "talk", "type"
FRAMES = 4

# Skin, hair, hair style, shirt, trousers, accessory.
EMPLOYEES = (
    ((246, 204, 164), (98, 62, 44), "short", (74, 122, 206), (58, 64, 96), "tie"),
    ((222, 168, 124), (44, 38, 54), "long", (212, 84, 96), (62, 56, 84), None),
    ((150, 98, 70), (36, 30, 42), "curly", (242, 186, 72), (74, 84, 116), "glasses"),
    ((250, 214, 180), (228, 128, 58), "spiky", (82, 164, 100), (92, 74, 62), None),
    ((240, 196, 156), (236, 204, 112), "bun", (152, 104, 196), (54, 58, 88), None),
    ((198, 140, 98), (62, 46, 44), "beard", (224, 224, 216), (84, 92, 110), "tie"),
    ((112, 72, 56), (46, 40, 58), "cap", (64, 172, 172), (48, 52, 78), None),
    ((248, 210, 178), (120, 92, 188), "long", (70, 74, 98), (112, 70, 90), "headphones"),
    ((248, 208, 176), (172, 62, 46), "ponytail", (48, 66, 122), (172, 146, 110), "scarf"),
    ((104, 66, 50), (40, 32, 40), "afro", (234, 124, 54), (56, 76, 120), "earrings"),
    ((232, 186, 140), (62, 118, 192), "bob", (238, 146, 176), (92, 58, 104), None),
    ((250, 216, 186), (222, 180, 96), "beanie", (150, 92, 60), (70, 96, 138), None),
    ((176, 120, 84), (200, 204, 214), "short", (136, 46, 68), (98, 100, 112), "glasses"),
    ((244, 206, 176), (242, 112, 168), "mohawk", (48, 48, 62), (150, 54, 62), None),
    ((138, 90, 64), (176, 146, 220), "headscarf", (150, 214, 180), (50, 60, 100), None),
    ((226, 176, 136), (206, 104, 48), "bald", (112, 180, 232), (70, 66, 74), "hood"),
)


def draw_hair(c, y, style, hair, direction):
    light, dark = shade(hair, 26), shade(hair, -22)
    if style == "bald":
        return
    if style == "mohawk":
        if direction == RIGHT:
            c.rounded(9, y - 4, 12, 6, hair)
            c.rect(8, y - 1, 3, 9, hair)
            c.rect(11, y - 3, 7, 1, light)
        else:
            c.rounded(14, y - 4, 4, 14 if direction == UP else 9, hair)
            c.rect(15, y - 3, 1, 5, light)
        return
    if style == "headscarf":
        if direction == UP:
            c.rounded(8, y - 1, 16, 16, hair)
            c.rect(10, y + 13, 12, 1, dark)
        elif direction == DOWN:
            c.rounded(8, y - 1, 16, 6, hair)
            c.rect(8, y + 3, 3, 10, hair)
            c.rect(21, y + 3, 3, 10, hair)
            c.rounded(9, y + 12, 14, 3, hair)
            c.rect(11, y + 13, 10, 1, dark)
        else:
            c.rounded(8, y - 1, 14, 6, hair)
            c.rect(8, y + 3, 7, 10, hair)
            c.rounded(9, y + 12, 12, 3, hair)
            c.rect(10, y + 13, 9, 1, dark)
        c.rect(11, y, 7, 1, light)
        return
    if direction == UP:
        c.rounded(9, y, 14, 11, hair)
        c.rect(11, y + 1, 7, 1, light)
        c.rect(10, y + 10, 12, 1, dark)
    elif direction == DOWN:
        c.rounded(9, y, 14, 5, hair)
        c.rect(9, y + 4, 2, 4, hair)
        c.rect(21, y + 4, 2, 4, hair)
        c.rect(11, y + 5, 4, 1, hair)
        c.rect(12, y + 1, 6, 1, light)
    else:
        c.rounded(9, y, 13, 5, hair)
        c.rect(9, y + 3, 6, 7, hair)
        c.rect(15, y + 5, 2, 1, hair)
        c.rect(11, y + 1, 6, 1, light)
        c.rect(9, y + 9, 5, 1, dark)

    if style == "long":
        if direction == UP:
            c.rounded(8, y + 5, 16, 11, hair)
            c.rect(10, y + 15, 12, 1, dark)
            c.rect(12, y + 7, 1, 6, light)
        elif direction == DOWN:
            c.rect(8, y + 4, 2, 11, hair)
            c.rect(22, y + 4, 2, 11, hair)
        else:
            c.rect(8, y + 4, 5, 12, hair)
            c.rect(8, y + 15, 5, 1, dark)
    elif style == "curly":
        for x in (8, 11, 14, 17, 20):
            c.rounded(x, y - 2, 4, 4, hair)
            c.dot(x + 1, y - 1, light)
        if direction in (DOWN, UP):
            c.rect(8, y + 1, 1, 6, hair)
            c.rect(23, y + 1, 1, 6, hair)
        else:
            c.rect(8, y + 1, 1, 7, hair)
    elif style == "spiky":
        for x, height in ((9, 2), (12, 3), (15, 4), (18, 3), (21, 2)):
            c.rect(x, y - height + 1, 2, height, hair)
            c.dot(x, y - height + 1, light)
    elif style == "bun":
        x = 13 if direction in (DOWN, UP) else 8
        c.rounded(x, y - 4, 6, 5, hair)
        c.rect(x + 1, y - 3, 2, 1, light)
    elif style == "cap":
        cap = RED
        c.rounded(9, y - 1, 14, 5, cap)
        c.rect(11, y, 5, 1, shade(cap, 36))
        if direction == DOWN:
            c.rect(9, y + 4, 14, 2, shade(cap, -44))
        elif direction == UP:
            c.rect(13, y + 3, 6, 1, WHITE)
        else:
            c.rect(16, y + 4, 9, 2, shade(cap, -44))
    elif style == "ponytail":
        if direction == UP:
            c.rounded(13, y + 5, 6, 13, hair)
            c.rect(15, y + 8, 1, 7, light)
            c.rect(14, y + 5, 4, 1, YELLOW)
        elif direction == DOWN:
            c.rounded(23, y + 2, 4, 9, hair)
            c.rect(23, y + 3, 1, 2, YELLOW)
        else:
            c.rounded(4, y + 2, 5, 11, hair)
            c.rect(5, y + 4, 1, 6, light)
            c.rect(8, y + 3, 1, 3, YELLOW)
    elif style == "afro":
        if direction == UP:
            c.ellipse(6, y - 5, 20, 18, hair)
        elif direction == DOWN:
            c.ellipse(6, y - 5, 20, 11, hair)
            c.rounded(6, y, 3, 9, hair)
            c.rounded(23, y, 3, 9, hair)
        else:
            c.ellipse(5, y - 5, 18, 11, hair)
            c.rounded(5, y - 1, 9, 11, hair)
        for x, height in ((11, 3), (15, 4), (19, 2), (13, 1), (17, 0)):
            c.dot(x, y - height, light)
    elif style == "bob":
        if direction == UP:
            c.rounded(8, y + 2, 16, 12, hair)
            c.rect(9, y + 12, 14, 1, dark)
        elif direction == DOWN:
            c.rect(8, y + 3, 3, 10, hair)
            c.rect(21, y + 3, 3, 10, hair)
            c.rect(10, y + 4, 12, 2, hair)
        else:
            c.rect(8, y + 3, 6, 10, hair)
            c.rect(8, y + 12, 6, 1, dark)
            c.rect(14, y + 4, 7, 2, hair)
    elif style == "beanie":
        c.rounded(9, y - 3, 14, 7, GREEN_DARK)
        c.rect(8, y + 2, 16, 3, GREEN)
        for x in range(9, 24, 3):
            c.rect(x, y + 2, 1, 3, GREEN_DARK)
        c.rounded(14, y - 5, 4, 4, WHITE)


def draw_person(employee, direction, pose, frame):
    if direction == LEFT:
        return draw_person(employee, RIGHT, pose, frame).flipped()
    skin, hair, style, shirt, trousers, accessory = employee
    c = Canvas(TILE, TILE)
    step = {1: 1, 3: -1}.get(frame, 0) if pose == WALK else 0
    bob = 1 if step else 0
    if pose == IDLE and frame in (1, 2):
        bob = -1
    head, body = 7 - bob, 19 - max(bob, 0)
    skin_dark, shirt_dark = shade(skin, -34), shade(shirt, -30)
    shoes = DARKER

    # Legs. A lifted foot is two pixels shorter.
    if direction == RIGHT:
        spread = 3 * abs(step)
        c.rect(13 - spread // 2, 25, 4, 4, shade(trousers, -18))
        c.rect(15 + spread // 2, 25, 4, 4, trousers)
        c.rect(13 - spread // 2, 28, 5, 2, shoes)
        c.rect(15 + spread // 2, 28, 5, 2, shoes)
    else:
        left, right = (2 if step > 0 else 0), (2 if step < 0 else 0)
        c.rect(12, 25, 4, 4 - left, trousers)
        c.rect(17, 25, 4, 4 - right, shade(trousers, -12))
        c.rect(12, 28 - left, 4, 2, shoes)
        c.rect(17, 28 - right, 4, 2, shoes)
        c.rect(12, 24, 9, 2, trousers)

    # Body.
    if direction == RIGHT:
        c.rounded(12, body, 8, 7, shirt)
        c.rect(12, body + 5, 7, 1, shirt_dark)
    else:
        c.rounded(10, body, 12, 7, shirt)
        c.rect(11, body + 5, 10, 1, shirt_dark)
        if direction == DOWN:
            c.rect(14, body, 4, 1, skin_dark)
            if accessory == "tie":
                c.rect(15, body + 1, 2, 4, RED if shirt != RED else BLUE)

    # Arms.
    gesture = pose == TALK and frame in (1, 2)
    if direction == RIGHT:
        if gesture:
            c.rect(16, body + 1, 6, 2, shirt_dark)
            c.rect(21, body - (frame - 1), 3, 3, skin)
        else:
            swing = 3 * step
            c.rect(14 + swing, body + 1, 3, 4, shirt_dark)
            c.rect(14 + swing, body + 5, 3, 2, skin)
    elif pose == TYPE:
        left, right = (frame % 2), 1 - (frame % 2)
        c.rect(8, body + 1, 3, 4, shirt_dark)
        c.rect(21, body + 1, 3, 4, shirt_dark)
        c.rect(8, body - 1 + left, 3, 2, skin)
        c.rect(21, body - 1 + right, 3, 2, skin)
    else:
        c.rect(8, body + 1 + max(step, 0), 3, 4, shirt_dark)
        c.rect(8, body + 5 + max(step, 0), 3, 2, skin)
        if gesture:
            c.rect(21, body, 3, 3, shirt_dark)
            c.rect(22, body - 3 + frame, 3, 3, skin)
        else:
            c.rect(21, body + 1 + max(-step, 0), 3, 4, shirt_dark)
            c.rect(21, body + 5 + max(-step, 0), 3, 2, skin)

    if accessory == "scarf":
        c.rect(12 if direction == RIGHT else 10, body + 1, 8 if direction == RIGHT else 12, 2, RED)
        c.rect({DOWN: 18, RIGHT: 11, UP: 12}[direction], body + 2, 3, 4, RED_DARK)
    elif accessory == "hood":
        if direction == UP:
            c.rounded(11, body, 10, 5, shirt_dark)
        elif direction == DOWN:
            c.rect(10, body + 1, 12, 1, shirt_dark)
            c.rect(14, body + 2, 1, 3, WHITE)
            c.rect(17, body + 2, 1, 3, WHITE)
        else:
            c.rounded(9, body, 5, 4, shirt_dark)

    # Head.
    if direction == RIGHT:
        c.rounded(9, head + 1, 13, 12, skin)
        c.rect(11, head + 12, 9, 1, skin_dark)
    else:
        c.rounded(9, head + 1, 14, 12, skin)
        c.rect(10, head + 12, 12, 1, skin_dark)
        c.rect(8, head + 7, 1, 3, skin)
        c.rect(23, head + 7, 1, 3, skin)
    if style in ("beard", "bald"):
        if direction == DOWN:
            c.rect(10, head + 10, 12, 3, hair)
            c.rect(9, head + 8, 2, 3, hair)
            c.rect(21, head + 8, 2, 3, hair)
        elif direction == RIGHT:
            c.rect(12, head + 10, 9, 3, hair)
            c.rect(11, head + 8, 3, 3, hair)
    draw_hair(c, head, style, hair, direction)

    # Face.
    blink = pose == IDLE and frame == 3
    eyes = {DOWN: (12, 18), RIGHT: (18,)}.get(direction, ())
    for x in eyes:
        if blink:
            c.rect(x, head + 9, 2, 1, skin_dark)
        else:
            c.rect(x, head + 7, 2, 3, OUTLINE)
            c.dot(x, head + 7, WHITE)
    if direction == DOWN and style not in ("beard", "bald"):
        c.dot(11, head + 10, shade(skin, -18))
        c.dot(20, head + 10, shade(skin, -18))
    if pose == TALK and direction != UP:
        x = 15 if direction == DOWN else 19
        c.rect(x, head + 11, 2, 1 + frame % 2, (142, 48, 60))
    if accessory == "glasses" and direction != UP:
        for x in eyes:
            for px, py in ((-1, 0), (-1, 1), (-1, 2), (2, 0), (2, 1), (2, 2)):
                c.dot(x + px, head + 7 + py, DARK)
            c.rect(x - 1, head + 6, 4, 1, DARK)
        if direction == DOWN:
            c.rect(15, head + 7, 2, 1, DARK)
    if accessory == "earrings":
        for x in {DOWN: (8, 23), RIGHT: (14,)}.get(direction, ()):
            c.rect(x, head + 10, 1, 2, YELLOW)
    if accessory == "headphones":
        c.rect(10, head - 1, 12, 1, CYAN)
        if direction == RIGHT:
            c.rounded(12, head + 5, 4, 5, CYAN)
        else:
            c.rect(7, head + 5, 2, 5, CYAN)
            c.rect(23, head + 5, 2, 5, CYAN)
    c.outline()
    c.under(7, 27, 18, 5)
    return c


def employee_sheet(employee):
    rows = [(direction, pose) for pose in (WALK, IDLE, TALK)
            for direction in (DOWN, LEFT, RIGHT, UP)] + [(UP, TYPE)]
    result = Canvas(TILE * FRAMES, TILE * len(rows))
    for row, (direction, pose) in enumerate(rows):
        for frame in range(FRAMES):
            result.paste(draw_person(employee, direction, pose, frame), frame * TILE, row * TILE)
    return result


# Room -----------------------------------------------------------------------

def floor_tile(base, joint):
    c = Canvas(TILE, TILE)
    c.rect(0, 0, TILE, TILE, base)
    for y in range(0, TILE, 8):
        c.rect(0, y, TILE, 1, shade(base, 10))
        c.rect(0, y + 7, TILE, 1, shade(base, -20))
        c.rect((joint + y * 2) % TILE, y, 1, 8, shade(base, -20))
        c.rect((joint + y * 2 + 9) % (TILE - 7), y + 3, 6, 1, shade(base, -8))
    return c


def wall_tile(lower):
    c = Canvas(TILE, TILE)
    paint = (204, 214, 214)
    c.rect(0, 0, TILE, TILE, paint)
    for x in range(0, TILE, 16):
        c.rect(x, 0, 1, TILE, shade(paint, -10))
    if lower:
        c.rect(0, 14, TILE, 18, (128, 148, 164))
        c.rect(0, 12, TILE, 2, WHITE)
        c.rect(0, 14, TILE, 1, (92, 110, 130))
        for x in range(0, TILE, 16):
            c.rect(x, 15, 1, 11, (108, 128, 146))
        c.rect(0, 26, TILE, 5, (84, 92, 112))
        c.rect(0, 26, TILE, 1, (116, 126, 146))
        c.rect(0, 31, TILE, 1, OUTLINE)
    else:
        c.rect(0, 0, TILE, 5, DARK)
        c.rect(0, 5, TILE, 2, STEEL)
        c.rect(0, 7, TILE, 1, shade(paint, -28))
    return c


def room_tiles():
    base = (218, 180, 134)
    return sheet([floor_tile(base, 5), floor_tile(shade(base, -5), 19),
                  wall_tile(False), wall_tile(True)])


def rug(base, trim):
    """Return a 3x3 grid of tiles: corners, edges and centre."""
    size = TILE * 3
    c = Canvas(size, size)
    c.rounded(2, 2, size - 4, size - 4, shade(base, -30))
    c.rect(4, 4, size - 8, size - 8, trim)
    c.rect(6, 6, size - 12, size - 12, base)
    for y in range(8, size - 8):
        for x in range(8, size - 8):
            if x % 8 == y % 8 == 0:
                c.dot(x, y, shade(base, 16))
            elif x % 8 == y % 8 == 4:
                c.dot(x, y, shade(base, -14))
    return c


# Props ----------------------------------------------------------------------

def desk(frame):
    """Frame 0 has a dark monitor. Frames 1 and 2 show scrolling code."""
    c = Canvas(96, 64)
    c.rect(6, 48, 6, 13, WOOD_DARK)
    c.rect(84, 48, 6, 13, WOOD_DARK)
    c.rect(12, 48, 72, 6, shade(WOOD_DARK, -24))
    c.rect(64, 46, 22, 14, WOOD)
    for y in (48, 54):
        c.rect(66, y, 18, 5, WOOD_LIGHT)
        c.rect(73, y + 2, 4, 1, WOOD_DARK)
    c.rounded(2, 30, 92, 16, WOOD_LIGHT)
    c.rect(3, 31, 90, 1, shade(WOOD_LIGHT, 28))
    c.rect(2, 42, 92, 5, WOOD)
    c.rect(3, 46, 90, 1, WOOD_DARK)
    # Monitor, keyboard and mouse.
    c.rect(44, 30, 8, 5, STEEL_DARK)
    c.rect(40, 34, 16, 2, STEEL_DARK)
    c.rounded(30, 6, 36, 25, STEEL_LIGHT)
    c.rect(32, 28, 32, 2, STEEL)
    c.rect(32, 8, 32, 19, DARKER)
    if frame:
        c.rect(32, 8, 32, 19, (30, 48, 76))
        code = (14, 22, 9, 18, 25, 12, 20)
        colors = (CYAN, YELLOW, GREEN_LIGHT, BLUE_LIGHT)
        for line in range(5):
            index = line + frame * 2
            c.rect(34 + index % 3 * 2, 10 + line * 3, code[index % 7], 1, colors[index % 4])
    else:
        c.rect(34, 10, 6, 1, STEEL_DARK)
        c.rect(34, 11, 3, 1, STEEL_DARK)
    c.dot(62, 29, GREEN_LIGHT if frame else RED)
    c.rounded(35, 37, 24, 5, PAPER)
    for x in range(37, 57, 2):
        c.dot(x, 38, STEEL)
        c.dot(x + 1, 40, STEEL)
    c.rounded(62, 38, 4, 5, WHITE)
    # Papers, mug and pencil pot.
    c.rect(9, 32, 14, 9, WHITE)
    c.rect(7, 34, 14, 8, PAPER)
    for y in (36, 38, 40):
        c.rect(9, y, 9, 1, STEEL)
    c.rounded(73, 32, 7, 8, RED)
    c.rect(74, 33, 5, 1, (90, 50, 44))
    c.rect(80, 34, 2, 3, RED)
    c.rect(85, 33, 5, 7, BLUE)
    c.rect(85, 28, 1, 5, YELLOW)
    c.rect(87, 27, 1, 6, GREEN)
    c.rect(89, 29, 1, 4, RED)
    c.outline()
    c.under(3, 55, 90, 9)
    return c


def chair():
    """The back covers the lower part of a seated employee."""
    c = Canvas(TILE, TILE)
    fabric = (72, 82, 116)
    c.rect(15, 24, 2, 4, STEEL_DARK)
    c.rect(9, 27, 14, 2, STEEL_DARK)
    c.rect(8, 28, 3, 2, DARKER)
    c.rect(21, 28, 3, 2, DARKER)
    c.rounded(8, 15, 16, 10, fabric)
    c.rect(10, 16, 12, 1, shade(fabric, 30))
    c.rect(10, 22, 12, 1, shade(fabric, -22))
    c.outline()
    c.under(6, 27, 20, 5)
    return c


DIGITS = ("111101101101111", "010110010010111", "111001111100111", "111001111001111",
          "101101111001001", "111100111001111", "111100111101111", "111001001001001",
          "111101111101111")


def desk_number(number):
    c = Canvas(16, 16)
    c.rounded(3, 3, 10, 10, YELLOW)
    c.rect(4, 11, 8, 1, shade(YELLOW, -50))
    for index, bit in enumerate(DIGITS[number]):
        if bit == "1":
            c.dot(6 + index % 3, 5 + index // 3, OUTLINE)
    c.outline()
    return c


def whiteboard():
    c = Canvas(128, 64)
    c.rounded(3, 9, 122, 44, STEEL_LIGHT)
    c.rect(6, 12, 116, 37, WHITE)
    c.rect(6, 48, 116, 1, PAPER)
    c.rect(20, 51, 88, 4, STEEL)
    # Three columns of sticky notes, like a to-do board.
    for column, (x, color) in enumerate(((12, RED), (49, YELLOW), (86, GREEN))):
        c.rect(x, 15, 26, 2, color)
        for row in range(3 - column % 2):
            note = ((250, 224, 118), (154, 212, 236), (246, 170, 178))[(row + column) % 3]
            left, top = x + row % 2 * 13, 20 + row // 2 * 13
            c.rect(left, top, 11, 11, note)
            c.rect(left + 2, top + 3, 7, 1, STEEL_DARK)
            c.rect(left + 2, top + 6, 5, 1, STEEL_DARK)
            c.rect(left, top + 10, 11, 1, shade(note, -36))
    c.rect(44, 14, 1, 32, PAPER)
    c.rect(81, 14, 1, 32, PAPER)
    for x, color in ((30, RED), (42, BLUE), (54, GREEN)):
        c.rect(x, 50, 8, 2, color)
    c.rect(88, 49, 12, 3, DARK)
    c.outline()
    return c


MORNING, DAY, EVENING, NIGHT = range(4)
# High sky, low sky, clouds, buildings, and which of their windows have light: 2 is each second one.
SKIES = (
    ((244, 178, 150), (252, 214, 168), (255, 236, 220), (150, 128, 158), 3),
    ((132, 200, 236), (168, 220, 238), WHITE, (100, 142, 178), 1),
    ((116, 84, 150), (240, 136, 104), (222, 150, 160), (78, 62, 106), 2),
    ((24, 28, 62), (38, 44, 88), None, (20, 22, 44), 2),
)


def window(look):
    high, low, cloud, building, lit = SKIES[look]
    c = Canvas(64, 64)
    c.rect(4, 11, 56, 38, WHITE)
    c.rect(7, 14, 50, 32, high)
    c.rect(7, 34, 50, 12, low)
    if look in (MORNING, EVENING):
        c.rect(7, 27, 50, 7, tuple((a + b) // 2 for a, b in zip(high, low)))
    if look == MORNING:
        c.ellipse(40, 27, 10, 10, (255, 240, 176))
    elif look == EVENING:
        c.ellipse(13, 28, 10, 10, (255, 206, 112))
    elif look == NIGHT:
        for x, y in ((11, 17), (18, 24), (25, 18), (36, 25), (53, 27), (28, 27), (38, 16)):
            c.dot(x, y, (226, 230, 255))
        c.ellipse(43, 16, 9, 9, (244, 240, 208))
        c.ellipse(41, 15, 8, 8, high)
    if cloud:
        for x, y, width in ((12, 18, 12), (38, 22, 14)):
            c.rounded(x, y, width, 4, cloud)
            c.rounded(x + 3, y - 2, width - 6, 4, cloud)
    number = 0
    for x, top, width in ((8, 36, 8), (17, 31, 7), (25, 38, 9), (36, 33, 8), (45, 37, 11)):
        c.rect(x, top, width, 46 - top, building)
        for y in range(top + 2, 45, 3):
            for column in (2, 5):
                number += 1
                if number % lit == 0:
                    c.dot(x + column, y, YELLOW)
    c.rect(31, 14, 2, 32, WHITE)
    c.rect(7, 29, 50, 2, WHITE)
    c.rect(2, 48, 60, 4, STEEL_LIGHT)
    c.outline()
    return c


def clock():
    """The face without hands. The code draws them for the time of day, around the pixel (15, 16)."""
    c = Canvas(TILE, TILE)
    c.ellipse(3, 4, 25, 25, STEEL_DARK)
    c.ellipse(5, 6, 21, 21, WHITE)
    for x, y, width, height in ((15, 7, 1, 2), (15, 24, 1, 2), (6, 16, 2, 1), (23, 16, 2, 1)):
        c.rect(x, y, width, height, STEEL_DARK)
    c.outline()
    return c


ELEVATOR_OPENING = (10, 17, 44, 46)  # The doors and the cabin behind them. The code draws the floor number above.


def elevator(gap):
    """The elevator in the back wall. gap is the number of columns that each door panel has moved aside."""
    c = Canvas(64, 64)
    c.rect(4, 4, 56, 59, STEEL_DARK)
    c.rect(5, 5, 54, 1, STEEL_LIGHT)
    c.rect(5, 5, 1, 58, STEEL)
    c.rect(58, 5, 1, 58, shade(STEEL_DARK, -24))
    # The floor display. office-app draws the lit number in it.
    c.rect(21, 7, 22, 8, DARK)
    c.rect(22, 8, 20, 6, DARKER)
    x, y, width, height = ELEVATOR_OPENING
    c.rect(x - 1, y - 1, width + 2, height + 1, OUTLINE)
    # The cabin: a lit back wall, a handrail, and the floor.
    c.rect(x, y, width, height, WOOD_LIGHT)
    c.rect(x, y, width, 4, shade(YELLOW, 20))
    c.rect(x, y + 4, width, 1, WOOD_DARK)
    for panel in range(4):
        c.rect(x + 10 * panel + 2, y + 8, 9, 16, shade(WOOD_LIGHT, 18))
    c.rect(x, y + 28, width, 2, STEEL_LIGHT)
    c.rect(x, y + 30, width, 1, STEEL_DARK)
    c.rect(x, y + 39, width, 7, WOOD_DARK)
    half = width // 2
    for side in (0, 1):
        left = x if side == 0 else x + half + gap
        visible = half - gap
        if visible <= 0:
            continue
        c.rect(left, y, visible, height, STEEL)
        c.rect(left, y, visible, 1, STEEL_LIGHT)
        # The edge where the two panels meet, and a brushed band that slides with the panel.
        meeting = left + visible - 1 if side == 0 else left
        c.rect(meeting, y, 1, height, shade(STEEL_DARK, -10))
        if visible > 6:
            c.rect(left + 3, y + 4, visible - 6, 17, STEEL_LIGHT)
            c.rect(left + 3, y + 24, visible - 6, 17, shade(STEEL, 14))
            c.rect(left + 3, y + 24, visible - 6, 1, STEEL_LIGHT)
    # The call button.
    c.rect(56, 34, 2, 6, DARK)
    c.dot(56, 35, YELLOW)
    c.dot(56, 38, GREEN_LIGHT)
    c.outline()
    return c


def machine_terminal(frame):
    """A console for a machine bay. The lower tile stands in front of the feet of its user."""
    c = Canvas(64, 64)
    c.rounded(8, 34, 48, 26, STEEL)
    c.rect(8, 40, 48, 2, STEEL_DARK)
    c.rect(12, 45, 18, 11, STEEL_LIGHT)
    c.rect(34, 45, 18, 11, STEEL_LIGHT)
    c.rounded(14, 12, 36, 24, DARK)
    c.rect(17, 15, 30, 18, DARKER)
    for row in range(5):
        c.rect(19, 17 + row * 3, ((14, 22, 9, 18, 12)[(row + frame) % 5]) if frame else 4 * (row == 0), 1, GREEN_LIGHT)
    c.rect(18, 37, 28, 2, STEEL_LIGHT)
    c.dot(52, 37, GREEN_LIGHT if frame else STEEL_DARK)
    c.outline()
    c.under(5, 54, 54, 10)
    return c


def machine_radar(frame):
    c = Canvas(64, 64)
    c.rounded(8, 36, 48, 24, (74, 80, 104))
    c.rect(8, 42, 48, 2, DARKER)
    for x in (13, 23, 33, 43):
        c.rect(x, 48, 7, 5, YELLOW if (x // 10 + frame) % 4 == 1 and frame else STEEL_DARK)
    c.ellipse(16, 6, 32, 32, STEEL)
    c.ellipse(18, 8, 28, 28, (24, 58, 46))
    c.ellipse(24, 14, 16, 16, GREEN_DARK)
    c.ellipse(26, 16, 12, 12, (24, 58, 46))
    c.rect(31, 9, 1, 26, GREEN_DARK)
    c.rect(19, 21, 26, 1, GREEN_DARK)
    if frame:
        step_x, step_y = ((1, -1), (1, 1), (-1, 1))[frame - 1]
        for step in range(9):
            c.dot(31 + step_x * step, 21 + step_y * step, GREEN_LIGHT)
        x, y = ((38, 13), (27, 28), (23, 15))[frame - 1]
        c.rect(x, y, 2, 2, YELLOW)
    c.outline()
    c.under(5, 54, 54, 10)
    return c


def machine_cabinet(frame):
    c = Canvas(64, 64)
    c.rounded(10, 10, 44, 50, STEEL)
    c.rect(12, 11, 40, 2, STEEL_LIGHT)
    for row in range(3):
        y = 16 + row * 14
        c.rect(13, y, 38, 12, STEEL_LIGHT)
        c.rect(13, y + 11, 38, 1, STEEL_DARK)
        c.rect(27, y + 5, 10, 2, STEEL_DARK)
        c.dot(48, y + 2, GREEN_LIGHT if frame and (row + frame) % 3 == 0 else STEEL_DARK)
    if frame:
        # A drawer is open and shows its papers.
        y = 16 + (frame - 1) * 14
        c.rect(15, y - 2, 34, 4, WHITE)
        c.rect(15, y - 1, 34, 1, BLUE)
    c.outline()
    c.under(7, 54, 50, 10)
    return c


def tickets(waiting, lit):
    """The machine of the tickets. The room draws the number, the tray pile and the ticket that comes out."""
    c = Canvas(64, 64)
    lamp = YELLOW if waiting else GREEN_LIGHT
    c.rect(30, 2, 4, 3, YELLOW if lit else STEEL_DARK)
    if lit:
        c.dot(31, 2, WHITE)
    c.rounded(11, 5, 42, 31, RED)
    c.rect(12, 6, 40, 2, RED_LIGHT)
    c.rect(50, 8, 2, 27, RED_DARK)
    # The plate shows three tickets.
    c.rect(14, 9, 36, 6, PAPER)
    c.rect(14, 14, 36, 1, STEEL)
    for x in (18, 28, 38):
        c.rect(x, 10, 8, 3, YELLOW_DARK)
        c.rect(x + 1, 11, 4, 1, WHITE)
    # The display, the speaker and the button.
    c.rect(15, 17, 19, 11, DARK)
    c.rect(16, 18, 17, 9, DARKER)
    for y in range(18, 24, 2):
        c.rect(38, y, 10, 1, RED_DARK)
    c.rect(41, 25, 5, 3, lamp)
    # The slot.
    c.rect(16, 30, 30, 4, DARK)
    c.rect(17, 31, 28, 2, SHADOW[:3])
    # The console and its tray.
    c.rounded(6, 36, 52, 24, RED)
    c.rect(7, 36, 50, 2, RED_LIGHT)
    c.rect(6, 40, 52, 1, RED_DARK)
    c.rect(55, 41, 2, 17, RED_DARK)
    c.rect(14, 42, 36, 15, DARK)
    c.rect(15, 43, 34, 14, SHADOW[:3])
    c.rect(12, 57, 40, 2, RED_DARK)
    c.outline()
    c.under(5, 54, 54, 10)
    return c


def ticket():
    c = Canvas(22, 13)
    brown = (140, 100, 40)
    c.rect(0, 0, 22, 13, YELLOW)
    c.rect(0, 0, 22, 1, YELLOW_LIGHT)
    c.rect(0, 12, 22, 1, YELLOW_DARK)
    for y, width in ((3, 14), (6, 16), (9, 12)):
        c.rect(3, y, width, 1, brown)
    c.rect(17, 9, 2, 1, RED)
    return c


def ticket_pile(count):
    """The tickets in the tray, from the side."""
    c = Canvas(28, 12)
    for index, side in enumerate((0, 2, -1, 1, -2, 0)[:count]):
        y = 10 - 2 * index
        c.rect(2 + side, y, 24, 1, YELLOW_LIGHT if index % 2 else YELLOW)
        c.rect(2 + side, y + 1, 24, 1, YELLOW_DARK)
    return c


def mailbox(unread):
    """The machine of the mails. The flag is up for unread mail. The room draws the number and the letters."""
    c = Canvas(64, 64)
    light, dark, inside = (116, 162, 232), (48, 84, 152), SHADOW[:3]
    # The round top.
    for area in ((18, 5, 24, 2), (14, 7, 32, 2), (12, 9, 36, 3), (11, 12, 38, 26)):
        c.rect(*area, BLUE)
    c.rect(18, 6, 22, 1, light)
    c.rect(14, 8, 4, 1, light)
    c.rect(46, 12, 3, 25, dark)
    # The slot.
    c.rect(15, 13, 29, 6, DARK)
    c.rect(16, 14, 27, 4, inside)
    c.rect(14, 19, 31, 2, light)
    # The display and the sign with an envelope.
    c.rect(15, 24, 17, 11, DARK)
    c.rect(16, 25, 15, 9, DARKER)
    c.rect(35, 25, 9, 7, WHITE)
    for x, y in ((36, 26), (42, 26), (37, 27), (41, 27)):
        c.dot(x, y, STEEL_DARK)
    c.rect(38, 28, 3, 1, STEEL_DARK)
    # The base has a window for the letters.
    c.rounded(6, 37, 52, 23, BLUE)
    c.rect(7, 37, 50, 2, light)
    c.rect(6, 41, 52, 1, dark)
    c.rect(55, 42, 2, 16, dark)
    c.rect(14, 43, 36, 14, DARK)
    c.rect(15, 44, 34, 13, inside)
    c.rect(12, 57, 40, 2, dark)
    if unread:
        c.rect(50, 10, 2, 16, STEEL_DARK)
        c.rect(50, 4, 10, 7, RED)
        c.rect(50, 4, 10, 1, RED_LIGHT)
        c.rect(50, 10, 10, 1, RED_DARK)
    else:
        c.rect(50, 24, 2, 4, STEEL_DARK)
        c.rect(50, 25, 3, 7, RED_DARK)
    c.outline()
    c.under(5, 54, 54, 10)
    return c


def letter(width, height):
    """A closed envelope with a red seal."""
    c = Canvas(width + 2, height + 2)
    c.rect(1, 1, width, height, WHITE)
    c.rect(1, height, width, 1, STEEL)
    for i in range(width // 2):
        y = 2 + i * 3 // 5
        c.dot(1 + i, y, STEEL)
        c.dot(width - i, y, STEEL)
    seal = 3 if height > 10 else 2
    c.rect(width // 2, 1 + height // 2, seal, seal, RED)
    c.outline()
    return c


def folder():
    """The closed folder with work for review that an employee carries."""
    c = Canvas(16, 12)
    c.rect(2, 1, 5, 2, YELLOW_DARK)
    c.rect(1, 2, 14, 9, YELLOW_DARK)
    c.rect(3, 2, 11, 2, WHITE)  # The paper looks out behind the front.
    c.rect(1, 4, 14, 6, YELLOW)
    c.rect(1, 4, 14, 1, YELLOW_LIGHT)
    c.rect(5, 6, 6, 2, PAPER)
    c.outline()
    return c


def letter_pile(count):
    """The letters behind the window of the mailbox."""
    c = Canvas(32, 11)
    for index in range(count):
        x, y = 5 * index, 1 - index % 2
        c.rect(x, y, 11, 10, PAPER if index % 2 else WHITE)
        c.rect(x, y, 1, 10, STEEL)
        c.rect(x + 3, y + 3, 6, 1, STEEL)
        if index == count - 1:
            c.rect(x + 7, y + 1, 2, 2, RED)
    return c


def server_rack(frame):
    c = Canvas(64, 64)
    c.rounded(4, 5, 56, 55, DARK)
    c.rect(6, 6, 52, 2, shade(DARK, 30))
    for bay in (7, 34):
        c.rect(bay, 10, 23, 45, DARKER)
        for row in range(7):
            y = 11 + row * 6
            c.rect(bay + 1, y, 21, 5, (74, 80, 104))
            c.rect(bay + 1, y, 21, 1, (100, 108, 134))
            for slot in range(4):
                c.rect(bay + 3 + slot * 3, y + 2, 2, 1, DARKER)
            lit = (row * 3 + frame + bay) % 4
            c.rect(bay + 16, y + 2, 2, 1, GREEN_LIGHT if lit else GREEN_DARK)
            c.rect(bay + 19, y + 2, 2, 1, YELLOW if lit == 2 else BLUE)
    c.rect(8, 57, 48, 2, DARKER)
    c.outline()
    c.under(2, 54, 60, 10)
    return c


def printer(frame):
    """Frame 0 is idle. Frames 1 and 2 feed a page."""
    c = Canvas(64, 64)
    c.rect(8, 40, 48, 20, STEEL)
    for x in (10, 33):
        c.rect(x, 43, 21, 15, STEEL_LIGHT)
        c.rect(x + 8, 45, 5, 2, STEEL_DARK)
    c.rect(18, 8, 26, 10, WHITE)
    c.rect(20, 10, 22, 1, STEEL)
    c.rounded(8, 16, 48, 24, PAPER)
    c.rect(10, 17, 44, 2, WHITE)
    c.rect(10, 35, 44, 4, STEEL)
    c.rect(14, 26, 32, 4, DARK)
    c.rect(48, 21, 5, 4, BLUE_LIGHT if frame else DARK)
    c.rect(48, 27, 2, 2, GREEN_LIGHT)
    c.rect(51, 27, 2, 2, YELLOW if frame else STEEL_DARK)
    length = (3, 7, 12)[frame]
    c.rect(18, 28, 24, length, WHITE)
    for y in range(30, 28 + length - 1, 3):
        c.rect(21, y, 16, 1, STEEL)
    c.outline()
    c.under(5, 54, 54, 10)
    return c


def water_dispenser(frame):
    c = Canvas(TILE, 64)
    c.rounded(8, 4, 16, 21, (120, 188, 232))
    c.rect(10, 6, 3, 15, (196, 232, 248))
    c.rect(9, 6, 14, 2, (186, 224, 244))
    for x, y in (((17, 18), (20, 13)), ((18, 14), (15, 9)))[frame]:
        c.rect(x, y, 2, 2, WHITE)
    c.rect(11, 24, 10, 3, STEEL)
    c.rounded(6, 27, 20, 33, WHITE)
    c.rect(23, 28, 2, 31, STEEL_LIGHT)
    c.rect(9, 33, 14, 11, STEEL_DARK)
    c.rect(11, 34, 3, 4, BLUE)
    c.rect(18, 34, 3, 4, RED)
    c.rect(9, 43, 14, 2, DARK)
    c.rect(9, 49, 14, 8, STEEL_LIGHT)
    c.outline()
    c.under(3, 55, 26, 8)
    return c


def plant():
    c = Canvas(TILE, 64)
    leaves = ((13, 12, 7, 24), (5, 20, 10, 9), (18, 17, 10, 10), (3, 30, 12, 8),
              (18, 29, 11, 9), (9, 24, 14, 16))
    for index, (x, y, width, height) in enumerate(leaves):
        c.ellipse(x, y, width, height, (GREEN, GREEN_DARK, GREEN)[index % 3])
        c.rect(x + width // 2 - 1, y + 3, 1, height - 6, GREEN_LIGHT)
    c.rect(15, 38, 2, 6, WOOD_DARK)
    c.rounded(7, 43, 18, 5, (222, 128, 88))
    c.rect(9, 48, 14, 11, (196, 100, 70))
    c.rect(10, 48, 3, 10, (222, 128, 88))
    c.outline()
    c.under(4, 54, 24, 8)
    return c


def lamp(on):
    c = Canvas(TILE, 64)
    bright, stripe, edge = (YELLOW, (255, 232, 150), shade(YELLOW, -50)) if on else (
        (206, 196, 164), (222, 214, 186), (150, 140, 112))
    c.rect(15, 24, 2, 33, STEEL_DARK)
    c.rounded(9, 56, 14, 4, DARK)
    for row in range(14):
        half = 5 + row // 3
        c.rect(16 - half, 10 + row, half * 2, 1, bright if row % 5 else stripe)
    c.rect(8, 24, 16, 1, edge)
    c.outline()
    c.under(6, 55, 20, 7)
    return c


def light():
    """A warm pool of light in flat bands, drawn on top of the floor."""
    c = Canvas(96, 96)
    for inset, alpha in ((0, 14), (10, 26), (22, 40)):
        c.ellipse(inset, inset, 96 - 2 * inset, 96 - 2 * inset, (255, 236, 150, alpha))
    return c


def glow(width, height, color, levels):
    """Light for the light layer, in flat bands from the edge to the center. Black adds no light."""
    c = Canvas(width, height)
    c.rect(0, 0, width, height, (0, 0, 0))
    for band, level in enumerate(levels):
        x, y = width * band // (2 * len(levels)), height * band // (2 * len(levels))
        c.ellipse(x, y, width - 2 * x, height - 2 * y, tuple(round(channel * level) for channel in color))
    return c


def sofa():
    c = Canvas(96, 64)
    base = (206, 96, 92)
    c.rounded(4, 20, 88, 28, shade(base, -18))
    c.rect(6, 21, 84, 2, shade(base, 24))
    c.rect(47, 24, 1, 14, shade(base, -44))
    c.rounded(12, 38, 36, 14, base)
    c.rounded(48, 38, 36, 14, base)
    c.rect(14, 39, 32, 1, shade(base, 32))
    c.rect(50, 39, 32, 1, shade(base, 32))
    c.rect(8, 51, 80, 7, shade(base, -40))
    for x in (3, 83):
        c.rounded(x, 30, 10, 28, shade(base, 8))
        c.rect(x + 2, 31, 6, 1, shade(base, 38))
    c.rounded(18, 29, 13, 12, YELLOW)
    c.rect(20, 31, 6, 1, shade(YELLOW, 30))
    c.outline()
    c.under(2, 54, 92, 9)
    return c


def coffee_table():
    c = Canvas(64, TILE)
    c.rect(8, 20, 4, 9, WOOD_DARK)
    c.rect(52, 20, 4, 9, WOOD_DARK)
    c.rounded(4, 5, 56, 15, WOOD_LIGHT)
    c.rect(5, 18, 54, 4, WOOD)
    c.rect(6, 6, 52, 1, shade(WOOD_LIGHT, 28))
    c.rect(13, 9, 14, 8, BLUE)
    c.rect(15, 11, 8, 1, WHITE)
    c.rect(13, 16, 14, 1, WHITE)
    c.rounded(40, 7, 8, 8, WHITE)
    c.rect(41, 8, 6, 2, (110, 66, 46))
    c.outline()
    c.under(3, 23, 58, 8)
    return c


def tv(frame):
    c = Canvas(96, 64)
    c.rounded(4, 8, 88, 46, DARK)
    c.rect(5, 9, 86, 1, STEEL_DARK)
    c.rect(7, 11, 82, 39, (24, 34, 58))
    for y in (20, 29, 38):
        c.rect(9, y, 78, 1, (38, 52, 82))
    heights = ((9, 15, 12, 22, 18, 27, 20), (11, 14, 16, 20, 21, 25, 23))[frame]
    for i, h in enumerate(heights):
        color = (CYAN, BLUE_LIGHT, GREEN_LIGHT, YELLOW)[i % 4]
        c.rect(11 + i * 7, 47 - h, 5, h, color)
        c.rect(11 + i * 7, 47 - h, 5, 1, shade(color, 30))
    c.ellipse(65, 15, 20, 20, STEEL_DARK)
    c.ellipse(65, 15, 20, 20, GREEN)
    for y in range(15, 25):
        for x in range(75, 85):
            if c.get(x, y)[:3] == GREEN:
                c.dot(x, y, YELLOW)
    c.ellipse(70, 20, 10, 10, (24, 34, 58))
    c.rect(64, 40, 22, 2, BLUE_LIGHT)
    c.rect(64, 44, 14 + frame * 4, 2, RED_LIGHT)
    c.dot(86, 52, GREEN_LIGHT)
    c.outline()
    return c


def console():
    """A low cabinet with a game console and two controllers. One row high."""
    c = Canvas(96, 32)
    c.rounded(3, 9, 90, 19, WOOD)
    c.rect(4, 9, 88, 3, WOOD_LIGHT)
    c.rect(4, 12, 88, 1, WOOD_DARK)
    for x in (7, 63):
        c.rect(x, 15, 26, 10, WOOD_LIGHT)
        c.rect(x + 11, 17, 4, 1, WOOD_DARK)
    c.rect(36, 15, 24, 10, DARKER)
    c.rounded(38, 18, 20, 6, DARK)
    c.rect(40, 20, 5, 1, STEEL_DARK)
    c.dot(55, 20, GREEN_LIGHT)
    c.rounded(12, 0, 5, 11, WHITE)
    c.rounded(17, 1, 3, 10, DARKER)
    c.rounded(20, 0, 5, 11, WHITE)
    c.rect(18, 2, 1, 7, BLUE_LIGHT)
    for x, color in ((66, WHITE), (79, DARK)):
        c.rounded(x, 5, 10, 4, color)
        c.rect(x, 7, 3, 3, color)
        c.rect(x + 7, 7, 3, 3, color)
        c.dot(x + 2, 6, BLUE)
        c.dot(x + 7, 6, RED)
    c.outline()
    c.under(2, 23, 92, 8)
    return c


def git_station(frame):
    """A wide screen with the branches, on a console with a merge lever and a cat on top."""
    c = Canvas(64, 64)
    body, light, dark = (112, 84, 164), (150, 122, 204), (76, 56, 118)
    c.rounded(8, 7, 48, 30, DARK)
    c.rect(10, 9, 44, 25, (22, 26, 44))
    c.rect(13, 28, 38, 2, GREEN_LIGHT)
    for i in range(5):
        c.rect(18 + i, 27 - i * 2, 2, 2, YELLOW)
    c.rect(23, 18, 14, 2, YELLOW)
    for i in range(5):
        c.rect(37 + i, 19 + i * 2, 2, 2, YELLOW)
    c.rect(28, 12, 20, 2, BLUE_LIGHT)
    for i in range(3):
        c.rect(25 + i, 16 - i * 2, 2, 2, BLUE_LIGHT)
    for x, y, color in ((13, 27, GREEN_LIGHT), (30, 27, GREEN_LIGHT), (45, 27, GREEN_LIGHT), (26, 17, YELLOW), (34, 17, YELLOW), (34, 11, BLUE_LIGHT), (46, 11, BLUE_LIGHT)):
        c.rounded(x, y, 4, 4, WHITE)
        c.rect(x + 1, y + 1, 2, 2, color)
    # The cat on the screen.
    c.rounded(38, 1, 12, 7, DARKER)
    c.rect(38, 0, 3, 2, DARKER)
    c.rect(47, 0, 3, 2, DARKER)
    c.dot(41, 4, WHITE)
    c.dot(46, 4, WHITE)
    c.rounded(6, 37, 52, 23, body)
    c.rect(7, 37, 50, 2, light)
    c.rect(6, 41, 52, 1, dark)
    c.rect(55, 42, 2, 16, dark)
    c.rect(12, 44, 24, 12, DARK)
    for i, color in enumerate((GREEN_LIGHT, GREEN_LIGHT, YELLOW if frame else RED_LIGHT)):
        c.rounded(14, 45 + i * 4, 3, 3, color)
        c.rect(19, 46 + i * 4, 13 - i * 3, 1, STEEL)
    c.rect(41, 44, 11, 12, dark)
    c.rect(46, 46, 2, 7, STEEL_LIGHT)
    c.rounded(44, 44, 6, 4, RED)
    c.outline()
    c.under(5, 54, 54, 10)
    return c


def sofa_back():
    c = Canvas(96, 64)
    base = (206, 96, 92)
    for x in (3, 83):
        c.rounded(x, 24, 10, 34, shade(base, 8))
        c.rect(x + 2, 25, 6, 1, shade(base, 38))
    c.rounded(8, 28, 80, 28, shade(base, -14))
    c.rect(9, 28, 78, 4, shade(base, 14))
    c.rect(9, 32, 78, 1, shade(base, -50))
    c.rect(47, 34, 1, 18, shade(base, -44))
    c.rect(9, 52, 78, 5, shade(base, -44))
    c.rounded(20, 23, 13, 7, YELLOW)
    c.outline()
    c.under(2, 54, 92, 9)
    return c


def counter(kind):
    """The desk between the ticket machine and the mailbox. Its front has the height of theirs."""
    c = Canvas(64, 64)
    c.rect(0, 37, 64, 23, WOOD)
    c.rect(0, 35, 64, 6, WOOD_LIGHT)
    c.rect(0, 35, 64, 1, shade(WOOD_LIGHT, 28))
    c.rect(0, 41, 64, 1, WOOD_DARK)
    for x in (3, 34):
        c.rect(x, 44, 27, 13, WOOD_LIGHT)
        c.rect(x, 56, 27, 1, WOOD_DARK)
        c.rect(x + 11, 49, 5, 2, WOOD_DARK)
    c.rect(0, 58, 64, 2, WOOD_DARK)
    if kind == 'trays':
        for x, color, light in ((5, RED, RED_LIGHT), (35, BLUE, BLUE_LIGHT)):
            for y in (30, 23):
                c.rect(x, y, 24, 7, STEEL_DARK)
                c.rect(x + 1, y + 1, 22, 4, WHITE)
                c.rect(x + 3, y + 2, 13, 1, STEEL)
                c.rect(x, y + 5, 24, 2, color)
                c.rect(x, y + 5, 24, 1, light)
    else:
        c.rounded(6, 30, 12, 6, YELLOW_DARK)
        c.rect(8, 30, 8, 1, YELLOW_LIGHT)
        c.rect(11, 28, 2, 2, STEEL_LIGHT)
        c.rect(27, 24, 14, 12, YELLOW)
        c.rect(27, 24, 14, 1, YELLOW_LIGHT)
        c.rect(27, 24, 6, 2, YELLOW_DARK)
        c.rect(30, 28, 8, 3, PAPER)
        c.rect(49, 30, 8, 6, (196, 100, 70))
        c.ellipse(46, 20, 14, 12, GREEN)
        c.ellipse(49, 18, 6, 9, GREEN_LIGHT)
    c.outline()
    c.under(0, 55, 64, 8)
    return c


def bookshelf(pulled):
    """One book in the middle comes out of its row, in two steps."""
    c = Canvas(64, 64)
    c.rounded(4, 14, 56, 45, WOOD)
    c.rect(5, 14, 54, 2, WOOD_LIGHT)
    colors = (RED, BLUE, GREEN, YELLOW, (112, 84, 164), CYAN, WHITE, BLUE_LIGHT)
    for row, y in enumerate((18, 32, 46)):
        c.rect(7, y, 50, 11, shade(WOOD_DARK, -24))
        x = 8
        for i in range(12):
            if (i + row * 5) % 7 == 5:
                x += 4
                continue
            w, h = 3 + (i * 7 + row) % 2, 8 + (i * 5 + row) % 3
            if x + w > 56:
                break
            color = colors[(i * 3 + row * 2) % 8]
            c.rect(x, y + 11 - h, w, h, color)
            c.rect(x, y + 13 - h, w, 1, shade(color, -40))
            if row == 1 and i == 5:
                book = x, y + 11 - h, w, h, color
            x += w
    c.rounded(12, 5, 10, 10, STEEL_LIGHT)
    c.rect(14, 7, 6, 5, BLUE)
    c.rect(42, 9, 9, 6, (196, 100, 70))
    c.ellipse(39, 2, 15, 9, GREEN)
    c.outline()
    c.under(3, 55, 58, 8)
    if pulled:
        x, y, w, h, color = book
        c.rect(x, y, w, h, shade(WOOD_DARK, -50))
        x, y, w, h = x - pulled, y + 2 * pulled, w + 2 * pulled, h + pulled
        c.rect(x - 1, y - 1, w + 2, h + 2, OUTLINE)
        c.rect(x, y, w, h, shade(color, 20))
        c.rect(x, y, w, 1, PAPER)
        c.rect(x, y + 3, w, 1, shade(color, -40))
    return c


def planter():
    c = Canvas(64, 64)
    for i, x in enumerate((3, 14, 26, 37, 47)):
        y = 24 + (i * 5) % 7
        c.ellipse(x, y, 14, 24, (GREEN, GREEN_DARK)[i % 2])
        c.rect(x + 6, y + 4, 1, 15, GREEN_LIGHT)
    c.rounded(3, 42, 58, 17, WHITE)
    c.rect(4, 43, 56, 2, shade(WHITE, 8))
    c.rect(4, 54, 56, 4, STEEL_LIGHT)
    c.rect(4, 42, 56, 1, STEEL)
    c.outline()
    c.under(2, 54, 60, 9)
    return c


def beanbag(color):
    c = Canvas(32, 32)
    c.ellipse(4, 8, 24, 21, color)
    c.ellipse(8, 9, 16, 9, shade(color, 24))
    c.rect(9, 25, 14, 1, shade(color, -30))
    c.outline()
    c.under(2, 23, 28, 8)
    return c


def kitchenette(cupboard):
    """A break counter with a sink, a coffee machine and mugs, and a cupboard on the wall above it."""
    c = Canvas(96, 64)
    front = (238, 228, 206)
    edge = (196, 180, 150)
    if cupboard:
        c.rounded(30, 0, 62, 14, front)
        c.rect(31, 13, 60, 1, edge)
        for x in (50, 71):
            c.rect(x, 1, 1, 12, edge)
        for x in (46, 53, 74):
            c.rect(x, 9, 2, 2, STEEL_DARK)
    c.rect(1, 37, 94, 22, front)
    c.rect(0, 33, 96, 5, WOOD_LIGHT)
    c.rect(0, 33, 96, 1, shade(WOOD_LIGHT, 28))
    c.rect(0, 38, 96, 1, WOOD_DARK)
    for x in (4, 27, 50, 73):
        c.rect(x, 41, 19, 14, shade(front, 8))
        c.rect(x, 54, 19, 1, edge)
        c.rect(x + 18, 41, 1, 14, edge)
        c.rect(x + 7, 43, 5, 2, STEEL_DARK)
    c.rect(1, 57, 94, 2, STEEL_DARK)
    c.rounded(8, 14, 20, 20, DARK)
    c.rect(9, 14, 18, 2, STEEL_DARK)
    c.rect(11, 18, 14, 4, RED)
    c.dot(23, 19, GREEN_LIGHT)
    c.dot(21, 19, YELLOW)
    c.rect(11, 23, 14, 9, DARKER)
    c.rect(16, 23, 4, 3, STEEL)
    c.rect(15, 27, 6, 5, WHITE)
    c.rect(16, 27, 4, 1, WOOD_DARK)
    c.rect(10, 32, 16, 1, STEEL)
    for x, color in ((34, RED), (41, BLUE), (48, YELLOW)):
        c.rect(x, 28, 5, 5, color)
        c.rect(x + 5, 29, 1, 3, color)
        c.rect(x, 28, 5, 1, shade(color, 30))
    c.rect(60, 33, 20, 3, STEEL_DARK)
    c.rect(61, 34, 18, 1, DARK)
    c.rect(69, 24, 2, 9, STEEL_LIGHT)
    c.rect(69, 24, 7, 2, STEEL_LIGHT)
    c.rect(74, 26, 2, 3, STEEL_LIGHT)
    c.rect(85, 27, 7, 6, (196, 100, 70))
    c.ellipse(83, 19, 11, 10, GREEN)
    c.ellipse(86, 18, 5, 7, GREEN_LIGHT)
    c.outline()
    c.under(0, 55, 96, 8)
    return c


def fridge(opened=0):
    """The door is closed, a little open, or open. Its hinges are at the right."""
    c = Canvas(32, 64)
    body = (120, 188, 196)
    c.rounded(4, 8, 25, 51, body)
    c.rect(5, 8, 23, 2, shade(body, 40))
    c.rect(5, 10, 2, 47, shade(body, 24))
    c.rect(27, 10, 1, 48, shade(body, -34))
    c.rect(4, 25, 25, 1, shade(body, -60))
    c.rect(8, 17, 2, 6, WHITE)
    c.rect(8, 29, 2, 10, WHITE)
    c.rect(15, 14, 6, 6, YELLOW)
    c.rect(16, 16, 4, 1, YELLOW_DARK)
    c.rect(17, 32, 7, 8, PAPER)
    c.rect(18, 34, 5, 1, STEEL)
    c.rect(18, 36, 4, 1, STEEL)
    c.dot(20, 31, RED)
    if opened:
        width = (8, 19)[opened - 1]
        c.rect(5, 10, width, 47, (224, 240, 244))
        c.rect(5, 10, width, 1, WHITE)
        c.rect(5, 25, width, 2, STEEL)
        for y in (18, 37, 47):
            c.rect(5, y, width, 1, STEEL_LIGHT)
        food = ((7, 13, 3, 5, RED), (12, 14, 6, 4, GREEN_LIGHT), (20, 12, 3, 6, WOOD), (6, 20, 5, 5, BLUE_LIGHT),
                (14, 21, 7, 4, YELLOW), (7, 29, 4, 8, GREEN), (13, 31, 5, 6, RED_LIGHT), (19, 28, 3, 9, BLUE),
                (6, 42, 7, 5, YELLOW_DARK), (15, 41, 6, 6, WHITE), (7, 51, 5, 6, GREEN), (14, 51, 8, 6, RED))
        for x, y, w, h, color in food:
            if x + w <= 5 + width:
                c.rect(x, y, w, h, color)
        # The door, from its side. The ajar door still shows a part of its front.
        c.rect(5 + width, 9, 1, 49, OUTLINE)
        if opened == 1:
            c.rect(6 + width, 25, 28 - 6 - width, 1, shade(body, -60))
            c.rect(7 + width, 29, 2, 10, WHITE)
        else:
            c.rect(6 + width, 9, 4, 49, shade(body, -20))
            c.rect(6 + width, 9, 1, 49, shade(body, 40))
    c.rect(6, 57, 21, 2, STEEL_DARK)
    c.outline()
    c.under(3, 55, 26, 8)
    return c


def small_table():
    c = Canvas(32, 32)
    c.rect(14, 15, 4, 12, STEEL_DARK)
    c.rounded(9, 25, 14, 3, STEEL_DARK)
    c.ellipse(2, 5, 28, 14, WOOD_DARK)
    c.ellipse(2, 3, 28, 14, WOOD_LIGHT)
    c.ellipse(5, 4, 20, 8, shade(WOOD_LIGHT, 16))
    c.rect(9, 5, 5, 5, WHITE)
    c.rect(10, 5, 3, 1, WOOD_DARK)
    c.ellipse(17, 7, 8, 5, WHITE)
    c.rect(19, 7, 4, 2, YELLOW_DARK)
    c.outline()
    c.under(5, 23, 22, 8)
    return c


def snack_machine(step):
    """It rests, its button lights up, a can falls, and the can is in the tray."""
    c = Canvas(32, 64)
    body = (196, 78, 96)
    c.rounded(3, 6, 27, 53, body)
    c.rect(4, 6, 25, 2, shade(body, 36))
    c.rect(28, 8, 1, 50, shade(body, -40))
    c.rect(6, 11, 16, 30, (30, 38, 60))
    for r, y in enumerate((13, 20, 27, 34)):
        c.rect(6, y + 5, 16, 1, STEEL_DARK)
        for i in range(4):
            c.rect(7 + i * 4, y, 2, 5, (YELLOW, GREEN_LIGHT, BLUE_LIGHT, WHITE, RED_LIGHT)[(i + r * 2) % 5])
    c.rect(24, 14, 3, 4, YELLOW_LIGHT if step == 1 else CYAN)
    c.rect(24, 20, 3, 6, DARK)
    if step == 1:
        c.rect(24, 22, 3, 2, GREEN_LIGHT)
    c.rect(6, 46, 16, 7, DARKER)
    c.rect(6, 46, 16, 1, STEEL_DARK)
    if step >= 2:
        # The place of the can in the third row stays empty until it is gone from the tray.
        c.rect(15, 27, 2, 5, (30, 38, 60))
    if step == 2:
        c.rect(14, 35, 3, 6, RED_LIGHT)
        c.rect(14, 37, 3, 1, WHITE)
    if step == 3:
        c.rect(11, 49, 7, 4, RED_LIGHT)
        c.rect(11, 49, 7, 1, shade(RED_LIGHT, 22))
        c.rect(14, 49, 1, 4, WHITE)
        c.rect(17, 49, 1, 4, STEEL_LIGHT)
    c.rect(4, 57, 25, 2, STEEL_DARK)
    c.outline()
    c.under(2, 55, 28, 8)
    return c


def pictures():
    """Three framed pictures: a planet, mountains and the office cat."""
    c = Canvas(128, 64)
    for x, y, w, h in ((3, 12, 34, 38), (44, 8, 40, 32), (91, 12, 34, 38)):
        c.rect(x, y, w, h, WOOD_DARK)
        c.rect(x, y, w, 1, WOOD_LIGHT)
        c.rect(x + 2, y + 2, w - 4, h - 4, WHITE)
    c.rect(8, 17, 24, 28, (34, 34, 70))
    for x, y in ((10, 20), (28, 22), (13, 40), (26, 41), (21, 19), (30, 34)):
        c.dot(x, y, WHITE)
    c.ellipse(13, 24, 14, 14, (226, 128, 92))
    c.ellipse(15, 25, 8, 7, (246, 170, 112))
    c.rect(10, 31, 20, 2, YELLOW)
    c.rect(49, 13, 30, 22, BLUE_LIGHT)
    c.ellipse(69, 15, 6, 6, YELLOW)
    for i in range(14):
        c.rect(62 - i, 19 + i, 1 + i * 2, 1, (112, 124, 160) if i > 3 else WHITE)
    for i in range(8):
        c.rect(72 - i, 25 + i, 1 + i * 2, 1, (92, 104, 142))
    c.rect(49, 32, 30, 3, GREEN)
    c.rect(96, 17, 24, 28, (240, 196, 120))
    c.ellipse(101, 27, 14, 13, DARK)
    c.rect(102, 24, 3, 6, DARK)
    c.rect(111, 24, 3, 6, DARK)
    c.rect(100, 38, 16, 7, DARK)
    c.rect(105, 32, 2, 2, GREEN_LIGHT)
    c.rect(110, 32, 2, 2, GREEN_LIGHT)
    c.rect(108, 35, 1, 1, RED_LIGHT)
    # A small shelf below the picture in the middle.
    c.rect(46, 52, 36, 3, WOOD)
    c.rect(46, 52, 36, 1, WOOD_LIGHT)
    for x, h, color in ((49, 7, RED), (52, 8, BLUE), (55, 6, YELLOW)):
        c.rect(x, 52 - h, 3, h, color)
    c.rect(70, 47, 7, 5, (196, 100, 70))
    c.ellipse(68, 42, 11, 7, GREEN)
    c.outline()
    return c


def picture(kind):
    """One small framed picture, for a wall place of one tile."""
    c = Canvas(32, 64)
    c.rect(3, 17, 26, 27, WOOD_DARK)
    c.rect(3, 17, 26, 1, WOOD_LIGHT)
    c.rect(5, 19, 22, 23, WHITE)
    if kind == 'planet':
        c.rect(7, 21, 18, 19, (34, 34, 70))
        c.ellipse(11, 25, 10, 10, (226, 128, 92))
        c.ellipse(12, 26, 6, 5, (246, 170, 112))
        c.rect(8, 30, 16, 1, YELLOW)
        for x, y in ((8, 22), (22, 23), (10, 38), (21, 37)):
            c.dot(x, y, WHITE)
    elif kind == 'mountain':
        c.rect(7, 21, 18, 19, BLUE_LIGHT)
        c.ellipse(19, 22, 4, 4, YELLOW)
        for i in range(11):
            c.rect(14 - min(i, 7), 26 + i, 1 + min(i, 7) + i, 1, (112, 124, 160) if i > 2 else WHITE)
        c.rect(7, 37, 18, 3, GREEN)
    elif kind == 'cat':
        c.rect(7, 21, 18, 19, (240, 196, 120))
        c.ellipse(11, 26, 10, 9, DARK)
        c.rect(11, 24, 2, 4, DARK)
        c.rect(19, 24, 2, 4, DARK)
        c.rect(10, 34, 12, 6, DARK)
        c.dot(14, 30, GREEN_LIGHT)
        c.dot(18, 30, GREEN_LIGHT)
    else:
        c.rect(7, 21, 18, 19, (52, 104, 120))
        c.rect(14, 24, 4, 10, WHITE)
        c.rect(15, 22, 2, 2, RED)
        c.rect(15, 27, 2, 2, BLUE)
        c.rect(12, 31, 2, 4, RED)
        c.rect(18, 31, 2, 4, RED)
        c.rect(15, 34, 2, 4, YELLOW)
    c.outline()
    return c


def dartboard():
    c = Canvas(32, 32)
    c.ellipse(3, 3, 26, 26, DARKER)
    c.ellipse(6, 6, 20, 20, PAPER)
    c.ellipse(8, 8, 16, 16, GREEN)
    c.ellipse(10, 10, 12, 12, PAPER)
    c.ellipse(13, 13, 6, 6, RED)
    c.rect(20, 10, 5, 1, STEEL_LIGHT)
    c.rect(24, 8, 3, 2, BLUE)
    c.outline()
    return c


def dart(flies):
    """Its tip is at the lower left. A dart that flies is nearer, so it is larger."""
    c = Canvas(12, 12)
    if flies:
        for i in range(4):
            c.rect(1 + i, 9 - i, 2, 1, STEEL_LIGHT)
        for i in range(3):
            c.rect(5 + i, 5 - i, 2, 2, DARK)
        c.rect(7, 1, 4, 3, YELLOW)
        c.rect(7, 1, 4, 1, YELLOW_LIGHT)
        c.outline()
    else:
        c.dot(0, 11, OUTLINE)
        for i in range(1, 5):
            c.dot(i, 11 - i // 2, STEEL_LIGHT)
            c.dot(i, 12 - i // 2, OUTLINE)
        c.rect(5, 7, 3, 3, YELLOW)
        c.rect(5, 7, 3, 1, YELLOW_LIGHT)
        c.rect(5, 10, 3, 1, OUTLINE)
    return c


def steam(frame):
    """Two threads of steam above the coffee machine. They go up, and get weaker at the top."""
    c = Canvas(16, 14)
    for x, start in ((4, 0), (10, 2)):
        for y in range(13):
            wave = (0, 1, 1, 0, -1, -1)[(y + start + frame * 2) % 6]
            if (y + start - frame) % 7 < 5:
                c.rect(x + wave, y, 2, 1, (*WHITE, 60 + 11 * y))
    return c


def partition(kind):
    """An inside wall, two tiles high: the top edge, then the same panels as the back wall."""
    c = Canvas(32, 64)
    paint = (204, 214, 214)
    c.rect(0, 6, 32, 58, paint)
    c.rect(0, 6, 32, 8, DARK)
    c.rect(0, 7, 32, 2, STEEL_DARK)
    c.rect(0, 14, 32, 2, STEEL)
    c.rect(0, 16, 32, 1, shade(paint, -28))
    for x in (0, 16):
        c.rect(x, 17, 1, 28, shade(paint, -10))
    c.rect(0, 44, 32, 2, WHITE)
    c.rect(0, 46, 32, 18, (128, 148, 164))
    c.rect(0, 46, 32, 1, (92, 110, 130))
    for x in (0, 16):
        c.rect(x, 47, 1, 11, (108, 128, 146))
    c.rect(0, 58, 32, 5, (84, 92, 112))
    c.rect(0, 58, 32, 1, (116, 126, 146))
    c.rect(0, 63, 32, 1, OUTLINE)
    c.rect(0, 5, 32, 1, OUTLINE)
    if kind == 'left':
        c.rect(0, 5, 1, 59, OUTLINE)
        c.rect(1, 6, 4, 57, STEEL_DARK)
        c.rect(1, 6, 1, 57, STEEL)
    if kind == 'right':
        c.rect(31, 5, 1, 59, OUTLINE)
        c.rect(27, 6, 4, 57, STEEL_DARK)
        c.rect(27, 6, 1, 57, STEEL)
    return c


def widen(c, *cuts):
    """The same furniture one tile wider: repeats the column at each cut."""
    wide = Canvas(c.width + TILE, c.height)
    step = TILE // len(cuts)
    to = 0
    for x in range(c.width):
        for _ in range(1 + step * (x in cuts)):
            for y in range(c.height):
                color = c.get(x, y)
                if color[3]:
                    wide.dot(to, y, color)
            to += 1
    return wide


def tv_set(frame, *cuts):
    """The TV on the wall and the cabinet below it. The cuts make both one tile wider."""
    parts = tv(frame), console()
    if cuts:
        parts = widen(parts[0], cuts[0]), widen(parts[1], *cuts[1:])
    c = Canvas(parts[0].width, 3 * TILE)
    c.paste(parts[0], 0, 0)
    c.paste(parts[1], 0, 2 * TILE)
    return c


def box():
    """An open carton with the things of a fired employee. It stands on the lower edge of the image."""
    c = Canvas(TILE, TILE)
    carton = (200, 152, 98)
    # A plant, a rolled poster, and a mug look out of the box.
    c.rect(10, 15, 1, 5, GREEN_DARK)
    c.rect(8, 14, 2, 3, GREEN)
    c.rect(11, 13, 2, 3, GREEN_LIGHT)
    c.rect(10, 12, 1, 3, GREEN)
    c.rect(15, 11, 3, 9, PAPER)
    c.rect(15, 11, 1, 9, WHITE)
    c.rect(15, 14, 3, 1, RED)
    c.rect(20, 16, 3, 4, BLUE)
    c.rect(20, 16, 3, 1, BLUE_LIGHT)
    c.rect(7, 20, 18, 10, carton)
    c.rect(7, 20, 18, 2, shade(carton, 28))
    c.rect(7, 28, 18, 2, shade(carton, -34))
    c.rect(15, 22, 2, 8, shade(carton, 44))
    c.rect(9, 24, 4, 2, shade(carton, -70))
    c.rect(19, 24, 4, 2, shade(carton, -70))
    c.outline()
    return c


def badge(symbol):
    c = Canvas(TILE, TILE)
    fill = WHITE if symbol == "?" else YELLOW
    c.rounded(6, 4, 20, 18, fill)
    c.rect(13, 22, 6, 2, fill)
    c.rect(15, 24, 2, 2, fill)
    ink = BLUE if symbol == "?" else (196, 48, 56)
    if symbol == "?":
        c.rect(13, 7, 6, 2, ink)
        c.rect(11, 8, 3, 3, ink)
        c.rect(18, 8, 3, 4, ink)
        c.rect(15, 11, 4, 2, ink)
        c.rect(15, 12, 3, 3, ink)
    else:
        c.rect(14, 7, 4, 6, ink)
        c.rect(15, 13, 2, 2, ink)
    c.rect(15, 17, 2 if symbol == "!" else 3, 3, ink)
    c.outline()
    return c


def speech(dots):
    c = Canvas(TILE, TILE)
    c.rounded(4, 6, 24, 15, WHITE)
    c.rect(13, 21, 5, 2, WHITE)
    c.rect(14, 23, 2, 2, WHITE)
    for dot in range(dots):
        c.rect(9 + dot * 6, 12, 3, 3, DARK)
    c.outline()
    return c


HOURGLASS_INSETS = (0, 0, 1, 2, 3, 3, 2, 1, 0, 0)
SAND = (236, 170, 60)
GLASS = (206, 226, 238)


def hourglass(sand, turned=False):
    """A job runs. sand has the rows of the glass with sand. A turned glass lies on its side."""
    c = Canvas(TILE, TILE)
    c.rounded(6, 4, 20, 18, WHITE)
    c.rect(13, 22, 6, 2, WHITE)
    c.rect(15, 24, 2, 2, WHITE)

    def rect(x, y, width, height, color):
        # The glass is 12 pixels wide and 14 pixels high.
        if turned:
            c.rect(9 + y, 7 + x, height, width, color)
        else:
            c.rect(10 + x, 6 + y, width, height, color)

    for y in (0, 12):
        rect(0, y, 12, 2, WOOD_DARK)
    for row, inset in enumerate(HOURGLASS_INSETS):
        rect(1 + inset, 2 + row, 10 - 2 * inset, 1, DARK)
        rect(2 + inset, 2 + row, 8 - 2 * inset, 1, GLASS)
        if turned:
            # The sand lies on the lower side of the glass.
            depth = min(3, 8 - 2 * inset)
            rect(10 - inset - depth, 2 + row, depth, 1, SAND)
        elif row in sand:
            rect(2 + inset, 2 + row, 8 - 2 * inset, 1, SAND)
    c.outline()
    return c


LETTER_Z = {4: ("####", "  # ", " #  ", "####"), 5: ("#####", "   # ", "  #  ", " #   ", "#####"),
            7: ("#######", "#######", "    ## ", "   ##  ", "  ##   ", "#######", "#######")}


def sleep(letters):
    """An employee sleeps. The letters rise to the right and get larger."""
    c = Canvas(TILE, TILE)
    for size, x, y in ((4, 7, 19), (5, 12, 12), (7, 18, 3))[:letters]:
        for row, line in enumerate(LETTER_Z[size]):
            for column, pixel in enumerate(line):
                if pixel == "#":
                    c.dot(x + column, y + row, WHITE if size < 7 else BLUE_LIGHT)
    c.outline()
    return c


def file_icons():
    """The icons of the files at the printer, in the order of Office_File_Kind in office_ui_window.h."""
    size = 16
    icons = [Canvas(size, size) for _ in range(11)]
    other, web, image, video, audio, text, pdf, data, code, archive, folder = icons
    for page in (other, text, pdf):
        page.rect(3, 1, 10, 14, WHITE)
        page.rect(10, 1, 3, 3, (0, 0, 0, 0))
        page.rect(10, 1, 1, 3, STEEL)
        page.rect(10, 3, 3, 1, STEEL)
    for y, width in ((5, 6), (7, 6), (9, 4), (11, 6)):
        text.rect(5, y, width, 1, BLUE)
    pdf.rect(1, 6, 14, 7, RED)
    for x, rows in ((3, ("###", "# #", "###", "#  ", "#  ")), (7, ("## ", "# #", "# #", "# #", "## ")), (11, ("###", "#  ", "## ", "#  ", "#  "))):
        for y, row in enumerate(rows):
            for step, pixel in enumerate(row):
                if pixel == "#":
                    pdf.dot(x + step, 7 + y, WHITE)
    web.rect(1, 2, 14, 12, WHITE)
    web.rect(1, 2, 14, 3, BLUE)
    for x, color in ((2, RED), (4, YELLOW), (6, GREEN_LIGHT)):
        web.dot(x, 3, color)
    web.ellipse(4, 6, 8, 7, BLUE_LIGHT)
    web.rect(4, 9, 8, 1, BLUE)
    web.rect(7, 6, 2, 7, BLUE)
    image.rect(1, 2, 14, 12, WHITE)
    image.rect(2, 3, 12, 10, BLUE_LIGHT)
    image.rect(10, 4, 3, 3, YELLOW)
    for step in range(5):
        image.rect(5 - step, 7 + step, 2 + 2 * step, 1, GREEN)
    image.rect(9, 9, 3, 1, GREEN_DARK)
    image.rect(8, 10, 6, 1, GREEN_DARK)
    image.rect(2, 11, 12, 2, GREEN_DARK)
    image.rect(1, 2, 1, 12, WHITE)
    video.rect(1, 2, 14, 12, STEEL)
    video.rect(4, 3, 8, 10, DARKER)
    for y in (3, 6, 9, 12):
        for x in (2, 13):
            video.dot(x, y, DARKER)
    for step, height in enumerate((7, 5, 3, 1)):
        video.rect(6 + step, 5 + step, 1, height, WHITE)
    audio.rect(5, 2, 8, 3, CYAN)
    audio.rect(5, 2, 1, 10, CYAN)
    audio.rect(12, 2, 1, 9, CYAN)
    audio.ellipse(2, 10, 4, 4, CYAN)
    audio.ellipse(9, 9, 4, 4, CYAN)
    data.rect(1, 2, 14, 12, WHITE)
    data.rect(1, 2, 14, 3, GREEN)
    for y in (7, 10):
        data.rect(1, y, 14, 1, STEEL)
    for x in (5, 10):
        data.rect(x, 5, 1, 9, STEEL)
    code.rounded(1, 2, 14, 12, DARKER)
    for step, inset in enumerate((2, 1, 0, 1, 2)):
        code.rect(3 + inset, 6 + step, 2, 1, YELLOW)
        code.rect(11 - inset, 6 + step, 2, 1, YELLOW)
        code.dot(8 - (step > 2) + (step < 2), 6 + step, WHITE)
    archive.rect(1, 3, 6, 3, WOOD)
    archive.rect(1, 5, 14, 9, SAND)
    for step in range(4):
        archive.rect(8 + step % 2, 5 + step, 1, 1, DARK)
    archive.rect(8, 9, 2, 3, STEEL_LIGHT)
    folder.rect(1, 3, 6, 3, WOOD)
    folder.rect(1, 5, 14, 9, YELLOW)
    folder.rect(1, 5, 14, 1, WHITE)
    for icon in icons:
        icon.outline()
    return sheet(icons)


def tool_icons():
    """The icons of the tool calls, in the order of Office_Icon in office_tool.h."""
    size = 16
    icons = [Canvas(size, size) for _ in range(12)]
    read, write, terminal, search, board, rack, print_, network, gear, memo, aside, directory = icons
    read.rect(3, 1, 8, 14, WHITE)
    read.rect(11, 4, 2, 11, WHITE)
    read.rect(11, 3, 1, 1, STEEL_LIGHT)
    read.rect(9, 1, 1, 4, STEEL)
    read.rect(9, 4, 4, 1, STEEL)
    for y, width in ((6, 6), (8, 6), (10, 4), (12, 6)):
        read.rect(5, y, width, 1, BLUE)
    write.rounded(1, 1, 14, 14, BLUE)
    write.rect(4, 1, 8, 5, STEEL_LIGHT)
    write.rect(9, 2, 2, 3, DARK)
    write.rect(3, 8, 10, 7, WHITE)
    write.rect(5, 10, 6, 1, STEEL)
    write.rect(5, 12, 6, 1, STEEL)
    terminal.rounded(1, 2, 14, 12, STEEL)
    terminal.rect(2, 4, 12, 9, DARKER)
    for x, y in ((4, 6), (5, 7), (6, 8), (5, 9), (4, 10)):
        terminal.dot(x, y, GREEN_LIGHT)
    terminal.rect(8, 10, 4, 1, GREEN_LIGHT)
    search.ellipse(1, 1, 10, 10, STEEL)
    search.ellipse(3, 3, 6, 6, BLUE_LIGHT)
    search.rect(4, 4, 2, 1, WHITE)
    for step in range(5):
        search.rect(9 + step, 9 + step, 2, 2, WOOD)
    board.rect(1, 2, 14, 10, WOOD)
    board.rect(2, 3, 12, 8, WHITE)
    for y, color in ((4, GREEN), (6, YELLOW), (8, RED)):
        board.rect(3, y, 2, 1, color)
        board.rect(6, y, 6, 1, STEEL_DARK)
    board.rect(4, 12, 2, 3, WOOD_DARK)
    board.rect(10, 12, 2, 3, WOOD_DARK)
    rack.rect(2, 1, 12, 14, STEEL_DARK)
    for y, color in ((2, GREEN_LIGHT), (6, GREEN_LIGHT), (10, YELLOW)):
        rack.rect(3, y, 10, 3, DARKER)
        rack.dot(4, y + 1, color)
        rack.dot(6, y + 1, CYAN)
        rack.rect(8, y + 1, 4, 1, STEEL)
    print_.rect(4, 1, 8, 5, WHITE)
    print_.rect(5, 3, 6, 1, STEEL)
    print_.rounded(1, 6, 14, 6, STEEL_LIGHT)
    print_.rect(2, 9, 12, 1, STEEL_DARK)
    print_.dot(12, 7, GREEN)
    print_.rect(4, 10, 8, 5, WHITE)
    print_.rect(5, 12, 6, 1, BLUE)
    network.rect(7, 5, 2, 4, STEEL)
    network.rect(3, 8, 10, 2, STEEL)
    network.rect(5, 1, 6, 5, BLUE)
    network.rect(6, 2, 4, 3, BLUE_LIGHT)
    for x in (1, 10):
        network.rect(x, 10, 5, 4, GREEN)
        network.rect(x + 1, 11, 3, 2, GREEN_LIGHT)
    gear.rect(6, 1, 4, 14, STEEL)
    gear.rect(1, 6, 14, 4, STEEL)
    for x, y in ((3, 3), (11, 3), (3, 11), (11, 11)):
        gear.rect(x, y, 2, 2, STEEL)
    gear.ellipse(3, 3, 10, 10, STEEL_LIGHT)
    gear.ellipse(6, 6, 4, 4, DARK)
    memo.rect(1, 3, 14, 10, PAPER)
    for step in range(6):
        memo.dot(2 + step, 4 + step, STEEL_DARK)
        memo.dot(13 - step, 4 + step, STEEL_DARK)
    memo.rect(1, 12, 14, 1, STEEL)
    aside.rounded(1, 2, 14, 9, WHITE)
    aside.rect(4, 11, 3, 1, WHITE)
    aside.rect(4, 12, 2, 1, WHITE)
    for x in (4, 7, 10):
        aside.rect(x, 6, 2, 2, BLUE)
    for x, y, color in ((1, 3, GREEN), (9, 3, YELLOW), (5, 6, BLUE)):  # Three employees.
        directory.rect(x + 1, y - 1, 4, 4, PAPER)
        directory.rect(x + 1, y - 2, 4, 2, WOOD_DARK)
        directory.rect(x, y + 3, 6, 5, color)
    for icon in icons:
        icon.outline()
    return sheet(icons)


def assets():
    result = {
        "room.png": room_tiles(),
        "rug_work.png": rug((112, 142, 176), (154, 180, 204)),
        "rug_lounge.png": rug((190, 116, 104), (232, 188, 132)),
        "desk.png": sheet([desk(frame) for frame in range(3)]),
        "desk_numbers.png": sheet([desk_number(number) for number in range(1, 9)]),
        "chair.png": chair(),
        "whiteboard.png": whiteboard(),
        "window.png": sheet([window(look) for look in (MORNING, DAY, EVENING, NIGHT)]),
        "clock.png": clock(),
        "elevator.png": sheet([elevator(gap) for gap in (0, 7, 14, 20)]),
        "machine_terminal.png": sheet([machine_terminal(frame) for frame in range(4)]),
        "machine_radar.png": sheet([machine_radar(frame) for frame in range(4)]),
        "machine_cabinet.png": sheet([machine_cabinet(frame) for frame in range(4)]),
        "tickets.png": sheet([tickets(False, False), tickets(True, False), tickets(True, True)]),
        "ticket.png": ticket(),
        "ticket_pile.png": sheet([ticket_pile(count) for count in range(7)]),
        "mailbox.png": sheet([mailbox(False), mailbox(True)]),
        "letter.png": letter(22, 14),
        "letter_small.png": letter(14, 10),
        "folder_small.png": folder(),
        "letter_pile.png": sheet([letter_pile(count) for count in range(6)]),
        "server_rack.png": sheet([server_rack(frame) for frame in range(4)]),
        "printer.png": sheet([printer(frame) for frame in range(3)]),
        "water_dispenser.png": sheet([water_dispenser(frame) for frame in range(2)]),
        "plant.png": plant(),
        "lamp.png": sheet([lamp(on) for on in (False, True)]),
        "light.png": light(),
        "glow_lamp.png": glow(300, 260, (255, 206, 132), (0.10, 0.20, 0.31, 0.43, 0.56, 0.70, 0.86)),
        "glow_screen.png": glow(112, 84, (120, 170, 255), (0.14, 0.24, 0.36)),
        "glow_rack.png": glow(90, 80, (90, 220, 170), (0.12, 0.20, 0.30)),
        "sofa.png": sofa(),
        "coffee_table.png": coffee_table(),
        "rug_mail.png": rug((126, 160, 130), (184, 206, 170)),
        "rug_machines.png": rug((128, 126, 150), (178, 176, 196)),
        "rug_kitchen.png": rug((214, 196, 158), (240, 228, 198)),
        "tv.png": sheet([tv_set(frame) for frame in range(2)]),
        "tv_wide.png": sheet([tv_set(frame, 62, 34, 61) for frame in range(2)]),
        "git_station.png": sheet([git_station(frame) for frame in range(2)]),
        "sofa_back.png": sofa_back(),
        "sofa_back_wide.png": widen(sofa_back(), 45, 50),
        "counter.png": sheet([counter(kind) for kind in ("trays", "bell")]),
        "bookshelf.png": sheet([bookshelf(pulled) for pulled in range(3)]),
        "planter.png": planter(),
        "beanbag.png": sheet([beanbag(color) for color in (BLUE, YELLOW_DARK)]),
        "kitchenette.png": sheet([kitchenette(cupboard) for cupboard in (True, False)]),
        "fridge.png": sheet([fridge(opened) for opened in range(3)]),
        "small_table.png": small_table(),
        "snack_machine.png": sheet([snack_machine(step) for step in range(4)]),
        "pictures.png": pictures(),
        "picture.png": sheet([picture(kind) for kind in ("planet", "mountain", "cat", "rocket")]),
        "dartboard.png": dartboard(),
        "dart.png": sheet([dart(flies) for flies in (False, True)]),
        "steam.png": sheet([steam(frame) for frame in range(4)]),
        "partition.png": sheet([partition(kind) for kind in ("left", "middle", "right")]),
        "box.png": box(),
        "tool_icons.png": tool_icons(),
        "file_icons.png": file_icons(),
        "badges.png": sheet([badge("?"), badge("!"), *(speech(dots) for dots in (1, 2, 3)),
                             hourglass((1, 2, 3, 4)), hourglass((2, 3, 4, 5, 8, 9)), hourglass((4, 7, 8, 9)), hourglass((), turned=True),
                             *(sleep(letters) for letters in (1, 2, 3, 3))]),
    }
    for index, employee in enumerate(EMPLOYEES, 1):
        result[f"employee_{index}.png"] = employee_sheet(employee)
    return result


def png_pixels(data):
    """Decode the header and pixels of a file that this script wrote.

    zlib versions can compress the same pixels differently, so --check does not compare files.
    """
    if data[:len(PNG_SIGNATURE)] != PNG_SIGNATURE:
        raise ValueError("not a PNG file")
    offset, header, body = len(PNG_SIGNATURE), b"", b""
    while offset < len(data):
        length, kind = struct.unpack_from(">I4s", data, offset)
        payload = data[offset + 8:offset + 8 + length]
        if kind == b"IHDR":
            header = payload
        elif kind == b"IDAT":
            body += payload
        offset += length + 12
    return header, zlib.decompress(body)


def main():
    parser = argparse.ArgumentParser(description="Generate the Office pixel art.")
    parser.add_argument("directory", nargs="?", type=Path, default=DEFAULT_DIRECTORY)
    parser.add_argument("--check", action="store_true",
                        help="compare the existing files with the generated pixels")
    options = parser.parse_args()
    generated = assets()
    if options.check:
        present = {path.name for path in options.directory.glob("*.png")}
        wrong = present ^ generated.keys()
        for name in present & generated.keys():
            if png_pixels((options.directory / name).read_bytes()) != png_pixels(
                    generated[name].png()):
                wrong.add(name)
        if wrong:
            sys.exit(f"Out of date: {', '.join(sorted(wrong))}")
        return
    options.directory.mkdir(parents=True, exist_ok=True)
    for name, canvas in generated.items():
        (options.directory / name).write_bytes(canvas.png())


if __name__ == "__main__":
    main()
