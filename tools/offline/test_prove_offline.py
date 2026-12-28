import contextlib
import io
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import prove_offline as po  # noqa: E402

FAKE_WEAVON = """
last=""; output=""
for word in "$@"; do [ "$last" = -o ] && output="$word"; last="$word"; done
echo report
[ -z "$output" ] || echo document > "$output"
"""
HIDDEN = (
    (po.CHILD, "(/usr/bin/true)"),
    (po.NETWORK, "{ exec 3<>/dev/tcp/127.0.0.1/9; }"),
    (po.WRITE, '{ : > "$HOME/cache"; }'),
    (po.WRITE, '{ : > "$TMPDIR/scratch"; }'),
    (po.WRITE, "{ : > ../neighbour; }"),
)
COUNTED = {
    po.CHILD: "10 child processes, 0 network calls, 0 writes outside the output folder",
    po.NETWORK: "0 child processes, 10 network calls, 0 writes outside the output folder",
    po.WRITE: "0 child processes, 0 network calls, 10 writes outside the output folder",
}


def tracer_or_none():
    try:
        return po.tracer()
    except po.ToolMissing:
        return None


class Program(unittest.TestCase):
    def run_tool(self, extra=""):
        with tempfile.TemporaryDirectory() as temp:
            script = Path(temp) / "weavon.sh"
            script.write_text(FAKE_WEAVON + extra)
            out, err = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = po.main(["--weavon", f"/bin/bash {script}"])
        return code, out.getvalue(), err.getvalue()

    @unittest.skipUnless(tracer_or_none(), "sandbox-exec or strace is missing, LIM-593")
    def test_a_program_with_no_forbidden_act_passes(self):
        code, out, err = self.run_tool()
        self.assertEqual((code, err), (0, ""))
        self.assertIn("0 child processes, 0 network calls, 0 writes outside the output folder, 0 failures", out)

    @unittest.skipUnless(tracer_or_none(), "sandbox-exec or strace is missing, LIM-593")
    def test_a_hidden_act_fails_the_run_and_has_a_name(self):
        for act, command in HIDDEN:
            with self.subTest(command):
                code, out, err = self.run_tool(f'case "$output" in out.docx) {command} 2>/dev/null;; esac; true')
                self.assertEqual(code, 1)
                self.assertIn(COUNTED[act], out)
                self.assertIn(f"-o out.docx: {act}", err)

    @unittest.skipUnless(tracer_or_none(), "sandbox-exec or strace is missing, LIM-593")
    def test_a_conversion_with_no_output_fails_the_run(self):
        code, _, err = self.run_tool('[ "$output" = out.epub ] && : > "$output"')
        self.assertEqual(code, 1)
        self.assertIn("the output is empty", err)

    def test_a_tracer_that_sees_nothing_or_everything_gives_no_proof(self):
        for acts in (frozenset(), frozenset({po.CHILD, po.NETWORK, po.WRITE})):
            with self.subTest(acts), mock.patch.object(po, "tracer", lambda acts=acts: lambda *run: po.Outcome(0, "", "", acts)):
                code, out, err = self.run_tool()
                self.assertEqual((code, out), (po.EXIT_NO_PROOF, ""))
                self.assertIn("no proof, the control failed", err)

    def test_a_missing_tracer_is_not_a_pass(self):
        with mock.patch.object(po, "TRACERS", {}):
            self.assertEqual(self.run_tool()[0], po.EXIT_TOOL_MISSING)


