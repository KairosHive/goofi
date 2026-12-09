/* Goofi.app/Contents/MacOS/goofi: the fixed program of the app bundle, a stand-in.
 *
 * The bundle is never written. The install root is the user's own folder,
 * ~/Library/Application Support/goofi (GOOFI_INSTALL_ROOT for the launcher). The bundle carries
 * the launcher (Contents/Helpers/goofi-launcher, where Apple places a helper tool) and one version tree with its receipt
 * (Contents/Resources/seed: VERSION, install.json, tree/). At each start:
 *   1. If the root has no tree of the shipped version, copy it there (into a staging name, then
 *      one rename) and let the launcher adopt it (`--adopt V`): with no current version it is
 *      current; over an older one it is tried at this start; over a newer one nothing changes.
 *   2. Exec the bundle's launcher with the same arguments.
 * The icon runs Contents/MacOS/goofi-open, the main executable of the bundle: it runs this stub
 * as `goofi open` in a new session and ends, so a second click starts the app again.
 * So a bundle that a package manager replaces never takes away a newer tree, and the button's
 * update never writes into the bundle.
 */
#include <errno.h>
#include <limits.h>
#include <mach-o/dyld.h>
#include <pwd.h>
#include <spawn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/wait.h>
#include <unistd.h>

extern char **environ;

static int run(char *const argv[]) {
	pid_t pid;
	int status;
	if (posix_spawn(&pid, argv[0], NULL, NULL, argv, environ) != 0) return -1;
	if (waitpid(pid, &status, 0) < 0) return -1;
	return WIFEXITED(status) ? WEXITSTATUS(status) : 128;
}

static int mkdirs(const char *path) {
	char p[PATH_MAX];
	snprintf(p, sizeof p, "%s", path);
	for (char *s = p + 1; *s; s++) {
		if (*s == '/') {
			*s = 0;
			if (mkdir(p, 0755) != 0 && errno != EEXIST) return -1;
			*s = '/';
		}
	}
	return (mkdir(p, 0755) != 0 && errno != EEXIST) ? -1 : 0;
}

int main(int argc, char **argv) {
	char exe[PATH_MAX], real[PATH_MAX], res[PATH_MAX], launcher[PATH_MAX], seed[PATH_MAX];
	char root[PATH_MAX], tree[PATH_MAX], stage[PATH_MAX], from[PATH_MAX], receipt[PATH_MAX], path[PATH_MAX];
	char version[64] = {0};
	uint32_t size = sizeof exe;
	if (_NSGetExecutablePath(exe, &size) != 0 || !realpath(exe, real)) {
		fprintf(stderr, "goofi: cannot find the app bundle\n");
		return 70;
	}
	*strrchr(real, '/') = 0; /* Contents/MacOS */
	*strrchr(real, '/') = 0; /* Contents */
	snprintf(res, sizeof res, "%s/Resources", real);
	snprintf(launcher, sizeof launcher, "%s/Helpers/goofi-launcher", real);
	snprintf(seed, sizeof seed, "%s/seed", res);

	const char *home = getenv("HOME");
	if (!home || !*home) {
		struct passwd *pw = getpwuid(getuid());
		home = pw ? pw->pw_dir : NULL;
	}
	if (!home) {
		fprintf(stderr, "goofi: no home folder\n");
		return 70;
	}
	const char *given = getenv("GOOFI_INSTALL_ROOT");
	if (given && *given) snprintf(root, sizeof root, "%s", given);
	else snprintf(root, sizeof root, "%s/Library/Application Support/goofi", home);
	setenv("GOOFI_INSTALL_ROOT", root, 1);

	snprintf(path, sizeof path, "%s/VERSION", seed);
	FILE *f = fopen(path, "r");
	if (!f || !fgets(version, sizeof version, f)) {
		fprintf(stderr, "goofi: the app carries no version\n");
		return 70;
	}
	fclose(f);
	version[strcspn(version, "\r\n")] = 0;

	snprintf(tree, sizeof tree, "%s/versions/%s", root, version);
	struct stat st;
	if (stat(tree, &st) != 0) {
		snprintf(path, sizeof path, "%s/versions", root);
		if (mkdirs(path) != 0) {
			fprintf(stderr, "goofi: cannot make %s: %s\n", path, strerror(errno));
			return 70;
		}
		snprintf(receipt, sizeof receipt, "%s/install.json", root);
		if (stat(receipt, &st) != 0) {
			snprintf(from, sizeof from, "%s/install.json", seed);
			char *cp[] = {"/bin/cp", from, receipt, NULL};
			if (run(cp) != 0) return 70;
		}
		snprintf(stage, sizeof stage, "%s/versions/.place-%s-%d", root, version, (int)getpid());
		snprintf(from, sizeof from, "%s/tree", seed);
		char *cp[] = {"/bin/cp", "-R", from, stage, NULL};
		if (run(cp) != 0 || rename(stage, tree) != 0) {
			fprintf(stderr, "goofi: cannot place version %s in %s\n", version, root);
			return 70;
		}
		char *adopt[] = {launcher, "--adopt", version, NULL};
		int code = run(adopt);
		if (code != 0) fprintf(stderr, "goofi: adopt %s: exit %d\n", version, code);
	}
#ifdef EXEC_OPEN
	/* BROKEN control of round 14: the stub is the main executable of the bundle and becomes the
	 * launcher of `goofi open` in the app's own process. */
	char *opened[argc + 2];
	opened[0] = launcher;
	opened[1] = "open";
	for (int i = 1; i < argc; i++) opened[i + 1] = argv[i];
	opened[argc + 1] = NULL;
	execv(launcher, opened);
#else
	argv[0] = launcher;
	execv(launcher, argv);
#endif
	fprintf(stderr, "goofi: cannot start the launcher: %s\n", strerror(errno));
	(void)argc;
	return 70;
}
