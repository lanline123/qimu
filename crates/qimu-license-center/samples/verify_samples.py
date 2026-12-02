#!/usr/bin/env python3
"""Verify the sample geo libraries from make_samples.py.

This reader is an independent transliteration of the parsing
logic in the center's src/geo.rs (same offset arithmetic, same
28-bit stream packing, same pointer rules). It exists so the
sample files and the algorithm can be checked for mutual
consistency without building the Rust binary; it is NOT a
substitute for testing against a real ip2region / GeoLite2 file.

    python3 make_samples.py /tmp/geo-samples
    python3 verify_samples.py /tmp/geo-samples
"""
import struct
import sys

# ---------------------------------------------------------------------------
# xdb reader (transliteration of geo.rs Xdb::lookup)
# ---------------------------------------------------------------------------

def xdb_lookup(data: bytes, ip: int):
    def u32le(off):
        return struct.unpack_from("<I", data, off)[0]

    def u16le(off):
        return struct.unpack_from("<H", data, off)[0]

    start_index_ptr = u32le(8)
    end_index_ptr = u32le(12)
    b0 = (ip >> 24) & 0xFF
    b1 = (ip >> 16) & 0xFF
    vec_off = 256 + (b0 * 256 + b1) * 4
    sptr = u32le(vec_off)
    eptr = end_index_ptr if (b0 * 256 + b1) == 65535 else u32le(vec_off + 4)
    if sptr < start_index_ptr or eptr > end_index_ptr or eptr <= sptr:
        return None
    count = (eptr - sptr) // 14
    lo, hi = 0, count
    while lo < hi:
        mid = (lo + hi) // 2
        off = sptr + mid * 14
        start = u32le(off)
        end = u32le(off + 4)
        if ip < start:
            hi = mid
        elif ip > end:
            lo = mid + 1
        else:
            data_len = u16le(off + 8)
            data_ptr = u32le(off + 10)
            return data[data_ptr:data_ptr + data_len].decode("utf-8")
    return None


# ---------------------------------------------------------------------------
# mmdb reader (transliteration of geo.rs Mmdb + decoder)
# ---------------------------------------------------------------------------

def decode_value(data: bytes, off: int, depth: int, data_base):
    if depth > 64:
        raise ValueError("too deep")
    ctrl = data[off]
    pos = off + 1
    ty = ctrl >> 5
    size_bits = ctrl & 0x1F
    if ty == 0:
        ty = data[pos] + 7
        pos += 1
    if ty == 1:  # pointer
        pclass = (size_bits >> 3) & 0x3
        base_bits = size_bits & 0x7
        if pclass == 0:
            value = (base_bits << 8) | data[pos]
            nxt = pos + 1
        elif pclass == 1:
            value = ((base_bits << 16) | (data[pos] << 8) | data[pos + 1]) + 2048
            nxt = pos + 2
        elif pclass == 2:
            value = ((base_bits << 24) | (data[pos] << 16) | (data[pos + 1] << 8) | data[pos + 2]) + 526336
            nxt = pos + 3
        else:
            value = struct.unpack_from(">I", data, pos)[0]
            nxt = pos + 4
        if data_base is None:
            raise ValueError("pointer without data base")
        resolved, _ = decode_value(data, data_base + value, depth + 1, data_base)
        return resolved, nxt
    if size_bits < 29:
        size, pos = size_bits, pos
    elif size_bits == 29:
        size, pos = 29 + data[pos], pos + 1
    elif size_bits == 30:
        size, pos = 285 + struct.unpack_from(">H", data, pos)[0], pos + 2
    else:
        size = 65821 + int.from_bytes(data[pos:pos + 3], "big")
        pos += 3
    if ty == 2:
        return data[pos:pos + size].decode("utf-8"), pos + size
    if ty == 3:
        return struct.unpack_from(">d", data, pos)[0], pos + 8
    if ty == 15:
        return struct.unpack_from(">f", data, pos)[0], pos + 4
    if ty == 4:
        return data[pos:pos + size], pos + size
    if ty in (5, 6, 9, 10):
        return int.from_bytes(data[pos:pos + size], "big"), pos + size
    if ty == 8:
        raw = data[pos:pos + size]
        return int.from_bytes(raw, "big", signed=True) if size == 4 else \
            int.from_bytes(raw, "big") - (1 << (8 * size)) if raw and raw[0] & 0x80 else \
            int.from_bytes(raw, "big"), pos + size
    if ty == 14:
        return size_bits != 0, pos
    if ty == 7:
        out = {}
        p = pos
        for _ in range(size):
            k, p = decode_value(data, p, depth + 1, data_base)
            v, p = decode_value(data, p, depth + 1, data_base)
            out[k] = v
        return out, p
    if ty == 11:
        out = []
        p = pos
        for _ in range(size):
            v, p = decode_value(data, p, depth + 1, data_base)
            out.append(v)
        return out, p
    raise ValueError(f"unknown type {ty}")


