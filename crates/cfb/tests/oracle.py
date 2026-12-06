# SPDX-License-Identifier: GPL-3.0-or-later

"""Independent MS-CFB binary fixture generator and reader using Python stdlib.

References: MS-CFB sections 2.2–2.6 and 4.1:
https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-cfb/
"""
import struct
import sys
from pathlib import Path

FREE, END, FAT, DIF = 0xffffffff, 0xfffffffe, 0xfffffffd, 0xfffffffc
SIGNATURE = bytes.fromhex("d0cf11e0a1b11ae1")


def payload(size, seed):
    return bytes((i * 13 + seed) % 251 for i in range(size))


def expected():
    rows = [(None, "Root Entry", 5, b""),
            (0, "Outer", 1, b""), (1, "Inner", 1, b"")]
    for i, size in enumerate([0, 1, 63, 64, 65, 4095, 4096, 4097, 8193]):
        rows.append((2, f"Data{i:02}", 2, payload(size, i)))
    for i in range(40):
        rows.append((1, f"Item{i:02}", 2, payload(i + 1, i)))
    rows.append((1, "Éclair", 2, b"unicode"))
    rows.extend((1, name, 2, name.encode("utf-8")) for name in
                ["ᾀ", "ß", "z", "𐐀", "𐐨"])
    rows.append((0, "Large", 2, payload(16 * 1024 * 1024, 17)))
    return rows


def metadata(name, kind):
    if kind == 2:
        return bytes(16), 0, 0, 0
    seed = {"Root Entry": 1, "Outer": 2, "Inner": 3}[name]
    return bytes(range(seed, seed + 16)), seed * 17, 0 if kind == 5 else seed * 100, seed * 200


def name_key(name):
    units = struct.unpack(f"<{len(name.encode('utf-16le')) // 2}H", name.encode("utf-16le"))
    def upper_unit(unit):
        upper = chr(unit).upper()
        if len(upper) == 1 and ord(upper) <= 0xffff:
            return ord(upper)
        # A one-character titlecase for Greek with ypogegrammeni gives the
        # simple uppercase code point where full upper() expands it.
        title = chr(unit).title()
        if len(title) == 1 and ord(title) <= 0xffff:
            return ord(title)
        return unit
    return len(units), tuple(upper_unit(unit) for unit in units)


