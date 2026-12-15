#!/usr/bin/env bash
# Rebuilds every MacBot runtime asset from source.
#
#   design/robot/build.sh            model + textures + three.js bundle
#   design/robot/build.sh --render   ...plus Cycles preview renders
#
# Needs: Blender 4.x (with python3-numpy for the glTF exporter), Node 18+,
# Python 3 with Pillow. The dev tools (gltf-transform, esbuild, three) are
# installed into a throwaway folder; none of them is a runtime dependency.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
TOOLS="${MACBOT_TOOLS:-${TMPDIR:-/tmp}/macbot-tools}"

mkdir -p "$TOOLS"
if [ ! -x "$TOOLS/node_modules/.bin/gltf-transform" ]; then
  (cd "$TOOLS" && npm init -y >/dev/null && npm i --no-audit --no-fund @gltf-transform/cli@4 esbuild three@0.170.0 >/dev/null)
fi

# 1. Visor expression textures, rendered from brand/robot/faces.js.
node "$HERE/render_faces.cjs"
python3 - "$HERE" <<'PY'
import sys
from PIL import Image
d = sys.argv[1] + '/textures'
Image.open(d + '/face-happy.png').resize((384, 256), Image.LANCZOS).save(d + '/face-happy-384.png', optimize=True)
# small expression chips for the app's MacBot profile screen
import glob, os
out = sys.argv[1] + '/../../brand/robot/faces'
os.makedirs(out, exist_ok=True)
for p in glob.glob(d + '/face-*.png'):
    if '-384' not in p:
        Image.open(p).resize((144, 96), Image.LANCZOS).save(os.path.join(out, os.path.basename(p)), optimize=True)
PY

# 2. Model + animation clips → design/robot/macbot.blend + macbot.raw.glb
blender -b --python "$HERE/build_macbot.py" -- "$@"

# 3. Weld + meshopt-compress → brand/robot/macbot.glb
"$TOOLS/node_modules/.bin/gltf-transform" weld "$HERE/macbot.raw.glb" "$TOOLS/welded.glb"
"$TOOLS/node_modules/.bin/gltf-transform" meshopt "$TOOLS/welded.glb" "$ROOT/brand/robot/macbot.glb"

# 4. The three.js subset the robot component imports.
cp "$HERE/tools/three-entry.js" "$TOOLS/three-entry.js"
"$TOOLS/node_modules/.bin/esbuild" "$TOOLS/three-entry.js" --bundle --minify --format=esm \
  --legal-comments=eof --outfile="$ROOT/brand/robot/three.bundle.js"

ls -la "$ROOT/brand/robot"