class Trace(unittest.TestCase):
    START = '41 execve("/w/weavon", ["weavon"], 0x7ffd /* 9 vars */) = 0\n'
    OUTPUT = Path("/w/out")

    def acts(self, calls):
        return po.acts_in_trace(self.START + calls, self.OUTPUT, self.OUTPUT)

    def test_threads_the_start_and_the_user_name_are_not_acts(self):
        permitted = (
            "41 clone3({flags=CLONE_VM|CLONE_FS|CLONE_THREAD|CLONE_SETTLS, exit_signal=0}, 88 <unfinished ...>\n"
            "42 <... clone3 resumed> => {parent_tid=[42]}, 88) = 42\n"
            "41 clone(child_stack=0x7f, flags=CLONE_VM|CLONE_THREAD|CLONE_SYSVSEM) = 43\n"
            "41 socket(AF_UNIX, SOCK_STREAM, 0) = 3\n"
            '41 connect(3, {sa_family=AF_UNIX, sun_path="/var/run/nscd/socket"}, 110) = -1 ENOENT\n'
        )
        self.assertEqual(self.acts(permitted), frozenset())

    def test_each_forbidden_call_is_an_act(self):
        calls = {
            "41 clone(child_stack=NULL, flags=CLONE_CHILD_SETTID|SIGCHLD) = 44": po.CHILD,
            "41 clone3({flags=CLONE_VM|CLONE_VFORK, exit_signal=SIGCHLD}, 88) = 44": po.CHILD,
            "41 vfork() = 44": po.CHILD,
            '44 execve("/usr/bin/true", ["true"], 0x7f) = -1 ENOENT (No such file or directory)': po.CHILD,
            "41 socket(AF_INET6, SOCK_DGRAM, IPPROTO_IP) = 3": po.NETWORK,
            '41 connect(3, {sa_family=AF_UNIX, sun_path="/run/systemd/resolve/io.systemd.Resolve"}, 42) = 0': po.NETWORK,
        }
        for call, act in calls.items():
            with self.subTest(call):
                self.assertEqual(self.acts(call + "\n"), frozenset({act}))

    def test_a_read_and_a_write_in_the_output_folder_are_not_acts(self):
        permitted = (
            '41 openat(AT_FDCWD</w/out>, "/etc/hosts", O_RDONLY|O_CLOEXEC) = 3</etc/hosts>\n'
            '41 openat(AT_FDCWD</w/out>, "a.pdf", O_WRONLY|O_CREAT|O_TRUNC, 0666) = 3</w/out/a.pdf>\n'
            '41 openat(AT_FDCWD</w/out>, "/dev/null", O_RDWR) = 3</dev/null>\n'
            '41 mkdirat(AT_FDCWD, "deep", 0777) = 0\n'
            '41 renameat(5</w/out/deep>, "tmp", AT_FDCWD</w/out>, "b.pdf") = 0\n'
            '41 linkat(AT_FDCWD</w/out>, "/w/font.ttf", AT_FDCWD</w/out>, "font.ttf", 0) = 0\n'
            '41 symlink("/w/font.ttf", "/w/out/link") = 0\n'
        )
        self.assertEqual(self.acts(permitted), frozenset())

    def test_each_write_outside_the_output_folder_is_an_act(self):
        calls = (
            '41 openat(AT_FDCWD</w/out>, "/home/a/.cache/x", O_WRONLY|O_CREAT, 0666) = -1 EACCES (Permission denied)',
            '41 open("/w/output", O_RDWR) = 3',
            '41 openat(AT_FDCWD</w/out>, "../x", O_WRONLY|O_CREAT, 0666) = 3</w/x>',
            '41 openat(6</w>, "x", O_WRONLY|O_CREAT, 0666) = 7</w/x>',
            '41 openat(AT_FDCWD</w/out>, "link", O_WRONLY) = 7</etc/passwd>',
            '41 mkdir("/tmp/weavon", 0700) = 0',
            '41 rename("/w/out/a", "/w/a") = 0',
            '41 rename("/w/a", "/w/out/a") = 0',
            '41 linkat(AT_FDCWD</w/out>, "a", AT_FDCWD</w/out>, "/w/a", 0) = 0',
            '41 symlink("a", "/w/link") = 0',
            '41 unlink("/w/a") = 0',
            '41 openat(AT_FDCWD</w/out>, "link", O_WRONLY <unfinished ...>\n42 mkdir("/w/out/b", 0700) = 0\n41 <... openat resumed>) = 7</etc/passwd>',
            '41 unlink("/w/a" <unfinished ...>',
        )
        for call in calls:
            with self.subTest(call):
                self.assertEqual(self.acts(call + "\n"), frozenset({po.WRITE}))

    def test_an_empty_trace_is_an_error(self):
        with self.assertRaisesRegex(RuntimeError, "no trace"):
            po.acts_in_trace("", self.OUTPUT, self.OUTPUT)


if __name__ == "__main__":
    unittest.main()
