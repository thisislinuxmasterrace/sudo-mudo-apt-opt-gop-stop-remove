"""write a unique fixture marker and count its raw occurrences."""

import argparse
import hashlib
import mmap


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("action", choices=("write", "count"))
    parser.add_argument("label")
    parser.add_argument("path")
    args = parser.parse_args()
    marker = hashlib.sha256(b"mudo fs matrix\0" + args.label.encode("ascii")).digest()
    if args.action == "write":
        with open(args.path, "xb") as file:
            file.write(marker * 32768)
        return
    count = 0
    with open(args.path, "rb") as file, mmap.mmap(file.fileno(), 0, access=mmap.ACCESS_READ) as image:
        offset = image.find(marker)
        while offset != -1:
            count += 1
            offset = image.find(marker, offset + len(marker))
    print(count)


if __name__ == "__main__":
    main()
