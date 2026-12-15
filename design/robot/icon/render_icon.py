# Renders the MacBot bust used for the app icon (design/robot/icon/bust.png).
#   blender -b design/robot/macbot.blend --python design/robot/icon/render_icon.py
import bpy, math, os
from mathutils import Vector
s = bpy.context.scene
cam = s.camera
cam.data.type = 'ORTHO'
cam.data.ortho_scale = 1.02
target = Vector((0.0, -0.1, 0.70))
cam.location = target + Vector((0.55, -3.6, 0.55))
d = target - cam.location
cam.rotation_euler = d.to_track_quat('-Z', 'Y').to_euler()
s.render.resolution_x = s.render.resolution_y = 1024
s.render.resolution_percentage = 100
s.render.film_transparent = True
s.render.image_settings.file_format = 'PNG'
s.render.image_settings.color_mode = 'RGBA'
out = os.path.join(os.path.dirname(os.path.abspath(__file__)), 'bust.png')
s.render.filepath = out
bpy.ops.render.render(write_still=True)
print("WROTE", out)
