// MIT. Network interface, socket and storage of the WireGuard service for
// src/wireguard.rs.
#include <string.h>
#include "esp_log.h"
#include "esp_random.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/queue.h"
#include "freertos/task.h"
#include "listen.h"
#include "lwip/ip4.h"
#include "lwip/netdb.h"
#include "lwip/netif.h"
#include "lwip/sockets.h"
#include "lwip/tcpip.h"
#include "lwip/udp.h"
#include "nvs.h"
#include "tunnel_hook.h"

#if !LWIP_TCPIP_CORE_LOCKING
#error "The network task calls lwIP directly. See sdkconfig.wireguard."
#endif
// The sizes that crates/wg-node defines
#define MTU 1420
#define HEADROOM 16
#define TAILROOM 31
#define QUEUE_LENGTH 16
#define STACK_SIZE 8192

typedef struct {
    struct pbuf *p;
    uint32_t from;
    uint16_t port;
    bool outgoing;
} packet_t;

typedef struct {
    uint8_t *data;
    size_t len;
    uint32_t from;
    uint16_t port;
    bool outgoing;
} item_t;

extern void air_wg_task(void) __attribute__((noreturn));

static QueueHandle_t queue;
static struct netif tunnel;
static struct udp_pcb *udp;
// The packet in the hands of the task, and what happens to it afterwards.
static struct {
    struct pbuf *p;
    enum { DROP, SEND, DELIVER } next;
    ip_addr_t to;
    uint16_t port;
} current;

// Values are purged when they are replaced or erased. See storage.c.
// Returns 0 if there is no such value, and SIZE_MAX if it cannot be read.
size_t air_wg_get(const char *name, void *buf, size_t len) {
    nvs_handle_t nvs;
    esp_err_t err = nvs_open("wg", NVS_READONLY, &nvs);
    if (err == ESP_OK) {
        err = nvs_get_blob(nvs, name, buf, &len);
        nvs_close(nvs);
    }
    return err == ESP_OK ? len : err == ESP_ERR_NVS_NOT_FOUND ? 0 : SIZE_MAX;
}
bool air_wg_put(const char *name, const void *buf, size_t len) {
    nvs_handle_t nvs;
    if (nvs_open("wg", NVS_READWRITE_PURGE, &nvs) != ESP_OK) return false;
    bool ok = nvs_set_blob(nvs, name, buf, len) == ESP_OK && nvs_commit(nvs) == ESP_OK;
    nvs_close(nvs);
    return ok;
}
void air_wg_erase(void) {
    nvs_handle_t nvs;
    if (nvs_open("wg", NVS_READWRITE_PURGE, &nvs) != ESP_OK) return;
    nvs_erase_all(nvs);
    nvs_purge_all(nvs);
    nvs_commit(nvs);
    nvs_close(nvs);
}
void air_wg_random(void *buf, size_t len) { esp_fill_random(buf, len); }
uint64_t air_wg_uptime_ms(void) { return esp_timer_get_time() / 1000; }

static void push(packet_t packet) {
    if (xQueueSend(queue, &packet, 0) != pdTRUE) pbuf_free(packet.p); // full, like any network
}
static void on_datagram(void *arg, struct udp_pcb *pcb, struct pbuf *p, const ip_addr_t *from, u16_t port) {
    if (p->next) p = pbuf_coalesce(p, PBUF_RAW);
    // lwIP accepts the source 0.0.0.0 for DHCP. It cannot be answered.
    if (p->next || ip_addr_isany(from)) pbuf_free(p);
    else push((packet_t){.p = p, .from = ntohl(ip4_addr_get_u32(ip_2_ip4(from))), .port = port});
}
static err_t on_output(struct netif *netif, struct pbuf *p, const ip4_addr_t *to) {
    if (p->tot_len > MTU) return ERR_BUF;
    struct pbuf *copy = pbuf_alloc(PBUF_TRANSPORT, HEADROOM + p->tot_len + TAILROOM, PBUF_RAM);
    if (!copy) return ERR_MEM;
    pbuf_copy_partial(p, (uint8_t *)copy->payload + HEADROOM, p->tot_len, 0);
    push((packet_t){.p = copy, .outgoing = true});
    return ERR_OK;
}
static err_t on_init(struct netif *netif) {
    netif->name[0] = 'w';
    netif->name[1] = 'g';
    netif->mtu = MTU;
    netif->output = on_output;
    return ERR_OK;
}

