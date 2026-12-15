"""Docker smoke test with an isolated service, no mail volumes and no network."""

import json
import subprocess
import sys
import tempfile
from pathlib import Path
from uuid import uuid4

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "scripts"))
from release import deploy, run

project = "release-check-" + uuid4().hex[:10]
with tempfile.TemporaryDirectory() as temp:
    root = Path(temp)
    folder = root / project
    folder.mkdir()
    compose = ("docker", "compose", "-p", project, "-f", root / "compose.yaml")
    (root / "compose.yaml").write_text("""services:
  webmail:
    image: glass-dms:local
    network_mode: none
    command: ["sleep","300"]
    healthcheck:
      test: ["CMD", "true"]
      interval: 1s
""")
    image = run("docker", "image", "inspect", "-f", "{{.Id}}", "glass-dms:local")
    initial = {"tag": None, "image": image}
    try:
        deploy(compose, folder, initial, image, "v1.0.0")
        assert json.loads((folder / "previous.json").read_text()) == initial
        try:
            deploy(
                compose,
                folder,
                {"tag": "v1.0.0", "image": image},
                "glass-dms:" + project,
                "v1.1.0",
            )
        except subprocess.CalledProcessError:
            assert (folder / "paused").exists()
            assert (
                run(
                    "docker",
                    "inspect",
                    "-f",
                    "{{.State.Health.Status}}",
                    run(*compose, "ps", "-q", "webmail"),
                )
                == "healthy"
            )
            assert json.loads((folder / "current.json").read_text())["tag"] == "v1.0.0"
            print("Release start and rollback passed")
        else:
            raise AssertionError("Missing release should have failed")
    finally:
        run(*compose, "down", "-t", "1")
        run("docker", "image", "rm", "glass-dms:rollback-" + project)
