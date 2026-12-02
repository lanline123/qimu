#!/usr/bin/env python3
"""Generate tiny sample geo libraries for qimu-license-center.

The real libraries (an ip2region xdb and a GeoLite2-ASN mmdb) have
licensing/acquisition hurdles, so the crate ships this generator
instead: it writes two minimal but format-faithful sample files
with a handful of segments, enough to exercise the center's
parsing paths end to end.

    python3 make_samples.py [output-dir]

Files written: ip2region.xdb, geo_asn.mmdb — drop them into the
center's data directory under geo/ and restart-free reload will
pick them up.

Sample segments:
  xdb  1.2.3.0/24       中国|0|北京市|北京市|电信
       203.0.113.0/24   中国|0|上海市|上海市|联通
       8.8.8.0/24       美国|0|加利福尼亚州|山景城|谷歌
  mmdb 1.2.3.0/24       AS64500  "China Telecom"     (operator)
       203.0.113.0/24   AS64512  "Acme Networks Ltd" (organisation)
       8.8.8.0/24       AS15169  "Google LLC"        (organisation)
"""
import struct
import sys

# ---------------------------------------------------------------------------
# ip2region xdb (IPv4)
# ---------------------------------------------------------------------------

XDB_SEGMENTS = [
    (0x01020300, 0x010203FF, "中国|0|北京市|北京市|电信"),
    (0xCB007100, 0xCB0071FF, "中国|0|上海市|上海市|联通"),  # 203.0.113.0/24
    (0x08080800, 0x080808FF, "美国|0|加利福尼亚州|山景城|谷歌"),
]


def build_xdb() -> bytes:
    segments = sorted(XDB_SEGMENTS)
    header_len = 256
    vec_len = 65536 * 4
    seg_index_ptr = header_len + vec_len
    data_ptr = seg_index_ptr + len(segments) * 14
    end_index_ptr = data_ptr

    entries = []
    data = bytearray()
    for start, end, text in segments:
        raw = text.encode("utf-8")
        entries.append((start, end, len(raw), data_ptr + len(data)))
        data += raw

    seg_offsets = [seg_index_ptr + i * 14 for i in range(len(segments))]
    vec = []
    for cell in range(65536):
        own = [off for (s, _e, _l, _p), off in zip(entries, seg_offsets) if (s >> 16) == cell]
        if own:
            vec.append(own[0])
        else:
            later = [off for (s, _e, _l, _p), off in zip(entries, seg_offsets) if (s >> 16) > cell]
            vec.append(later[0] if later else end_index_ptr)

    header = bytearray(256)
    struct.pack_into("<H", header, 0, 2)            # version
    struct.pack_into("<H", header, 2, 1)            # index policy: vector index
    struct.pack_into("<I", header, 4, 1700000000)   # created at
    struct.pack_into("<I", header, 8, seg_index_ptr)
    struct.pack_into("<I", header, 12, end_index_ptr)
    struct.pack_into("<H", header, 16, 1)           # ip version: ipv4

    out = bytearray(header)
    for v in vec:
        out += struct.pack("<I", v)
    for start, end, length, ptr in entries:
        out += struct.pack("<IIHI", start, end, length, ptr)
    out += data
    return bytes(out)


# ---------------------------------------------------------------------------
# MaxMind DB (GeoLite2-ASN flavour, 28-bit records, IPv6 tree)
# ---------------------------------------------------------------------------

def enc_ctrl(ty: int, size: int) -> bytes:
    assert size < 285, "sample encoder supports sizes < 285"
    if size < 29:
        size_part, extra = size, b""
    else:
        size_part, extra = 29, bytes([size - 29])
    if ty < 8:
        return bytes([(ty << 5) | size_part]) + extra
    return bytes([size_part, ty - 7]) + extra  # extended type


def enc_utf8(s: str) -> bytes:
    raw = s.encode("utf-8")
    return enc_ctrl(2, len(raw)) + raw


