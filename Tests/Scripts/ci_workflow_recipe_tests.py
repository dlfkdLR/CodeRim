#!/usr/bin/env python3
"""Verify which GitHub workflow changes invalidate an Apple build cache."""
from pathlib import Path
import json
import os
import subprocess
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[2] / "Scripts/ci_workflow_recipe.rb"
PATH = ".github/workflows/test.yml"
WORKFLOW = """name: Test
jobs:
  apple:
    runs-on: macos-26
    env:
      ON: on
      YES: keep
  other:
    runs-on: ubuntu-24.04
"""


def read_yaml(path):
    return json.loads(subprocess.check_output([
        "ruby", "-rjson", "-rpsych", "-e", "puts JSON.generate(Psych.parse_file(ARGV[0]).to_ruby)", path
    ], text=True))


class WorkflowRecipeTests(unittest.TestCase):
    def digest(self, source, reference=PATH, filename=PATH):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / filename
            path.parent.mkdir(parents=True)
            path.write_text(source)
            return subprocess.check_output(["ruby", SCRIPT, reference, "apple"], cwd=directory, text=True)

    def test_job_environment_values_and_keys(self):
        original = self.digest(WORKFLOW)
        for changed in ["      ON: yes", "      ON: 2026-12-05", "      OFF: on"]:
            with self.subTest(changed=changed):
                self.assertNotEqual(original, self.digest(WORKFLOW.replace("      ON: on", changed)))
        other_job = WORKFLOW.replace("ubuntu-24.04", "2026-12-05")
        self.assertEqual(original, self.digest(other_job))

    def test_caller_reference_and_global_options(self):
        original = self.digest(WORKFLOW)
        self.assertEqual(original, self.digest(WORKFLOW, "owner/repo/" + PATH + "@refs/heads/main"))
        self.assertEqual(original, self.digest(WORKFLOW, "owner/repo/" + PATH + "@release.yml"))
        filename = ".github/workflows/check@nightly.yml"
        self.assertEqual(original, self.digest(WORKFLOW, "owner/repo/" + filename + "@refs/heads/main", filename))
        self.assertNotEqual(original, self.digest("defaults:\n  run:\n    shell: zsh\n" + WORKFLOW))

    def test_referenced_alias_and_aliased_key(self):
        linked = WORKFLOW.replace(
            "  apple:", "  source:\n    runs-on: macos-26\n    env: &cfg {FLAG: on}\n  apple:"
        ).replace("    env:\n      ON: on\n      YES: keep", "    env: *cfg")
        key_alias = WORKFLOW.replace("name: Test", "name: &selected apple").replace("  apple:", "  *selected :")
        self.assertNotEqual(self.digest(linked), self.digest(linked.replace("FLAG: on", "FLAG: yes")))
        # A key alias can refer to a declaration outside the selected job.
        self.assertNotEqual(self.digest(key_alias), self.digest(key_alias.replace("ubuntu-24.04", "macos-26")))


class MigrationRecipeTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        (self.root / "Scripts").mkdir()
        (self.root / "Scripts" / SCRIPT.name).write_bytes(SCRIPT.read_bytes())
        self.workflows = self.root / ".github/workflows"
        self.workflows.mkdir(parents=True)
        self.ci = self.workflows / "ci.yml"
        self.parity = self.workflows / "rust-migration.yml"
        self.ci.write_text("jobs:\n  apple-tests: {timeout-minutes: 60}\n  release-build: {timeout-minutes: 60}\n")
        self.parity.write_text("jobs:\n  macos-tests: {timeout-minutes: 60}\n  macos-package-build: {timeout-minutes: 60}\n")
        action = SCRIPT.parents[1] / ".github/actions/swift-cache/action.yml"
        self.command = subprocess.check_output([
            "ruby", "-rpsych", "-e", 'puts Psych.parse_file(ARGV[0]).to_ruby["runs"]["steps"].find '
            '{ |step| step["id"] == "recipe" }.fetch("run")', action], text=True)

    def test_simulator_cache_tracks_its_job_and_ignores_other_jobs(self):
        path = self.parity.relative_to(self.root)
        source = (SCRIPT.parents[1] / path).read_text()

        def digest(workflow):
            self.parity.write_text(workflow)
            return subprocess.check_output(["ruby", SCRIPT, path, "mobile-contracts"], cwd=self.root)

        original = digest(source)
        unrelated = source.replace("\njobs:\n", "\njobs:\n  other: {runs-on: macos-26, steps: [{run: echo other}]}\n", 1)
        self.assertNotEqual(source, unrelated)
        self.assertEqual(original, digest(unrelated))
        changed = source.replace("  mobile-contracts:\n", "  mobile-contracts:\n    env: {RUSTFLAGS: -Copt-level=1}\n", 1)
        self.assertNotEqual(original, digest(changed))

    def recipe(self, job, event="push", ref="refs/heads/migration/full-rust"):
        path = self.parity if job.startswith("macos-") else self.ci
        variant = {"apple-tests": "tests", "macos-tests": "rust-migration-tests"}.get(job, "release")
        output = self.root / "output"
        output.write_text("")
        env = dict(os.environ, VARIANT=variant, GITHUB_REPOSITORY="owner/repo", GITHUB_JOB=job,
                   WORKFLOW_REF=f"owner/repo/.github/workflows/{path.name}@{ref}",
                   GITHUB_EVENT_NAME=event, GITHUB_REF=ref, GITHUB_OUTPUT=str(output))
        subprocess.run(["bash", "-eo", "pipefail", "-c", self.command], cwd=self.root, env=env, check=True)
        return dict(line.split("=", 1) for line in output.read_text().splitlines())

    def test_late_lookup_reuses_restore_paths_and_never_downloads(self):
        actions = SCRIPT.parents[1] / ".github/actions/swift-cache"

        restore = read_yaml(actions / "action.yml")
        initial = next(s for s in restore["runs"]["steps"] if s.get("id") == "restore")
        late, warning, save = read_yaml(actions / "save/action.yml")["runs"]["steps"]
        self.assertEqual(restore["outputs"]["save-key"]["value"],
                         "${{ steps.restore.outputs.cache-hit != 'true' && steps.restore.outputs.cache-primary-key || '' }}")
        self.assertTrue(initial["uses"].startswith("actions/cache/restore@"))
        self.assertEqual(late["uses"], initial["uses"])
        self.assertEqual(late["id"], "recheck")
        self.assertIs(late["continue-on-error"], True)
        self.assertNotIn("continue-on-error", initial)
        self.assertNotIn("continue-on-error", save)
        self.assertEqual(warning["if"], "steps.recheck.outcome == 'failure'")
        self.assertIn("::warning::", warning["run"])
        self.assertEqual(save["if"], "steps.recheck.outcome == 'failure' || steps.recheck.outputs.cache-hit != 'true'")
        self.assertEqual(save["uses"], initial["uses"].replace("/restore@", "/save@"))
        self.assertEqual(save["with"], {"path": initial["with"]["path"], "key": "${{ inputs.key }}"})
        self.assertEqual(initial["with"]["path"], late["with"]["path"])
        self.assertIn("restore-keys", initial["with"])
        self.assertNotIn("restore-keys", late["with"])
        self.assertIs(late["with"]["lookup-only"], True)
        self.assertEqual(late["with"]["key"], "${{ inputs.key }}")

        for workflow, job in [("ci", "apple-tests"), ("ci", "release-build"),
                              ("rust-migration", "macos-tests"), ("rust-migration", "macos-package-build")]:
            steps = read_yaml(actions.parents[1] / f"workflows/{workflow}.yml")["jobs"][job]["steps"]
            restore_index, = [i for i, s in enumerate(steps) if s.get("id") == "swift-cache"]
            self.assertLess(restore_index, len(steps) - 2)
            self.assertEqual(steps[restore_index]["uses"], "./.github/actions/swift-cache")
            self.assertEqual(steps[-2]["run"], "python3 Scripts/ci_source_mtimes.py save")
            self.assertEqual(steps[-1]["uses"], "./.github/actions/swift-cache/save")
            self.assertEqual(steps[-1]["with"]["key"], "${{ steps.swift-cache.outputs.save-key }}")
            self.assertEqual(steps[-1]["if"], "steps.swift-cache.outputs.save-key != ''")

    def test_release_prepares_rust_before_restoring_swift_outputs(self):
        path = SCRIPT.parents[1] / ".github/workflows/ci.yml"
        workflow = read_yaml(path)
        steps = workflow["jobs"]["release-build"]["steps"]
        targets, = [i for i, s in enumerate(steps) if s.get("run", "").startswith("rustup target add ")]
        rust, = [i for i, s in enumerate(steps) if s.get("id") == "rust-inputs"]
        lookup, = [i for i, s in enumerate(steps) if s.get("id") == "swift-cache"]
        build, = [i for i, s in enumerate(steps) if s.get("run") == "Scripts/build_release.sh"]
        self.assertTrue(targets < rust < lookup < build)
        self.assertIn('python3 Scripts/rust_migration/apple.py prepare-bundle "$inputs"', steps[rust]["run"])
        self.assertIn('echo "path=$inputs" >> "$GITHUB_OUTPUT"', steps[rust]["run"])
        for i in (targets, rust, lookup, build):
            self.assertNotIn("if", steps[i])
            self.assertNotIn("continue-on-error", steps[i])
        prefix = "${{ steps.rust-inputs.outputs.path }}/"
        for key, name in {
            "CODERIM_RUST_ACCOUNTING_ARCHIVE": "libcoderim_accounting_bridge.a",
            "CODERIM_RUST_WIDGET_ARCHIVE": "libcoderim_widget.a",
            "CODERIM_MIGRATION_CLI": "CodeRimCLI",
            "CODERIM_CLAUDE_STATUS_BRIDGE": "CodeRimClaudeBridge",
        }.items():
            self.assertEqual(steps[build]["env"][key], prefix + name)

    def test_only_corresponding_migration_pushes_share_a_recipe(self):
        tests = self.recipe("apple-tests")
        release = self.recipe("release-build")
        self.assertEqual(tests["variant"], "tests")
        self.assertEqual(release["variant"], "release")
        self.assertNotEqual(tests["digest"], release["digest"])
        self.assertEqual(tests, self.recipe("macos-tests"))
        self.assertEqual(release, self.recipe("macos-package-build"))
        self.assertNotEqual(tests, self.recipe("macos-tests", event="pull_request"))
        self.assertNotEqual(release, self.recipe("release-build", ref="refs/heads/main"))

        self.parity.write_text(self.parity.read_text().replace("60", "45", 1))
        self.assertNotEqual(tests, self.recipe("apple-tests"))
        self.assertEqual(release, self.recipe("release-build"))
        self.ci.write_text(self.ci.read_text().replace("release-build: {timeout-minutes: 60}",
                                                        "release-build: {timeout-minutes: 50}"))
        self.assertNotEqual(release, self.recipe("macos-package-build"))


if __name__ == "__main__":
    unittest.main()
