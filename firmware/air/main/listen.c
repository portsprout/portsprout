// MIT. Sockets of the test service. Uses lwIP only: test/ runs it on a computer.
#include "listen.h"
#include "lwip/sockets.h"

static uint32_t reserved_peer;

void air_reserve(uint32_t peer) { reserved_peer = peer; }

// Limited to the interface of the tunnel. An address alone is not enough: lwIP takes
// packets for any address of the board from any interface, so that the local
// network would reach the service past the packet filter, with any source address.
int air_listen(uint32_t ip, uint16_t port) {
    struct sockaddr_in local = {
        .sin_family = AF_INET, .sin_port = htons(port), .sin_addr.s_addr = htonl(ip)};
    struct ifreq tunnel = {0};
    struct timeval wait = {.tv_sec = 5};
    // lwIP takes an empty name for no limit at all.
    if (!air_tunnel_name(tunnel.ifr_name) || !tunnel.ifr_name[0]) return -1;
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) return -1;
    if (setsockopt(fd, SOL_SOCKET, SO_BINDTODEVICE, &tunnel, sizeof tunnel) ||
        bind(fd, (struct sockaddr *)&local, sizeof local) ||
        listen(fd, 1) || setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &wait, sizeof wait)) {
        close(fd);
        return -1;
    }
    return fd;
}

// The service has one client at a time. lwIP does not copy the timeouts of the
// listener, and without them a client that falls silent would block it for good.
int air_accept(int listener) {
    struct timeval wait = {.tv_sec = 30};
    int fd = accept(listener, NULL, NULL);
    if (fd < 0) return -1;
    if (setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &wait, sizeof wait) ||
        setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &wait, sizeof wait)) {
        close(fd);
        return -1;
    }
    return fd;
}

// WireGuard authenticates the source address of every tunnel packet.
bool air_from_reserved_peer(int fd) {
    struct sockaddr_in from;
    socklen_t len = sizeof from;
    return reserved_peer && getpeername(fd, (struct sockaddr *)&from, &len) == 0 &&
           from.sin_family == AF_INET && ntohl(from.sin_addr.s_addr) == reserved_peer;
}
