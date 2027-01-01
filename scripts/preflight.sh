#!/bin/sh
set -eu

git log -1 --format='Tested commit %H tree %T'
./scripts/verify.sh quick
python3 scripts/test_pipeline.py -v
MARYPORT_GUI_ROOT="$PWD" node --test tools/gui-checks/installation.unit.mjs
