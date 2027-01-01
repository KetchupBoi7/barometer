"""Packs the pictures that barometer's tests write, for the README and the website.

    python scripts/pictures.py docs/looks.png pictures/looks.png
    python scripts/pictures.py docs/demo.png pictures/demo-??.png

The tests write them without compression. Of several pictures of the same size this
makes one that moves: it plays twice, rests on the first picture, and holds only what
changed from one to the next. Needs nothing but Python.
"""

import glob
import struct
import sys
import zlib

FRAME = 400  # milliseconds


def read(path):
    """Width, height and rows of red, green, blue and opacity."""
    with open(path, "rb") as file:
        data = file.read()
    at, packed = 8, b""
    while at < len(data):
        size, kind = struct.unpack(">I4s", data[at : at + 8])
        body = data[at + 8 : at + 8 + size]
        at += 12 + size
        if kind == b"IHDR":
            width, height, depth, color = struct.unpack(">IIBB", body[:10])
            if (depth, color) != (8, 6):
                raise SystemExit(f"{path} isn't a picture of barometer's tests")
        elif kind == b"IDAT":
            packed += body
    raw, line = zlib.decompress(packed), width * 4 + 1
    if any(raw[y * line] for y in range(height)):
        raise SystemExit(f"{path} is packed already")
    return width, height, [raw[y * line + 1 : (y + 1) * line] for y in range(height)]


def without_opacity(rows):
    """The same rows with three bytes for each dot, where nothing shines through."""
    if any(row[3::4].count(255) * 4 != len(row) for row in rows):
        return rows, 4
    made = []
    for row in rows:
        line = bytearray(len(row) // 4 * 3)
        for channel in range(3):
            line[channel::3] = row[channel::4]
        made.append(bytes(line))
    return made, 3


def pack(rows, size):
    """Tries what PNG offers for each row, and takes the smallest result."""

    def attempt(filters):
        out, above = bytearray(), bytes(len(rows[0]))
        for row in rows:
            options = []
            for number in filters:
                if number == 0:
                    line = row
                elif number == 1:
                    line = bytes((a - b) & 255 for a, b in zip(row, bytes(size) + row))
                else:
                    line = bytes((a - b) & 255 for a, b in zip(row, above))
                options.append((sum(min(v, 256 - v) for v in line), number, line))
            _, number, line = min(options)
            out.append(number)
            out += line
            above = row
        return zlib.compress(bytes(out), 9)

    return min((attempt(filters) for filters in ([0], [2], [0, 1, 2])), key=len)


def changed(old, new, size):
    """The smallest box around what differs: left, top, right, bottom."""
    lines = [y for y in range(len(new)) if new[y] != old[y]]
    if not lines:
        return 0, 0, 1, 1
    left, right = len(new[0]), 0
    for y in lines:
        places = [i for i, (a, b) in enumerate(zip(old[y], new[y])) if a != b]
        left, right = min(left, places[0]), max(right, places[-1])
    return left // size, lines[0], right // size + 1, lines[-1] + 1


def chunk(kind, body):
    check = struct.pack(">I", zlib.crc32(kind + body))
    return struct.pack(">I", len(body)) + kind + body + check


def main(out, patterns):
    paths = [path for pattern in patterns for path in sorted(glob.glob(pattern))]
    if not paths:
        raise SystemExit("No such pictures")
    width, height, rows = read(paths[0])
    rows, size = without_opacity(rows)
    color = 2 if size == 3 else 6
    header = struct.pack(">IIBBBBB", width, height, 8, color, 0, 0, 0)
    parts = [chunk(b"IHDR", header)]
    if len(paths) == 1:
        parts.append(chunk(b"IDAT", pack(rows, size)))
    else:
        frames = [rows]
        for path in paths[1:]:
            w, h, more = read(path)
            more, s = without_opacity(more)
            if (w, h, s) != (width, height, size):
                raise SystemExit(f"{path} doesn't fit to {paths[0]}")
            frames.append(more)
        frames.append(rows)
        parts.append(chunk(b"acTL", struct.pack(">II", len(frames), 2)))
        number = 0
        for index, frame in enumerate(frames):
            left, top, right, bottom = 0, 0, width, height
            if index:
                left, top, right, bottom = changed(frames[index - 1], frame, size)
            box = struct.pack(">IIII", right - left, bottom - top, left, top)
            time = struct.pack(">HHBB", FRAME, 1000, 0, 0)
            parts.append(chunk(b"fcTL", struct.pack(">I", number) + box + time))
            number += 1
            body = pack([row[left * size : right * size] for row in frame[top:bottom]], size)
            if index:
                parts.append(chunk(b"fdAT", struct.pack(">I", number) + body))
                number += 1
            else:
                parts.append(chunk(b"IDAT", body))
    parts.append(chunk(b"IEND", b""))
    data = b"\x89PNG\r\n\x1a\n" + b"".join(parts)
    with open(out, "wb") as file:
        file.write(data)
    print(f"{out}: {width} x {height}, {len(paths)} pictures, {len(data)} bytes")


if __name__ == "__main__":
    if len(sys.argv) < 3:
        raise SystemExit(__doc__)
    main(sys.argv[1], sys.argv[2:])
