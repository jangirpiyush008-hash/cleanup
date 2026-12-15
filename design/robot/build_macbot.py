# MacBot — Mac Cleaner robot mascot, built procedurally in Blender.
#
#   blender -b --python design/robot/build_macbot.py -- [--render]
#
# Produces (paths relative to the repo root):
#   design/robot/macbot.blend          editable source scene
#   brand/robot/macbot.glb             runtime model (app + website)
#   design/robot/previews/*.png        turnaround renders (with --render)
#
# Proportions follow the reference sheet: overall height 1.0 (nozzle tip
# to crown, antenna excluded), width ≈ 0.85 across the hands, depth ≈ 0.6.
# Blender is Z-up with the robot facing -Y; the glTF exporter converts to
# Y-up facing +Z, which is what three.js expects.
#
# Every part is its own named object so the runtime can animate it:
#   MacBot > Rig > Torso > {Neck, Head > {Visor, VisorRim, Ear.L/R,
#   EarRing.L/R, EarCap.L/R, Antenna > AntennaTip}, Badge, BadgeM,
#   Thruster > {ThrusterRing, Nozzle, Flame}, Shoulder.L/R > UpperArm.L/R >
#   Elbow.L/R > Forearm.L/R > Hand.L/R}
#
# Animation clips are authored as NLA tracks with one name per clip, which
# the glTF exporter merges into one glTF animation per clip.

import bpy
import bmesh
import math
import os
import sys
from mathutils import Vector, Matrix, Euler

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..'))
DESIGN = os.path.join(ROOT, 'design', 'robot')
BRAND = os.path.join(ROOT, 'brand', 'robot')
ARGS = sys.argv[sys.argv.index('--') + 1:] if '--' in sys.argv else []

# ─── scene reset ────────────────────────────────────────────────────
bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
scene.render.fps = 30

# ─── materials (reference palette) ──────────────────────────────────
def hex_rgb(h):
    h = h.lstrip('#')
    c = [int(h[i:i + 2], 16) / 255 for i in (0, 2, 4)]
    # sRGB → linear
    return [((x + 0.055) / 1.055) ** 2.4 if x > 0.04045 else x / 12.92 for x in c] + [1.0]

def material(name, base, rough=0.4, metal=0.0, emit=None, emit_strength=0.0, coat=0.0, alpha=1.0, image=None):
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    p = m.node_tree.nodes['Principled BSDF']
    p.inputs['Base Color'].default_value = hex_rgb(base)
    p.inputs['Roughness'].default_value = rough
    p.inputs['Metallic'].default_value = metal
    if 'Coat Weight' in p.inputs:
        p.inputs['Coat Weight'].default_value = coat
        p.inputs['Coat Roughness'].default_value = 0.08
    if emit:
        p.inputs['Emission Color'].default_value = hex_rgb(emit)
        p.inputs['Emission Strength'].default_value = emit_strength
    if image:
        tex = m.node_tree.nodes.new('ShaderNodeTexImage')
        tex.image = bpy.data.images.load(image)
        tex.image.pack()
        m.node_tree.links.new(tex.outputs['Color'], p.inputs['Emission Color'])
        p.inputs['Emission Strength'].default_value = emit_strength or 2.0
    if alpha < 1.0:
        p.inputs['Alpha'].default_value = alpha
        m.blend_method = 'BLEND'
    return m

M = {
    'shell': material('Shell', '#F6F6F4', rough=0.32, coat=0.7),            # #FFFFFF primary shell
    'trim': material('Trim', '#E5E7EB', rough=0.22, metal=0.85),            # #E5E7EB secondary / metal trim
    'joint': material('Joint', '#1F1F23', rough=0.42, metal=0.35),          # #1F1F23 face / joints
    'glass': material('VisorGlass', '#0B0B0F', rough=0.05, coat=1.0,        # #0B0B0F screen black
                      image=os.path.join(DESIGN, 'textures', 'face-happy-384.png'), emit_strength=2.2),
    'screen': material('Screen', '#0B0B0F', rough=0.08, coat=1.0),
    'amber': material('Amber', '#FF8A00', rough=0.3, emit='#FF8A00', emit_strength=1.6),   # brand amber
    'glow': material('Glow', '#FFC67A', rough=0.5, emit='#FFC67A', emit_strength=2.0, alpha=0.85),  # glow light
}

# ─── geometry helpers ───────────────────────────────────────────────
def sgnpow(v, e):
    return math.copysign(abs(v) ** e, v)

def superellipsoid_bm(a, b, c, p=2.5, segs=48, rings=32, warp=None):
    """Rounded solid: a UV sphere pushed toward a p-norm 'rounded box'."""
    bm = bmesh.new()
    bmesh.ops.create_uvsphere(bm, u_segments=segs, v_segments=rings, radius=1.0)
    for v in bm.verts:
        x, y, z = v.co
        n = (abs(x) ** p + abs(y) ** p + abs(z) ** p) ** (1.0 / p)
        if n > 0:
            x, y, z = x / n, y / n, z / n
        co = Vector((x * a, y * b, z * c))
        if warp:
            co = warp(co)
        v.co = co
    return bm

def cylinder_bm(r1, r2, depth, segs=40):
    """r1 = bottom radius, r2 = top radius."""
    bm = bmesh.new()
    bmesh.ops.create_cone(bm, cap_ends=True, cap_tris=False, segments=segs, radius1=r1, radius2=r2, depth=depth)
    return bm

