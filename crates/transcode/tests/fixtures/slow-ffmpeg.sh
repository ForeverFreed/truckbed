#!/bin/sh
# Stands in for ffmpeg in tests of the encoding speed: takes any arguments, writes no media,
# and reports half of realtime as its progress until it is killed.
while :; do
    echo "speed=0.5x"
    sleep 0.05
done