// lwIP accepts packets for the address of any interface on every interface, and
// sends ICMP errors about them through the tunnel. The tunnel address is only
// reachable through the tunnel.
int air_ip4_input(struct pbuf *p, struct netif *from) {
    const struct ip_hdr *header = p->payload;
    ip4_addr_t to;
    if (from == &tunnel || p->len < IP_HLEN) return 0;
    ip4_addr_copy(to, header->dest);
    if (ip4_addr_isany_val(*netif_ip4_addr(&tunnel)) || !ip4_addr_eq(&to, netif_ip4_addr(&tunnel))) return 0;
    pbuf_free(p);
    return 1;
}

static void task(void *arg) { air_wg_task(); }

// The interface has no network behind it, only an address. lwIP selects it for
// packets with that source address, and it is never the default route.
bool air_wg_open(uint32_t address) {
    ip4_addr_t ip = {.addr = htonl(address)}, mask = {.addr = 0xffffffff}, gateway = {0};
    queue = xQueueCreate(QUEUE_LENGTH, sizeof(packet_t));
    if (!queue) return false;
    LOCK_TCPIP_CORE();
    udp = udp_new();
    bool ok = udp && udp_bind(udp, IP4_ADDR_ANY, 0) == ERR_OK &&
              netif_add(&tunnel, &ip, &mask, &gateway, NULL, on_init, tcpip_input);
    if (ok) {
        udp_recv(udp, on_datagram, NULL);
        netif_set_up(&tunnel);
        netif_set_link_up(&tunnel);
    }
    UNLOCK_TCPIP_CORE();
    return ok && xTaskCreate(task, "wireguard", STACK_SIZE, NULL, 5, NULL) == pdPASS;
}

bool air_tunnel_name(char *name) {
    LOCK_TCPIP_CORE();
    bool ok = netif_index_to_name(netif_get_index(&tunnel), name) != NULL;
    UNLOCK_TCPIP_CORE();
    return ok;
}

bool air_wg_next(item_t *item, uint32_t ms) {
    packet_t packet;
    if (xQueueReceive(queue, &packet, pdMS_TO_TICKS(ms)) != pdTRUE) return false;
    current.p = packet.p;
    current.next = DROP;
    *item = (item_t){packet.p->payload, packet.p->len, packet.from, packet.port, packet.outgoing};
    if (packet.outgoing) item->len -= HEADROOM + TAILROOM;
    return true;
}
void air_wg_done(void) {
    struct pbuf *p = current.p;
    current.p = NULL;
    if (current.next == DELIVER && tunnel.input(p, &tunnel) == ERR_OK) return;
    LOCK_TCPIP_CORE();
    if (current.next == SEND) udp_sendto(udp, p, &current.to, current.port);
    pbuf_free(p);
    UNLOCK_TCPIP_CORE();
}

// The current packet leaves after encryption in place, any other buffer as a copy.
void air_wg_send(uint32_t address, uint16_t port, const uint8_t *data, size_t len) {
    ip_addr_t to = IPADDR4_INIT(htonl(address));
    if (current.p && data == current.p->payload) {
        pbuf_realloc(current.p, len);
        current.next = SEND;
        current.to = to;
        current.port = port;
        return;
    }
    LOCK_TCPIP_CORE();
    struct pbuf *p = pbuf_alloc(PBUF_TRANSPORT, len, PBUF_RAM);
    if (p) {
        pbuf_take(p, data, len);
        udp_sendto(udp, p, &to, port);
        pbuf_free(p);
    }
    UNLOCK_TCPIP_CORE();
}

// The current packet goes to the IP stack after decryption in place.
void air_wg_deliver(const uint8_t *data, size_t len) {
    pbuf_remove_header(current.p, data - (const uint8_t *)current.p->payload);
    pbuf_realloc(current.p, len);
    current.next = DELIVER;
}

// Blocks for some seconds when the name server does not answer.
uint32_t air_wg_resolve(const char *name) {
    struct addrinfo hints = {.ai_family = AF_INET, .ai_socktype = SOCK_DGRAM}, *found = NULL;
    uint32_t address = 0;
    if (getaddrinfo(name, NULL, &hints, &found) == 0 && found)
        address = ntohl(((struct sockaddr_in *)found->ai_addr)->sin_addr.s_addr);
    if (found) freeaddrinfo(found);
    return address;
}
