# shellcheck shell=bash
# What the tests of the shell and of the gate both use.

shell() { timeout 10 speshell "$@"; }

# Types through a fresh virtual keyboard once the compositor has bound it.
keys() { wtype -k Shift_L -s 400 -k Shift_L -s 150 "$@" -s 300; }

# Saves what a window draws as /out/NAME.png.
snap() { [[ $(shell msg snap "$1" "/out/$2.png") == *" saved"* ]]; }

# Fails, saying why, when two pictures are the same.
differ() {
    python -c '
import sys
from PIL import Image, ImageChops
a, b = (Image.open(path).convert("RGB") for path in sys.argv[1:3])
if not ImageChops.difference(a, b).getbbox():
    sys.exit(sys.argv[3])
' "$@"
}
