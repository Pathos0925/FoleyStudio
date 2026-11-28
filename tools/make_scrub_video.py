#!/usr/bin/env python3
"""Make a video that scrubs instantly, from rendered frames or from another video.

    python make_scrub_video.py  path/to/frames_folder  --fps 60
    python make_scrub_video.py  some_video.mp4

Ordinary video stores most frames as changes from earlier ones, so showing an arbitrary
frame means decoding a run of frames first - that is the lag when scrubbing, worst going
backwards. This writes an MP4 in which *every* frame is a keyframe: any frame can be shown
on its own, so stepping is immediate in both directions, in the FoleyRec app and in the cue
editor. Timing is untouched: frame N of the result is frame N of the source.

Needs ffmpeg on the PATH.
"""

import argparse
import os
import re
import shutil
import subprocess
import sys

IMAGE_EXTENSIONS = {".png", ".jpg", ".jpeg", ".tif", ".tiff", ".bmp", ".exr", ".webp"}
NUMBERED = re.compile(r"^(.*?)(\d+)(\.[A-Za-z0-9]+)$")


def find_sequence(folder):
    """The largest run of numbered images in `folder`.

    Returns (ffmpeg pattern, first number, frame count). Raises ValueError with a message for
    the user if there is none or it has a gap.
    """
    runs = {}
    for name in os.listdir(folder):
        match = NUMBERED.match(name)
        if match and match.group(3).lower() in IMAGE_EXTENSIONS:
            prefix, digits, ext = match.groups()
            # Zero-padded names (frame_0001) have a fixed width; unpadded ones (frame_1) do not.
            width = len(digits) if digits.startswith("0") and len(digits) > 1 else 0
            runs.setdefault((prefix, width, ext), []).append((int(digits), len(digits)))
    if not runs:
        raise ValueError("No numbered image files (like frame_0001.png) in %s" % folder)

    # Unpadded names of different lengths (9, 10) belong together; padded ones must share a width.
    merged = {}
    for (prefix, width, ext), items in runs.items():
        widths = {w for _, w in items}
        key = (prefix, width if len(widths) == 1 and width else 0, ext)
        merged.setdefault(key, []).extend(n for n, _ in items)
    (prefix, width, ext), numbers = max(merged.items(), key=lambda item: len(item[1]))
    numbers.sort()

    first = numbers[0]
    for expected, actual in enumerate(numbers, start=first):
        if actual != expected:
            raise ValueError("Frame %d is missing (the sequence goes %d ... %d then jumps to %d). "
                             "A gap would shift every later frame." % (expected, first, expected - 1, actual))
    pattern = "%s%%0%dd%s" % (prefix.replace("%", "%%"), width, ext) if width else "%s%%d%s" % (prefix.replace("%", "%%"), ext)
    return os.path.join(folder, pattern), first, len(numbers)


def main():
    parser = argparse.ArgumentParser(description="Make an instantly-scrubbable (all-keyframe) MP4 for FoleyRec.")
    parser.add_argument("source", help="folder of numbered frames, or a video file")
    parser.add_argument("-o", "--output", help="where to write the MP4 (default: next to the source, named <source>_scrub.mp4)")
    parser.add_argument("--fps", type=float, help="frame rate of the frames (required for a folder; ignored for a video)")
    parser.add_argument("--height", type=int, default=720, help="scale down to this height if the source is taller (default 720; 0 keeps the size)")
    parser.add_argument("--quality", type=int, default=20, help="x264 CRF: lower is better and bigger (default 20)")
    args = parser.parse_args()

    if not shutil.which("ffmpeg"):
        sys.exit("ffmpeg was not found. Install it and make sure it is on the PATH.")

    source = os.path.abspath(args.source.rstrip("\\/"))
    command = ["ffmpeg", "-hide_banner", "-loglevel", "error", "-stats", "-y"]
    first_frame = None
    frames = None
    if os.path.isdir(source):
        try:
            pattern, first_frame, frames = find_sequence(source)
        except ValueError as problem:
            sys.exit(str(problem))
        fps = args.fps
        if not fps:
            if not sys.stdin.isatty():
                sys.exit("Give the frame rate of these frames with --fps (the one set in Blender's Output properties).")
            try:
                fps = float(input("Frame rate of these %d frames (as set in Blender, e.g. 24, 30, 60): " % frames))
            except ValueError:
                sys.exit("That is not a number.")
        if not 1 <= fps <= 480:
            sys.exit("Frame rate must be between 1 and 480.")
        command += ["-framerate", repr(fps) if fps != int(fps) else str(int(fps)), "-start_number", str(first_frame), "-i", pattern]
    elif os.path.isfile(source):
        command += ["-i", source, "-c:a", "aac", "-b:a", "192k"]
    else:
        sys.exit("Not found: %s" % source)

    output = os.path.abspath(args.output) if args.output else os.path.splitext(source)[0] + "_scrub.mp4"
    if os.path.abspath(output) == source:
        sys.exit("The output would overwrite the source. Choose another name with -o.")
    os.makedirs(os.path.dirname(output), exist_ok=True)

    filters = []
    if args.height > 0:
        filters.append("scale=-2:'min(%d,ih)'" % args.height)
    filters.append("format=yuv420p")
    command += [
        "-vf", ",".join(filters),
        "-c:v", "libx264", "-preset", "veryfast", "-crf", str(args.quality),
        "-g", "1", "-bf", "0",          # every frame a keyframe, nothing predicted from the future
        "-movflags", "+faststart",
        output,
    ]

    print("Writing %s" % output)
    result = subprocess.run(command)
    if result.returncode != 0:
        sys.exit("ffmpeg failed (exit code %d)." % result.returncode)

    size_mb = os.path.getsize(output) / 1e6
    if frames:
        print("Done: %d frames at %g fps = %.1f s, %.0f MB." % (frames, fps, frames / fps, size_mb))
        print("In Blender, import the FoleyRec export with \"Video Starts at Frame\" = %d (the number of the first frame used)." % first_frame)
    else:
        print("Done: %.0f MB." % size_mb)
    print("Load this file in the FoleyRec app and in the cue editor instead of the original video.")


if __name__ == "__main__":
    main()
