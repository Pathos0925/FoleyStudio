# SPDX-License-Identifier: GPL-3.0-or-later
"""FoleyRec Import.

Reads an export from the FoleyRec phone app (a ``.foleyrec.zip``, or an unpacked
``foleyrec.json`` next to its ``takes/`` folder) and puts every recorded take into the scene
at the frame it was recorded against - by default as a Speaker object with a sound strip in
the NLA, optionally as sound strips in the Video Sequencer.

A "FoleyRec" tab in the 3D Viewport sidebar lists what has been imported; clicking a sound
selects it and moves the playhead to where it starts.

The manifest format is documented in ``docs/FORMAT.md`` of the FoleyRec repository.
"""

import json
import math
import os
import re
import zipfile

import bpy
from bpy.props import BoolProperty, EnumProperty, IntProperty, StringProperty
from bpy_extras.io_utils import ImportHelper

from . import sound_scrub

# Lets the folder also be installed as a legacy add-on; ignored when blender_manifest.toml is used.
bl_info = {
    "name": "FoleyRec",
    "author": "FoleyRec",
    "version": (1, 7, 0),
    "blender": (4, 2, 0),
    "location": "File > Import > FoleyRec, and 3D Viewport > Sidebar > FoleyRec",
    "description": "Put FoleyRec sounds on speakers at the right frame; Sound Scrub scrub copies; "
                   "live link with FoleyStudio",
    "category": "Import-Export",
}

MANIFEST_NAME = "foleyrec.json"
# The phone shares takes as WAV or FLAC; the PC editor passes on whatever sound files were
# placed in it. All of these are formats Blender can load.
AUDIO_EXTENSIONS = (".wav", ".flac", ".mp3", ".ogg", ".oga", ".opus", ".m4a", ".aac", ".aif", ".aiff")
SUPPORTED_VERSION = 1

# Custom properties that tie a speaker / strip back to the take it came from, so a
# re-import updates it instead of adding a duplicate.
PROP_PROJECT = "foleyrec_project"
PROP_TAKE = "foleyrec_take"
# On a speaker: the event group its take belongs to. On an empty: the group it stands for.
PROP_GROUP = "foleyrec_group"
# On a speaker playing a group mix: the ids of the takes mixed into it, comma-separated.
PROP_MIXED = "foleyrec_mixed"


class FoleyRecError(Exception):
    """A problem with the export that the user should be told about."""


# --------------------------------------------------------------------------- reading


def _safe_name(name):
    cleaned = re.sub(r"[^\w\-. ]+", "_", name).strip(". ")
    return cleaned or "foleyrec"


def _check_manifest(manifest):
    if not isinstance(manifest, dict) or manifest.get("format") != "foleyrec":
        raise FoleyRecError("This is not a FoleyRec export (no \"format\": \"foleyrec\")")
    if not isinstance(manifest.get("takes"), list):
        raise FoleyRecError("The FoleyRec export has no list of takes")
    return manifest


def _take_parts(take):
    """Path components of a take's file, or None if the path is unusable or unsafe."""
    rel = str(take.get("file", "")).replace("\\", "/")
    parts = [p for p in rel.split("/") if p]
    if not parts or rel.startswith("/") or ":" in rel or any(p == ".." for p in parts):
        return None
    if not parts[-1].lower().endswith(AUDIO_EXTENSIONS):
        return None
    return parts


def _extract_zip(zip_path, blend_dir):
    """Unpacks manifest + WAVs and returns (manifest, folder).

    Sounds are kept with the .blend when there is one (``//foleyrec/<project>/``), otherwise
    next to the zip.
    """
    try:
        archive = zipfile.ZipFile(zip_path)
    except (zipfile.BadZipFile, OSError) as ex:
        raise FoleyRecError("Could not open the zip: %s" % ex)

    with archive:
        try:
            manifest = _check_manifest(json.loads(archive.read(MANIFEST_NAME).decode("utf-8")))
        except KeyError:
            raise FoleyRecError("The zip has no %s - is it a FoleyRec export?" % MANIFEST_NAME)
        except ValueError as ex:
            raise FoleyRecError("%s in the zip is not valid JSON: %s" % (MANIFEST_NAME, ex))

        if blend_dir:
            folder = os.path.join(blend_dir, "foleyrec", _safe_name(str(manifest.get("name", ""))))
        else:
            stem = os.path.basename(zip_path)
            stem = stem[:-4] if stem.lower().endswith(".zip") else stem + "_files"
            folder = os.path.join(os.path.dirname(zip_path), stem)
        os.makedirs(folder, exist_ok=True)

        with open(os.path.join(folder, MANIFEST_NAME), "wb") as out:
            out.write(archive.read(MANIFEST_NAME))

        names = set(archive.namelist())
        for take in manifest["takes"]:
            parts = _take_parts(take)
            member = "/".join(parts) if parts else None
            if member is None or member not in names:
                continue
            dest = os.path.join(folder, *parts)
            os.makedirs(os.path.dirname(dest), exist_ok=True)
            with open(dest, "wb") as out:
                out.write(archive.read(member))

    return manifest, folder


