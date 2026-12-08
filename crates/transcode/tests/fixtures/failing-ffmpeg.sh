#!/bin/sh
# Stands in for ffmpeg in tests of failed conversions: takes any arguments, says why it
# can't convert, and fails at once.
echo "frame=    0 fps=0.0 q=0.0 size=       0kB" >&2
echo "Error opening input file: Invalid data found when processing input" >&2
exit 1
