// The sockets of the test service on a real lwIP with two interfaces: Wi-Fi and
// the WireGuard tunnel. The clients are TCP segments written by hand.
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include "listen.h"
#include "lwip/netif.h"
#include "lwip/prot/ip.h"
#include "lwip/prot/ip4.h"
#include "lwip/prot/tcp.h"
#include "lwip/sockets.h"
#include "lwip/tcpip.h"

#define ADDR(a, b, c, d) ((uint32_t)(a) << 24 | (b) << 16 | (c) << 8 | (d))
#define PORT 7777
static const uint32_t NEIGHBOR = ADDR(192, 0, 2, 9);
static const uint32_t BOARD = ADDR(100, 64, 0, 2), RESERVED = ADDR(100, 64, 0, 1),
                      OTHER = ADDR(100, 64, 0, 3);

static int failed;
#define EXPECT(x) do { if (!(x)) { printf("%s:%d: %s\n", __func__, __LINE__, #x); failed++; } } while (0)

// The last TCP segment that left through each interface
typedef struct { struct netif netif; volatile bool sent; struct tcp_hdr tcp; uint32_t to; } port_t;
static port_t wifi, tunnel;

static err_t output(struct netif *netif, struct pbuf *p, const ip4_addr_t *to) {
    port_t *port = netif->state;
    struct ip_hdr ip;
    pbuf_copy_partial(p, &ip, sizeof ip, 0);
    pbuf_copy_partial(p, &port->tcp, sizeof port->tcp, IPH_HL_BYTES(&ip));
    port->to = ntohl(ip.dest.addr);
    port->sent = true;
    return ERR_OK;
}
static err_t setup(struct netif *netif) {
    netif->output = output;
    netif->mtu = 1420;
    return ERR_OK;
}
// As lwip_default_hooks.c in ESP-IDF
struct netif *route_by_source(const ip4_addr_t *src, const ip4_addr_t *dst) {
    struct netif *n;
    if (src && !ip4_addr_isany(src))
        NETIF_FOREACH(n)
            if (netif_is_up(n) && netif_is_link_up(n) && ip4_addr_cmp(src, netif_ip4_addr(n))) return n;
    return NULL;
}

static void nap(int ms) { usleep(ms * 1000); }

// The name of the tunnel, as the VPN service would report it
static char tunnel_name[IFNAMSIZ];
static bool have_tunnel = true;
bool air_tunnel_name(char *name) {
    strcpy(name, tunnel_name);
    return have_tunnel;
}

// The interface of the WireGuard image, with a number that lwIP assigns.
static void add_tunnel(void) {
    ip4_addr_t ip, mask, gw = {0};
    ip4_addr_set_u32(&ip, htonl(BOARD));
    IP4_ADDR(&mask, 255, 255, 255, 255);
    netif_add(&tunnel.netif, &ip, &mask, &gw, &tunnel, setup, tcpip_input);
    tunnel.netif.name[0] = 'w';
    tunnel.netif.name[1] = 'g';
    netif_set_up(&tunnel.netif);
    netif_set_link_up(&tunnel.netif);
    netif_index_to_name(netif_get_index(&tunnel.netif), tunnel_name);
}

static void start(bool wireguard) {
    ip4_addr_t ip, mask, gw;
    tcpip_init(NULL, NULL);
    LOCK_TCPIP_CORE();
    IP4_ADDR(&ip, 192, 0, 2, 2);
    IP4_ADDR(&mask, 255, 255, 255, 0);
    IP4_ADDR(&gw, 192, 0, 2, 1);
    netif_add(&wifi.netif, &ip, &mask, &gw, &wifi, setup, tcpip_input);
    wifi.netif.name[0] = 's';
    wifi.netif.name[1] = 't';
    netif_set_default(&wifi.netif);
    netif_set_up(&wifi.netif);
    netif_set_link_up(&wifi.netif);
    if (wireguard) {
        add_tunnel();
        UNLOCK_TCPIP_CORE();
        return;
    }
    // MicroLink links its interface into the list itself. Its number stays 0.
    strcpy(tunnel_name, "wg0");
    struct netif *n = &tunnel.netif;
    n->state = &tunnel;
    n->name[0] = 'w';
    n->name[1] = 'g';
    n->input = tcpip_input;
    setup(n);
    ip4_addr_set_u32(ip_2_ip4(&n->ip_addr), htonl(BOARD));
    IP4_ADDR(ip_2_ip4(&n->netmask), 255, 192, 0, 0);
    n->next = netif_list;
    netif_list = n;
    netif_set_up(n);
    netif_set_link_up(n);
    UNLOCK_TCPIP_CORE();
}

static void tunnel_link(bool up) {
    LOCK_TCPIP_CORE();
    if (up) netif_set_link_up(&tunnel.netif);
    else netif_set_link_down(&tunnel.netif); // no peer has a session
    UNLOCK_TCPIP_CORE();
}