def load_export(path, blend_dir=""):
    """Returns ``(manifest, base_dir)`` for a .zip, a foleyrec.json, or a folder containing one."""
    path = os.path.abspath(path)
    if os.path.isdir(path):
        path = os.path.join(path, MANIFEST_NAME)
    if not os.path.isfile(path):
        raise FoleyRecError("File not found: %s" % path)
    if zipfile.is_zipfile(path):
        return _extract_zip(path, blend_dir)
    try:
        with open(path, "r", encoding="utf-8") as f:
            manifest = json.load(f)
    except (OSError, ValueError) as ex:
        raise FoleyRecError("Could not read %s: %s" % (os.path.basename(path), ex))
    return _check_manifest(manifest), os.path.dirname(path)


# --------------------------------------------------------------------------- timing


def scene_fps(scene):
    return scene.render.fps / scene.render.fps_base


def take_start_ms(take):
    """Where the sound begins on the video timeline, including the take's manual nudge."""
    return max(0.0, float(take.get("start_ms", 0)) + float(take.get("offset_ms", 0)))


def frame_for(ms, fps, frame_zero):
    """Scene frame for a video time.

    Placement goes by *time*, so it is right even when the scene's frame rate differs from the
    video's. The manifest stores whole milliseconds; a result within that rounding of a whole
    frame is snapped to it so strips recorded on a frame land exactly on that frame.
    """
    exact = ms * fps / 1000.0
    nearest = round(exact)
    if abs(exact - nearest) <= fps / 1000.0 + 1e-9:
        exact = float(nearest)
    return frame_zero + exact


def _factor(take, key, low, high):
    """A take's ``volume`` or ``pitch`` factor clamped to [low, high], or None if it has none."""
    value = take.get(key)
    if isinstance(value, bool) or not isinstance(value, (int, float)) or not math.isfinite(value):
        return None
    return min(high, max(low, float(value)))


def take_volume(take, most=100.0):
    """Gain set in the PC editor (1 = as recorded), or None. Speakers stop at 1, strips at 100."""
    return _factor(take, "volume", 0.0, most)


def take_pitch(take):
    """Playback-rate factor set in the PC editor (1 = as recorded, 2 = an octave up and half as long)."""
    return _factor(take, "pitch", 0.1, 10.0)


def louder_than_speakers_allow(manifest):
    return sum(1 for take in manifest["takes"] if (take_volume(take) or 0.0) > 1.0 + 1e-6)


# --------------------------------------------------------------------------- speakers


def _sound_strip(obj):
    anim = obj.animation_data
    if anim:
        for track in anim.nla_tracks:
            for strip in track.strips:
                if strip.type == 'SOUND':
                    return strip
    return None


def _set_strip_range(strip, start, end):
    # Never let start pass end on the way: order the two writes by direction of travel.
    if start >= strip.frame_end:
        strip.frame_end = end
        strip.frame_start = start
    else:
        strip.frame_start = start
        strip.frame_end = end


def _load_sound(path, pack):
    sound = bpy.data.sounds.load(path, check_existing=True)
    if pack and sound.packed_file is None:
        sound.pack()
    elif bpy.data.is_saved:
        try:
            sound.filepath = bpy.path.relpath(path)
        except ValueError:
            pass  # different drive: keep the absolute path
    return sound


def _ensure_collection(scene, project_name):
    """The collection new speakers go into, linked into the scene if it is not already."""
    name = "FoleyRec: %s" % project_name
    collection = bpy.data.collections.get(name)
    if collection is None:
        collection = bpy.data.collections.new(name)
    if collection not in scene.collection.children_recursive:
        scene.collection.children.link(collection)
    return collection


def _hex_color(text):
    """'#RRGGBB' -> (r, g, b, 1.0), or None."""
    if isinstance(text, str) and re.fullmatch(r"#[0-9a-fA-F]{6}", text):
        return tuple(int(text[i:i + 2], 16) / 255.0 for i in (1, 3, 5)) + (1.0,)
    return None


