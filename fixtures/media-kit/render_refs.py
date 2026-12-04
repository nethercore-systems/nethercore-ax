"""Independent visual references; run with Blender's Python."""
import sys
from pathlib import Path

import bpy
from mathutils import Vector

kit = Path(__file__).resolve().parent
out = Path(sys.argv[sys.argv.index("--") + 1]).resolve()
out.mkdir(parents=True, exist_ok=True)

bpy.ops.wm.read_factory_settings(use_empty=True)
scene = bpy.context.scene
scene.render.engine = "CYCLES"
scene.cycles.samples = 32
scene.cycles.seed = 4
scene.cycles.use_denoising = True
scene.render.resolution_x, scene.render.resolution_y = 640, 400
scene.render.resolution_percentage = 100
scene.render.image_settings.file_format = "PNG"
scene.view_settings.view_transform = "AgX"
scene.view_settings.exposure = 0
world = bpy.data.worlds.new("Kloofendal")
scene.world = world
world.use_nodes = True
nodes = world.node_tree.nodes
sky = nodes.new("ShaderNodeTexEnvironment")
sky.image = bpy.data.images.load(str(kit / "kloofendal.hdr"))
world.node_tree.links.new(sky.outputs["Color"], nodes["Background"].inputs["Color"])
nodes["Background"].inputs["Strength"].default_value = 1.0
bpy.ops.object.camera_add()
cam = bpy.context.object
scene.camera = cam

def render(name, eye, target, scale=None):
    cam.location = eye
    cam.rotation_euler = (Vector(target) - cam.location).to_track_quat("-Z", "Y").to_euler()
    cam.data.type = "PERSP" if scale is None else "ORTHO"
    cam.data.lens = 45
    cam.data.clip_start = (scale / 100) if scale else 0.01
    if scale is not None:
        cam.data.ortho_scale = scale
    scene.render.filepath = str(out / (name + ".png"))
    bpy.ops.render.render(write_still=True)

bpy.ops.import_scene.gltf(filepath=str(kit / "BoomBox.glb"))
bpy.context.view_layer.update()
meshes = [o for o in scene.objects if o.type == "MESH"]
points = [o.matrix_world @ Vector(v) for o in meshes for v in o.bound_box]
mid = Vector([(min(p[k] for p in points) + max(p[k] for p in points)) / 2 for k in range(3)])
size = max(max(p[k] for p in points) - min(p[k] for p in points) for k in range(3))
assert size > 0 and len(bpy.data.images) >= 5
for label, eye in (("prop-front", (1.0, -2.0, 0.7)), ("prop-back", (-1.0, 2.0, 0.7))):
    render(label, mid + size * Vector(eye), mid, size * 2.1)
for obj in meshes:
    bpy.data.objects.remove(obj, do_unlink=True)

for x, rough, name in ((-1.1, 0.04, "Polished"), (1.1, 0.48, "Rough")):
    bpy.ops.mesh.primitive_uv_sphere_add(segments=64, ring_count=32, radius=0.94, location=(x, 0, 0))
    obj = bpy.context.object
    for poly in obj.data.polygons:
        poly.use_smooth = True
    mat = bpy.data.materials.new(name)
    mat.use_nodes = True
    shader = mat.node_tree.nodes.get("Principled BSDF")
    shader.inputs["Base Color"].default_value = (0.72, 0.72, 0.72, 1)
    shader.inputs["Metallic"].default_value = 1
    shader.inputs["Roughness"].default_value = rough
    obj.data.materials.append(mat)
render("environment", (0, -6.9, 0.18), (0, 0, 0))