def torus_bm(R, r, segs=64, csegs=16):
    bm = bmesh.new()
    rows = []
    for i in range(segs):
        u = 2 * math.pi * i / segs
        row = []
        for j in range(csegs):
            w = 2 * math.pi * j / csegs
            row.append(bm.verts.new(((R + r * math.cos(w)) * math.cos(u), (R + r * math.cos(w)) * math.sin(u), r * math.sin(w))))
        rows.append(row)
    for i in range(segs):
        for j in range(csegs):
            a, b2 = rows[i][j], rows[(i + 1) % segs][j]
            c2, d = rows[(i + 1) % segs][(j + 1) % csegs], rows[i][(j + 1) % csegs]
            bm.faces.new((a, b2, c2, d))
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    return bm

def transform_bm(bm, mat):
    bmesh.ops.transform(bm, matrix=mat, verts=bm.verts)
    return bm

def bm_merge(*bms):
    """Join several bmeshes; returns (bm, per-source face material index)."""
    out = bmesh.new()
    for idx, src in enumerate(bms):
        me = bpy.data.meshes.new('tmp')
        src.to_mesh(me)
        for poly in me.polygons:
            poly.material_index = idx
        out.from_mesh(me)
        bpy.data.meshes.remove(me)
    return out

PIVOTS = {}

def make_obj(name, bm, pivot, parent=None, mats=('shell',), smooth=True, uv=None):
    """Create an object whose origin is `pivot` (world coords, rest pose)."""
    pivot = Vector(pivot)
    me = bpy.data.meshes.new(name)
    transform_bm(bm, Matrix.Translation(-pivot))
    bm.to_mesh(me)
    bm.free()
    for poly in me.polygons:
        poly.use_smooth = smooth
    if hasattr(me, 'use_auto_smooth'):          # Blender ≤ 4.0
        me.use_auto_smooth = True
        me.auto_smooth_angle = math.radians(50)
    for m in mats:
        me.materials.append(M[m])
    if uv:
        uv(me, pivot)
    ob = bpy.data.objects.new(name, me)
    bpy.context.collection.objects.link(ob)
    PIVOTS[name] = pivot
    attach(ob, pivot, parent)
    return ob

def make_empty(name, pivot, parent=None):
    ob = bpy.data.objects.new(name, None)
    ob.empty_display_size = 0.05
    bpy.context.collection.objects.link(ob)
    PIVOTS[name] = Vector(pivot)
    attach(ob, Vector(pivot), parent)
    return ob

def attach(ob, pivot, parent):
    if parent is not None:
        ob.parent = parent
        ob.location = pivot - PIVOTS[parent.name]
    else:
        ob.location = pivot

def surface_z_front(a, b, c, p, x, z):
    """y of the front (-Y) surface of a centred superellipsoid at (x, z)."""
    t = 1 - abs(x / a) ** p - abs(z / c) ** p
    return -b * max(t, 0) ** (1 / p)

# ─── dimensions (Blender units, overall height 1.0) ────────────────
HEAD_C = Vector((0, 0.0, 0.745))
HEAD_A, HEAD_B, HEAD_C_ = 0.30, 0.265, 0.235      # half width / depth / height
HEAD_P = 2.45

TORSO_C = Vector((0, 0.0, 0.335))
TORSO_A, TORSO_B, TORSO_C_ = 0.185, 0.165, 0.175
TORSO_P = 2.35

# ─── root / rig ─────────────────────────────────────────────────────
root = make_empty('MacBot', (0, 0, 0))
rig = make_empty('Rig', (0, 0, 0.30), root)

# Torso: rounded, broad at the chest, tapering into the thruster.
def torso_warp(co):
    dz = (co.z) / TORSO_C_
    k = 1.0 - 0.22 * max(0.0, -dz) ** 1.4 + 0.05 * max(0.0, dz)
    return Vector((co.x * k, co.y * k, co.z))
bm = superellipsoid_bm(TORSO_A, TORSO_B, TORSO_C_, TORSO_P, 56, 36, torso_warp)
transform_bm(bm, Matrix.Translation(TORSO_C))
torso = make_obj('Torso', bm, TORSO_C, rig)

# Waist seam: a thin dark band where the chest plate meets the lower shell.
bm = torus_bm(0.172, 0.006, 72, 8)
transform_bm(bm, Matrix.Diagonal((1.0, 0.92, 1.0, 1.0)) @ Matrix.Identity(4))
transform_bm(bm, Matrix.Translation((0, 0, TORSO_C.z - 0.065)))
make_obj('WaistSeam', bm, TORSO_C, torso, mats=('joint',))

# Neck
bm = cylinder_bm(0.075, 0.085, 0.09, 40)
transform_bm(bm, Matrix.Translation((0, 0, 0.525)))
make_obj('Neck', bm, (0, 0, 0.525), torso, mats=('joint',))

# ─── head ───────────────────────────────────────────────────────────
def head_warp(co):
    # Slightly fuller at the back and crown, a touch narrower at the chin.
    dz = co.z / HEAD_C_
    k = 1.0 + 0.04 * dz
    y = co.y * (1.06 if co.y > 0 else 1.0)
    return Vector((co.x * k, y, co.z))
bm = superellipsoid_bm(HEAD_A, HEAD_B, HEAD_C_, HEAD_P, 64, 44, head_warp)
transform_bm(bm, Matrix.Translation(HEAD_C))
head = make_obj('Head', bm, (0, 0, 0.53), torso)

# Visor: a rounded-rectangle patch conformed to the face, with a metal rim.
VIS_W, VIS_H, VIS_CZ = 0.242, 0.161, -0.004    # half sizes, centre offset from head centre
VIS_E = 4.2                                    # rounded-rect superellipse exponent