class _GroupParents:
    """One Empty per event group, made on demand.

    A group's speakers are parented to its empty: move, rotate or hide the empty and the whole
    group follows, while every speaker keeps its own sound strip and can still be edited alone.
    """

    def __init__(self, scene, manifest, project_id, collection, location):
        self.project_id = project_id
        self.collection = collection
        self.location = location
        self.groups = {}
        for group in manifest.get("cue_groups") or []:
            if isinstance(group, dict) and group.get("id"):
                self.groups[str(group["id"])] = group
        self.empties = {}
        for obj in scene.objects:
            if obj.type == 'EMPTY' and obj.get(PROP_PROJECT) == project_id and PROP_GROUP in obj.keys():
                self.empties[obj[PROP_GROUP]] = obj

    def group_of(self, take):
        """The take's group id if it names a group in this export, else ''."""
        group_id = str(take.get("group") or "")
        return group_id if group_id in self.groups else ""

    def parent_for(self, group_id):
        group = self.groups[group_id]
        name = str(group.get("name") or "Group")
        empty = self.empties.get(group_id)
        if empty is None:
            empty = bpy.data.objects.new(name, None)
            empty.empty_display_type = 'SPHERE'
            empty.empty_display_size = 0.5
            empty.location = self.location
            empty[PROP_PROJECT] = self.project_id
            empty[PROP_GROUP] = group_id
            self.collection.objects.link(empty)
            self.empties[group_id] = empty
        else:
            empty.name = name  # the group may have been renamed in the cue editor
        color = _hex_color(group.get("color"))
        if color:
            empty.color = color
        return empty

    def place(self, obj, take, is_new):
        """Puts a speaker under its group's empty. Returns True if it has a group."""
        group_id = self.group_of(take)
        before = obj.get(PROP_GROUP, "")
        if group_id:
            parent = self.parent_for(group_id)
            if is_new or before != group_id or obj.parent is None:
                # New here, or moved to another group in the app: sit on the group's empty.
                obj.parent = parent
                obj.matrix_parent_inverse.identity()
                obj.location = (0.0, 0.0, 0.0)
            # Otherwise leave it exactly where the user put it.
            obj[PROP_GROUP] = group_id
            return True
        if before:
            # Taken out of its group in the app: let go of the parent, stay where it is.
            world = obj.matrix_world.copy()
            obj.parent = None
            obj.matrix_world = world
            del obj[PROP_GROUP]
        return False


def _new_speaker(context, location):
    """A speaker *with* its NLA sound strip.

    The operator is used on purpose: sound strips cannot be created through the data API,
    and ``speaker_add`` makes the track and strip for us.
    """
    if context.mode != 'OBJECT':
        bpy.ops.object.mode_set(mode='OBJECT')
    bpy.ops.object.speaker_add(location=location)
    return context.view_layer.objects.active


def _same_file(a, b):
    """True if the two paths hold the same bytes."""
    import filecmp
    try:
        return os.path.normcase(os.path.abspath(a)) == os.path.normcase(os.path.abspath(b)) or filecmp.cmp(a, b, shallow=False)
    except OSError:
        return False


def _rebuild_speaker(context, obj, location):
    """A new speaker object (with its own sound strip) in place of `obj`, keeping its data, name,
    collections, parent, place, marks and animation. Blender plays a speaker's sound as it was
    when its sound strip was made: after the sound changes, the old object stays silent."""
    # Everything kept is taken first: the old object goes before the new one is made, so the view
    # layer is rebuilt by the operator and never lists the removed object.
    keep = {
        "name": obj.name, "data": obj.data, "collections": list(obj.users_collection),
        "props": {key: obj[key] for key in obj.keys()}, "parent": obj.parent, "parent_type": obj.parent_type,
        "parent_bone": obj.parent_bone, "parent_inverse": obj.matrix_parent_inverse.copy(),
        "basis": obj.matrix_basis.copy(), "color": tuple(obj.color),
        "action": obj.animation_data.action if obj.animation_data else None,
    }
    bpy.data.objects.remove(obj)
    new = _new_speaker(context, location)
    for other in list(new.users_collection):
        other.objects.unlink(new)
    for c in keep["collections"]:
        c.objects.link(new)
    spare = new.data
    new.data = keep["data"]
    if spare is not None and spare.users == 0:
        bpy.data.speakers.remove(spare)
    for key, value in keep["props"].items():
        new[key] = value
    new.parent, new.parent_type = keep["parent"], keep["parent_type"]
    if keep["parent_type"] == 'BONE':
        new.parent_bone = keep["parent_bone"]
    new.matrix_parent_inverse = keep["parent_inverse"]
    new.matrix_basis = keep["basis"]
    new.color = keep["color"]
    if keep["action"] is not None:
        new.animation_data_create().action = keep["action"]
    new.name = keep["name"]
    return new


