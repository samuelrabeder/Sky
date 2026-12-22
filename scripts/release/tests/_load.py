"""Imports a release script by file name (several contain a hyphen)."""

from __future__ import annotations

import importlib.util
import sys
from pathlib import Path
from types import ModuleType

RELEASE = Path(__file__).resolve().parents[1]
ROOT = RELEASE.parents[1]


def script(name: str) -> ModuleType:
    path = RELEASE / f"{name}.py"
    module_name = "sky_release_" + name.replace("-", "_")
    if module_name in sys.modules:
        return sys.modules[module_name]
    spec = importlib.util.spec_from_file_location(module_name, path)
    assert spec and spec.loader
    module = importlib.util.module_from_spec(spec)
    sys.modules[module_name] = module
    spec.loader.exec_module(module)
    return module


def run(name: str, *args: str, env: dict[str, str] | None = None):
    """Runs a script as a subprocess, the way CI calls it."""
    import os
    import subprocess

    full_env = dict(os.environ)
    if env:
        full_env.update(env)
    return subprocess.run(
        [sys.executable, str(RELEASE / f"{name}.py"), *args],
        capture_output=True,
        encoding="utf-8",
        env=full_env,
    )
