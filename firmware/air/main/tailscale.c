// MIT. The Tailscale service: MicroLink calls for src/tailscale.rs.
#include <string.h>
#include "esp_netif.h"
#include "esp_netif_net_stack.h"
#include "listen.h"
#include "lwip/etharp.h"
#include "microlink.h"
#include "service.h"

// A build directory keeps its old configuration when the defaults change.
#ifdef CONFIG_ML_OTA_ROLLBACK
#error "MicroLink would keep an update that no manager can reach: turn off ML_OTA_ROLLBACK"
#endif
#ifndef CONFIG_ML_PACKET_FILTER_ENFORCE
#error "The access rules of the tailnet would not apply: choose ML_PACKET_FILTER_ENFORCE"
#endif
#ifndef CONFIG_ML_DERP_VERIFY_CERT
#error "Any relay would be trusted: turn on ML_DERP_VERIFY_CERT"
#endif
#ifndef CONFIG_LWIP_NETIF_LOOPBACK
#error "The tunnel is interface 0. Without loopback Wi-Fi could be 0 too and reach the service: turn on LWIP_NETIF_LOOPBACK"
#endif
#ifdef CONFIG_ML_ENABLE_CONFIG_HTTPD
#error "The configuration server stores and serves credentials: turn off ML_ENABLE_CONFIG_HTTPD"
#endif

static microlink_t *ml;

// The key is present after a change to this service. Without one the control server
// answers with a login link.
bool air_ts_start(uint32_t priority_peer, const char *auth_key) {
    microlink_config_t config = {
        .auth_key = auth_key,
        .device_name = "portsprout-air",
        .enable_derp = true,
        .enable_stun = true,
        .enable_disco = true,
        .max_peers = CONFIG_ML_MAX_PEERS,
        .priority_peer_ip = priority_peer,
        .wifi_tx_power_dbm = air_tx_power_dbm(),
    };
    ml = microlink_init(&config);
    return ml && microlink_start(ml) == ESP_OK;
}
int air_ts_state(void) { return ml ? microlink_get_state(ml) : 0; }
uint32_t air_ts_ip(void) { return ml ? microlink_get_vpn_ip(ml) : 0; }
size_t air_ts_url(char *buf, size_t len) {
    return microlink_get_auth_url(ml, buf, len) == ESP_OK ? strnlen(buf, len) : 0;
}

typedef struct {
    struct netif *netif;
    uint32_t *address;
    uint8_t *router;
} network_t;
// Runs on the task of lwIP, which owns the table of hardware addresses. An entry is removed
// after five minutes without use, when another one needs its place, and when the connection ends.
static esp_err_t read_network(void *arg) {
    const network_t *to = arg;
    const ip4_addr_t *gateway = netif_ip4_gw(to->netif), *found;
    struct eth_addr *router;
    to->address[0] = ntohl(netif_ip4_addr(to->netif)->addr);
    to->address[1] = ntohl(netif_ip4_netmask(to->netif)->addr);
    to->address[2] = ntohl(gateway->addr);
    if (ip4_addr_isany(gateway)) return ESP_OK;
    if (etharp_find_addr(to->netif, gateway, &router, &found) >= 0) memcpy(to->router, router->addr, 6);
    else etharp_request(to->netif, gateway); // for the next question
    return ESP_OK;
}
// Address, netmask and gateway in host byte order, the hardware address of the gateway if it is
// known, and the name. Returns the length of the name, or 0 without a network.
size_t air_ts_network(uint32_t address[3], uint8_t router[6], char name[32]) {
    size_t len = 0;
    esp_netif_t *wifi = air_network(name, &len);
    if (!wifi) return 0;
    network_t to = {esp_netif_get_netif_impl(wifi), address, router};
    return esp_netif_tcpip_exec(read_network, &to) == ESP_OK && address[0] ? len : 0;
}
// MicroLink names its interface itself and gives it no number.
bool air_tunnel_name(char *name) {
    strcpy(name, "wg0");
    return true;
}
