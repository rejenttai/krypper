import importlib.util
import json
import os
from pathlib import Path
import stat
import tempfile
import unittest
from unittest.mock import patch


SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "migrate-workspace-skills.py"
SPEC = importlib.util.spec_from_file_location("migrate_workspace_skills", SCRIPT)
MIGRATOR = importlib.util.module_from_spec(SPEC)
assert SPEC is not None and SPEC.loader is not None
SPEC.loader.exec_module(MIGRATOR)


class WorkspaceSkillMigrationTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.addCleanup(self.temporary.cleanup)
        self.workspace = Path(self.temporary.name)
        self.previous = self.workspace / ".krypper" / "skills"
        self.canonical = self.workspace / ".rejentt" / "skills"
        self.previous.mkdir(parents=True)

    def manifest(self, *, instructions="Preserve the exact text."):
        return (
            "{\n"
            '  "schema": "krypper-skill/v1",\n'
            '  "name": "review",\n'
            '  "description": "Review code",\n'
            f'  "instructions": {json.dumps(instructions)}\n'
            "}\n"
        ).encode()

    def test_dry_run_does_not_change_or_move_previous_data(self):
        source = self.previous / "review.json"
        original = self.manifest()
        source.write_bytes(original)

        self.assertEqual(MIGRATOR.migrate(self.workspace, apply=False), (1, True))
        self.assertEqual(source.read_bytes(), original)
        self.assertFalse(self.canonical.exists())

    def test_apply_renames_all_data_and_replaces_only_the_schema_value(self):
        source = self.previous / "review.json"
        original = self.manifest(instructions="The text krypper-skill/v1 stays as authored.")
        source.write_bytes(original)
        (self.previous / "notes.txt").write_bytes(b"preserved auxiliary file")
        (self.previous / "nested").mkdir()
        nested_manifest = self.previous / "nested" / "other.json"
        nested_manifest.write_bytes(
            b'{"schema":"krypper-skill\\/v1","instructions":"krypper-skill/v1"}'
        )

        self.assertEqual(MIGRATOR.migrate(self.workspace, apply=True), (2, True))

        migrated = (self.canonical / "review.json").read_bytes()
        document = json.loads(migrated)
        self.assertEqual(document["schema"], "rejentt-skill/v1")
        self.assertEqual(document["instructions"], "The text krypper-skill/v1 stays as authored.")
        self.assertEqual((self.canonical / "notes.txt").read_bytes(), b"preserved auxiliary file")
        nested = json.loads((self.canonical / "nested" / "other.json").read_bytes())
        self.assertEqual(nested["schema"], "rejentt-skill/v1")
        self.assertEqual(nested["instructions"], "krypper-skill/v1")
        self.assertFalse(self.previous.exists())

    def test_json_directory_preserves_contents_and_converts_nested_manifest(self):
        group = self.previous / "nested" / "group.json"
        group.mkdir(parents=True)
        original = self.manifest()
        (group / "review.json").write_bytes(original)
        (group / "notes.txt").write_bytes(b"preserve me")

        self.assertEqual(MIGRATOR.migrate(self.workspace, apply=False), (1, True))
        self.assertEqual((group / "review.json").read_bytes(), original)
        self.assertEqual(MIGRATOR.migrate(self.workspace, apply=True), (1, True))
        moved = self.canonical / "nested" / "group.json"
        self.assertEqual(
            (moved / "review.json").read_bytes(),
            original.replace(b"krypper-skill/v1", b"rejentt-skill/v1"),
        )
        self.assertEqual((moved / "notes.txt").read_bytes(), b"preserve me")
        self.assertEqual(MIGRATOR.migrate(self.workspace, apply=True), (0, False))

    def test_json_directory_is_not_a_recovered_manifest(self):
        (self.previous / "review.json").mkdir()
        backup = self.previous / "review.json.rejentt-original"
        backup.write_bytes(self.manifest())
        with self.assertRaises(MIGRATOR.MigrationError):
            MIGRATOR.migrate(self.workspace, apply=True)
        self.assertEqual(backup.read_bytes(), self.manifest())
        self.assertFalse(self.canonical.exists())

    def test_nested_schema_properties_are_not_rewritten_as_top_level_manifests(self):
        source = self.previous / "metadata.json"
        source.write_bytes(b'{"metadata":{"schema":"krypper-skill/v1"}}')

        self.assertEqual(MIGRATOR.migrate(self.workspace, apply=True), (0, True))
        self.assertEqual(
            (self.canonical / "metadata.json").read_bytes(),
            b'{"metadata":{"schema":"krypper-skill/v1"}}',
        )

    def test_read_only_manifest_keeps_its_permissions_and_converts(self):
        source = self.previous / "review.json"
        source.write_bytes(self.manifest())
        source.chmod(0o444)

        MIGRATOR.migrate(self.workspace, apply=True)

        migrated = self.canonical / "review.json"
        self.assertEqual(json.loads(migrated.read_bytes())["schema"], "rejentt-skill/v1")
        self.assertEqual(stat.S_IMODE(migrated.stat().st_mode), 0o444)

    def test_hard_link_requires_an_independent_manifest_before_retry(self):
        source = self.previous / "review.json"
        original = self.manifest()
        source.write_bytes(original)
        other = self.workspace / "shared.json"
        try:
            os.link(source, other)
        except (NotImplementedError, OSError) as error:
            self.skipTest(f"hard links unavailable on this filesystem: {error}")

        for apply in (False, True):
            with self.assertRaisesRegex(
                MIGRATOR.MigrationError, r"review\.json.*independent copy.*dry run"
            ):
                MIGRATOR.migrate(self.workspace, apply=apply)
            self.assertFalse(self.canonical.exists())
            self.assertTrue(source.samefile(other))
            self.assertEqual(other.read_bytes(), original)

        retained = self.workspace / "retained.json"
        source.rename(retained)
        source.write_bytes(original)
        self.assertFalse(source.samefile(other))
        self.assertEqual(MIGRATOR.migrate(self.workspace, apply=False), (1, True))
        self.assertEqual(MIGRATOR.migrate(self.workspace, apply=True), (1, True))
        self.assertTrue(retained.samefile(other))
        self.assertEqual(other.read_bytes(), original)
        migrated = self.canonical / "review.json"
        self.assertEqual(json.loads(migrated.read_bytes())["schema"], "rejentt-skill/v1")

    def test_empty_destination_created_during_rename_is_not_replaced(self):
        source = self.previous / "review.json"
        original = self.manifest()
        source.write_bytes(original)
        rename = MIGRATOR._rename_no_replace

        def create_destination_then_rename(origin, destination):
            destination.mkdir(parents=True)
            return rename(origin, destination)

        with patch.object(
            MIGRATOR, "_rename_no_replace", side_effect=create_destination_then_rename
        ):
            with self.assertRaises(MIGRATOR.MigrationError):
                MIGRATOR.migrate(self.workspace, apply=True)

        self.assertTrue(source.is_file())
        self.assertEqual(source.read_bytes(), original)
        self.assertTrue(self.canonical.is_dir())
        self.assertEqual(list(self.canonical.iterdir()), [])

    def test_retry_finishes_after_atomic_manifest_replacement_was_interrupted(self):
        source = self.previous / "review.json"
        original = self.manifest()
        source.write_bytes(original)

        with patch.object(MIGRATOR, "_replace_manifest", side_effect=OSError("simulated failure")):
            with self.assertRaises(OSError):
                MIGRATOR.migrate(self.workspace, apply=True)

        self.assertFalse(self.previous.exists())
        self.assertEqual((self.canonical / "review.json").read_bytes(), original)
        self.assertEqual(list(self.canonical.glob(".rejentt-manifest-*")), [])

        self.assertEqual(MIGRATOR.migrate(self.workspace, apply=True), (1, True))
        self.assertEqual(
            json.loads((self.canonical / "review.json").read_bytes())["schema"],
            "rejentt-skill/v1",
        )

    def test_save_after_pending_read_survives_canonical_retry(self):
        self.canonical.parent.mkdir()
        self.previous.rename(self.canonical)
        target = self.canonical / "review.json"
        target.write_bytes(self.manifest())
        edited = self.manifest(instructions="Updated in editor")
        replace = MIGRATOR._replace_manifest

        def save_then_replace(path, expected, contents):
            path.write_bytes(edited)
            replace(path, expected, contents)

        with patch.object(MIGRATOR, "_replace_manifest", side_effect=save_then_replace):
            with self.assertRaises(MIGRATOR.MigrationError):
                MIGRATOR.migrate(self.workspace, apply=True)
        self.assertEqual(target.read_bytes(), edited)
        self.assertEqual(MIGRATOR.migrate(self.workspace, apply=True), (1, True))
        self.assertEqual(json.loads(target.read_bytes())["instructions"], "Updated in editor")
        self.assertEqual((self.canonical / "review.json.rejentt-original").read_bytes(), edited)
        self.assertEqual(MIGRATOR.migrate(self.workspace, apply=True), (0, False))

    def test_concurrent_publish_keeps_both_versions_and_closes_stage(self):
        (self.previous / "review.json").write_bytes(self.manifest())
        target = self.canonical / "review.json"
        edited = self.manifest(instructions="Saved during publish")
        rename = MIGRATOR._rename_no_replace
        make = tempfile.mkstemp
        descriptors = []

        def remember_stage(*args, **kwargs):
            fd, name = make(*args, **kwargs)
            descriptors.append(fd)
            return fd, name

        def concurrent_save(origin, destination):
            if destination == target and origin.name.startswith(".rejentt-manifest-"):
                with self.assertRaises(OSError):
                    os.fstat(descriptors[0])
                target.write_bytes(edited)
            rename(origin, destination)

        with patch.object(tempfile, "mkstemp", side_effect=remember_stage), patch.object(
            MIGRATOR, "_rename_no_replace", side_effect=concurrent_save
        ):
            with self.assertRaisesRegex(MIGRATOR.MigrationError, "both preserved"):
                MIGRATOR.migrate(self.workspace, apply=True)
        self.assertEqual(target.read_bytes(), edited)
        self.assertEqual((self.canonical / "review.json.rejentt-original").read_bytes(), self.manifest())

    def test_interruption_leaves_recoverable_original_and_requires_recovery(self):
        (self.previous / "review.json").write_bytes(self.manifest())
        target = self.canonical / "review.json"
        rename = MIGRATOR._rename_no_replace

        def interrupt(origin, destination):
            if destination == target:
                raise KeyboardInterrupt
            rename(origin, destination)

        with patch.object(MIGRATOR, "_rename_no_replace", side_effect=interrupt):
            with self.assertRaises(KeyboardInterrupt):
                MIGRATOR.migrate(self.workspace, apply=True)
        with self.assertRaisesRegex(MIGRATOR.MigrationError, "restore"):
            MIGRATOR.migrate(self.workspace, apply=True)
        backup = self.canonical / "review.json.rejentt-original"
        self.assertEqual(backup.read_bytes(), self.manifest())
        backup.rename(target)
        self.assertEqual(MIGRATOR.migrate(self.workspace, apply=True), (1, True))

    def test_rename_syncs_both_parents_and_workspace_even_without_manifests(self):
        synced = []
        with patch.object(MIGRATOR, "_sync_directory", side_effect=synced.append):
            MIGRATOR.migrate(self.workspace, apply=True)
        self.assertEqual(synced, [
            self.canonical.parent.resolve(), self.previous.parent.resolve(),
            self.workspace.resolve(), self.workspace.resolve(),
        ])

    def test_sync_failure_propagates_and_retry_can_finish(self):
        (self.previous / "review.json").write_bytes(self.manifest())
        with patch.object(MIGRATOR, "_sync_directory", side_effect=OSError("sync failed")):
            with self.assertRaisesRegex(OSError, "sync failed"):
                MIGRATOR.migrate(self.workspace, apply=True)
        self.assertEqual((self.canonical / "review.json").read_bytes(), self.manifest())
        self.assertEqual(MIGRATOR.migrate(self.workspace, apply=True), (1, True))

    def test_retry_syncs_nested_manifest_parent_after_publication_failure(self):
        nested = self.previous / "nested"
        nested.mkdir()
        (nested / "review.json").write_bytes(self.manifest())
        target = self.canonical / "nested" / "review.json"
        backup = target.with_name(target.name + MIGRATOR.BACKUP_SUFFIX)
        sync = MIGRATOR._sync_directory

        def fail_after_publish(parent):
            if parent == target.parent.resolve() and target.exists() and backup.exists():
                raise OSError("publication sync failed")
            sync(parent)

        with patch.object(MIGRATOR, "_sync_directory", side_effect=fail_after_publish):
            with self.assertRaisesRegex(OSError, "publication sync failed"):
                MIGRATOR.migrate(self.workspace, apply=True)
            published = target.read_bytes()
            self.assertEqual(json.loads(published)["schema"], MIGRATOR.CANONICAL_SCHEMA)
            self.assertEqual(MIGRATOR.migrate(self.workspace, apply=False), (0, False))
            with self.assertRaisesRegex(OSError, "publication sync failed"):
                MIGRATOR.migrate(self.workspace, apply=True)

        with patch.object(MIGRATOR, "_sync_directory", wraps=sync) as retried:
            self.assertEqual(MIGRATOR.migrate(self.workspace, apply=True), (0, False))
            retried.assert_any_call(target.parent.resolve())
        self.assertEqual(target.read_bytes(), published)
        self.assertEqual(backup.read_bytes(), self.manifest())

    def test_existing_backup_and_manifest_are_not_overwritten(self):
        (self.previous / "review.json").write_bytes(self.manifest())
        (self.previous / "review.json.rejentt-original").write_bytes(b"earlier edit")
        with self.assertRaisesRegex(MIGRATOR.MigrationError, "existing backup"):
            MIGRATOR.migrate(self.workspace, apply=True)
        self.assertEqual((self.canonical / "review.json").read_bytes(), self.manifest())
        self.assertEqual((self.canonical / "review.json.rejentt-original").read_bytes(), b"earlier edit")

    def test_canonical_collision_preserves_both_directories(self):
        source = self.previous / "review.json"
        source.write_bytes(self.manifest())
        self.canonical.mkdir(parents=True)
        destination = self.canonical / "existing.json"
        destination.write_bytes(b"existing canonical file")

        with self.assertRaises(MIGRATOR.MigrationError):
            MIGRATOR.migrate(self.workspace, apply=True)

        self.assertEqual(source.read_bytes(), self.manifest())
        self.assertEqual(destination.read_bytes(), b"existing canonical file")

    def test_invalid_json_is_preserved_while_the_directory_is_renamed(self):
        source = self.previous / "broken.json"
        source.write_bytes(b"{")

        MIGRATOR.migrate(self.workspace, apply=True)

        self.assertEqual((self.canonical / "broken.json").read_bytes(), b"{")
        self.assertFalse(self.previous.exists())

    def test_duplicate_schema_fields_are_refused_before_directory_rename(self):
        source = self.previous / "review.json"
        source.write_bytes(b'{"schema":"krypper-skill/v1","schema":"other"}')
        original = source.read_bytes()

        with self.assertRaises(MIGRATOR.MigrationError):
            MIGRATOR.migrate(self.workspace, apply=True)

        self.assertEqual(source.read_bytes(), original)
        self.assertFalse(self.canonical.exists())


if __name__ == "__main__":
    unittest.main()
