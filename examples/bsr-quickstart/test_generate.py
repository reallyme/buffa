"""Exact published generator guards must fail before invoking Buf."""
from pathlib import Path
import os
import subprocess
import tempfile
import unittest

DRIVER = Path(__file__).with_name("generate.sh")

class GeneratorTests(unittest.TestCase):
    def run_driver(
        self,
        version: str,
        missing_packaging: bool = False,
        failing_generator: str | None = None,
    ) -> tuple[int, list[str]]:
        with tempfile.TemporaryDirectory(prefix="generation-check-") as temporary:
            directory = Path(temporary)
            trace = directory / "trace"
            for executable in ("protoc-gen-reallyme-buffa", "protoc-gen-reallyme-buffa-packaging"):
                if missing_packaging and executable.endswith("-packaging"):
                    continue
                path = directory / executable
                exit_code = 1 if executable == failing_generator else 0
                path.write_text(
                    f"#!/bin/sh\nprintf '%s\\n' '{executable} {version}'\nexit {exit_code}\n"
                )
                path.chmod(0o755)
            for executable, body in {
                "buf": 'pwd >> "$GENERATION_TRACE"',
                "rustfmt": "exit 0",
            }.items():
                path = directory / executable
                path.write_text("#!/bin/sh\n" + body + "\n")
                path.chmod(0o755)
            result = subprocess.run(
                ["/bin/bash", str(DRIVER)],
                env={**os.environ, "PATH": str(directory) + ":/usr/bin:/bin", "GENERATION_TRACE": str(trace)},
                capture_output=True, text=True, check=False, timeout=10,
            )
            return result.returncode, trace.read_text().splitlines() if trace.exists() else []

    def test_exact_published_version(self) -> None:
        status, trace = self.run_driver("0.1.3")
        self.assertEqual(status, 0)
        self.assertEqual(len(trace), 1)
        self.assertTrue(trace[0].endswith("/bsr-quickstart"))

    def test_old_and_nonrelease_versions_fail_before_generation(self) -> None:
        for version in ("0.9.2", "0.1.2", "0.1.30", "0.1.3-dev"):
            with self.subTest(version=version):
                status, trace = self.run_driver(version)
                self.assertNotEqual(status, 0)
                self.assertEqual(trace, [])

    def test_missing_packaging_generator(self) -> None:
        status, trace = self.run_driver("0.1.3", missing_packaging=True)
        self.assertNotEqual(status, 0)
        self.assertEqual(trace, [])

    def test_failed_version_command_never_invokes_generation(self) -> None:
        for executable in ("protoc-gen-reallyme-buffa", "protoc-gen-reallyme-buffa-packaging"):
            with self.subTest(executable=executable):
                status, trace = self.run_driver("0.1.3", failing_generator=executable)
                self.assertNotEqual(status, 0)
                self.assertEqual(trace, [])

if __name__ == "__main__":
    unittest.main()