def face_patch(w, h, cz, offset, rings=18, segs=96):
    bm = bmesh.new()
    centre = None
    grid = []
    for i in range(1, rings + 1):
        r = i / rings
        row = []
        for j in range(segs):
            th = 2 * math.pi * j / segs
            x = w * r * sgnpow(math.cos(th), 2 / VIS_E)
            z = cz + h * r * sgnpow(math.sin(th), 2 / VIS_E)
            # conform to the head surface (in head-centred coords, pre-warp)
            y = surface_z_front(HEAD_A * (1 + 0.04 * z / HEAD_C_), HEAD_B, HEAD_C_, HEAD_P, x, z) - offset
            row.append(bm.verts.new((x, y, z)))
        grid.append(row)
    yc = surface_z_front(HEAD_A, HEAD_B, HEAD_C_, HEAD_P, 0, cz) - offset
    centre = bm.verts.new((0, yc, cz))
    for j in range(segs):
        bm.faces.new((centre, grid[0][j], grid[0][(j + 1) % segs]))
    for i in range(rings - 1):
        for j in range(segs):
            bm.faces.new((grid[i][j], grid[i + 1][j], grid[i + 1][(j + 1) % segs], grid[i][(j + 1) % segs]))
    bm.normal_update()
    # Make sure faces look forward (-Y).
    if sum(f.normal.y for f in bm.faces) > 0:
        bmesh.ops.reverse_faces(bm, faces=bm.faces)
    transform_bm(bm, Matrix.Translation(HEAD_C))
    return bm

def planar_uv(w, h, cz):
    def apply(me, pivot):
        uvl = me.uv_layers.new(name='UVMap')
        for loop in me.loops:
            co = me.vertices[loop.vertex_index].co + pivot - HEAD_C
            uvl.data[loop.index].uv = (co.x / (2 * w) + 0.5, (co.z - cz) / (2 * h) + 0.5)
    return apply

bm = face_patch(VIS_W + 0.018, VIS_H + 0.018, VIS_CZ, 0.004)
make_obj('VisorRim', bm, (0, 0, 0.53), head, mats=('trim',))
bm = face_patch(VIS_W, VIS_H, VIS_CZ, 0.011)
visor = make_obj('Visor', bm, (0, 0, 0.53), head, mats=('glass',), uv=planar_uv(VIS_W, VIS_H, VIS_CZ))

# Ears: metal puck + glowing amber ring + dark glass cap, both sides.
EAR_Z = HEAD_C.z - 0.01
for side, sx in (('L', 1), ('R', -1)):
    ex = sx * (HEAD_A + 0.012)
    bm = superellipsoid_bm(0.05, 0.112, 0.112, 3.2, 48, 24)
    transform_bm(bm, Matrix.Translation((ex, 0.0, EAR_Z)))
    ear = make_obj(f'Ear.{side}', bm, (ex, 0, EAR_Z), head, mats=('trim',))
    bm = torus_bm(0.078, 0.0135, 64, 14)
    transform_bm(bm, Matrix.Rotation(math.radians(90), 4, 'Y'))
    transform_bm(bm, Matrix.Translation((ex + sx * 0.043, 0, EAR_Z)))
    make_obj(f'EarRing.{side}', bm, (ex, 0, EAR_Z), ear, mats=('amber',))
    bm = superellipsoid_bm(0.012, 0.066, 0.066, 2.0, 40, 16)
    transform_bm(bm, Matrix.Translation((ex + sx * 0.042, 0, EAR_Z)))
    make_obj(f'EarCap.{side}', bm, (ex, 0, EAR_Z), ear, mats=('screen',))

# Antenna: a small stalk set back on the crown, leaning back and right.
ANT_BASE = Vector((0.05, 0.07, HEAD_C.z + HEAD_C_ * 0.985))
bm = cylinder_bm(0.016, 0.02, 0.025, 24)
transform_bm(bm, Matrix.Translation(ANT_BASE + Vector((0, 0, 0.004))))
antenna = make_obj('Antenna', bm, ANT_BASE, head, mats=('joint',))
stalk = cylinder_bm(0.0045, 0.0065, 0.09, 16)
transform_bm(stalk, Matrix.Translation((0, 0, 0.055)))
tip = superellipsoid_bm(0.015, 0.015, 0.015, 2.0, 20, 12)
transform_bm(tip, Matrix.Translation((0, 0, 0.105)))
lean = Matrix.Rotation(math.radians(-14), 4, 'X') @ Matrix.Rotation(math.radians(10), 4, 'Y')
transform_bm(stalk, lean); transform_bm(tip, lean)
transform_bm(stalk, Matrix.Translation(ANT_BASE)); transform_bm(tip, Matrix.Translation(ANT_BASE))
make_obj('AntennaStalk', stalk, ANT_BASE, antenna, mats=('joint',))
tip_world = ANT_BASE + lean.to_3x3() @ Vector((0, 0, 0.105))
make_obj('AntennaTip', tip, tip_world, antenna, mats=('amber',))

# ─── chest badge: rounded shield with an amber outline and "M" ─────
BADGE_Z = TORSO_C.z + 0.07
def badge_outline(w, h, n=64):
    pts = []
    for j in range(n):
        th = 2 * math.pi * j / n
        x = w * sgnpow(math.cos(th), 2 / 3.6)
        z = h * sgnpow(math.sin(th), 2 / 3.6)
        if z < 0:                      # gentle shield point at the bottom
            x *= 1 - 0.28 * (-z / h) ** 2
        pts.append((x, z))
    return pts

