// MIT. Sockets of the test service. Uses lwIP only: test/ runs it on a computer.
#include "listen.h"
#include "lwip/sockets.h"

static uint32_t reserved_peer;

void air_reserve(uint32_t peer) { reserved_peer = peer; }

int air_listen(uint32_t ip, uint16_t port) {
    struct sockaddr_in local = {
        .sin_family = AF_INET, .sin_port = htons(port), .sin_addr.s_addr = htonl(ip)};
    struct timeval wait = {.tv_sec = 5};
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) return -1;
    if (bind(fd, (struct sockaddr *)&local, sizeof local) || listen(fd, 1) ||
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &wait, sizeof wait)) {
        close(fd);
        return -1;
    }
    return fd;
}

int air_accept(int listener) { return accept(listener, NULL, NULL); }

bool air_from_reserved_peer(int fd) {
    struct sockaddr_in from;
    socklen_t len = sizeof from;
    return reserved_peer && getpeername(fd, (struct sockaddr *)&from, &len) == 0 &&
           from.sin_family == AF_INET && ntohl(from.sin_addr.s_addr) == reserved_peer;
}
