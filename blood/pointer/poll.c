#include "native.h"

#include <errno.h>
#include <poll.h>
#include <unistd.h>

int32_t cue_desktop_stdin_ready(int32_t timeout_ms) {
    struct pollfd input = { .fd = STDIN_FILENO, .events = POLLIN };
    int n = poll(&input, 1, timeout_ms);
    return n > 0 || (n < 0 && errno != EINTR);
}
