/* BROKEN-variant helper: a Mach-O main executable for the round 9 layout (install root in
 * Contents/Resources/goofi). It only replaces the shell script, to separate the script from the
 * layout as a cause of a refused `open`. */
#include <limits.h>
#include <mach-o/dyld.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

int main(int argc, char **argv) {
	char exe[PATH_MAX], real[PATH_MAX], launcher[PATH_MAX];
	uint32_t size = sizeof exe;
	if (_NSGetExecutablePath(exe, &size) != 0 || !realpath(exe, real)) return 70;
	*strrchr(real, '/') = 0;
	*strrchr(real, '/') = 0;
	snprintf(launcher, sizeof launcher, "%s/Resources/goofi/goofi", real);
	argv[0] = launcher;
	execv(launcher, argv);
	perror("goofi: exec");
	(void)argc;
	return 70;
}
