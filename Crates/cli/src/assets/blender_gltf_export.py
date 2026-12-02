"""Blender entry point used by `ignit convert`.

The CLI writes a JSON job description and passes its path after `--`. This
script runs inside Blender's bundled Python and writes a JSON result file so the
CLI can report useful errors. Unhandled exceptions are re-raised; together with
`--python-exit-code 1` that makes the Blender process fail.
"""

import json
import os
import sys
import traceback

import bpy


FORMATS = {
    "glb": "GLB",
    "gltf": "GLTF_EMBEDDED",
    "gltf+bin": "GLTF_SEPARATE",
}


def read_spec():
    if "--" not in sys.argv:
        raise RuntimeError("missing `-- <job.json>` argument")
    spec_path = sys.argv[sys.argv.index("--") + 1]
    with open(spec_path, "r", encoding="utf-8") as handle:
        return json.load(handle)


def clear_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)


def import_asset(path):
    extension = os.path.splitext(path)[1].lower()

    if extension == ".blend":
        bpy.ops.wm.open_mainfile(filepath=path)
        return

    clear_scene()

    importers = [
        (".fbx", lambda: bpy.ops.import_scene.fbx(filepath=path)),
        (".obj", lambda: bpy.ops.wm.obj_import(filepath=path)),
        (".gltf", lambda: bpy.ops.import_scene.gltf(filepath=path)),
        (".glb", lambda: bpy.ops.import_scene.gltf(filepath=path)),
        (".dae", lambda: bpy.ops.wm.collada_import(filepath=path)),
        (".stl", lambda: bpy.ops.wm.stl_import(filepath=path)),
        (".ply", lambda: bpy.ops.wm.ply_import(filepath=path)),
        (".usd", lambda: bpy.ops.wm.usd_import(filepath=path)),
        (".usda", lambda: bpy.ops.wm.usd_import(filepath=path)),
        (".usdc", lambda: bpy.ops.wm.usd_import(filepath=path)),
        (".abc", lambda: bpy.ops.wm.alembic_import(filepath=path)),
        (".x3d", lambda: bpy.ops.import_scene.x3d(filepath=path)),
    ]

    handlers = {suffix: handler for suffix, handler in importers}
    handler = handlers.get(extension)
    if handler is None:
        raise RuntimeError("unsupported input format: {}".format(extension))

    try:
        handler()
    except AttributeError:
        # Blender 3.x used different operator names for OBJ and STL.
        if extension == ".obj":
            bpy.ops.import_scene.obj(filepath=path)
        elif extension == ".stl":
            bpy.ops.import_scene.stl(filepath=path)
        else:
            raise


def export_gltf(output_path, output_format, options):
    export_format = FORMATS.get(output_format)
    if export_format is None:
        raise RuntimeError("unsupported output format: {}".format(output_format))

    os.makedirs(os.path.dirname(output_path), exist_ok=True)

    kwargs = {
        "filepath": output_path,
        "export_format": export_format,
        "use_selection": False,
        "check_existing": False,
        "export_yup": True,
        "export_cameras": bool(options.get("cameras", True)),
        "export_lights": bool(options.get("lights", True)),
        "export_animations": bool(options.get("animations", True)),
        "export_apply": bool(options.get("apply_modifiers", True)),
        "export_materials": "EXPORT",
        "export_image_format": "AUTO",
        "export_extras": True,
    }

    # Exporter options changed names across Blender releases. Drop anything the
    # running build does not expose instead of failing with a TypeError.
    properties = bpy.ops.export_scene.gltf.get_rna_type().properties
    kwargs = {key: value for key, value in kwargs.items() if key in properties}

    bpy.ops.export_scene.gltf(**kwargs)


def write_result(path, status, message=None):
    payload = {"status": status, "blender": bpy.app.version_string}
    if message:
        payload["message"] = message
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(payload, handle, indent=2)
        handle.write("\n")


def main():
    spec = read_spec()
    result_path = spec["result"]

    try:
        input_path = os.path.abspath(spec["input"])
        output_path = os.path.abspath(spec["output"])

        if not os.path.isfile(input_path):
            raise RuntimeError("input file does not exist: {}".format(input_path))

        import_asset(input_path)
        export_gltf(
            output_path,
            spec.get("format", "glb"),
            spec.get("options", {}),
        )
        write_result(result_path, "ok")
        print("### IGNIT EXPORT FINISHED ###")
    except Exception as error:  # noqa: BLE001 - report every failure to the CLI
        write_result(result_path, "error", str(error))
        traceback.print_exc()
        raise


main()
