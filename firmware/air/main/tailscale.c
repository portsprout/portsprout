// MIT. The Tailscale service: MicroLink calls for src/tailscale.rs.
#include <string.h>
#include "esp_netif.h"
#include "esp_netif_net_stack.h"
#include "esp_timer.h"
#include "freertos/FreeRTOS.h"
#include "freertos/semphr.h"
#include "lwip/netif.h"
#include "microlink.h"
#include "microlink_internal.h"
#include "ml_filter.h"
#include "ml_router.h"
#include "listen.h"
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
#ifndef CONFIG_ML_HOST_ROUTER
#error "A stored route would never open: turn on ML_HOST_ROUTER"
#endif
#ifdef CONFIG_ML_ENABLE_CONFIG_HTTPD
#error "The configuration server stores and serves credentials: turn off ML_ENABLE_CONFIG_HTTPD"
#endif

static microlink_t *ml;
static SemaphoreHandle_t lock;

// The key is present after a change to this service. Without one the control server
// answers with a login link.
bool air_ts_start(uint32_t priority_peer, const char *auth_key, uint32_t host_route) {
    microlink_config_t config = {
        .auth_key = auth_key,
        .device_name = "portsprout-air",
        .enable_derp = true,
        .enable_stun = true,
        .enable_disco = true,
        .max_peers = CONFIG_ML_MAX_PEERS,
        .priority_peer_ip = priority_peer,
        .wifi_tx_power_dbm = air_tx_power_dbm(),
        .host_route = host_route,
    };
    static StaticSemaphore_t memory;
    lock = xSemaphoreCreateMutexStatic(&memory);
    ml = microlink_init(&config);
    return ml && microlink_start(ml) == ESP_OK;
}
int air_ts_state(void) { return ml ? microlink_get_state(ml) : 0; }
uint32_t air_ts_ip(void) { return ml ? microlink_get_vpn_ip(ml) : 0; }
// Whether data can be sent to this peer now. MicroLink forgets it when the session ends.
bool air_ts_session(uint32_t peer) { return ml_wg_mgr_peer_is_up(ml, peer); }
size_t air_ts_url(char *buf, size_t len) {
    return microlink_get_auth_url(ml, buf, len) == ESP_OK ? strnlen(buf, len) : 0;
}

typedef struct {
    struct netif *netif;
    uint32_t *address;
    uint8_t *router;
} network_t;
// Runs on the task of lwIP, which owns the table of hardware addresses.
static esp_err_t read_network(void *arg) {
    const network_t *to = arg;
    to->address[0] = ntohl(netif_ip4_addr(to->netif)->addr);
    to->address[1] = ntohl(netif_ip4_netmask(to->netif)->addr);
    to->address[2] = ntohl(netif_ip4_gw(to->netif)->addr);
    const uint8_t *router = ml_router_gateway_of(to->netif);
    if (router) memcpy(to->router, router, 6);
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

// The router, which exists once the service has started
// Before the start only the main task is here.
void air_ts_lock(void) {
    if (lock) xSemaphoreTake(lock, portMAX_DELAY);
}
void air_ts_unlock(void) {
    if (lock) xSemaphoreGive(lock);
}
uint32_t air_ts_route_host(void) { return ml ? ml_router_target() : 0; }
void air_ts_route_allow(const ml_router_port_t *ports, int n, const uint8_t gateway[6]) {
    if (ml) ml_router_allow(ports, n, gateway);
}
void air_ts_route_pause(void) {
    if (ml) ml_router_pause();
}
void air_ts_route_close(void) {
    if (ml) ml_router_close();
}
// In the order of src/tailscale.rs and of the answer in README.md
_Static_assert(ML_ROUTER_DROPS == 11, "Each reason is a part of the answer");
void air_ts_route_report(uint32_t out[8 + ML_ROUTER_DROPS]) {
    ml_router_state_t state = {.control_age_s = UINT32_MAX, .target_age_s = UINT32_MAX};
    ml_router_stats_t stats = {0};
    ml_filter_stats_t filter = {0};
    if (ml) {
        ml_router_get_state(esp_timer_get_time() / 1000000, &state);
        ml_router_get_stats(&stats);
        ml_filter_get_stats(&filter);
    }
    const uint32_t first[8] = {state.approved, state.control_alive, state.control_age_s, state.target_age_s,
                               stats.flows, stats.to_lan, stats.to_tunnel, filter.dropped};
    memcpy(out, first, sizeof first);
    memcpy(out + 8, stats.dropped, sizeof stats.dropped);
}
// MicroLink names its interface itself and gives it no number.
bool air_tunnel_name(char *name) {
    strcpy(name, "wg0");
    return true;
}
