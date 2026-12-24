"""Run the upstream fabrication jobset with isolated ZIP destinations."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import zipfile

from compare_parity import BOARDS, ORACLE_CLI
from gerber_geometry import parse


def run(cli, project, folder, template):
    folder.mkdir()
    spec = json.loads(template)
    output = spec["outputs"][0]
    spec["outputs"] = [output]
    output["settings"]["output_path"] = (folder / "${PROJECTNAME}-fab.zip").as_posix()
    plan = folder / "fab.kicad_jobset"
    plan.write_text(json.dumps(spec))
    env = os.environ.copy()
    env.pop("BLOOD_KICAD_BRIDGE", None)
    subprocess.run([cli, "jobset", "run", "-f", plan, "--output", output["id"], project],
                   env=env, check=True, stdout=subprocess.DEVNULL)
    archive = folder / (project.stem + "-fab.zip")
    assert set(folder.iterdir()) == {archive, plan}
    with zipfile.ZipFile(archive) as z:
        assert z.testzip() is None
        names = z.namelist()
        assert len(set(names)) == len(names) and names
        assert all(Path(n).name == n and "\\" not in n for n in names)
        z.extractall(folder)
        return set(names)


def content(p):
    if p.suffix == ".gbrjob":
        data = json.loads(p.read_bytes())
        del data["Header"]
        data["FilesAttributes"].sort(key=lambda row: row["Path"])
        return data
    if p.suffix == ".drl":
        return [line for line in p.read_bytes().splitlines()
                if not line.startswith((b"; DRILL file ", b"; #@! TF.CreationDate,"))]
    return parse(p)


def failure_cases(cli, project):
    with tempfile.TemporaryDirectory() as tmp:
        folder = Path(tmp)
        archive, plan = folder / "old.zip", folder / "jobs.kicad_jobset"
        archive.write_bytes(b"preserve")
        output = {"id": "out", "type": "archive", "settings": {"output_path": archive.as_posix()}}
        env = os.environ.copy()
        env.pop("BLOOD_KICAD_BRIDGE", None)
        # First reject traversal during planning, then force a filesystem
        # error during execution after the first job has already succeeded.
        for path in ("../outside.csv", "x" * 300 + ".csv"):
            jobs = [{"id": "a", "type": "pcb_export_pos", "settings": {"output_filename": "good.csv"}},
                    {"id": "b", "type": "pcb_export_pos", "settings": {"output_filename": path}}]
            plan.write_text(json.dumps({"jobs": jobs, "outputs": [output]}))
            result = subprocess.run([cli, "jobset", "run", "--stop-on-error", "-f", plan, project],
                                    env=env, capture_output=True)
            assert result.returncode > 0, result
            assert archive.read_bytes() == b"preserve"
            assert set(folder.iterdir()) == {archive, plan}


def main():
    fixture = Path(sys.argv[2]).resolve() / "qa/data/pcbnew/issue24474"
    template = (fixture / "common.kicad_jobset").read_text()
    projects = [fixture / "issue24474.kicad_pro"]
    failure_cases(sys.argv[1], projects[0])
    projects.extend(Path(board).with_suffix(".kicad_pro") for _, board, _ in BOARDS)
    failed = []
    for project in projects:
        with tempfile.TemporaryDirectory() as tmp:
            oracle, native = Path(tmp)/"oracle", Path(tmp)/"native"
            expected = run(ORACLE_CLI, project, oracle, template)
            actual = run(sys.argv[1], project, native, template)
            assert expected == actual, expected ^ actual
            diffs = [n for n in sorted(expected) if content(oracle/n) != content(native/n)]
            print(project.stem, len(expected), "members, differing contents", diffs)
            failed.extend(diffs)
    assert not failed, failed


if __name__ == "__main__":
    main()