def enc_uint(ty: int, v: int) -> bytes:
    if v == 0:
        return enc_ctrl(ty, 0)
    raw = v.to_bytes((v.bit_length() + 7) // 8, "big")
    return enc_ctrl(ty, len(raw)) + raw


def enc_map(d: dict) -> bytes:
    out = enc_ctrl(7, len(d))
    for k, v in d.items():
        out += enc_utf8(k) + v
    return out


class Node:
    __slots__ = ("child", "record")

    def __init__(self):
        self.child = [None, None]
        self.record = None


def v4_mapped(a: int, b: int, c: int, d: int) -> int:
    return (0xFFFF << 32) | (a << 24) | (b << 16) | (c << 8) | d


MMDB_PREFIXES = [
    (v4_mapped(1, 2, 3, 0), 120,
     {"autonomous_system_number": 64500, "autonomous_system_organization": "China Telecom"}),
    (v4_mapped(203, 0, 113, 0), 120,
     {"autonomous_system_number": 64512, "autonomous_system_organization": "Acme Networks Ltd"}),
    (v4_mapped(8, 8, 8, 0), 120,
     {"autonomous_system_number": 15169, "autonomous_system_organization": "Google LLC"}),
]


def build_mmdb() -> bytes:
    root = Node()
    records = []
    for key, plen, fields in MMDB_PREFIXES:
        rec = enc_map({
            "autonomous_system_number": enc_uint(6, fields["autonomous_system_number"]),
            "autonomous_system_organization": enc_utf8(fields["autonomous_system_organization"]),
        })
        records.append(rec)
        node = root
        for i in range(plen):
            bit = (key >> (127 - i)) & 1
            if node.child[bit] is None:
                node.child[bit] = Node()
            node = node.child[bit]
        node.record = len(records) - 1

    # Index internal nodes (nodes with children) breadth-first.
    index = {}
    order = []
    queue = [root]
    while queue:
        node = queue.pop(0)
        if node.child[0] is None and node.child[1] is None:
            continue  # leaf record node: not a tree node
        index[id(node)] = len(order)
        order.append(node)
        for c in node.child:
            if c is not None:
                queue.append(c)
    node_count = len(order)

    data_section = bytearray()
    data_offsets = []
    for rec in records:
        data_offsets.append(len(data_section))
        data_section += rec

    def slot_value(child):
        if child is None:
            return node_count
        if child.child[0] is None and child.child[1] is None:
            return node_count + 16 + data_offsets[child.record]
        return index[id(child)]

    tree = bytearray()
    for node in order:
        left = slot_value(node.child[0])
        right = slot_value(node.child[1])
        packed = (left << 28) | right  # 28-bit records: one 56-bit stream
        tree += packed.to_bytes(7, "big")

    metadata = enc_map({
        "binary_format_major_version": enc_uint(5, 2),
        "binary_format_minor_version": enc_uint(5, 0),
        "build_epoch": enc_uint(6, 1700000000),
        "database_type": enc_utf8("GeoLite2-ASN"),
        "ip_version": enc_uint(5, 6),
        "node_count": enc_uint(6, node_count),
        "record_size": enc_uint(5, 28),
    })
    return bytes(tree) + b"\x00" * 16 + bytes(data_section) + b"\xab\xcd\xefMaxMind.com" + metadata


def main() -> None:
    out_dir = sys.argv[1] if len(sys.argv) > 1 else "."
    import os
    os.makedirs(out_dir, exist_ok=True)
    with open(os.path.join(out_dir, "ip2region.xdb"), "wb") as f:
        f.write(build_xdb())
    with open(os.path.join(out_dir, "geo_asn.mmdb"), "wb") as f:
        f.write(build_mmdb())
    print("wrote ip2region.xdb and geo_asn.mmdb to", out_dir)


if __name__ == "__main__":
    main()
