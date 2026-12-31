// MIT. ESP-IDF and MicroLink calls for the Rust application.
#include <stdlib.h>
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
#include "freertos/freertos_debug.h"
#include "freertos/task.h"
#include "listen.h"
#include "lwip/dns.h"
#include "lwip/ip4_addr.h"
#include "lwip/netif.h"
#include "lwip/tcpip.h"
#include "microlink.h"
#include "nvs_flash.h"
#include "storage.h"

// A build directory keeps its old configuration when the defaults change.
#ifdef CONFIG_ML_OTA_ROLLBACK
#error "MicroLink would keep an update that the reserved peer cannot reach: turn off ML_OTA_ROLLBACK"
#endif
#ifndef CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE
#error "An update that does not work would stay: turn on BOOTLOADER_APP_ROLLBACK_ENABLE"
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

#define CHECK(x) do { if (!(x)) return false; } while (0)
#define OK(x) CHECK((x) == ESP_OK)
// 11 dBm, the middle of the range that works on the tested board. More power
// distorts its signal: 15 dBm is erratic and nothing gets through at 20 dBm.
#define TX_POWER_QUARTER_DBM 44

extern void air_main(void) __attribute__((noreturn));
extern void air_server(void) __attribute__((noreturn));
extern void air_packet_out(const uint8_t *packet, size_t len, uint8_t *frame, size_t frame_len);

static volatile bool got_ip;
static bool have_network;
static microlink_t *ml;
static struct netif usb_if;

void air_usb_start(uint32_t rx, uint32_t tx) {
    usb_serial_jtag_driver_config_t usb = {.tx_buffer_size = tx, .rx_buffer_size = rx};
    ESP_ERROR_CHECK(usb_serial_jtag_driver_install(&usb));
    usb_serial_jtag_vfs_use_driver();
}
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

// The memory report. The handshake task lives for a few seconds at most, so its
// stack is measured when it ends.
static uint32_t allocation_failures, handshake_overlaps, ended_handshake_stack = UINT32_MAX;
static void on_allocation_failure(size_t size, uint32_t caps, const char *function) {
    // MicroLink asks for external memory first, which this board does not have.
    if (!(caps & MALLOC_CAP_SPIRAM)) allocation_failures++;
}
void vTaskPreDeletionHook(void *task) {
    if (strcmp(pcTaskGetName(task), "wg_hs")) return;
    uint32_t unused = uxTaskGetStackHighWaterMark(task);
    if (unused < ended_handshake_stack) ended_handshake_stack = unused;
    // The idle task frees a stack. Until then a second task can get another one.
    if (xTaskGetHandle("wg_hs")) handshake_overlaps++;
}
static size_t put(uint8_t *out, size_t at, uint32_t value) {
    value = htonl(value);
    memcpy(out + at, &value, 4);
    return at + 4;
}
static size_t put_task(uint8_t *out, size_t at, const char *name, uint32_t unused) {
    strncpy((char *)out + at, name, 16);
    out[0]++;
    return put(out, at + 16, unused);
}
// Free, minimum free and largest block of the memory that DMA can use, failed
// allocations, handshake tasks whose memory overlapped, then the name and the
// unused stack bytes of each task.
size_t air_memory(uint8_t *out, size_t len) {
    size_t at = 1;
    out[0] = 0; // number of tasks
    at = put(out, at, heap_caps_get_free_size(MALLOC_CAP_DMA));
    at = put(out, at, heap_caps_get_minimum_free_size(MALLOC_CAP_DMA));
    at = put(out, at, heap_caps_get_largest_free_block(MALLOC_CAP_DMA));
    at = put(out, at, allocation_failures);
    at = put(out, at, handshake_overlaps);
    if (ended_handshake_stack != UINT32_MAX) at = put_task(out, at, "wg_hs ended", ended_handshake_stack);
    TaskIterator_t it = {0};
    vTaskSuspendAll();
    while (at + 20 <= len && xTaskGetNext(&it) != -1)
        if (it.pxTaskHandle)
            at = put_task(out, at, pcTaskGetName(it.pxTaskHandle), uxTaskGetStackHighWaterMark(it.pxTaskHandle));
    xTaskResumeAll();
    return at;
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
    // With 802.11n, but without aggregated reception (sdkconfig.defaults).
    // Limited to 802.11b/g, the access point fell back to 1 Mbit/s.
    OK(esp_wifi_set_protocol(WIFI_IF_STA, WIFI_PROTOCOL_11B | WIFI_PROTOCOL_11G | WIFI_PROTOCOL_11N));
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

void air_forget(void) {
    air_erase();
    esp_restart();
}

// Updates. Only the reserved peer may write.
static esp_ota_handle_t ota;
static const esp_partition_t *ota_slot;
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
static struct {
    uint8_t packet[1500];
    uint8_t frame[3004]; // every byte escaped
} *uplink; // allocated when the uplink starts, and never freed
static err_t uplink_output(struct netif *netif, struct pbuf *p, const ip4_addr_t *to) {
    if (p->tot_len > sizeof uplink->packet) return ERR_BUF;
    pbuf_copy_partial(p, uplink->packet, p->tot_len, 0);
    air_packet_out(uplink->packet, p->tot_len, uplink->frame, sizeof uplink->frame);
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
    CHECK(uplink = malloc(sizeof *uplink));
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
    air_reserve(priority_peer);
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

static void server_task(void *arg) { air_server(); }
bool air_spawn_server(void) { return xTaskCreate(server_task, "service", 4096, NULL, 4, NULL) == pdPASS; }

void app_main(void) {
    heap_caps_register_failed_alloc_callback(on_allocation_failure);
    // Never erase on error: the node identity lives here.
    ESP_ERROR_CHECK(nvs_flash_init());
    ESP_ERROR_CHECK(esp_netif_init());
    ESP_ERROR_CHECK(esp_event_loop_create_default());
    air_main();
}