def mixed_ids(take):
    """The ids of the takes a group mix (from the PC editor) was made of; empty for other takes."""
    mixed = take.get("mixed")
    return [str(i) for i in mixed if i] if isinstance(mixed, list) else []


def _remove_speaker(obj):
    data = obj.data
    bpy.data.objects.remove(obj, do_unlink=True)
    if data is not None and data.users == 0:
        bpy.data.speakers.remove(data)


def _superseded_speakers(existing, manifest):
    """Speakers from an earlier import that this export replaces with something else.

    A group mixed down in the PC editor arrives as one take that lists the takes it was made
    of: their own speakers go. A group no longer mixed brings its takes back one by one: the
    speaker of the old mix goes. Either way the group is not heard twice.
    """
    incoming = {str(t.get("id", "")) for t in manifest["takes"]}
    now_mixed = set()
    for take in manifest["takes"]:
        now_mixed.update(mixed_ids(take))
    gone = []
    for take_id, obj in existing.items():
        if str(take_id) in incoming:
            continue
        was_mix_of = set(filter(None, str(obj.get(PROP_MIXED, "")).split(",")))
        if str(take_id) in now_mixed or (was_mix_of & incoming):
            gone.append(take_id)
    return gone


def import_speakers(context, manifest, base_dir, frame_zero, location, replace_existing, pack, group_by_event=True):
    """Returns ``(created, updated, missing_files, removed)``; `removed` counts speakers replaced
    by a group mix, or by the takes of a group no longer mixed (see _superseded_speakers)."""
    scene = context.scene
    fps = scene_fps(scene)
    project_id = str(manifest.get("id", ""))
    collection = _ensure_collection(scene, str(manifest.get("name", "Untitled")))
    parents = _GroupParents(scene, manifest, project_id, collection, location) if group_by_event else None

    existing = {}
    if replace_existing:
        for obj in scene.objects:
            if obj.type == 'SPEAKER' and obj.get(PROP_PROJECT) == project_id:
                existing[obj.get(PROP_TAKE)] = obj

    removed = 0
    for take_id in _superseded_speakers(existing, manifest):
        _remove_speaker(existing.pop(take_id))
        removed += 1

    created = updated = missing = 0
    touched = []
    for take in manifest["takes"]:
        parts = _take_parts(take)
        path = os.path.join(base_dir, *parts) if parts else ""
        if not path or not os.path.isfile(path):
            missing += 1
            continue

        start = frame_for(take_start_ms(take), fps, frame_zero)
        name = str(take.get("name") or os.path.splitext(parts[-1])[0])

        obj = existing.get(take.get("id"))
        strip = _sound_strip(obj) if obj else None
        is_new = obj is None
        if obj is not None and strip is None:
            # The user removed the strip; rebuild the speaker where it stood.
            matrix = obj.matrix_world.copy()
            bpy.data.objects.remove(obj)
            obj = _new_speaker(context, location)
            obj.matrix_world = matrix
            strip = _sound_strip(obj)
            updated += 1
        elif obj is None:
            obj = _new_speaker(context, location)
            strip = _sound_strip(obj)
            for other in list(obj.users_collection):
                other.objects.unlink(obj)
            collection.objects.link(obj)
            # Only on first import: after that, muting is yours to change in Blender.
            obj.data.muted = bool(take.get("muted", False))
            created += 1
        else:
            updated += 1

        current = obj.data.sound
        if current is not None and _same_file(bpy.path.abspath(current.filepath, library=current.library), path):
            sound = current   # the same audio (e.g. the same take, unpacked elsewhere): keep it as it is
        else:
            sound = _load_sound(path, pack)
        if current is not None and current != sound:
            # A changed file (a re-trimmed sound, a new group mix): a new speaker object, or it
            # would stay silent.
            obj.data.sound = sound
            obj = _rebuild_speaker(context, obj, location)
            strip = _sound_strip(obj)
        obj.name = name
        obj.data.name = name
        obj.data.sound = sound
        # Volume and pitch come from the PC editor. A phone export has neither, so re-importing
        # one leaves whatever was set in Blender alone.
        volume, pitch = take_volume(take, most=1.0), take_pitch(take)
        if volume is not None:
            obj.data.volume = volume
        if pitch is not None:
            obj.data.pitch = pitch
        # Pitch is a playback-rate change, so the sound is shorter or longer by the same factor.
        end = start + max(1.0, float(take.get("duration_ms", 0)) * fps / 1000.0 / obj.data.pitch)
        obj[PROP_PROJECT] = project_id
        obj[PROP_TAKE] = take.get("id", "")
        if mixed_ids(take):
            obj[PROP_MIXED] = ",".join(mixed_ids(take))
        elif PROP_MIXED in obj.keys():
            del obj[PROP_MIXED]
        if take.get("notes"):
            obj["foleyrec_notes"] = str(take["notes"])
        _set_strip_range(strip, start, end)
        strip.name = name
        if parents is not None:
            parents.place(obj, take, is_new)
        touched.append(obj)

    for obj in context.view_layer.objects:
        obj.select_set(False)
    for obj in touched:
        if obj.name in context.view_layer.objects:
            obj.select_set(True)
    if touched and touched[-1].name in context.view_layer.objects:
        context.view_layer.objects.active = touched[-1]
    return created, updated, missing, removed


