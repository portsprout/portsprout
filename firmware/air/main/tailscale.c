// MIT. The Tailscale service: MicroLink calls for src/tailscale.rs.
#include <string.h>
#include "listen.h"
#include "microlink.h"
#include "service.h"

// A build directory keeps its old configuration when the defaults change.
#ifdef CONFIG_ML_OTA_ROLLBACK
#error "MicroLink would keep an update that the reserved peer cannot reach: turn off ML_OTA_ROLLBACK"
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
// MicroLink names its interface itself and gives it no number.
bool air_tunnel_name(char *name) {
    strcpy(name, "wg0");
    return true;
}
