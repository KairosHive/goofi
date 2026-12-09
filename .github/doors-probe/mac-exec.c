/* Starts argv[1] with the remaining arguments and reports how it ended: the parent of the
 * hardened-runtime fixture (signed with and without `--options runtime`). With `-l PATH` it
 * loads a library instead (library validation). */
#include <dlfcn.h>
#include <spawn.h>
#include <stdio.h>
#include <string.h>
#include <sys/wait.h>

extern char **environ;

int main(int argc, char **argv) {
	if (argc > 2 && strcmp(argv[1], "-l") == 0) {
		void *h = dlopen(argv[2], RTLD_NOW);
		if (h) printf("loaded\n");
		else printf("refused: %s\n", dlerror());
		return h ? 0 : 1;
	}
	if (argc < 2) return 2;
	pid_t pid;
	int status, e = posix_spawn(&pid, argv[1], NULL, NULL, argv + 1, environ);
	if (e != 0) {
		printf("spawn refused: %s\n", strerror(e));
		return 1;
	}
	waitpid(pid, &status, 0);
	if (WIFSIGNALED(status)) printf("killed by signal %d\n", WTERMSIG(status));
	else printf("exit %d\n", WEXITSTATUS(status));
	return 0;
}