def write(path, version):
    rows = expected()
    size = 512 if version == 3 else 4096
    sectors, fat, mini, minifat = [], [], bytearray(), []

    def allocate(data, unit=size, allocation=fat, blocks=sectors):
        if not data:
            return END
        first = len(allocation)
        for offset in range(0, len(data), unit):
            blocks.append(data[offset:offset + unit].ljust(unit, b"\0"))
            allocation.append(len(allocation) + 1)
        allocation[-1] = END
        return first

    starts = []
    for _, _, kind, data in rows:
        if kind != 2:
            starts.append(0)
        elif not data:
            starts.append(END)
        elif len(data) < 4096:
            parts = []
            starts.append(allocate(data, 64, minifat, parts))
            mini.extend(b"".join(parts))
        else:
            starts.append(allocate(data))
    mini_start = allocate(mini)
    mini_count = (len(minifat) * 4 + size - 1) // size
    mini_table = minifat + [FREE] * (mini_count * size // 4 - len(minifat))
    minifat_start = allocate(struct.pack(f"<{len(mini_table)}I", *mini_table))

    links = [[FREE, FREE, FREE, 1] for _ in rows]

    # A balanced search tree with its deepest level red has equal black
    # heights when all leaves lie at at most two adjacent depths.
    def tree(ids, depth, bottom):
        if not ids:
            return FREE
        mid = len(ids) // 2
        node = ids[mid]
        links[node][0] = tree(ids[:mid], depth + 1, bottom)
        links[node][1] = tree(ids[mid + 1:], depth + 1, bottom)
        links[node][3] = int(depth != bottom or depth == 0)
        return node

    for parent in range(len(rows)):
        ids = sorted((i for i, row in enumerate(rows) if row[0] == parent),
                     key=lambda i: name_key(rows[i][1]))
        if ids:
            links[parent][2] = tree(ids, 0, len(ids).bit_length() - 1)

    directory = bytearray()
    for i, (_, name, kind, data) in enumerate(rows):
        left, right, child, color = links[i]
        name_bytes = name.encode("utf-16le") + b"\0\0"
        stream_size = len(mini) if i == 0 else len(data)
        start = mini_start if i == 0 else starts[i]
        record = bytearray(128)
        record[:len(name_bytes)] = name_bytes
        struct.pack_into("<HBBIII", record, 64, len(name_bytes), kind,
                         color, left, right, child)
        clsid, state, created, modified = metadata(name, kind)
        struct.pack_into("<16sIQQ", record, 80, clsid, state, created, modified)
        struct.pack_into("<IQ", record, 116, start, stream_size)
        directory.extend(record)
    for _ in range((-len(directory) % size) // 128):
        record = bytearray(128)
        struct.pack_into("<III", record, 68, FREE, FREE, FREE)
        directory.extend(record)
    directory_start = allocate(directory)
    directory_count = len(directory) // size
    fat_count = 1
    while True:
        dif_count = (max(0, fat_count - 109) + size // 4 - 2) // (size // 4 - 1)
        if fat_count * (size // 4) >= len(sectors) + fat_count + dif_count:
            break
        fat_count += 1
    fat_ids = list(range(len(sectors), len(sectors) + fat_count))
    dif_ids = list(range(fat_ids[-1] + 1, fat_ids[-1] + 1 + dif_count))
    fat.extend([FAT] * fat_count + [DIF] * dif_count)
    fat.extend([FREE] * (fat_count * size // 4 - len(fat)))
    table = struct.pack(f"<{len(fat)}I", *fat)
    header = bytearray(size)
    header[:8] = SIGNATURE
    struct.pack_into("<HHHHH", header, 24, 0x3e, version, 0xfffe,
                     9 if version == 3 else 12, 6)
    struct.pack_into("<IIIIIIIII", header, 40,
                     directory_count if version == 4 else 0,
                     fat_count, directory_start, 0, 4096, minifat_start,
                     mini_count, dif_ids[0] if dif_ids else END, dif_count)
    struct.pack_into("<109I", header, 76, *((fat_ids + [FREE] * 109)[:109]))
    dif_data = bytearray()
    for i, _ in enumerate(dif_ids):
        capacity = size // 4 - 1
        ids = fat_ids[109 + i * capacity:109 + (i + 1) * capacity]
        ids += [FREE] * (capacity - len(ids))
        ids.append(dif_ids[i + 1] if i + 1 < dif_count else END)
        dif_data.extend(struct.pack(f"<{len(ids)}I", *ids))
    Path(path).write_bytes(header + b"".join(sectors) + table + dif_data)


def read(path, version):
    image = Path(path).read_bytes()
    assert image[:8] == SIGNATURE
    minor, major, order, shift, mini_shift = struct.unpack_from("<5H", image, 24)
    assert (minor, major, order, shift, mini_shift) == (
        0x3e, version, 0xfffe, 9 if version == 3 else 12, 6)
    size = 1 << shift
    assert len(image) % size == 0
    count = len(image) // size - 1
    dirs, fats, first_dir, _, cutoff, first_mini, nmini, first_dif, ndif = (
        struct.unpack_from("<9I", image, 40))
    assert cutoff == 4096

    def sector(i):
        assert 0 <= i < count
        return image[(i + 1) * size:(i + 2) * size]

    fat_ids = list(struct.unpack_from("<109I", image, 76))
    dif = first_dif
    seen = set()
    for _ in range(ndif):
        assert dif not in seen
        seen.add(dif)
        ids = struct.unpack(f"<{size // 4}I", sector(dif))
        fat_ids.extend(ids[:-1])
        dif = ids[-1]
    assert dif == END
    assert all(i == FREE for i in fat_ids[fats:])
    fat_ids = fat_ids[:fats]
    assert len(set(fat_ids)) == fats and not set(fat_ids).intersection(seen)
    regular_owned = set(fat_ids) | seen
    fat_table = b"".join(sector(i) for i in fat_ids)
    fat = struct.unpack(f"<{len(fat_table) // 4}I", fat_table)
    assert all(fat[i] == FAT for i in fat_ids)
    assert all(fat[i] == DIF for i in seen)
    assert version != 3 or len(seen) >= 2

    def chain(first, table, getter, owned):
        blocks = []
        while first != END:
            assert 0 <= first < len(table) and first not in owned
            owned.add(first)
            blocks.append(getter(first))
            first = table[first]
        return b"".join(blocks)

    directory = chain(first_dir, fat, sector, regular_owned)
    assert version != 4 or dirs == len(directory) // size
    minifat_data = chain(first_mini, fat, sector, regular_owned)
    assert len(minifat_data) == nmini * size
    minifat = struct.unpack(f"<{len(minifat_data) // 4}I", minifat_data)
    entries = []
    for offset in range(0, len(directory), 128):
        record = directory[offset:offset + 128]
        length, kind, color, left, right, child = struct.unpack_from("<HBBIII", record, 64)
        start, length_data = struct.unpack_from("<IQ", record, 116)
        if kind:
            assert 2 <= length <= 64 and record[length - 2:length] == b"\0\0"
            name = record[:length - 2].decode("utf-16le")
            meta = struct.unpack_from("<16sIQQ", record, 80)
            entries.append((name, kind, color, left, right, child, start, length_data, meta))
        else:
            assert record[:68] == bytes(68) and record[68:80] == bytes([255]) * 12 and record[80:] == bytes(48)
            entries.append(None)
    root = entries[0]
    assert root[:3] == ("Root Entry", 5, 1)
    assert root[3:5] == (FREE, FREE)
    ministream = chain(root[6], fat, sector, regular_owned)
    assert len(ministream) == ((root[7] + size - 1) // size) * size
    ministream = ministream[:root[7]]
    assert len(ministream) % 64 == 0
    mini_owned = set()
    actual = {(): (5, b"", root[8])}
    visited = {0}

    def mini_sector(i):
        assert 0 <= i * 64 < len(ministream)
        return ministream[i * 64:(i + 1) * 64]

    def siblings(i, parent, lower=None, upper=None, red=False):
        if i == FREE:
            return 1
        assert 0 <= i < len(entries) and i not in visited
        visited.add(i)
        name, kind, color, left, right, child, start, length, meta = entries[i]
        assert kind in (1, 2) and color in (0, 1) and (color or not red)
        key = name_key(name)
        assert (lower is None or lower < key) and (upper is None or key < upper)
        path = parent + (name,)
        if kind == 2:
            assert child == FREE
            table, getter, owned, unit = (minifat, mini_sector, mini_owned, 64) if length < 4096 else (fat, sector, regular_owned, size)
            data = chain(start, table, getter, owned)
            assert len(data) == ((length + unit - 1) // unit) * unit
            actual[path] = (kind, data[:length], meta)
        else:
            assert (start, length) == (0, 0)
            actual[path] = (kind, b"", meta)
            if child != FREE:
                assert entries[child][2] == 1
                siblings(child, path)
        a = siblings(left, parent, lower, key, color == 0)
        b = siblings(right, parent, key, upper, color == 0)
        assert a == b
        return a + color

    if root[5] != FREE:
        assert entries[root[5]][2] == 1
        siblings(root[5], ())
    assert visited == {i for i, entry in enumerate(entries) if entry}
    assert len(fat) >= count and all(value == FREE for value in fat[count:])
    assert all(fat[i] == FREE for i in range(count) if i not in regular_owned)
    assert len(minifat) >= len(ministream) // 64
    assert all(value == FREE for i, value in enumerate(minifat) if i not in mini_owned)
    paths, wanted = [], {}
    for parent, name, kind, data in expected():
        path = () if parent is None else paths[parent] + (name,)
        paths.append(path)
        wanted[path] = (kind, data, metadata(name, kind))
    assert actual == wanted


if __name__ == "__main__":
    operation, version, path = sys.argv[1:]
    version = int(version)
    if operation == "write":
        write(path, version)
    elif operation == "check":
        read(path, version)
    else:
        raise SystemExit("expected write/check")
