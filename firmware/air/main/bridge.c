// MIT. ESP-IDF and MicroLink calls for the Rust application.
#include <string.h>
#include "driver/usb_serial_jtag.h"
#include "driver/usb_serial_jtag_vfs.h"
#include "esp_app_desc.h"
#include "esp_event.h"
#include "esp_heap_caps.h"
#include "esp_log.h"
#include "esp_netif.h"
#include "esp_ota_ops.h"
#include "esp_system.h"
#include "esp_timer.h"
#include "esp_wifi.h"
#include "freertos/FreeRTOS.h"
#include "freertos/task.h"
#include "lwip/dns.h"
#include "lwip/ip4_addr.h"
#include "lwip/netif.h"
#include "lwip/sockets.h"
#include "lwip/tcpip.h"
#include "microlink.h"
#include "nvs.h"
#include "nvs_flash.h"

#define CHECK(x) do { if (!(x)) return false; } while (0)
#define OK(x) CHECK((x) == ESP_OK)
// 11 dBm, the middle of the range that works on the tested board. More power
// distorts its signal: 15 dBm is erratic and nothing gets through at 20 dBm.
#define TX_POWER_QUARTER_DBM 44

extern void air_main(void) __attribute__((noreturn));
extern void air_server(void) __attribute__((noreturn));
extern void air_packet_out(const uint8_t *packet, size_t len);

static volatile bool got_ip;
static bool have_network;
static microlink_t *ml;
static struct netif usb_if;
static uint32_t reserved_peer;

