#!/bin/sh
# Deletes everything that is created by building (Linux and macOS). The next build takes longer.
# Settings, the catalog and website/owner.json stay.
set -eu
root=$(cd "$(dirname "$0")" && pwd)
# target also contains the finished website and the photos for its screenshots, dist the installers.
for folder in target dist experiments/mask-models/target website/__pycache__ packaging/__pycache__ packaging/linux/__pycache__; do
    if [ -e "$root/$folder" ] || [ -L "$root/$folder" ]; then
        echo "Deleting $folder"
        rm -rf "${root:?}/$folder"
    fi
done
echo "Done."
