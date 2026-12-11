"""Validate the structure and build identity of a packaged macOS release."""
import os
import plistlib
import stat
import struct
import zipfile


LIMIT = 256 * 1024 * 1024
DIRECTORY_LIMIT = 64 * 1024
CONTENTS = "Zack.app/Contents/"
# The licence and third-party notices that travel with every desktop archive.
NOTICES = ("LICENSE", "THIRD_PARTY_NOTICES.txt", "OFL-GeistMono.txt", "OFL-InstrumentSans.txt")
FILES = {
    CONTENTS + "Info.plist",
    CONTENTS + "MacOS/zack-desktop",
    CONTENTS + "Resources/Zack.icns",
    *(CONTENTS + "Resources/" + name for name in NOTICES),
    CONTENTS + "_CodeSignature/CodeResources",
}
DIRS = {"Zack.app/", CONTENTS, *(CONTENTS + part + "/" for part in ("MacOS", "Resources", "_CodeSignature"))}


def open_bounded_zip(source):
    # We package a single-disk ZIP with no comment. Rule out the ZIP64
    # locator explicitly because zipfile otherwise trusts its replacement offsets.
    end = source.seek(0, os.SEEK_END)
    if end < 22 or end > LIMIT:
        raise ValueError("invalid ZIP size")
    source.seek(-22, os.SEEK_END)
    signature, disk, directory_disk, here, total, size, offset, comment = struct.unpack(
        "<4s4H2IH", source.read(22)
    )
    if (signature != b"PK\x05\x06" or disk or directory_disk or comment
            or here != total or not 0 < total <= len(FILES | DIRS)
            or not 0 < size <= DIRECTORY_LIMIT or offset + size != end - 22):
        raise ValueError("invalid or oversized ZIP directory")
    if end >= 42:
        source.seek(-42, os.SEEK_END)
        if source.read(4) == b"PK\x06\x07":
            raise ValueError("ZIP64 archives are not supported")
    return zipfile.ZipFile(source)


def validate_archive(path, identity):
    try:
        with path.open("rb") as source, open_bounded_zip(source) as archive:
            members = archive.infolist()
            if (len(members) != len({item.filename for item in members})
                    or {item.filename for item in members if not item.is_dir()} != FILES
                    or any(item.filename not in FILES | DIRS for item in members)
                    or any(stat.S_ISLNK(item.external_attr >> 16) for item in members)
                    or sum(item.file_size for item in members) > 2 * LIMIT
                    or archive.getinfo(CONTENTS + "Info.plist").file_size > 64 * 1024):
                raise ValueError("unexpected bundle members")
            info = plistlib.loads(archive.read(CONTENTS + "Info.plist"))
            if any(info.get(field) != value for field, value in identity.items()):
                raise ValueError("wrong bundle version, commit or run")
            binary = archive.getinfo(CONTENTS + "MacOS/zack-desktop")
            if not (binary.external_attr >> 16) & 0o111:
                raise ValueError("bundle binary is not executable")
            with archive.open(binary) as executable:
                magic, count = struct.unpack(">II", executable.read(8))
                if (magic, count) != (0xCAFEBABE, 2):
                    raise ValueError("not a two-slice universal binary")
                slices = [struct.unpack(">IIIII", executable.read(20)) for _ in range(count)]
                if {cpu for cpu, *_ in slices} != {0x01000007, 0x0100000C}:
                    raise ValueError("missing Intel or ARM64 slice")
                end = 8 + count * 20
                for cpu, _, offset, size, _ in sorted(slices, key=lambda slice_: slice_[2]):
                    if offset < end or size < 32 or offset + size > binary.file_size:
                        raise ValueError("invalid Mach-O slice range")
                    end = offset + size
                    executable.seek(offset)
                    magic, thin_cpu, _, kind = struct.unpack("<IIII", executable.read(16))
                    if (magic, thin_cpu, kind) != (0xFEEDFACF, cpu, 2):
                        raise ValueError("invalid Mach-O executable slice")
            if archive.testzip() is not None:
                raise ValueError("invalid archive checksum")
    except (ValueError, KeyError, TypeError, struct.error, zipfile.BadZipFile) as error:
        raise SystemExit(f"Invalid macOS release bundle: {error}") from None
