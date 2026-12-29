"""Check resolved package names, including renamed, optional and target dependencies."""
import json
import subprocess
from pathlib import Path


def check(packages):
    ui = [package for package in packages if package["name"] == "omnibox-nsh"]
    if len(ui) != 1:
        raise ValueError("expected one omnibox-nsh workspace member")
    violations = [
        f"{dep['name']} as {dep.get('rename') or dep['name']} "
        f"({dep.get('kind') or 'normal'}, {dep.get('target') or 'all targets'})"
        for dep in ui[0]["dependencies"] if dep["name"] in {"reqwest", "serde_json"}
    ]
    if violations:
        raise ValueError("Move these UI dependencies to the core layer:\n" + "\n".join(violations))


if __name__ == "__main__":
    metadata = subprocess.check_output(
        ["cargo", "metadata", "--locked", "--no-deps", "--format-version", "1"],
        cwd=Path(__file__).resolve().parents[1],
    )
    try:
        check(json.loads(metadata)["packages"])
    except ValueError as error:
        raise SystemExit(str(error)) from error
