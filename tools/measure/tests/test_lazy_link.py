import platform
import re
import signal
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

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
LIBRARY = "/usr/lib/system/lib%s.dylib"


@unittest.skipUnless(sys.platform == "darwin" and platform.machine() == "arm64", "needs macOS on Apple silicon")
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

    def test_a_weak_import_stays_an_import(self) -> None:
        self.assertEqual(lazy_link.main(self.arguments(WEAK)), 0)
        self.assertIn("getentropy", self.imports())
        self.assertEqual(self.run_program().returncode, 0)

    def test_a_program_with_a_different_name_keeps_its_imports(self) -> None:
        source = CALLS.replace("extern const", "//")
        self.assertEqual(lazy_link.main(self.arguments(source, "build-script")), 0)
        self.assertIn("getppid", self.imports("build-script"))
        self.assertEqual(self.run_program(name="build-script").returncode, 9)


if __name__ == "__main__":
    unittest.main()