def extrude_outline(pts, depth, y0):
    bm = bmesh.new()
    front = [bm.verts.new((x, y0, z)) for x, z in pts]
    face = bm.faces.new(front)
    r = bmesh.ops.extrude_face_region(bm, geom=[face])
    vs = [e for e in r['geom'] if isinstance(e, bmesh.types.BMVert)]
    bmesh.ops.translate(bm, vec=(0, depth, 0), verts=vs)
    bmesh.ops.triangulate(bm, faces=bm.faces[:], quad_method='BEAUTY', ngon_method='EAR_CLIP')
    bm.normal_update()
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    return bm

yfront = surface_z_front(TORSO_A * 1.03, TORSO_B * 1.03, TORSO_C_, TORSO_P, 0, BADGE_Z - TORSO_C.z)
bm = extrude_outline(badge_outline(0.062, 0.056), 0.03, yfront - 0.006)
transform_bm(bm, Matrix.Translation((0, 0, BADGE_Z)))
badge_ring = make_obj('BadgeRing', bm, (0, 0, BADGE_Z), torso, mats=('amber',), smooth=False)
bm = extrude_outline(badge_outline(0.054, 0.048), 0.03, yfront - 0.009)
transform_bm(bm, Matrix.Translation((0, 0, BADGE_Z)))
make_obj('Badge', bm, (0, 0, BADGE_Z), torso, mats=('screen',), smooth=False)
# "M" glyph: chunky, rounded-feeling letterform built from a polygon.
Mx = [(-0.5, -0.42), (-0.5, 0.42), (-0.29, 0.42), (0.0, 0.04), (0.29, 0.42), (0.5, 0.42),
      (0.5, -0.42), (0.31, -0.42), (0.31, 0.08), (0.0, -0.3), (-0.31, 0.08), (-0.31, -0.42)]
s = 0.058
bm = extrude_outline([(x * s, z * s) for x, z in Mx], 0.012, yfront - 0.0115)
transform_bm(bm, Matrix.Translation((0, 0, BADGE_Z + 0.002)))
make_obj('BadgeM', bm, (0, 0, BADGE_Z), torso, mats=('amber',), smooth=False)

# Amber trim lines curving down the chest sides, as on the reference.
def tube_bm(points, r, csegs=8):
    bm = bmesh.new()
    rings = []
    for i, pnt in enumerate(points):
        a = points[max(i - 1, 0)]
        b = points[min(i + 1, len(points) - 1)]
        t = (b - a).normalized()
        n = t.cross(Vector((0, 1, 0)))
        if n.length < 1e-6:
            n = Vector((1, 0, 0))
        n.normalize()
        bnorm = t.cross(n)
        rings.append([bm.verts.new(pnt + (n * math.cos(2 * math.pi * k / csegs) + bnorm * math.sin(2 * math.pi * k / csegs)) * r)
                      for k in range(csegs)])
    for i in range(len(rings) - 1):
        for k in range(csegs):
            bm.faces.new((rings[i][k], rings[i + 1][k], rings[i + 1][(k + 1) % csegs], rings[i][(k + 1) % csegs]))
    for ring in (rings[0], rings[-1][::-1]):
        bm.faces.new(ring[::-1] if ring is rings[0] else ring)
    bm.normal_update()
    return bm

def torso_front_y(x, z):
    dz = (z - TORSO_C.z) / TORSO_C_
    k = 1.0 - 0.22 * max(0.0, -dz) ** 1.4 + 0.05 * max(0.0, dz)
    return surface_z_front(TORSO_A * k, TORSO_B * k, 1.0, TORSO_P, x, dz)

for side, sx in (('L', 1), ('R', -1)):
    pts = []
    N = 24
    for i in range(N + 1):
        t = i / N
        z = TORSO_C.z + 0.12 - 0.2 * t
        x = sx * (0.118 + 0.028 * math.sin(math.pi * t))
        pts.append(Vector((x, torso_front_y(x, z) - 0.0015, z)))
    make_obj(f'Trim.{side}', tube_bm(pts, 0.0035), TORSO_C, torso, mats=('amber',))

# ─── thruster (hover, no legs) ─────────────────────────────────────
THR_Z = 0.15
bm = superellipsoid_bm(0.1, 0.092, 0.036, 3.0, 48, 20)
transform_bm(bm, Matrix.Translation((0, 0, THR_Z)))
thruster = make_obj('Thruster', bm, (0, 0, THR_Z), torso, mats=('joint',))
bm = torus_bm(0.07, 0.01, 64, 12)
transform_bm(bm, Matrix.Translation((0, 0, THR_Z - 0.034)))
make_obj('ThrusterRing', bm, (0, 0, THR_Z - 0.04), thruster, mats=('amber',))
bm = cylinder_bm(0.03, 0.072, 0.06, 40)
transform_bm(bm, Matrix.Translation((0, 0, THR_Z - 0.065)))
make_obj('Nozzle', bm, (0, 0, THR_Z - 0.04), thruster, mats=('trim',))
bm = cylinder_bm(0.0, 0.03, 0.1, 32)
transform_bm(bm, Matrix.Translation((0, 0, THR_Z - 0.145)))
make_obj('Flame', bm, (0, 0, THR_Z - 0.095), thruster, mats=('glow',))

# ─── arms (articulated: shoulder → elbow → wrist → hand) ───────────
def capsule_along_z(rx, ry, length, p=2.3):
    return superellipsoid_bm(rx, ry, length / 2, p, 32, 20)

def finger_bm(length, r, curl):
    """Two-segment finger pointing down -Z, curled toward -Y (palm side)."""
    a = superellipsoid_bm(r, r, length * 0.3, 2.0, 14, 10)
    transform_bm(a, Matrix.Translation((0, 0, -length * 0.28)))
    b = superellipsoid_bm(r * 0.92, r * 0.92, length * 0.28, 2.0, 14, 10)
    transform_bm(b, Matrix.Translation((0, 0, -length * 0.26)))
    transform_bm(b, Matrix.Rotation(math.radians(curl), 4, 'X'))
    transform_bm(b, Matrix.Translation((0, 0, -length * 0.55)))
    out = bm_merge(a, b)
    a.free(); b.free()
    return out

