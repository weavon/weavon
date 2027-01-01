import os
import platform
import re
import signal
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "tools/measure"))
import dist_build
import lazy_link

HEADERS = """
#include <ctype.h>
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <pthread.h>
#include <setjmp.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
extern const uint32_t weavon_lazy_count;
extern const char *weavon_lazy_missing(uint32_t);
"""
# The arguments use general and vector registers, and the stack for `printf` and `open`.
CALLS = HEADERS + r"""
static int (*const change[])(int) = {toupper, tolower};
int main(int argc, char **argv) {
    jmp_buf again;
    volatile int jumps = 0;
    if (setjmp(again) < 3) longjmp(again, ++jumps);
    char text[64];
    snprintf(text, sizeof text, "%s %d %.3f %ld", "a", argc, pow(2, argc + 0.5), strtol("-7x", NULL, 10));
    text[0] = change[argc > 9](text[0]);
    printf("%s %d %d\n", text, jumps, open("/dev/null", O_RDONLY | O_CREAT, 0600) > 2);
    errno = 77;
    pid_t parent = getppid();
    printf("%d %d\n", errno, parent > 0);
    if (open("/no/such/file", O_RDONLY) < 0) printf("%s\n", strerror(errno));
    return fma(argc, 2, 3) == 5 ? 9 : 1;
}
"""
CHECK = HEADERS + r"""
int no_such_function(void);
int main(int argc, char **argv) {
    for (uint32_t i = 0; i < weavon_lazy_count; i++) {
        const char *name = weavon_lazy_missing(i);
        if (name) puts(name);
    }
    printf("%u\n", weavon_lazy_count);
    fflush(stdout);
    return argc > 1 ? no_such_function() + (getppid() > 0) : 0;
}
"""
THREADS = HEADERS + r"""
static atomic_int ready;
static void *work(void *start) {
    long wrong = 0;
    atomic_fetch_add(&ready, 1);
    while (atomic_load(&ready) < 16) {}
    for (int i = 0; i < 6; i++) {
        switch (((long)start + i) % 6) {
        case 0: wrong += ffs(8) != 4; break;
        case 1: wrong += strtol("41", NULL, 10) != 41; break;
        case 2: wrong += pow(3, 2) != 9; break;
        case 3: wrong += strcmp(strrchr("a/b", '/'), "/b") != 0; break;
        case 4: wrong += getppid() <= 0; break;
        case 5: wrong += atoi("12") != 12; break;
        }
    }
    return (void *)wrong;
}
int main(void) {
    pthread_t threads[16];
    long wrong = 0;
    for (long i = 0; i < 16; i++) pthread_create(&threads[i], NULL, work, (void *)i);
    for (int i = 0; i < 16; i++) {
        void *result;
        pthread_join(threads[i], &result);
        wrong += (long)result;
    }
    return wrong != 0;
}
"""
WEAK = HEADERS + r"""
extern int getentropy(void *, size_t) __attribute__((weak_import));
int main(void) {
    char byte;
    return getentropy ? getentropy(&byte, 1) : 1;
}
"""
OWN_PID = HEADERS + r"""
int main(void) {
    printf("%d\n", getpid());
    return 0;
}
"""
INTERRUPTED_WRITE = r"""
#include <sys/uio.h>
ssize_t write(int file, const void *bytes, size_t count) {
    static int calls;
    if (calls++ % 2 == 0) { errno = EINTR; return -1; }
    return writev(file, &(struct iovec){(void *)bytes, count > 1 ? 1 : count}, 1);
}
"""
# The labels have the names that the outliner of LLVM gives to its functions.
ORDERED = HEADERS + r"""
#define CODE __attribute__((noinline))
CODE int shared(int value) __asm__("_OUTLINED_FUNCTION_7");
CODE int shared(int value) { return value * 3; }
CODE int unused(int value) { return value + 40; }
CODE int second(int value) __asm__("__RNvCs8cY7AoTXvTw_6weavon6second.12");
CODE int second(int value) { return shared(value) + 2; }
CODE int first(int value) { return value - 5; }
int main(int argc, char **argv) { return argc > 7 ? unused(argc) : first(second(argc)) + 9; }
"""
# A compact entry cannot describe this frame, so the linker needs its DWARF table.
DWARF_FRAME = HEADERS + r"""
int nine(void);
__asm__(".p2align 2\n_nine:\n.cfi_startproc\nsub sp, sp, #32\n.cfi_def_cfa_offset 32\nstr x30, [sp, #8]\n"
        ".cfi_offset x30, -24\nmov w0, #9\nadd sp, sp, #32\nret\n.cfi_endproc");
int main(void) { return nine(); }
"""
LIBRARY = "/usr/lib/system/lib%s.dylib"
# A signal handler or the child of a fork can call these functions, and `dlopen` is not safe there.
STAY_IMPORTS = """
__stack_chk_fail _exit close dup dup2 fcntl kill mprotect open openat pipe pthread_get_stackaddr_np
pthread_get_stacksize_np pthread_self read readlink sigaction sigaddset sigaltstack sigemptyset signal unlink
waitpid writev
_NSGetEnviron chdir chroot execvp fork setgid setgroups setpgid setsid setuid
""".split()
STRICT = """
-arch arm64 -mmacosx-version-min=12.0 -std=c11 -Wall -Wextra -Werror -Wpedantic -Wconversion -Wsign-conversion
-Wshadow -Wstrict-prototypes -Wmissing-prototypes -Wundef -Wformat=2
""".split()


