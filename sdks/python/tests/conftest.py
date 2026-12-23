# SPDX-License-Identifier: MPL-2.0
# Copyright (C) 2026 Pigeon contributors.

"""Makes the schema modules that `directory_server` imports, as the device
directory guide tells a server to."""

import sys
import tempfile
from pathlib import Path

from grpc_tools import protoc

SCHEMA = Path(__file__).parents[3] / "crates/pigeon-core/proto/pigeon/wire/v1"
_generated = tempfile.TemporaryDirectory(prefix="pigeon-schema-")


def _generate() -> None:
    arguments = ["protoc", f"-I{SCHEMA}", f"--python_out={_generated.name}"]
    if protoc.main([*arguments, "person.proto", "identity.proto"]) != 0:
        raise RuntimeError(f"protoc could not read the schema in {SCHEMA}")
    sys.path.insert(0, _generated.name)


_generate()