# --------------------------------------------------------------------------- sequencer


def _strips_of(editor):
    # Renamed from "sequences" in Blender 5.0.
    return editor.strips if hasattr(editor, "strips") else editor.sequences


def _retime(strip, pitch):
    """Plays a sound strip `pitch` times faster, pitch going up with the speed like tape.

    Sound strips have no pitch setting of their own (Blender 4.2+), so this moves a retiming
    key. Strips end on whole frames, so the factor is only as exact as a whole-frame length
    allows; speakers take the pitch exactly.
    """
    if not hasattr(strip, "retiming_keys"):
        return
    start, end = strip.frame_final_start, strip.frame_final_end
    strip.pitch_correction = False
    keys = strip.retiming_keys
    if len(keys) < 2:
        keys.add(timeline_frame=end)
    keys[len(keys) - 1].timeline_frame = start + max(1, int(round((end - start) / pitch)))


def import_sequencer(context, manifest, base_dir, frame_zero, replace_existing, pack):
    """Returns ``(created, updated, missing_files)``. Sequencer strips sit on whole frames."""
    scene = context.scene
    fps = scene_fps(scene)
    project_id = str(manifest.get("id", ""))
    editor = scene.sequence_editor or scene.sequence_editor_create()
    strips = _strips_of(editor)

    replaced = set()
    if replace_existing:
        for strip in list(strips):
            if strip.type == 'SOUND' and strip.get(PROP_PROJECT) == project_id:
                replaced.add(strip.get(PROP_TAKE))
                strips.remove(strip)

    first_free = max((s.channel for s in strips), default=0) + 1
    lanes = []  # end frame of the last strip placed in each of our channels

    created = updated = missing = 0
    for take in sorted(manifest["takes"], key=take_start_ms):
        parts = _take_parts(take)
        path = os.path.join(base_dir, *parts) if parts else ""
        if not path or not os.path.isfile(path):
            missing += 1
            continue

        start = int(round(frame_for(take_start_ms(take), fps, frame_zero)))
        pitch = take_pitch(take) or 1.0
        length = max(1.0, float(take.get("duration_ms", 0)) * fps / 1000.0 / pitch)
        for lane, lane_end in enumerate(lanes):
            if lane_end <= start:
                break
        else:
            lane = len(lanes)
            lanes.append(0)
        lanes[lane] = start + length

        name = str(take.get("name") or os.path.splitext(parts[-1])[0])
        strip = strips.new_sound(name, path, first_free + lane, start)
        strip[PROP_PROJECT] = project_id
        strip[PROP_TAKE] = take.get("id", "")
        strip.mute = bool(take.get("muted", False))
        volume = take_volume(take)
        if volume is not None:
            strip.volume = volume
        if abs(pitch - 1.0) > 1e-6:
            _retime(strip, pitch)
        if pack and strip.sound.packed_file is None:
            strip.sound.pack()
        if take.get("id") in replaced:
            updated += 1
        else:
            created += 1
    return created, updated, missing


# --------------------------------------------------------------------------- operator