for side, sx in (('L', 1), ('R', -1)):
    sh = Vector((sx * 0.198, 0.0, 0.435))
    shoulder = make_obj(f'Shoulder.{side}',
                        transform_bm(superellipsoid_bm(0.046, 0.046, 0.046, 2.0, 32, 20), Matrix.Translation(sh)),
                        sh, torso, mats=('joint',))
    # upper arm, angled out ~24°
    ang_u = math.radians(-46) * sx
    rot_u = Matrix.Rotation(ang_u, 4, 'Y')
    up = capsule_along_z(0.044, 0.044, 0.1, 2.6)
    transform_bm(up, Matrix.Translation((0, 0, -0.055)))
    transform_bm(up, rot_u)
    transform_bm(up, Matrix.Translation(sh))
    upper = make_obj(f'UpperArm.{side}', up, sh, shoulder, mats=('shell',))
    el = sh + rot_u.to_3x3() @ Vector((0, 0, -0.108))
    elbow = make_obj(f'Elbow.{side}',
                     transform_bm(superellipsoid_bm(0.034, 0.034, 0.034, 2.0, 24, 16), Matrix.Translation(el)),
                     el, upper, mats=('joint',))
    ang_f = math.radians(-22) * sx
    rot_f = Matrix.Rotation(ang_f, 4, 'Y')
    fo = capsule_along_z(0.054, 0.054, 0.1, 2.9)
    transform_bm(fo, Matrix.Translation((0, 0, -0.055)))
    cuff = torus_bm(0.047, 0.006, 40, 8)
    transform_bm(cuff, Matrix.Translation((0, 0, -0.102)))
    fo_m = bm_merge(fo, cuff)
    fo.free(); cuff.free()
    transform_bm(fo_m, rot_f)
    transform_bm(fo_m, Matrix.Translation(el))
    fore = make_obj(f'Forearm.{side}', fo_m, el, elbow, mats=('shell', 'joint'))
    wr = el + rot_f.to_3x3() @ Vector((0, 0, -0.112))
    # hand: dark palm + four fingers + thumb, slightly cupped
    palm = superellipsoid_bm(0.036, 0.024, 0.032, 2.4, 24, 16)
    transform_bm(palm, Matrix.Translation((0, 0, -0.03)))
    parts = [palm]
    for k, fx in enumerate((-0.024, -0.008, 0.008, 0.024)):
        f = finger_bm(0.05 - abs(fx) * 0.5, 0.0085, 28 + k * 4)
        transform_bm(f, Matrix.Translation((fx, -0.002, -0.056)))
        parts.append(f)
    th = finger_bm(0.04, 0.009, 30)
    transform_bm(th, Matrix.Rotation(math.radians(-50) * -sx, 4, 'Y'))
    transform_bm(th, Matrix.Translation((-sx * 0.034, -0.012, -0.03)))
    parts.append(th)
    hand_bm = bm_merge(*parts)
    for p_ in parts:
        p_.free()
    for f in hand_bm.faces:
        f.material_index = 0
    transform_bm(hand_bm, Matrix.Diagonal((1.3, 1.3, 1.3, 1.0)))
    transform_bm(hand_bm, rot_f)
    transform_bm(hand_bm, Matrix.Translation(wr))
    make_obj(f'Hand.{side}', hand_bm, wr, fore, mats=('joint',))

# ─── animation clips (NLA tracks, merged per clip by the exporter) ──
OB = bpy.data.objects
FPS = scene.render.fps

def key(ob_name, frame, loc=None, rot=None, scale=None):
    ob = OB[ob_name]
    base_loc = BASE[ob_name]['loc']
    if loc is not None:
        ob.location = base_loc + Vector(loc)
        ob.keyframe_insert('location', frame=frame)
    if rot is not None:
        # Clips below are written with "L: +Y = outward, R: -Y = outward";
        # Blender's right-hand rule is the opposite, so arm Y turns flip.
        if ob_name.endswith(('.L', '.R')):
            rot = (rot[0], -rot[1], rot[2])
        ob.rotation_euler = Euler([math.radians(a) for a in rot])
        ob.keyframe_insert('rotation_euler', frame=frame)
    if scale is not None:
        ob.scale = Vector(scale)
        ob.keyframe_insert('scale', frame=frame)

BASE = {o.name: {'loc': o.location.copy()} for o in OB}
ANIMATED = ['Rig', 'Head', 'Antenna', 'Shoulder.L', 'Shoulder.R', 'Elbow.L', 'Elbow.R', 'Hand.L', 'Hand.R', 'Flame']

def clip(name, length, frames):
    """frames: {ob_name: [(frame, {loc|rot|scale}), ...]} — every animated
    object gets a keyed rest pose at start and end so clips blend cleanly."""
    for ob_name in ANIMATED:
        ob = OB[ob_name]
        ob.animation_data_create()
        act = bpy.data.actions.new(f'{name}|{ob_name}')
        ob.animation_data.action = act
        keys = frames.get(ob_name, [])
        if not keys:
            key(ob_name, 1, loc=(0, 0, 0), rot=(0, 0, 0))
            key(ob_name, length, loc=(0, 0, 0), rot=(0, 0, 0))
        for f, kv in keys:
            key(ob_name, f, **kv)
        for fc in act.fcurves:
            for kp in fc.keyframe_points:
                kp.interpolation = 'BEZIER'
                kp.easing = 'EASE_IN_OUT'
        track = ob.animation_data.nla_tracks.new()
        track.name = name
        strip = track.strips.new(name, 1, act)
        strip.name = name
        ob.animation_data.action = None
        # reset pose
        ob.location = BASE[ob_name]['loc']
        ob.rotation_euler = (0, 0, 0)
        ob.scale = (1, 1, 1)

