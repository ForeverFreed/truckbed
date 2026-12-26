#!/bin/sh
# Stands in for ffmpeg in tests of which encoders run: adds its process id and the first
# segment it was asked for to `runs` in the conversion folder (it is started in
# session-<id>/<rendition>/), writes no media, and runs until it is killed. While there is a
# file `finish` beside `runs`, it ends well at once, as if the rest of the video was done.
while [ "$1" != -start_number ]; do shift; done
echo "$$ $2" >> ../../runs
[ -e ../../finish ] && exit 0
exec sleep 86400