class IMPORT_SCENE_OT_foleyrec(bpy.types.Operator, ImportHelper):
    """Import sounds recorded with the FoleyRec phone app at the frames they were recorded against"""

    bl_idname = "import_scene.foleyrec"
    bl_label = "Import FoleyRec"
    bl_options = {'REGISTER', 'UNDO'}

    filename_ext = ".zip"
    filter_glob: StringProperty(default="*.zip;*.json", options={'HIDDEN'})

    target: EnumProperty(
        name="Add As",
        items=(
            ('SPEAKERS', "Speakers", "One Speaker object per take, timed with an NLA sound strip"),
            ('SEQUENCER', "Sequencer Strips", "Sound strips in this scene's Video Sequencer"),
        ),
        default='SPEAKERS',
    )
    frame_zero: IntProperty(
        name="Video Starts at Frame",
        description="Scene frame that shows the first frame of the video you recorded against",
        default=1,
    )
    location: EnumProperty(
        name="Place Speakers At",
        description="Speakers are 3D sound sources: the further from the camera, the quieter",
        items=(
            ('CURSOR', "3D Cursor", "At the 3D cursor"),
            ('CAMERA', "Active Camera", "At the scene camera, so the sound plays at full volume"),
            ('ORIGIN', "World Origin", "At the center of the world"),
        ),
        default='CURSOR',
    )
    replace_existing: BoolProperty(
        name="Update Existing",
        description="Re-time takes that were imported before instead of adding them again",
        default=True,
    )
    group_by_event: BoolProperty(
        name="Group by Event Group",
        description="Put the speakers of each event group under one parent object, "
                    "so a group can be moved or hidden as a whole. Each speaker stays editable on its own",
        default=True,
    )
    pack: BoolProperty(
        name="Pack Into .blend",
        description="Store the sounds inside the .blend file",
        default=False,
    )

    def invoke(self, context, event):
        self.frame_zero = context.scene.frame_start
        return super().invoke(context, event)

    def draw(self, context):
        layout = self.layout
        layout.use_property_split = True
        layout.use_property_decorate = False
        layout.prop(self, "target")
        layout.prop(self, "frame_zero")
        if self.target == 'SPEAKERS':
            layout.prop(self, "location")
            layout.prop(self, "group_by_event")
        layout.prop(self, "replace_existing")
        layout.prop(self, "pack")

    def execute(self, context):
        scene = context.scene
        blend_dir = os.path.dirname(bpy.data.filepath) if bpy.data.is_saved else ""
        try:
            manifest, base_dir = load_export(self.filepath, blend_dir)
        except FoleyRecError as ex:
            self.report({'ERROR'}, str(ex))
            return {'CANCELLED'}

        version = manifest.get("version", 1)
        if isinstance(version, int) and version > SUPPORTED_VERSION:
            self.report({'WARNING'}, "This export is from a newer FoleyRec; update the add-on if something looks off")

        if self.target == 'SEQUENCER':
            created, updated, missing = import_sequencer(
                context, manifest, base_dir, self.frame_zero, self.replace_existing, self.pack)
            removed = 0  # strips of the project are all rebuilt, so mixes need nothing extra
            what = "sequencer strip"
        else:
            if self.location == 'CAMERA' and scene.camera:
                location = scene.camera.matrix_world.translation.copy()
            elif self.location == 'ORIGIN':
                location = (0.0, 0.0, 0.0)
            else:
                location = scene.cursor.location.copy()
            created, updated, missing, removed = import_speakers(
                context, manifest, base_dir, self.frame_zero, location, self.replace_existing, self.pack,
                self.group_by_event)
            what = "speaker"

        if created + updated == 0:
            self.report({'ERROR'}, "No takes could be imported (%d sound file(s) missing)" % missing)
            return {'CANCELLED'}

        message = "FoleyRec: %d %s%s added" % (created, what, "" if created == 1 else "s")
        if updated:
            message += ", %d updated" % updated
        if removed:
            message += ", %d removed (a group was mixed down, or split up again)" % removed
        notes = []
        if missing:
            notes.append("%d sound file(s) missing" % missing)
        loud = louder_than_speakers_allow(manifest) if self.target != 'SEQUENCER' else 0
        if loud:
            notes.append("%d sound(s) were turned up above 0 dB, but speakers stop at 100%% volume "
                         "(import as Sequencer Strips to keep the boost)" % loud)
        video_fps = (manifest.get("video") or {}).get("fps")
        if isinstance(video_fps, (int, float)) and abs(video_fps - scene_fps(scene)) > 0.01:
            notes.append("video is %g fps, scene is %g fps (placed by time)" % (video_fps, scene_fps(scene)))
        if notes:
            self.report({'WARNING'}, message + " - " + "; ".join(notes))
        else:
            self.report({'INFO'}, message)
        return {'FINISHED'}