def loopk(n, length, fn):
    """n evenly spaced keys over a looping clip (first == last). At least
    8 keys, so a sine sampled at the keys can't collapse to a constant."""
    n = max(n, 8)
    return [(1 + round(i * (length - 1) / n), fn(i / n)) for i in range(n + 1)]

S = math.sin
TAU = 2 * math.pi

# 1 idle float — gentle bob, slight sway, arms breathing.
clip('idle', 90, {
    'Rig': loopk(4, 90, lambda u: {'loc': (0, 0, 0.018 * S(u * TAU)), 'rot': (0, 0, 2.0 * S(u * TAU + 1))}),
    'Head': loopk(4, 90, lambda u: {'loc': (0, 0, 0), 'rot': (1.5 * S(u * TAU + 0.8), 0, 2.5 * S(u * TAU))}),
    'Shoulder.L': loopk(4, 90, lambda u: {'loc': (0, 0, 0), 'rot': (0, -3 * S(u * TAU), 0)}),
    'Shoulder.R': loopk(4, 90, lambda u: {'loc': (0, 0, 0), 'rot': (0, 3 * S(u * TAU), 0)}),
    'Flame': loopk(6, 90, lambda u: {'loc': (0, 0, 0), 'scale': (1, 1, 1 + 0.12 * S(u * TAU * 3))}),
})

