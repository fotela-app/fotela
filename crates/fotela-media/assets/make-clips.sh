#!/usr/bin/env bash
# Rebuilds the synthetic video clips in this folder (see README.md).
# Made on macOS 27.2.1 with Homebrew's ffmpeg 9.1 (libx264, libx265, libvpx).
# Run from this folder: ./make-clips.sh
set -euo pipefail

ff() { ffmpeg -hide_banner -loglevel error -y "$@"; }
plain=(-an -map_metadata -1 -fflags +bitexact -flags:v +bitexact)

# Grey for the first half second, then four quarters: blue top left, red top
# right, yellow bottom left, green bottom right (the colours of the HEIC and
# DNG test pictures).
quarters="r='if(lt(T,0.5),128,if(lt(Y,H/2),if(lt(X,W/2),16,224),if(lt(X,W/2),224,16)))'"
quarters+=":g='if(lt(T,0.5),128,if(lt(Y,H/2),16,if(lt(X,W/2),224,192)))'"
quarters+=":b='if(lt(T,0.5),128,if(lt(Y,H/2),if(lt(X,W/2),224,16),16))'"

# The known clip: 64 x 96 upright, stored turned a quarter clockwise as
# 96 x 64, with a display matrix that turns it back. One keyframe, so a
# decoder that seeks only to keyframes returns the grey first frame.
ff -f lavfi -i "nullsrc=s=64x96:r=30:d=3,format=gbrp,geq=$quarters,transpose=1,format=yuv420p" \
   -c:v libx264 -preset veryslow -crf 18 -g 300 -bf 0 "${plain[@]}" stored.mov
ff -display_rotation 90 -i stored.mov -c copy -map_metadata -1 -fflags +bitexact quarters-sideways.mov
rm stored.mov

# One second long: orange from 0.25 s to 0.75 s, grey before and after.
ff -f lavfi -i "nullsrc=s=64x48:r=30:d=1,format=gbrp,geq=r='if(between(T,0.25,0.75),224,128)':g='128':b='if(between(T,0.25,0.75),16,128)',format=yuv420p" \
   -c:v libx264 -crf 18 -g 300 -bf 0 "${plain[@]}" one-second.mp4

# Tagged as HLG (BT.2020, ARIB STD-B67) like an HDR phone video; the pixels
# are the ordinary quarters.
ff -f lavfi -i "nullsrc=s=64x48:r=30:d=2,format=gbrp,geq=$quarters,format=yuv420p,setparams=color_primaries=bt2020:color_trc=arib-std-b67:colorspace=bt2020nc" \
   -c:v libx264 -crf 18 -g 300 -bf 0 "${plain[@]}" hlg.mp4

# One clip per codec the bundled decoder is built for, 3 s of the quarters.
ff -f lavfi -i "nullsrc=s=64x48:r=30:d=3,format=gbrp,geq=$quarters,format=yuv420p" \
   -c:v libx265 -x265-params log-level=error:keyint=300 -crf 18 -tag:v hvc1 "${plain[@]}" hevc.mp4
ff -f lavfi -i "nullsrc=s=64x48:r=10:d=3,format=gbrp,geq=$quarters,format=yuvj420p" \
   -c:v mjpeg -q:v 3 "${plain[@]}" mjpeg.avi
ff -f lavfi -i "nullsrc=s=64x48:r=10:d=3,format=gbrp,geq=$quarters,format=yuv420p" \
   -c:v mpeg4 -q:v 3 -g 300 "${plain[@]}" mpeg4.avi
ff -f lavfi -i "nullsrc=s=128x96:r=10:d=3,format=gbrp,geq=$quarters,format=yuv420p" \
   -c:v h263 -q:v 3 -g 300 "${plain[@]}" h263.3gp
ff -f lavfi -i "nullsrc=s=64x48:r=10:d=3,format=gbrp,geq=$quarters,format=yuv420p" \
   -c:v libvpx-vp9 -crf 20 -b:v 0 -g 300 "${plain[@]}" vp9.webm

# The known clip with its index in front, so that it can be read from its
# beginning without going back.
ff -i quarters-sideways.mov -c copy -map_metadata -1 -fflags +bitexact -movflags +faststart quarters-sideways-front.mov

# What the index of a video can have in it that the clips above have not: sound
# between the pictures, pictures out of order, several key frames, and a
# beginning that was cut off (an edit list). Every picture is another one.
ff -f lavfi -i "testsrc2=s=64x48:r=30:d=5" -f lavfi -i "sine=frequency=440:sample_rate=8000:d=5" \
   -c:v libx264 -crf 30 -g 24 -bf 3 -pix_fmt yuv420p -c:a aac -b:a 8k -map_metadata -1 -fflags +bitexact -flags:v +bitexact -flags:a +bitexact whole.mp4
ff -ss 1.3 -i whole.mp4 -c copy -map_metadata -1 -fflags +bitexact trimmed.mp4
ff -i whole.mp4 -an -c copy -map_metadata -1 -fflags +bitexact -movflags frag_keyframe+empty_moov fragments.mp4
rm whole.mp4

# HEVC as an iPhone writes it: pictures that are shown before a later key frame
# but need the ones before it, marked as if they did not (RADL, types 6 and 7,
# where x265 rightly writes RASL, 8 and 9). A decoder that begins at that key
# frame then finds something missing in a whole file.
ff -f lavfi -i "testsrc2=s=64x48:r=30:d=3,format=yuv420p" \
   -c:v libx265 -x265-params log-level=error:open-gop=1:keyint=24:min-keyint=24:bframes=4:scenecut=0 -crf 30 -tag:v hvc1 "${plain[@]}" leading.mov
python3 - leading.mov <<'PY'
import json, subprocess, sys
name = sys.argv[1]
data = bytearray(open(name, "rb").read())
asked = ["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries", "packet=pos,size", "-of", "json", name]
marked = 0
for packet in json.loads(subprocess.check_output(asked))["packets"]:
    at = int(packet["pos"])
    end = at + int(packet["size"])
    while at < end:
        kind = data[at + 4] >> 1 & 63
        if kind in (8, 9):
            data[at + 4] = data[at + 4] & 0x81 | kind - 2 << 1
            marked += 1
        at += 4 + int.from_bytes(data[at : at + 4], "big")
assert marked > 0
open(name, "wb").write(data)
PY