# --------------------------------------------------------------------------- sidebar panel


def _strip_start_frame(strip):
    # "left_handle" replaces "frame_final_start", which is deprecated from Blender 5.x.
    if hasattr(strip, "left_handle"):
        return strip.left_handle
    return strip.frame_final_start


def imported_speakers(scene):
    """``(object, nla_strip_or_None)`` for every FoleyRec speaker in the scene, earliest first."""
    found = []
    for obj in scene.objects:
        if obj.type == 'SPEAKER' and PROP_TAKE in obj.keys():
            strip = _sound_strip(obj)
            found.append((strip.frame_start if strip else float("inf"), obj.name, obj, strip))
    found.sort(key=lambda entry: entry[:2])
    return [(obj, strip) for _, _, obj, strip in found]


def grouped_speakers(scene):
    """FoleyRec speakers arranged for display: ``[(group_empty_or_None, [(object, strip), ...]), ...]``.

    Groups come in the order of their earliest sound; speakers without a group come last.
    """
    groups = {}
    loose = []
    for obj, strip in imported_speakers(scene):
        parent = obj.parent
        if parent is not None and parent.type == 'EMPTY' and PROP_GROUP in parent.keys():
            groups.setdefault(parent.name, (parent, []))[1].append((obj, strip))
        else:
            loose.append((obj, strip))
    result = list(groups.values())  # imported_speakers is in time order, so this is too
    if loose:
        result.append((None, loose))
    return result


def imported_strips(scene):
    """FoleyRec sound strips in the scene's sequencer, earliest first."""
    editor = scene.sequence_editor
    if editor is None:
        return []
    found = [s for s in _strips_of(editor) if s.type == 'SOUND' and PROP_TAKE in s.keys()]
    found.sort(key=lambda s: (_strip_start_frame(s), s.name))
    return found


def _frame_text(frame):
    shown = round(frame, 1)
    return "%d" % shown if shown == int(shown) else "%.1f" % shown


class FOLEYREC_OT_select_take(bpy.types.Operator):
    bl_idname = "foleyrec.select_take"
    bl_label = "Go to FoleyRec Sound"
    bl_options = {'REGISTER', 'UNDO'}

    name: StringProperty(options={'HIDDEN', 'SKIP_SAVE'})
    kind: EnumProperty(
        items=(('SPEAKER', "Speaker", ""), ('STRIP', "Sequencer Strip", ""), ('GROUP', "Event Group", "")),
        default='SPEAKER',
        options={'HIDDEN', 'SKIP_SAVE'},
    )
    play: BoolProperty(default=False, options={'HIDDEN', 'SKIP_SAVE'})
    extend: BoolProperty(default=False, options={'HIDDEN', 'SKIP_SAVE'})

    @classmethod
    def description(cls, context, properties):
        if properties.kind == 'GROUP':
            return "Select this event group's parent object. Moving it moves all of the group's speakers.\nShift-click to add it to the selection"
        if properties.play:
            return "Jump to where this sound starts and play from there"
        text = "Select this sound and move the playhead to where it starts.\nShift-click to add it to the selection"
        if properties.kind == 'SPEAKER':
            obj = context.scene.objects.get(properties.name)
            notes = obj.get("foleyrec_notes") if obj else None
            if notes:
                text = "%s\n\n%s" % (notes, text)
        return text

    def invoke(self, context, event):
        self.extend = event.shift
        return self.execute(context)

    def execute(self, context):
        scene = context.scene
        if self.kind == 'STRIP':
            editor = scene.sequence_editor
            strips = _strips_of(editor) if editor else None
            strip = strips.get(self.name) if strips else None
            if strip is None:
                self.report({'WARNING'}, "That strip is no longer in the sequencer")
                return {'CANCELLED'}
            if not self.extend:
                for other in strips:
                    other.select = False
            strip.select = True
            editor.active_strip = strip
            start = _strip_start_frame(strip)
        else:
            obj = scene.objects.get(self.name)
            if obj is None:
                self.report({'WARNING'}, "That object is no longer in the scene")
                return {'CANCELLED'}
            view_layer = context.view_layer
            if context.mode != 'OBJECT' and bpy.ops.object.mode_set.poll():
                bpy.ops.object.mode_set(mode='OBJECT')
            if not self.extend:
                for other in view_layer.objects:
                    other.select_set(False)
            if obj.name in view_layer.objects and obj.visible_get(view_layer=view_layer):
                obj.select_set(True)
                view_layer.objects.active = obj
            else:
                self.report({'INFO'}, "\"%s\" is hidden, so it could not be selected" % obj.name)
            if self.kind == 'GROUP':
                return {'FINISHED'}  # a group has no single moment to jump to
            strip = _sound_strip(obj)
            start = strip.frame_start if strip else scene.frame_current

        # Park on the last whole frame at or before the start so the head of the sound is heard.
        scene.frame_set(int(math.floor(start + 1e-6)))
        if self.play and context.screen and not context.screen.is_animation_playing:
            bpy.ops.screen.animation_play()
        return {'FINISHED'}


