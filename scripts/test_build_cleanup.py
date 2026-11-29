"""Exercise the Make entry points with a recording Docker CLI."""
import importlib.util
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch


ROOT = Path(__file__).resolve().parent.parent
REGISTRY_MOUNT = "debugbundle-rust-registry:/usr/local/cargo/registry"
TEMPORARY_MOUNT = "test-target-volume:/target"


class BuildCleanupTests(unittest.TestCase):
    def run_make(self, target, fail_fuzz_build=False, fail_browser_run=False):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for name in ("Makefile", "Cargo.toml"):
                shutil.copyfile(ROOT / name, root / name)
            (root / "scripts").mkdir()
            (root / "scripts/seed-fuzz.py").write_text("")
            (root / "scripts/native-package.py").write_text("")
            docker = root / "docker"
            docker.write_text(
                f"#!{sys.executable}\n"
                "import json, os, pathlib, sys\n"
                "args = sys.argv[1:]\n"
                "with open(os.environ['DOCKER_CALLS'], 'a') as file:\n"
                "    file.write(json.dumps(args) + '\\n')\n"
                "if args[:2] == ['volume', 'create']:\n"
                "    print('test-target-volume')\n"
                "if os.environ['FAIL_FUZZ_BUILD'] == '1' and args[-2:] == ['scripts/check-fuzz.sh', 'build']:\n"
                "    sys.exit(42)\n"
                "hosts = [arg for arg in args if arg.startswith('DEBUGBUNDLE_BROWSER_HOST=/work/')]\n"
                "if hosts:\n"
                "    host = pathlib.Path(hosts[0].split('=/work/', 1)[1])\n"
                "    if args[-2:] == ['scripts/check-package-consumers.sh', 'browser']:\n"
                "        host.touch()\n"
                "    else:\n"
                "        assert host.is_file()\n"
                "        if os.environ['FAIL_BROWSER_RUN'] == '1':\n"
                "            sys.exit(42)\n"
            )
            docker.chmod(0o755)
            calls = root / "calls.jsonl"
            env = dict(os.environ, PATH=str(root) + os.pathsep + os.environ["PATH"],
                       DOCKER_CALLS=str(calls), FAIL_FUZZ_BUILD=str(int(fail_fuzz_build)),
                       FAIL_BROWSER_RUN=str(int(fail_browser_run)))
            # This test starts an independent Make invocation with its own flags.
            env.pop("MAKEFLAGS", None)
            env.pop("MFLAGS", None)
            result = subprocess.run(["make", target], cwd=root, env=env, capture_output=True, text=True)
            self.assertFalse(list(root.glob(".tmp/relay-host.*")))
            return result, [json.loads(line) for line in calls.read_text().splitlines()]

    def test_regular_tests_and_package_use_disposable_targets(self):
        for target in ("test", "package", "fuzz-build"):
            with self.subTest(target=target):
                result, calls = self.run_make(target)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                runs = [args for args in calls if args[0] == "run"]
                self.assertTrue(runs)
                for args in runs:
                    self.assertIn("--rm", args)
                    self.assertIn("/target", args)
                    self.assertIn(REGISTRY_MOUNT, args)
                if target == "package":
                    self.assertEqual(len(runs), 1)
                    self.assertIn("cargo package --locked --allow-dirty", runs[0][-1])
                    self.assertIn("scripts/check-package-consumers.sh export", runs[0][-1])

    def test_fuzz_shares_its_target_and_keeps_execution_offline(self):
        result, calls = self.run_make("fuzz")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        build = next(args for args in calls if args[-2:] == ["scripts/check-fuzz.sh", "build"])
        run = next(args for args in calls if args[-2:] == ["scripts/check-fuzz.sh", "run"])
        for args in (build, run):
            self.assertIn(TEMPORARY_MOUNT, args)
            self.assertIn(REGISTRY_MOUNT, args)
        self.assertIn("--network", run)
        self.assertEqual(run[run.index("--network") + 1], "none")
        self.assertIn("CARGO_NET_OFFLINE=true", run)
        self.assertEqual(calls[-1], ["volume", "rm", "test-target-volume"])

    def test_failed_fuzz_build_releases_its_target_and_skips_execution(self):
        result, calls = self.run_make("fuzz", fail_fuzz_build=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Error 42", result.stderr)
        self.assertFalse(any(args[-2:] == ["scripts/check-fuzz.sh", "run"] for args in calls))
        self.assertEqual(calls[-1], ["volume", "rm", "test-target-volume"])


    def test_browser_qualification_uses_a_temporary_host_on_success_and_failure(self):
        for fail in (False, True):
            with self.subTest(fail=fail):
                result, calls = self.run_make("test-browser-relays", fail_browser_run=fail)
                if fail:
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn("Error 42", result.stderr)
                else:
                    self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                hosts = [arg for args in calls for arg in args if arg.startswith("DEBUGBUNDLE_BROWSER_HOST=")]
                self.assertEqual(len(hosts), 2)
                self.assertEqual(hosts[0], hosts[1])
                self.assertTrue(hosts[0].startswith("DEBUGBUNDLE_BROWSER_HOST=/work/.tmp/relay-host."))


class NativeCleanupTests(unittest.TestCase):
    def test_native_coverage_keeps_the_standard_disposable_target_layout(self):
        spec = importlib.util.spec_from_file_location("native_check", ROOT / "scripts/native-check.py")
        native = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(native)
        targets = []

        def cargo(command, **kwargs):
            self.assertEqual(command[:2], ["cargo", "llvm-cov"])
            env = kwargs["env"]
            self.assertFalse("CARGO_BUILD_BUILD_DIR" in env, "coverage requires the standard target layout")
            self.assertFalse("CARGO_LLVM_COV_BUILD_DIR" in env, "coverage must not split instrumented output")
            target = Path(env["CARGO_TARGET_DIR"])
            coverage_target = Path(env["CARGO_LLVM_COV_TARGET_DIR"])
            self.assertTrue(coverage_target.is_relative_to(target))
            targets.append(target)
            (target / "compiled-output").touch()

        with tempfile.TemporaryDirectory() as receipt_directory:
            receipt = str(Path(receipt_directory) / "native.info")
            with patch("sys.argv", ["native-check.py", "coverage", "--lcov", receipt]), \
                    patch.object(native.subprocess, "run", cargo), \
                    patch.object(native, "check_coverage") as gate:
                native.main()
                gate.assert_called_once()
        self.assertEqual(len(targets), 1)
        self.assertFalse(targets[0].exists())

    def test_native_target_directory_is_removed_after_failure(self):
        spec = importlib.util.spec_from_file_location("native_check", ROOT / "scripts/native-check.py")
        native = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(native)
        targets = []

        def cargo(command, **kwargs):
            env = kwargs["env"]
            target = Path(env["CARGO_TARGET_DIR"])
            self.assertEqual(Path(env["CARGO_BUILD_BUILD_DIR"]), target)
            targets.append(target)
            (target / "compiled-output").touch()
            raise subprocess.CalledProcessError(42, command)

        with patch("sys.argv", ["native-check.py", "test"]), patch.object(native.subprocess, "run", cargo):
            with self.assertRaises(subprocess.CalledProcessError) as stopped:
                native.main()
        self.assertEqual(stopped.exception.returncode, 42)
        self.assertEqual(len(targets), 1)
        self.assertFalse(targets[0].exists())