def sections(file: Path) -> str:
    return subprocess.run(["otool", "-l", str(file)], check=True, capture_output=True, text=True).stdout


@unittest.skipUnless(sys.platform == "darwin" and platform.machine() == "arm64", "needs macOS on Apple silicon, I-SETUP-04")
class LazyLink(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.linker = [flag.removeprefix("-Clink-arg=") for flag in dist_build.apple_icf("aarch64-apple-darwin")]

    def setUp(self) -> None:
        folder = tempfile.TemporaryDirectory(prefix="weavon-lazy-link-")
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)

    def arguments(self, source: str, name: str = "weavon-test") -> list[str]:
        (self.folder / "main.c").write_text(source, encoding="utf-8")
        return [*self.linker, "-O1", "-fno-builtin", str(self.folder / "main.c"), "-o", str(self.folder / name)]

    def run_program(self, *arguments: str, name: str = "weavon-test") -> subprocess.CompletedProcess:
        return subprocess.run([str(self.folder / name), *arguments], capture_output=True, text=True, timeout=120)

    def imports(self, name: str = "weavon-test") -> set[str]:
        listing = subprocess.run(["nm", "-u", str(self.folder / name)], check=True, capture_output=True, text=True).stdout
        return set(re.findall(r"^_(\S+)", listing, flags=re.M))

    def test_a_program_keeps_its_result_and_binds_only_the_eager_functions_and_the_data(self) -> None:
        self.assertEqual(lazy_link.main(self.arguments(CALLS)), 0)
        done = self.run_program()
        self.assertEqual((done.returncode, done.stdout), (9, "A 1 2.828 -7 3 1\n77 1\nNo such file or directory\n"))
        self.assertEqual(self.imports() - lazy_link.EAGER, {"__stack_chk_guard"})
        self.assertLessEqual({"setjmp", "longjmp"}, self.imports())

    def test_the_check_finds_each_function_of_a_normal_link(self) -> None:
        arguments = self.arguments(CHECK.replace("no_such_function() +", ""))
        self.assertEqual(lazy_link.main(arguments), 0)
        count = int(self.run_program().stdout)
        self.assertGreaterEqual(count, 3)

    def test_a_moved_function_and_a_missing_library_give_the_same_function(self) -> None:
        moved = {name: LIBRARY % "system_kernel" for name in ("snprintf", "printf", "strtol", "pow", "strerror", "fma", "toupper")}
        # The search for a missing library sets `errno`.
        gone = {name: LIBRARY % f"weavon_no_{name}" for name in ("open", "getppid")}
        self.assertEqual(lazy_link.link(self.arguments(CALLS), moved | gone), 0)
        self.assertFalse(self.imports() & {*moved, *gone})
        done = self.run_program()
        self.assertEqual((done.returncode, done.stdout), (9, "A 1 2.828 -7 3 1\n77 1\nNo such file or directory\n"))

    def test_the_check_and_the_first_call_name_a_function_that_macos_does_not_have(self) -> None:
        functions = {"no_such_function": LIBRARY % "system_c", "getppid": LIBRARY % "system_kernel"}
        self.assertEqual(lazy_link.link(self.arguments(CHECK), functions), 0)
        check = self.run_program()
        self.assertEqual((check.returncode, check.stdout), (0, "no_such_function\n2\n"))
        call = self.run_program("call")
        self.assertEqual(call.returncode, -signal.SIGABRT)
        self.assertEqual(call.stderr, "weavon: this macOS has no function no_such_function\n")

    def test_threads_that_call_a_function_first_at_the_same_time_get_the_function(self) -> None:
        self.assertEqual(lazy_link.main(self.arguments(THREADS)), 0)
        for _ in range(50):
            self.assertEqual(self.run_program().returncode, 0)

    def test_a_debug_build_keeps_its_unwind_tables(self) -> None:
        *flags, main, _, program = self.arguments(CALLS)
        unlinked = self.folder / "main.o"
        subprocess.run(["cc", "-O1", "-fno-builtin", "-c", main, "-o", str(unlinked)], check=True)
        for environ, kept in (({}, False), ({"CARGO_PROFILE_DIST_DEBUG": "true"}, True)):
            with self.subTest(environ=environ), mock.patch.dict(os.environ, environ):
                self.assertEqual(lazy_link.main([*flags, str(unlinked), "-o", program]), 0)
                self.assertEqual("__unwind_info" in sections(Path(program)), kept)
                self.assertEqual(self.run_program().returncode, 9)

    def test_a_debug_build_keeps_the_unwind_tables_of_the_resolver(self) -> None:
        *flags, main, _, program = self.arguments(CALLS)
        unlinked = self.folder / "main.o"
        subprocess.run(["cc", "-O1", "-fno-builtin", *lazy_link.NO_UNWIND, "-c", main, "-o", str(unlinked)], check=True)
        for environ, kept in (({}, False), ({"CARGO_PROFILE_DIST_DEBUG": "true"}, True)):
            with self.subTest(environ=environ), mock.patch.dict(os.environ, environ):
                self.assertEqual(lazy_link.main([*flags, str(unlinked), "-o", program]), 0)
                self.assertEqual("__unwind_info" in sections(Path(program)), kept)

    def test_a_program_and_its_archives_have_no_unwind_tables(self) -> None:
        *flags, main, _, program = self.arguments(CALLS.replace("return fma(", "return more() + fma("))
        source = Path(main)
        source.write_text(source.read_text(encoding="utf-8").replace("static int (*const", "int more(void);\nstatic int (*const"), encoding="utf-8")
        library, archive = self.folder / "more.o", self.folder / "libmore.a"
        code = 'int puts(const char *);\nint more(void) { puts("more"); return 0; }\n'
        subprocess.run(["cc", "-c", "-x", "c", "-", "-o", str(library)], input=code, text=True, check=True)
        subprocess.run(["ar", "-rcs", str(archive), str(library)], check=True, capture_output=True)
        unlinked = self.folder / "main.o"
        subprocess.run(["cc", "-O1", "-fno-builtin", "-c", main, "-o", str(unlinked)], check=True)

        self.assertIn("compact_unwind", sections(unlinked))
        before = unlinked.read_bytes(), archive.read_bytes()
        arguments = [*flags, str(unlinked), "-Wl,-force_load", f"-Wl,{archive}", "-o", program]
        self.assertEqual(lazy_link.main(arguments), 0)
        for table in ("__unwind_info", "__eh_frame", "__gcc_except_tab"):
            self.assertNotIn(table, sections(Path(program)))
        done = self.run_program()
        self.assertEqual((done.returncode, done.stdout), (9, "A 1 2.828 -7 3 1\n77 1\nNo such file or directory\nmore\n"))
        self.assertEqual((unlinked.read_bytes(), archive.read_bytes()), before)

    def test_a_weak_import_stays_an_import(self) -> None:
        self.assertEqual(lazy_link.main(self.arguments(WEAK)), 0)
        self.assertIn("getentropy", self.imports())
        self.assertEqual(self.run_program().returncode, 0)

    def test_a_program_with_a_different_name_keeps_its_imports(self) -> None:
        source = CALLS.replace("extern const", "//")
        self.assertEqual(lazy_link.main(self.arguments(source, "build-script")), 0)
        self.assertIn("getppid", self.imports("build-script"))
        self.assertEqual(self.run_program(name="build-script").returncode, 9)

    def test_a_function_of_a_signal_handler_or_a_forked_child_stays_an_import(self) -> None:
        names = [*STAY_IMPORTS, "getppid"]
        source = "".join(f"extern void {name}(void);\n" for name in names)
        source += f"void (*const calls[])(void) = {{{', '.join(names)}}};\nint main(void) {{ return 0; }}\n"
        self.assertEqual(lazy_link.main([*self.arguments(source), "-w"]), 0)
        self.assertEqual({*names} - self.imports(), {"getppid"})

    def test_a_missing_owner_never_gives_the_function_of_a_different_library(self) -> None:
        other = self.folder / "libother.dylib"
        code = "int getpid(void) { return 424242; }\n"
        subprocess.run(["cc", "-dynamiclib", "-x", "c", "-", "-o", str(other)], input=code, text=True, check=True)
        for owner in ("weavon_no_library", "system_c"):
            with self.subTest(owner=owner):
                arguments = [str(other), *self.arguments(OWN_PID)]
                self.assertEqual(lazy_link.link(arguments, {"getpid": LIBRARY % owner}), 0)
                with subprocess.Popen([str(self.folder / "weavon-test")], stdout=subprocess.PIPE, text=True) as process:
                    self.assertEqual(int(process.communicate(timeout=120)[0]), process.pid)

    def test_each_form_of_the_output_argument_names_the_program(self) -> None:
        *arguments, _, program = self.arguments(CALLS.replace("extern const", "//"))
        response = self.folder / "arguments"
        response.write_text(f"-o\n{program}\n", encoding="utf-8")
        forms = {
            "attached": [f"-o{program}"],
            "repeated": ["-o", str(self.folder / "other"), "-o", program],
            "response file": [f"@{response}"],
        }
        for form, output in forms.items():
            with self.subTest(form=form):
                self.assertEqual(lazy_link.main([*arguments, *output]), 0)
                self.assertNotIn("getppid", self.imports())
                self.assertEqual(self.run_program().returncode, 9)
                Path(program).unlink()
        self.assertEqual({path.name for path in self.folder.iterdir()}, {"main.c", "arguments"})

    def test_an_output_argument_without_a_path_fails_as_in_cc(self) -> None:
        self.assertEqual(lazy_link.main(["-o"]), 1)

    def test_an_image_that_is_not_a_program_keeps_its_imports(self) -> None:
        source = CALLS.replace("extern const", "//")
        kinds = [("weavon-plugin", kind) for kind in ("-dynamiclib", "-shared", "-bundle", "-Wl,-dylib", "-dylib")]
        kinds += [("weavon-plugin.dylib", "-dynamiclib"), ("weavon-plugin.dylib", "-g"), ("weavon-plugin.so", "-g")]
        for name, kind in kinds:
            with self.subTest(name=name, kind=kind):
                self.assertEqual(lazy_link.main([kind, *self.arguments(source, name)]), 0)
                self.assertIn("getppid", self.imports(name))

    def test_a_relocatable_object_gets_no_stub(self) -> None:
        source, relocatable = self.folder / "main.c", self.folder / "weavon-reloc"
        source.write_text(CALLS.replace("extern const", "//"), encoding="utf-8")
        unlinked = self.folder / "main.o"
        subprocess.run(["cc", "-c", str(source), "-o", str(unlinked)], check=True)
        for kind in ("-r", "-Wl,-r"):
            with self.subTest(kind=kind):
                self.assertEqual(lazy_link.main([kind, str(unlinked), "-o", str(relocatable)]), 0)
                symbols = subprocess.run(["nm", str(relocatable)], check=True, capture_output=True, text=True).stdout
                self.assertNotIn("weavon_lazy", symbols)
        self.assertIsNone(lazy_link.program_path(["-Wl,-preload", str(unlinked), "-o", str(self.folder / "weavon")]))

    def test_an_output_path_that_cc_cannot_write_fails_as_in_cc(self) -> None:
        source = CALLS.replace("extern const", "//")
        folder = self.folder / "weavon-folder"
        folder.mkdir()
        for name in ("no-folder/weavon", folder.name):
            with self.subTest(name=name):
                self.assertEqual(lazy_link.main(self.arguments(source, name)), 1)
        self.assertEqual({path.name for path in self.folder.iterdir()}, {"main.c", folder.name})

    def test_a_failed_second_link_leaves_the_folder_as_it_was(self) -> None:
        arguments = self.arguments(CALLS)
        program = self.folder / "weavon-test"
        too_long = {"x" * 70000: LIBRARY % "system_c"}
        for before in (None, b"an earlier program"):
            with self.subTest(before=before), mock.patch.object(lazy_link, "deferred_functions", return_value=too_long):
                if before:
                    program.write_bytes(before)
                self.assertNotEqual(lazy_link.main(arguments), 0)
                self.assertEqual(program.read_bytes() if program.exists() else None, before)
                self.assertEqual({path.name for path in self.folder.iterdir()} - {program.name}, {"main.c"})

    def test_the_listed_functions_start_the_code_with_the_outlined_functions_that_they_call(self) -> None:
        order = self.folder / "order.txt"
        order.write_text("__RNvC_6weavon6second\n_first\n_not_in_this_program\n", encoding="utf-8")
        with mock.patch.object(lazy_link, "ORDER", order):
            self.assertEqual(lazy_link.main(self.arguments(ORDERED)), 0)
        names = [name for here in lazy_link.code_symbols(self.folder / "weavon-test").values() for name in here]
        listed = ["__RNvCs8cY7AoTXvTw_6weavon6second.12", "_OUTLINED_FUNCTION_7", "_first"]
        self.assertEqual([name for name in names if name in {*listed, "_unused", "_main"}], [*listed, "_unused", "_main"])
        self.assertEqual(self.run_program().returncode, 9)

    def test_an_object_file_brings_no_unwind_table_into_the_program(self) -> None:
        *arguments, source, _, program = self.arguments(DWARF_FRAME)
        unit = self.folder / "unit.o"
        subprocess.run(["cc", "-c", source, "-o", str(unit)], check=True)
        before = unit.read_bytes()

        def tables(**environment: str) -> int:
            with mock.patch.dict(lazy_link.os.environ, environment):
                self.assertEqual(lazy_link.main([*arguments, str(unit), "-o", program]), 0)
            self.assertEqual(self.run_program().returncode, 9)
            command = ["xcrun", "dwarfdump", "--eh-frame", program]
            return subprocess.run(command, check=True, capture_output=True, text=True).stdout.count(" FDE ")

        self.assertLess(tables(CARGO_PROFILE_DIST_DEBUG=""), tables(CARGO_PROFILE_DIST_DEBUG="true"))
        self.assertEqual(unit.read_bytes(), before)

    def test_two_object_files_with_the_same_name_both_reach_the_program(self) -> None:
        *arguments, _, _, program = self.arguments("")
        sources = {
            "main": "int foo(void);\nint bar(void);\nint main(void) { return foo() + bar(); }\n",
            "a/unit": "int foo(void) { return 4; }\n",
            "b/unit": "int bar(void) { return 5; }\n",
        }
        objects = []
        for name, source in sources.items():
            unit = self.folder / f"{name}.o"
            unit.parent.mkdir(exist_ok=True)
            subprocess.run(["cc", "-c", "-x", "c", "-", "-o", str(unit)], input=source, text=True, check=True)
            objects.append(str(unit))
        self.assertEqual(lazy_link.main([*arguments, *objects, "-o", program]), 0)
        self.assertEqual(self.run_program().returncode, 9)

    def test_a_toolchain_without_objcopy_links_the_object_files_as_they_are(self) -> None:
        unit = self.folder / "unit.o"
        unit.touch()
        arguments = [f"-fuse-ld={self.folder / 'bin/gcc-ld/ld64.lld'}", str(unit)]
        self.assertEqual(lazy_link.without_unwind_tables(arguments, self.folder), arguments)

    def test_a_name_in_the_list_has_no_part_that_changes_from_build_to_build(self) -> None:
        drop = "__RINvNtCs9f9OP0tojmh_4core3ptr9drop_glueNtNtCsabc_6weavon4main5ThingE"
        changing = {
            "__RNvCs5fGHjzWXRav_6weavon4main": "__RNvC_6weavon4main",
            f"{drop}Cs8cY7AoTXvTw_10weavon_cli": "__RINvNtC_4core3ptr9drop_glueNtNtC_6weavon4main5ThingE",
            f"{drop}Cs4M5VCbHhCs6_11weavon_core.Tgm": "__RINvNtC_4core3ptr9drop_glueNtNtC_6weavon4main5ThingE",
            "__RNvNtCs8cY7AoTXvTw_3std7process4exit.llvm.77": "__RNvNtC_3std7process4exit",
            "_rehash.12": "_rehash",
            "_main": "_main",
        }
        self.assertEqual({name: lazy_link.stable_name(name) for name in changing}, changing)
        names = lazy_link.ORDER.read_text(encoding="utf-8").split()
        self.assertEqual(names, [lazy_link.stable_name(name) for name in names])
        self.assertEqual(len(names), len(set(names)))
        self.assertIn("_main", names)

    def test_a_name_that_assembly_cannot_hold_stops_the_link(self) -> None:
        for name in ('a"b', "a b", "a\n", ""):
            with self.subTest(name=name), self.assertRaises(ValueError):
                lazy_link.assembly({name: LIBRARY % "system_c"})
        self.assertIn("_realpath$DARWIN_EXTSN:", lazy_link.assembly({"realpath$DARWIN_EXTSN": LIBRARY % "system_c"}))

    def test_the_name_of_a_missing_function_survives_an_interrupted_write(self) -> None:
        source = CHECK.replace("int no_such_function", f"{INTERRUPTED_WRITE}int no_such_function")
        self.assertEqual(lazy_link.link(self.arguments(source), {"no_such_function": LIBRARY % "system_c"}), 0)
        call = self.run_program("call")
        self.assertEqual(call.stderr, "weavon: this macOS has no function no_such_function\n")

    def test_the_resolver_compiles_without_a_warning_and_only_for_apple_silicon(self) -> None:
        def compiled(*flags: str) -> subprocess.CompletedProcess:
            command = ["cc", *flags, "-c", str(lazy_link.RESOLVER), "-o", str(self.folder / "resolver.o")]
            return subprocess.run(command, capture_output=True, text=True)

        strict = compiled(*STRICT)
        self.assertEqual((strict.returncode, strict.stderr), (0, ""))
        other = compiled("-arch", "x86_64")
        self.assertEqual(other.returncode, 1)
        self.assertIn("lazy_imports.c needs macOS on Apple silicon", other.stderr)


if __name__ == "__main__":
    unittest.main()
