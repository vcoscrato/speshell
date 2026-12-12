/* The rig has no logind: preloaded into polkitd, this tells it every process is in the
 * session RIG_SESSION (default c1), which /rig/polkit.sh describes under /run/systemd. */
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>

static int session(char **out) {
    const char *s = getenv("RIG_SESSION");
    *out = strdup(s && *s ? s : "c1");
    return *out ? 0 : -12;
}

int sd_pid_get_session(pid_t pid, char **out) { (void)pid; return session(out); }
int sd_pidfd_get_session(int fd, char **out) { (void)fd; return session(out); }