int air_usb_read(uint8_t *buf, size_t len, uint32_t ms) {
    return usb_serial_jtag_read_bytes(buf, len, pdMS_TO_TICKS(ms));
}
bool air_usb_write(const uint8_t *buf, size_t len, uint32_t ms) {
    return usb_serial_jtag_write_bytes(buf, len, pdMS_TO_TICKS(ms)) == (int)len;
}
void air_sleep(uint32_t ms) { vTaskDelay(pdMS_TO_TICKS(ms)); }
void air_heap(uint32_t out[3]) {
    out[0] = heap_caps_get_free_size(MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
    out[1] = heap_caps_get_minimum_free_size(MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
    out[2] = heap_caps_get_largest_free_block(MALLOC_CAP_INTERNAL | MALLOC_CAP_8BIT);
}

static void on_event(void *arg, esp_event_base_t base, int32_t id, void *data) {
    if (base == IP_EVENT && id == IP_EVENT_STA_GOT_IP) {
        got_ip = true;
        wifi_ap_record_t ap;
        if (esp_wifi_sta_get_ap_info(&ap) == ESP_OK)
            ESP_LOGW("air", "Wi-Fi up: %d dBm, channel %u, 11n %u", ap.rssi, ap.primary, ap.phy_11n);
    } else if (base == WIFI_EVENT && id == WIFI_EVENT_STA_DISCONNECTED && have_network) {
        got_ip = false;
        const wifi_event_sta_disconnected_t *e = data;
        ESP_LOGW("air", "Wi-Fi down: reason %u, %d dBm", e->reason, e->rssi);
        esp_wifi_connect();
    }
}
// Without an SSID the radio only runs, and joins nothing.
bool air_wifi_start(const uint8_t *ssid, size_t ssid_len, const uint8_t *pass, size_t pass_len) {
    wifi_config_t sta = {0};
    CHECK(ssid_len <= sizeof sta.sta.ssid && pass_len < sizeof sta.sta.password);
    have_network = ssid_len > 0;
    esp_log_level_set("wifi", ESP_LOG_WARN); // INFO prints the SSID and addresses
    esp_log_level_set("esp_netif_handlers", ESP_LOG_WARN);
    CHECK(esp_netif_create_default_wifi_sta());
    wifi_init_config_t init = WIFI_INIT_CONFIG_DEFAULT();
    OK(esp_wifi_init(&init));
    OK(esp_wifi_set_storage(WIFI_STORAGE_RAM)); // never write credentials to flash
    OK(esp_event_handler_register(IP_EVENT, IP_EVENT_STA_GOT_IP, on_event, NULL));
    OK(esp_event_handler_register(WIFI_EVENT, WIFI_EVENT_STA_DISCONNECTED, on_event, NULL));
    OK(esp_wifi_set_mode(WIFI_MODE_STA));
    // Without 802.11n. With it the tested board lost up to half of the packets
    // sent to it, on a link that is otherwise nearly free of loss.
    OK(esp_wifi_set_protocol(WIFI_IF_STA, WIFI_PROTOCOL_11B | WIFI_PROTOCOL_11G));
    if (have_network) {
        memcpy(sta.sta.ssid, ssid, ssid_len);
        memcpy(sta.sta.password, pass, pass_len);
        sta.sta.threshold.authmode = WIFI_AUTH_WPA2_PSK;
        // The default takes the first access point that answers, not the strongest.
        sta.sta.scan_method = WIFI_ALL_CHANNEL_SCAN;
        sta.sta.sort_method = WIFI_CONNECT_AP_BY_SIGNAL;
        esp_err_t err = esp_wifi_set_config(WIFI_IF_STA, &sta);
        explicit_bzero(&sta, sizeof sta);
        OK(err);
    }
    OK(esp_wifi_start());
    OK(esp_wifi_set_max_tx_power(TX_POWER_QUARTER_DBM));
    OK(esp_wifi_set_ps(WIFI_PS_NONE));
    return !have_network || esp_wifi_connect() == ESP_OK;
}
bool air_wifi_up(void) { return got_ip; }
int air_rssi(void) { // 0 when not associated
    int rssi;
    return got_ip && esp_wifi_sta_get_rssi(&rssi) == ESP_OK ? rssi : 0;
}

// Optional start without USB. The passphrase is then stored unencrypted in
// flash, like the node key.
size_t air_saved(uint8_t *buf, size_t len, uint32_t *peer) {
    nvs_handle_t nvs;
    if (nvs_open("air", NVS_READONLY, &nvs) != ESP_OK) return 0;
    if (nvs_get_blob(nvs, "wifi", buf, &len) != ESP_OK || nvs_get_u32(nvs, "peer", peer) != ESP_OK) len = 0;
    nvs_close(nvs);
    return len;
}
bool air_save(const uint8_t *buf, size_t len, uint32_t peer) {
    nvs_handle_t nvs;
    OK(nvs_open("air", NVS_READWRITE, &nvs));
    bool ok = nvs_set_blob(nvs, "wifi", buf, len) == ESP_OK && nvs_set_u32(nvs, "peer", peer) == ESP_OK &&
              nvs_commit(nvs) == ESP_OK;
    nvs_close(nvs);
    return ok;
}
void air_forget(void) {
    nvs_handle_t nvs;
    if (nvs_open("air", NVS_READWRITE, &nvs) == ESP_OK) {
        nvs_erase_all(nvs);
        nvs_commit(nvs);
        nvs_close(nvs);
    }
    esp_restart();
}

// Updates. WireGuard authenticates the source address of every tunnel packet,
// and only the reserved peer may write.
static esp_ota_handle_t ota;
static const esp_partition_t *ota_slot;
bool air_from_reserved_peer(int fd) {
    struct sockaddr_in from;
    socklen_t len = sizeof from;
    return reserved_peer && getpeername(fd, (struct sockaddr *)&from, &len) == 0 &&
           from.sin_family == AF_INET && ntohl(from.sin_addr.s_addr) == reserved_peer;
}
bool air_ota_begin(uint32_t size) {
    ota_slot = esp_ota_get_next_update_partition(NULL);
    CHECK(ota_slot && size && size <= ota_slot->size);
    return esp_ota_begin(ota_slot, OTA_WITH_SEQUENTIAL_WRITES, &ota) == ESP_OK;
}
bool air_ota_write(const uint8_t *buf, size_t len) { return esp_ota_write(ota, buf, len) == ESP_OK; }
// Checks the image, its chip type and its hash before it becomes the next to start.
bool air_ota_finish(bool complete) {
    if (!complete) {
        esp_ota_abort(ota);
        return false;
    }
    return esp_ota_end(ota) == ESP_OK && esp_ota_set_boot_partition(ota_slot) == ESP_OK;
}
void air_restart(void) { esp_restart(); }
static bool unconfirmed(void) {
    esp_ota_img_states_t state;
    return esp_ota_get_state_partition(esp_ota_get_running_partition(), &state) == ESP_OK &&
           state == ESP_OTA_IMG_PENDING_VERIFY;
}
void air_confirm(void) {
    if (unconfirmed()) esp_ota_mark_app_valid_cancel_rollback();
}
void air_rollback_if_unreachable(void) {
    static bool settled;
    if (settled) return;
    if (!unconfirmed()) settled = true;
    else if (esp_timer_get_time() > 600 * 1000000LL) esp_ota_mark_app_invalid_rollback_and_reboot();
}
uint32_t air_uptime(void) { return esp_timer_get_time() / 1000000; }
void air_build(uint8_t out[4]) { memcpy(out, esp_app_get_description()->app_elf_sha256, 4); }

// Development uplink: IP packets over the USB port instead of Wi-Fi.
static err_t uplink_output(struct netif *netif, struct pbuf *p, const ip4_addr_t *to) {
    static uint8_t flat[1500];
    if (p->tot_len > sizeof flat) return ERR_BUF;
    pbuf_copy_partial(p, flat, p->tot_len, 0);
    air_packet_out(flat, p->tot_len);
    return ERR_OK;
}
static err_t uplink_init(struct netif *netif) {
    netif->name[0] = 'u';
    netif->name[1] = 's';
    netif->mtu = 1500;
    netif->output = uplink_output;
    return ERR_OK;
}
bool air_uplink_start(void) {
    // RFC 2544 test addresses, only seen by the relay on the host
    ip4_addr_t ip, mask, gw;
    IP4_ADDR(&ip, 198, 18, 0, 2);
    IP4_ADDR(&mask, 255, 255, 255, 252);
    IP4_ADDR(&gw, 198, 18, 0, 1);
    ip_addr_t dns = IPADDR4_INIT_BYTES(198, 18, 0, 1);
    LOCK_TCPIP_CORE();
    bool ok = netif_add(&usb_if, &ip, &mask, &gw, NULL, uplink_init, tcpip_input) != NULL;
    if (ok) {
        netif_set_default(&usb_if);
        netif_set_up(&usb_if);
        netif_set_link_up(&usb_if);
        dns_setserver(0, &dns);
    }
    UNLOCK_TCPIP_CORE();
    return ok;
}
void air_uplink_input(const uint8_t *packet, size_t len) {
    if (!len || len > 1500) return;
    struct pbuf *p = pbuf_alloc(PBUF_RAW, len, PBUF_RAM);
    if (!p) return;
    pbuf_take(p, packet, len);
    if (usb_if.input(p, &usb_if) != ERR_OK) pbuf_free(p);
}

bool air_ts_start(uint32_t priority_peer) {
    reserved_peer = priority_peer;
    // No auth key: the control server answers with a login link.
    microlink_config_t config = {
        .device_name = "portsprout-air",
        .enable_derp = true,
        .enable_stun = true,
        .enable_disco = true,
        .max_peers = CONFIG_ML_MAX_PEERS,
        .priority_peer_ip = priority_peer,
        .wifi_tx_power_dbm = TX_POWER_QUARTER_DBM / 4,
    };
    ml = microlink_init(&config);
    return ml && microlink_start(ml) == ESP_OK;
}
int air_ts_state(void) { return ml ? microlink_get_state(ml) : 0; }
uint32_t air_ts_ip(void) { return ml ? microlink_get_vpn_ip(ml) : 0; }
size_t air_ts_url(char *buf, size_t len) {
    return microlink_get_auth_url(ml, buf, len) == ESP_OK ? strnlen(buf, len) : 0;
}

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
static void server_task(void *arg) { air_server(); }
void air_spawn_server(void) { xTaskCreate(server_task, "service", 4096, NULL, 4, NULL); }

void app_main(void) {
    usb_serial_jtag_driver_config_t usb = {.tx_buffer_size = 8192, .rx_buffer_size = 4096};
    ESP_ERROR_CHECK(usb_serial_jtag_driver_install(&usb));
    usb_serial_jtag_vfs_use_driver();
    // Never erase on error: the node identity lives here.
    ESP_ERROR_CHECK(nvs_flash_init());
    ESP_ERROR_CHECK(esp_netif_init());
    ESP_ERROR_CHECK(esp_event_loop_create_default());
    air_main();
}