# 2 greeting / wave — right hand up, three waves.
clip('wave', 72, {
    'Rig': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (18, {'loc': (0, 0, 0.02), 'rot': (0, 4, 0)}), (72, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
    'Head': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (16, {'loc': (0, 0, 0), 'rot': (-4, 8, -6)}), (60, {'loc': (0, 0, 0), 'rot': (-4, 8, -6)}), (72, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
    'Shoulder.R': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (14, {'loc': (0, 0, 0), 'rot': (0, -150, 0)}), (62, {'loc': (0, 0, 0), 'rot': (0, -150, 0)}), (72, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
    'Elbow.R': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})] + [(14 + i * 8, {'loc': (0, 0, 0), 'rot': (0, -20 if i % 2 else 22, 0)}) for i in range(7)] + [(72, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
    'Hand.R': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (14, {'loc': (0, 0, 0), 'rot': (-25, 0, 0)}), (62, {'loc': (0, 0, 0), 'rot': (-25, 0, 0)}), (72, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
})

# 3 scanning / exploring — looks left and right, leans in.
clip('scan', 120, {
    'Rig': loopk(4, 120, lambda u: {'loc': (0, 0, 0.012 * S(u * TAU * 2)), 'rot': (4, 0, 10 * S(u * TAU))}),
    'Head': loopk(8, 120, lambda u: {'loc': (0, 0, 0), 'rot': (5 + 2 * S(u * TAU * 2), 0, 24 * S(u * TAU))}),
    'Antenna': loopk(8, 120, lambda u: {'loc': (0, 0, 0), 'rot': (0, 8 * S(u * TAU * 4), 0)}),
    'Shoulder.L': loopk(4, 120, lambda u: {'loc': (0, 0, 0), 'rot': (-30, -10, 0)}),
    'Shoulder.R': loopk(4, 120, lambda u: {'loc': (0, 0, 0), 'rot': (-30, 10, 0)}),
    'Elbow.L': loopk(4, 120, lambda u: {'loc': (0, 0, 0), 'rot': (-40, 0, 0)}),
    'Elbow.R': loopk(4, 120, lambda u: {'loc': (0, 0, 0), 'rot': (-40, 0, 0)}),
})

# 4 inspecting — leans forward, head tilt, one hand raised to the visor.
clip('inspect', 90, {
    'Rig': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (20, {'loc': (0, -0.02, 0), 'rot': (10, 0, 6)}), (70, {'loc': (0, -0.02, 0), 'rot': (10, 0, 6)}), (90, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
    'Head': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (20, {'loc': (0, 0, 0), 'rot': (8, -10, 8)}), (45, {'loc': (0, 0, 0), 'rot': (10, -12, 4)}), (70, {'loc': (0, 0, 0), 'rot': (8, -10, 8)}), (90, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
    'Shoulder.L': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (20, {'loc': (0, 0, 0), 'rot': (-70, 30, 0)}), (70, {'loc': (0, 0, 0), 'rot': (-70, 30, 0)}), (90, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
    'Elbow.L': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (20, {'loc': (0, 0, 0), 'rot': (-70, 0, 0)}), (70, {'loc': (0, 0, 0), 'rot': (-70, 0, 0)}), (90, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
})

# 5 thinking — hand to chin, head tilted, slow sway.
clip('think', 120, {
    'Rig': loopk(4, 120, lambda u: {'loc': (0, 0, 0.012 * S(u * TAU)), 'rot': (0, 3 * S(u * TAU), 0)}),
    'Head': loopk(4, 120, lambda u: {'loc': (0, 0, 0), 'rot': (-6, 12 + 3 * S(u * TAU), -8)}),
    'Shoulder.R': loopk(4, 120, lambda u: {'loc': (0, 0, 0), 'rot': (-60, -18, 0)}),
    'Elbow.R': loopk(4, 120, lambda u: {'loc': (0, 0, 0), 'rot': (-95, 0, 0)}),
    'Hand.R': loopk(4, 120, lambda u: {'loc': (0, 0, 0), 'rot': (-20, 0, 0)}),
    'Antenna': loopk(8, 120, lambda u: {'loc': (0, 0, 0), 'rot': (0, 6 * S(u * TAU * 2), 0)}),
})

# 6 discovering duplicates — quick double-take, both arms out.
clip('discover', 60, {
    'Rig': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (8, {'loc': (0, 0, 0.04), 'rot': (-6, 0, 0)}), (20, {'loc': (0, 0, 0.01), 'rot': (0, 0, 14)}), (32, {'loc': (0, 0, 0.01), 'rot': (0, 0, -14)}), (60, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
    'Head': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (8, {'loc': (0, 0, 0), 'rot': (-10, 0, 0)}), (20, {'loc': (0, 0, 0), 'rot': (0, 0, 22)}), (32, {'loc': (0, 0, 0), 'rot': (0, 0, -22)}), (60, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
    'Shoulder.L': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (10, {'loc': (0, 0, 0), 'rot': (0, 45, 0)}), (48, {'loc': (0, 0, 0), 'rot': (0, 45, 0)}), (60, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
    'Shoulder.R': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (10, {'loc': (0, 0, 0), 'rot': (0, -45, 0)}), (48, {'loc': (0, 0, 0), 'rot': (0, -45, 0)}), (60, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
})

# 7 cleanup — arms forward together, a scooping push toward the bin.
clip('cleanup', 90, {
    'Rig': loopk(3, 90, lambda u: {'loc': (0, -0.01 * (1 - math.cos(u * TAU)), 0.01 * S(u * TAU)), 'rot': (6 * (1 - math.cos(u * TAU)) / 2, 0, 0)}),
    'Shoulder.L': loopk(3, 90, lambda u: {'loc': (0, 0, 0), 'rot': (-55 - 20 * S(u * TAU), 12, 0)}),
    'Shoulder.R': loopk(3, 90, lambda u: {'loc': (0, 0, 0), 'rot': (-55 - 20 * S(u * TAU), -12, 0)}),
    'Elbow.L': loopk(3, 90, lambda u: {'loc': (0, 0, 0), 'rot': (-30, 0, 0)}),
    'Elbow.R': loopk(3, 90, lambda u: {'loc': (0, 0, 0), 'rot': (-30, 0, 0)}),
    'Head': loopk(3, 90, lambda u: {'loc': (0, 0, 0), 'rot': (8, 0, 0)}),
    'Flame': loopk(6, 90, lambda u: {'loc': (0, 0, 0), 'scale': (1.1, 1.1, 1.25 + 0.15 * S(u * TAU * 3))}),
})

# 8 celebrate — jump, both arms up, spin wiggle. Played only after the
# backend confirms a cleanup succeeded.
clip('celebrate', 72, {
    'Rig': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (12, {'loc': (0, 0, 0.09), 'rot': (0, 0, 0)}), (24, {'loc': (0, 0, 0.02), 'rot': (0, 0, 20)}), (36, {'loc': (0, 0, 0.08), 'rot': (0, 0, -20)}), (52, {'loc': (0, 0, 0.02), 'rot': (0, 0, 0)}), (72, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
    'Shoulder.L': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (10, {'loc': (0, 0, 0), 'rot': (0, 150, 0)}), (24, {'loc': (0, 0, 0), 'rot': (0, 130, 0)}), (38, {'loc': (0, 0, 0), 'rot': (0, 155, 0)}), (60, {'loc': (0, 0, 0), 'rot': (0, 140, 0)}), (72, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
    'Shoulder.R': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (10, {'loc': (0, 0, 0), 'rot': (0, -150, 0)}), (24, {'loc': (0, 0, 0), 'rot': (0, -155, 0)}), (38, {'loc': (0, 0, 0), 'rot': (0, -130, 0)}), (60, {'loc': (0, 0, 0), 'rot': (0, -140, 0)}), (72, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
    'Head': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (12, {'loc': (0, 0, 0), 'rot': (-12, 0, 0)}), (52, {'loc': (0, 0, 0), 'rot': (-8, 0, 0)}), (72, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
    'Flame': [(1, {'loc': (0, 0, 0), 'scale': (1, 1, 1)}), (10, {'loc': (0, 0, 0), 'scale': (1.3, 1.3, 1.8)}), (40, {'loc': (0, 0, 0), 'scale': (1.2, 1.2, 1.5)}), (72, {'loc': (0, 0, 0), 'scale': (1, 1, 1)})],
})

# 9 protected warning — raises a palm ("stop"), leans back.
clip('protect', 80, {
    'Rig': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (14, {'loc': (0, 0.02, 0), 'rot': (-8, 0, 0)}), (66, {'loc': (0, 0.02, 0), 'rot': (-8, 0, 0)}), (80, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
    'Shoulder.L': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (12, {'loc': (0, 0, 0), 'rot': (-80, 20, 0)}), (68, {'loc': (0, 0, 0), 'rot': (-80, 20, 0)}), (80, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
    'Elbow.L': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (12, {'loc': (0, 0, 0), 'rot': (-35, 0, 0)}), (68, {'loc': (0, 0, 0), 'rot': (-35, 0, 0)}), (80, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
    'Hand.L': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (12, {'loc': (0, 0, 0), 'rot': (70, 0, 0)}), (68, {'loc': (0, 0, 0), 'rot': (70, 0, 0)}), (80, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
    'Head': [(1, {'loc': (0, 0, 0), 'rot': (0, 0, 0)}), (14, {'loc': (0, 0, 0), 'rot': (-5, 0, -6)}), (66, {'loc': (0, 0, 0), 'rot': (-5, 0, -6)}), (80, {'loc': (0, 0, 0), 'rot': (0, 0, 0)})],
})

# 10 sleeping — sinks low, head droops, slow breathing, flame dims.
clip('sleep', 150, {
    'Rig': loopk(2, 150, lambda u: {'loc': (0, 0, -0.025 + 0.008 * S(u * TAU)), 'rot': (4, 0, 0)}),
    'Head': loopk(2, 150, lambda u: {'loc': (0, 0, 0), 'rot': (14 + 2 * S(u * TAU), 0, 0)}),
    'Shoulder.L': loopk(2, 150, lambda u: {'loc': (0, 0, 0), 'rot': (0, -10, 0)}),
    'Shoulder.R': loopk(2, 150, lambda u: {'loc': (0, 0, 0), 'rot': (0, 10, 0)}),
    'Antenna': loopk(2, 150, lambda u: {'loc': (0, 0, 0), 'rot': (18, 0, 0)}),
    'Flame': loopk(2, 150, lambda u: {'loc': (0, 0, 0), 'scale': (0.7, 0.7, 0.45 + 0.05 * S(u * TAU))}),
})

CLIPS = ['idle', 'wave', 'scan', 'inspect', 'think', 'discover', 'cleanup', 'celebrate', 'protect', 'sleep']

# ─── preview camera + light rig (for renders and the .blend) ───────
world = bpy.data.worlds.new('World')
scene.world = world
world.use_nodes = True
bg = world.node_tree.nodes['Background']
bg.inputs['Color'].default_value = (0.012, 0.012, 0.016, 1)
bg.inputs['Strength'].default_value = 1.0

def light(name, kind, loc, energy, size=1.0, color=(1, 1, 1)):
    ld = bpy.data.lights.new(name, kind)
    ld.energy = energy
    ld.color = color
    if hasattr(ld, 'size'):
        ld.size = size
    lo = bpy.data.objects.new(name, ld)
    bpy.context.collection.objects.link(lo)
    lo.location = loc
    lo.rotation_euler = (Vector((0, 0, 0.55)) - Vector(loc)).to_track_quat('-Z', 'Y').to_euler()
    return lo

light('Key', 'AREA', (-1.4, -2.0, 1.9), 260, 1.6)
light('Fill', 'AREA', (1.8, -1.4, 0.9), 90, 2.0, (0.92, 0.95, 1.0))
light('Rim', 'AREA', (0.6, 2.0, 1.6), 220, 1.2, (1.0, 0.8, 0.55))
light('Under', 'POINT', (0, -0.2, -0.05), 6, 0.1, (1.0, 0.6, 0.2))

cam_d = bpy.data.cameras.new('Camera')
cam_d.lens = 85
cam = bpy.data.objects.new('Camera', cam_d)
bpy.context.collection.objects.link(cam)
scene.camera = cam

def aim(angle_deg, dist=4.2, height=0.62, target_z=0.52):
    a = math.radians(angle_deg)
    cam.location = (math.sin(a) * dist, -math.cos(a) * dist, height)
    cam.rotation_euler = (Vector((0, 0, target_z)) - cam.location).to_track_quat('-Z', 'Y').to_euler()

aim(0)

# ─── save .blend + export GLB ───────────────────────────────────────
os.makedirs(BRAND, exist_ok=True)
bpy.ops.wm.save_as_mainfile(filepath=os.path.join(DESIGN, 'macbot.blend'), compress=True)

for o in bpy.data.objects:
    o.select_set(o.type in ('MESH', 'EMPTY'))
bpy.ops.export_scene.gltf(
    filepath=os.path.join(DESIGN, 'macbot.raw.glb'),   # compressed into brand/ by build.sh
    export_format='GLB',
    use_selection=True,
    export_apply=True,
    export_yup=True,
    export_texcoords=True,
    export_normals=True,
    export_materials='EXPORT',
    export_image_format='AUTO',
    export_animations=True,
    export_animation_mode='NLA_TRACKS',
    export_force_sampling=True,
    export_optimize_animation_size=True,
    export_optimize_animation_keep_anim_object=True,   # keep held (constant) poses
    export_frame_step=2,
    export_lights=False,
    export_cameras=False,
)
print('MACBOT: exported', os.path.join(DESIGN, 'macbot.raw.glb'))

# ─── optional preview renders ───────────────────────────────────────
if '--render' in ARGS:
    out = os.path.join(DESIGN, 'previews')
    os.makedirs(out, exist_ok=True)
    scene.render.engine = 'CYCLES'
    scene.cycles.samples = int(os.environ.get('MACBOT_SAMPLES', '48'))
    scene.cycles.use_denoising = False   # distro Blender ships without OIDN
    scene.render.resolution_x = int(os.environ.get('MACBOT_RES_X', '640'))
    scene.render.resolution_y = int(os.environ.get('MACBOT_RES_Y', '720'))
    scene.render.film_transparent = '--transparent' in ARGS
    # 'Standard' keeps brand amber (#FF8A00) orange; filmic transforms
    # desaturate bright emission toward yellow.
    scene.view_settings.view_transform = 'Standard'
    scene.view_settings.exposure = -0.35
    views = [('front', 0), ('front34', -35), ('side', -90), ('back34', -145), ('back', 180)]
    only = os.environ.get('MACBOT_VIEWS')
    for name, ang in views:
        if only and name not in only.split(','):
            continue
        aim(ang)
        scene.render.filepath = os.path.join(out, f'{name}.png')
        bpy.ops.render.render(write_still=True)
        print('MACBOT: rendered', name)