static void segment(port_t *port, uint32_t from, uint16_t from_port, uint32_t seq, uint32_t ack,
                    uint8_t flags, const void *data, size_t len) {
    struct { struct ip_hdr ip; struct tcp_hdr tcp; uint8_t data[64]; } PACK_STRUCT_STRUCT s = {0};
    size_t total = IP_HLEN + TCP_HLEN + len;
    IPH_VHL_SET(&s.ip, 4, IP_HLEN / 4);
    IPH_LEN_SET(&s.ip, htons(total));
    IPH_TTL_SET(&s.ip, 64);
    IPH_PROTO_SET(&s.ip, IP_PROTO_TCP);
    s.ip.src.addr = htonl(from);
    s.ip.dest.addr = htonl(BOARD);
    s.tcp.src = htons(from_port);
    s.tcp.dest = htons(PORT);
    s.tcp.seqno = htonl(seq);
    s.tcp.ackno = htonl(ack);
    TCPH_HDRLEN_FLAGS_SET(&s.tcp, TCP_HLEN / 4, flags);
    s.tcp.wnd = htons(5000);
    if (len) memcpy(s.data, data, len);
    struct pbuf *p = pbuf_alloc(PBUF_RAW, total, PBUF_RAM);
    pbuf_take(p, &s, total);
    if (port->netif.input(p, &port->netif) != ERR_OK) pbuf_free(p);
}

// Opens a connection that arrives on `in`. Returns the interface that carried the
// answer, or NULL when the service did not accept it.
static uint16_t client = 40000;
static port_t *connect_from(port_t *in, uint32_t from) {
    wifi.sent = tunnel.sent = false;
    segment(in, from, ++client, 1000, 0, TCP_SYN, NULL, 0);
    nap(30);
    port_t *out = wifi.sent ? &wifi : tunnel.sent ? &tunnel : NULL;
    if (!out || TCPH_FLAGS(&out->tcp) != (TCP_SYN | TCP_ACK)) return NULL;
    EXPECT(out->to == from);
    segment(in, from, client, 1001, ntohl(out->tcp.seqno) + 1, TCP_ACK, NULL, 0);
    nap(10);
    return out;
}

static double now(void) {
    struct timespec t;
    clock_gettime(CLOCK_MONOTONIC, &t);
    return t.tv_sec + t.tv_nsec / 1e9;
}

static void test_the_tunnel_reaches_the_service(int listener) {
    port_t *out = connect_from(&tunnel, RESERVED);
    EXPECT(out == &tunnel);
    if (!out) return;
    int fd = air_accept(listener);
    EXPECT(fd >= 0 && air_from_reserved_peer(fd));
    segment(&tunnel, RESERVED, client, 1001, ntohl(out->tcp.seqno) + 1, TCP_ACK | TCP_PSH, "I\0\0\0", 5);
    char head[5];
    EXPECT(recv(fd, head, sizeof head, 0) == 5 && head[0] == 'I');
    close(fd);

    EXPECT(connect_from(&tunnel, OTHER) == &tunnel);
    fd = air_accept(listener);
    EXPECT(fd >= 0 && !air_from_reserved_peer(fd));
    close(fd);
    air_reserve(0);
    EXPECT(connect_from(&tunnel, RESERVED) == &tunnel);
    fd = air_accept(listener);
    EXPECT(fd >= 0 && !air_from_reserved_peer(fd));
    close(fd);
    air_reserve(RESERVED);
}

// Wi-Fi delivers packets for any address of the board. The packet filter only
// sees the tunnel, and only the tunnel authenticates the source address.
static void test_the_local_network_does_not(void) {
    for (int up = 0; up < 2; up++) {
        tunnel_link(up);
        EXPECT(!connect_from(&wifi, NEIGHBOR));
        EXPECT(!connect_from(&wifi, RESERVED));
        EXPECT(!connect_from(&wifi, OTHER));
    }
    tunnel_link(true);
}

static void test_a_silent_client_is_dropped(int listener) {
    EXPECT(connect_from(&tunnel, OTHER) == &tunnel);
    int fd = air_accept(listener);
    EXPECT(fd >= 0);
    struct timeval receive = {0}, send = {0};
    socklen_t len = sizeof receive;
    EXPECT(getsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &receive, &len) == 0);
    len = sizeof send;
    EXPECT(getsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &send, &len) == 0);
    EXPECT(receive.tv_sec > 0 && receive.tv_sec <= 60);
    EXPECT(send.tv_sec > 0 && send.tv_sec <= 60);
    if (receive.tv_sec) { // otherwise this would wait forever
        char head[5];
        double before = now();
        EXPECT(recv(fd, head, sizeof head, 0) < 0);
        EXPECT(now() - before < receive.tv_sec + 5);
    }
    close(fd);
}

static void test_without_a_tunnel_there_is_no_service(void) {
    char name[IFNAMSIZ];
    strcpy(name, tunnel_name);
    have_tunnel = false;
    EXPECT(air_listen(BOARD, PORT) < 0);
    have_tunnel = true;
    strcpy(tunnel_name, "wg9"); // no such interface
    EXPECT(air_listen(BOARD, PORT) < 0);
    strcpy(tunnel_name, ""); // no limit, for lwIP
    EXPECT(air_listen(BOARD, PORT) < 0);
    strcpy(tunnel_name, name);
}

int main(int argc, char **argv) {
    start(argc > 1 && !strcmp(argv[1], "wireguard"));
    printf("tunnel %s\n", tunnel_name);
    test_without_a_tunnel_there_is_no_service();
    air_reserve(RESERVED);
    int listener = air_listen(BOARD, PORT);
    if (listener < 0) {
        printf("cannot listen\n");
        return 1;
    }
    test_the_tunnel_reaches_the_service(listener);
    test_the_local_network_does_not();
    test_a_silent_client_is_dropped(listener);
    close(listener);
    printf(failed ? "%d checks failed\n" : "passed\n", failed);
    fflush(stdout);
    _exit(failed != 0);
}