class Mmdb:
    def __init__(self, data: bytes):
        marker = b"\xab\xcd\xefMaxMind.com"
        meta_off = data.rfind(marker) + len(marker)
        meta, _ = decode_value(data, meta_off, 0, None)
        self.node_count = meta["node_count"]
        self.record_size = meta["record_size"]
        self.ip_version = meta["ip_version"]
        self.tree_size = self.node_count * self.record_size // 4
        self.data = data

    def read_node(self, node: int, right: bool) -> int:
        per = self.record_size // 4
        base = node * per
        buf = self.data[base:base + per]
        if self.record_size == 24:
            off = 3 if right else 0
            return (buf[off] << 16) | (buf[off + 1] << 8) | buf[off + 2]
        if self.record_size == 28:
            if right:
                return ((buf[3] & 0x0F) << 24) | (buf[4] << 16) | (buf[5] << 8) | buf[6]
            return (buf[0] << 20) | (buf[1] << 12) | (buf[2] << 4) | (buf[3] >> 4)
        off = 4 if right else 0
        return struct.unpack_from(">I", buf, off)[0]

    def lookup_asn(self, ip_str: str):
        parts = [int(x) for x in ip_str.split(".")]
        v4 = (parts[0] << 24) | (parts[1] << 16) | (parts[2] << 8) | parts[3]
        if self.ip_version == 4:
            key, nbits = v4, 32
            bits = [(key >> (31 - i)) & 1 for i in range(32)]
        else:
            mapped = (0xFFFF << 32) | v4
            bits = [(mapped >> (127 - i)) & 1 for i in range(128)]
        node = 0
        for bit in bits:
            if node >= self.node_count:
                break
            node = self.read_node(node, bit == 1)
        if node <= self.node_count:
            return None
        data_off = self.tree_size + (node - self.node_count)
        value, _ = decode_value(self.data, data_off, 0, self.tree_size + 16)
        return (str(value.get("autonomous_system_number", "")),
                value.get("autonomous_system_organization", ""))


def ip4(s: str) -> int:
    p = [int(x) for x in s.split(".")]
    return (p[0] << 24) | (p[1] << 16) | (p[2] << 8) | p[3]


def main() -> None:
    base = sys.argv[1] if len(sys.argv) > 1 else "."
    with open(f"{base}/ip2region.xdb", "rb") as f:
        xdb = f.read()
    with open(f"{base}/geo_asn.mmdb", "rb") as f:
        mmdb = Mmdb(f.read())

    checks = [
        ("xdb 1.2.3.4", xdb_lookup(xdb, ip4("1.2.3.4")), "中国|0|北京市|北京市|电信"),
        ("xdb 203.0.113.9", xdb_lookup(xdb, ip4("203.0.113.9")), "中国|0|上海市|上海市|联通"),
        ("xdb 8.8.8.8", xdb_lookup(xdb, ip4("8.8.8.8")), "美国|0|加利福尼亚州|山景城|谷歌"),
        ("xdb 9.9.9.9 (miss)", xdb_lookup(xdb, ip4("9.9.9.9")), None),
        ("mmdb 1.2.3.4", mmdb.lookup_asn("1.2.3.4"), ("64500", "China Telecom")),
        ("mmdb 203.0.113.9", mmdb.lookup_asn("203.0.113.9"), ("64512", "Acme Networks Ltd")),
        ("mmdb 8.8.8.8", mmdb.lookup_asn("8.8.8.8"), ("15169", "Google LLC")),
        ("mmdb 9.9.9.9 (miss)", mmdb.lookup_asn("9.9.9.9"), None),
    ]
    failed = 0
    for name, got, want in checks:
        ok = got == want
        failed += 0 if ok else 1
        print(f"{'PASS' if ok else 'FAIL'}  {name}: got={got!r} want={want!r}")
    print("metadata:", {"node_count": mmdb.node_count, "record_size": mmdb.record_size,
                        "ip_version": mmdb.ip_version, "tree_size": mmdb.tree_size})
    if failed:
        sys.exit(1)
    print("all sample checks passed")


if __name__ == "__main__":
    main()