class VIEW3D_PT_foleyrec(bpy.types.Panel):
    bl_label = "FoleyRec"
    bl_idname = "VIEW3D_PT_foleyrec"
    bl_space_type = 'VIEW_3D'
    bl_region_type = 'UI'
    bl_category = "FoleyRec"

    def draw(self, context):
        layout = self.layout
        scene = context.scene
        layout.operator(IMPORT_SCENE_OT_foleyrec.bl_idname, text="Import...", icon='IMPORT')

        speakers = imported_speakers(scene)
        strips = imported_strips(scene)
        if not speakers and not strips:
            layout.label(text="No sounds imported yet")
            return

        if speakers:
            active = context.view_layer.objects.active
            arranged = grouped_speakers(scene)
            has_groups = any(parent is not None for parent, _ in arranged)
            if not has_groups:
                self._header(layout, "Speakers")
            for parent, members in arranged:
                if has_groups:
                    # One box per event group, headed by the object that moves the whole group.
                    box = layout.box()
                    head = box.row(align=True)
                    if parent is not None:
                        op = head.operator(FOLEYREC_OT_select_take.bl_idname, text=parent.name, icon='EMPTY_AXIS',
                                           depress=parent == active and parent.select_get())
                        op.name, op.kind, op.play = parent.name, 'GROUP', False
                    else:
                        head.label(text="No group")
                    col = box.column(align=True)
                else:
                    col = layout.column(align=True)
                for obj, strip in members:
                    is_active = obj == active and obj.select_get()
                    frame = _frame_text(strip.frame_start) if strip else "-"
                    self._row(col, 'SPEAKER', obj.name, 'SPEAKER', is_active, frame, obj.data, "muted", obj.data.muted)

        if strips:
            active = scene.sequence_editor.active_strip
            self._header(layout, "Sequencer Strips")
            col = layout.column(align=True)
            for strip in strips:
                is_active = strip == active and strip.select
                frame = _frame_text(_strip_start_frame(strip))
                self._row(col, 'STRIP', strip.name, 'SEQ_SEQUENCER', is_active, frame, strip, "mute", strip.mute)

    @staticmethod
    def _header(layout, title):
        row = layout.row()
        row.label(text=title)
        sub = row.row()
        sub.alignment = 'RIGHT'
        sub.label(text="Frame      ")

    @staticmethod
    def _row(col, kind, name, icon, is_active, frame, mute_owner, mute_prop, muted):
        split = col.split(factor=0.7, align=True)
        left = split.row(align=True)
        op = left.operator(FOLEYREC_OT_select_take.bl_idname, text="", icon='PLAY')
        op.name, op.kind, op.play = name, kind, True
        op = left.operator(FOLEYREC_OT_select_take.bl_idname, text=name, icon=icon, depress=is_active)
        op.name, op.kind, op.play = name, kind, False

        right = split.row(align=True)
        label = right.row(align=True)
        label.alignment = 'RIGHT'
        label.label(text=frame)
        # Despite the names, MUTE_IPO_ON is the speaker *with* sound waves (checked in 5.2).
        right.prop(mute_owner, mute_prop, text="", icon='MUTE_IPO_OFF' if muted else 'MUTE_IPO_ON')


def _menu_import(self, context):
    self.layout.operator(IMPORT_SCENE_OT_foleyrec.bl_idname, text="FoleyRec (.zip, .json)")


_CLASSES = (IMPORT_SCENE_OT_foleyrec, FOLEYREC_OT_select_take, VIEW3D_PT_foleyrec)


def register():
    for cls in _CLASSES:
        bpy.utils.register_class(cls)
    bpy.types.TOPBAR_MT_file_import.append(_menu_import)
    # Sound Scrub (scrub copies, and the live link with FoleyStudio): its own module, see there.
    sound_scrub.register()


def unregister():
    sound_scrub.unregister()
    bpy.types.TOPBAR_MT_file_import.remove(_menu_import)
    for cls in reversed(_CLASSES):
        bpy.utils.unregister_class(cls)
