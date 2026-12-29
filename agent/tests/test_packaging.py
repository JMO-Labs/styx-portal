"""Every local module the agent imports at runtime must be served by the backend."""
import ast
import re
import subprocess
from pathlib import Path

AGENT = Path(__file__).resolve().parents[1]
BACKEND_LIST = AGENT.parent / "backend/app/services/workstations.py"
ENTRY = ["styx_agent", "engine", "gateway", "seat_gnome", "seat_labwc",
         "health", "portal_api", "refit", "seat_portal"]


def _local_imports(path: Path) -> set[str]:
    local = {p.stem for p in AGENT.glob("*.py")}
    mods = set()
    for n in ast.walk(ast.parse(path.read_text())):
        if isinstance(n, ast.Import):
            mods |= {a.name.split(".")[0] for a in n.names}
        elif isinstance(n, ast.ImportFrom) and n.module and n.level == 0:
            mods.add(n.module.split(".")[0])
    return mods & local


def test_all_imported_local_modules_are_served():
    text = BACKEND_LIST.read_text()
    block = text.split("AGENT_UPDATE_FILES = [", 1)[1].split("]", 1)[0]
    served = set(re.findall(r'\("[^"]+", "([^"]+)"\)', block))
    for name in ENTRY:
        for mod in _local_imports(AGENT / f"{name}.py"):
            assert f"{mod}.py" in served, f"{name} imports {mod}, not served"
    assert "selkies_launcher.py" not in served
    assert "seat_portal.py" in served   # launched by path, not imported


def test_enroll_upgrade_is_atomic_and_self_restoring():
    sh = (AGENT / "enroll.sh").read_text()
    assert 'mv "$INSTALL_DIR" "$INSTALL_DIR.prev"' in sh
    assert "trap restore_prev ERR" in sh
    body = sh.split("restore_prev() {", 1)[1].split("\n}", 1)[0]
    assert 'mv "$INSTALL_DIR.prev" "$INSTALL_DIR"' in body
    assert "restore_prev; exit 1" in sh  # fail() restores too
    assert 'cp -a "$INSTALL_DIR"' not in sh.replace('"$INSTALL_DIR.prev/', "")
    step5 = sh.split('step 5/8', 1)[1].split('step 6/8', 1)[0]
    assert 'if [[ "$UPGRADE" == 1 ]]' in step5.split("install_pkgs()", 1)[0]


def test_shim_files_are_served_and_installed():
    # The Rust gateway's alone, compiled into it.
    rust = ("shim_takeover.js", "shim_thumb.js")
    shims = sorted(p.name for p in AGENT.glob("shim_*.js") if p.name not in rust)
    assert len(shims) == 12
    block = BACKEND_LIST.read_text().split("AGENT_UPDATE_FILES = [", 1)[1].split("]", 1)[0]
    served = set(re.findall(r'\("[^"]+", "([^"]+)"\)', block))
    sh = (AGENT / "enroll.sh").read_text()
    for name in shims:
        assert name in served, f"{name} not in AGENT_UPDATE_FILES"
        assert f'"{name} {name}"' in sh, f"{name} not installed by enroll.sh"


def _install_engine(tmp_path, *served):
    """enroll.sh's engine step, with a server that has only `served`."""
    sh = (AGENT / "enroll.sh").read_text()
    step = sh[sh.index("SELKIES_RS="):sh.index('mkdir -p "$ENG/selkies-web-')]
    srv = tmp_path / "srv"
    for name, files in served:
        for f in files:
            p = tmp_path / name / "top" / f
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(name)
            p.chmod(0o755)
        srv.mkdir(exist_ok=True)
        subprocess.run(["tar", "-czf", srv / f"selkies-2.3.0{name}-x86_64-linux-gnu.tar.gz",
                        "-C", tmp_path / name, "top"], check=True)
    head = (f'set -euo pipefail; SERVER=x INSTALL_DIR="{tmp_path}"; note() {{ :; }}; fail() {{ exit 5; }}\n'
            f'fetch() {{ cp "{srv}/${{1##*/}}" "$3"; }}\n')
    rc = subprocess.run(["bash", "-c", head + step], capture_output=True).returncode
    return rc, tmp_path / "engines/selkies-2.3.0"


def test_enroll_takes_our_engine_build_first(tmp_path):
    rc, eng = _install_engine(tmp_path, ("-styx", ["bin/selkies", "web/index.html"]),
                              ("", ["bin/selkies"]))
    assert rc == 0 and (eng / "bin/selkies").read_text() == "-styx"
    assert (eng / "web/index.html").is_file()


def test_enroll_falls_back_to_the_upstream_engine_without_our_client(tmp_path):
    old = tmp_path / "engines/selkies-2.3.0/web"
    old.mkdir(parents=True)
    (old / "index.html").write_text("an earlier build's")
    rc, eng = _install_engine(tmp_path, ("", ["bin/selkies"]))
    assert rc == 0 and (eng / "bin/selkies").is_file() and not (eng / "web").exists()


def test_enroll_fails_without_any_engine(tmp_path):
    assert _install_engine(tmp_path)[0] == 5


def test_only_a_new_enrollment_without_the_flag_takes_gamepads_back(tmp_path):
    sh = (AGENT / "enroll.sh").read_text()
    step = sh[sh.index("GAMEPAD_RULE="):]
    step = step[:step.index('if [[ "$UPGRADE" == 1 ]]; then')]
    rule = tmp_path / "72.rules"
    step = step.replace("/etc/udev/rules.d/72-styx-gamepad.rules", str(rule))
    head = (f'set -euo pipefail; UNIT_DIR="{tmp_path}"; note() {{ :; }}; fail() {{ exit 5; }}\n'
            'chown() { :; }; udevadm() { :; }; export -f chown udevadm\n'
            'sudo() { shift; bash "$@"; }\n')
    for upgrade, kept in ((1, True), (0, False)):
        rule.touch()
        rc = subprocess.run(["bash", "-c", f"GAMEPADS=0 UPGRADE={upgrade}\n" + head + step],
                            capture_output=True).returncode
        assert rc == 0 and rule.exists() is kept
